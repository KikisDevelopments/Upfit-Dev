//! `addon run` and `check` end to end: a command edits a project without the app as
//! one undo step, needs consent, and add-on findings (with Fix) are in the shared list.

use std::path::{Path, PathBuf};
use std::process::Command;

use upfit_project::Project;
use upfit_scene::Scene;

fn cli(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).env_remove("UPFIT_ADDONS_DIR").output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

fn js(args: &[&str], code: i32) -> serde_json::Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let (c, out, err) = cli(&a);
    assert_eq!(c, code, "{a:?}\nstdout: {out}\nstderr: {err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{a:?}: stdout is not one JSON document ({e}):\n{out}"))
}

struct TmpDir(PathBuf);
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> TmpDir {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("run76_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    TmpDir(d)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn hash(s: &Scene) -> String {
    upfit_project::BlobHash::of(&serde_json::to_vec(s).unwrap()).hex()
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

#[test]
fn a_command_edits_a_project_as_one_undo_step() {
    let t = scratch("run");
    let (root, car) = (s(&t.0.join("addons")), t.0.join("car.upfit"));
    let mut sc = upfit_mesh::fixtures::vehicle_scene();
    let mut n = upfit_scene::Node::new("Light Bar 1", upfit_scene::NodeKind::Dummy);
    n.local = glam::Mat4::from_translation(glam::Vec3::Y);
    let chassis = sc.nodes.iter().position(|n| n.name == "chassis");
    sc.add_node(n, chassis);
    let start = hash(&sc);
    Project::create(&car, sc).unwrap();
    let car = s(&car);
    js(&["addon", "--addons-dir", &root, "install", &s(&repo().join("addons/_example_tools"))], 0);
    let run = |extra: &[&str]| {
        let mut a = vec!["addon", "--addons-dir", &root, "run", "tidy_names", "tidy", &car];
        a.extend_from_slice(extra);
        a.iter().map(|x| x.to_string()).collect::<Vec<_>>()
    };
    let call = |extra: &[&str], code: i32| {
        let v = run(extra);
        js(&v.iter().map(String::as_str).collect::<Vec<_>>(), code)
    };
    let now = || hash(Project::open(&car).unwrap().scene());

    // not built in, never allowed: refused, project untouched
    let v = run(&[]);
    let (c, _, err) = cli(&v.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(c == 3 && err.contains("--allow-edit"), "{c} {err}");
    assert_eq!(now(), start);
    let j = call(&["--allow-edit", "--dry-run"], 0);
    assert_eq!((j["changed"].as_bool(), j["undo_steps"].as_u64()), (Some(true), Some(0)));
    assert_eq!(now(), start);

    // the finding is in the shared list, next to the built-in ones
    let j = js(&["check", &car, "--addons-dir", &root], 0);
    let mine: Vec<_> = j["findings"].as_array().unwrap().iter().filter(|f| f["check"] == "tidy_names/untidy").cloned().collect();
    assert!(mine.iter().any(|f| f["finding"]["message"].as_str().unwrap().contains("Light Bar 1") && f["targets"]["nodes"][0]["name"] == "Light Bar 1"), "{j}");
    let l = js(&["check", &car, "--addons-dir", &root, "--list"], 0);
    assert!(l["checks"].as_array().unwrap().iter().any(|c| c["id"] == "tidy_names/untidy" && c["on"] == true));
    let j = js(&["check", &car, "--addons-dir", &root, "--no-addons"], 0);
    assert!(!j.to_string().contains("tidy_names"));

    // --out leaves the input alone
    let copy = s(&t.0.join("copy.upfit"));
    call(&["--allow-edit", "--out", &copy], 0);
    assert_eq!(now(), start);
    assert!(Project::open(&copy).unwrap().scene().nodes.iter().any(|n| n.name == "light_bar_1"));

    // allowed once and for all; the run is one step, undo restores the document
    js(&["addon", "--addons-dir", &root, "allow-edit", "tidy_names"], 0);
    let j = call(&["--arg", "prefix=my_", "--node", "Light Bar 1"], 0);
    assert_eq!((j["label"].as_str(), j["undo_steps"].as_u64()), (Some("Tidy names (example): Tidy names"), Some(1)));
    let mut p = Project::open(&car).unwrap();
    assert!(p.scene().nodes.iter().any(|n| n.name == "my_light_bar_1"));
    assert_eq!((p.undo_depth(), p.undo_label().as_deref()), (1, Some("Tidy names (example): Tidy names")));
    p.undo().unwrap();
    assert_eq!(hash(p.scene()), start);
    p.save().unwrap();
    drop(p);

    // Fix from the command line
    let j = js(&["check", &car, "--addons-dir", &root, "--fix", "tidy_names/untidy"], 0);
    assert!(!j["fixed"].as_array().unwrap().is_empty());
    assert!(!j["findings"].to_string().contains("tidy_names/untidy"), "{j}");
    let p = Project::open(&car).unwrap();
    assert!(p.scene().nodes.iter().any(|n| n.name == "light_bar_1"));
    drop(p);

    let v = run(&["--arg", "nope=1"]);
    assert_eq!(cli(&v.iter().map(String::as_str).collect::<Vec<_>>()).0, 3);
    js(&["addon", "--addons-dir", &root, "disable", "tidy_names"], 0);
    assert_eq!(cli(&["addon", "--addons-dir", &root, "run", "tidy_names", "tidy", &car]).0, 3);
}
