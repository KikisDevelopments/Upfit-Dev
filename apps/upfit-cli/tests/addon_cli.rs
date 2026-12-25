//! `upfit-cli addon ...` end to end with `--json` and the exit-code rules. Scratch
//! only below CARGO_TARGET_TMPDIR; every call passes --addons-dir (never the user's root).

use std::path::{Path, PathBuf};
use std::process::Command;

use glam::{Mat4, Vec3};
use upfit_scene::{Node, NodeKind, Scene};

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

fn scratch(tag: &str) -> TmpDir {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli38_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    TmpDir(d)
}
/// Scratch folder deleted when the test ends (test helpers no longer leak folders
/// under the target's tmp dir).
struct TmpDir(PathBuf);
impl std::ops::Deref for TmpDir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}
impl AsRef<std::path::Path> for TmpDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}


fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn dummy(sc: &mut Scene, name: &str, parent: Option<usize>, z: f32) -> usize {
    let mut n = Node::new(name, NodeKind::Dummy);
    n.local = Mat4::from_translation(Vec3::new(0.0, 0.0, z));
    sc.add_node(n, parent)
}

/// chassis; extra_1 {siren1, siren2}, extra_2 {siren3}, extra_ten {siren4}, extra_5, siren5 loose.
fn police(name: &str) -> Scene {
    let mut sc = Scene { name: name.into(), ..Default::default() };
    let c = dummy(&mut sc, "chassis", None, 0.0);
    let e1 = dummy(&mut sc, "extra_1", Some(c), 1.5);
    dummy(&mut sc, "siren1", Some(e1), 1.5);
    dummy(&mut sc, "siren2", Some(e1), 1.5);
    let e2 = dummy(&mut sc, "extra_2", Some(c), 1.2);
    dummy(&mut sc, "siren3", Some(e2), 1.2);
    let e10 = dummy(&mut sc, "extra_ten", Some(c), 0.6);
    dummy(&mut sc, "siren4", Some(e10), 0.6);
    dummy(&mut sc, "extra_5", Some(c), 1.0);
    dummy(&mut sc, "siren5", Some(c), 1.0);
    sc
}

#[test]
fn addon_cli_end_to_end() {
    let root = scratch("root");
    let ad = s(&root.join("addons"));
    let proj = root.join("car.upfit");
    let mut p = upfit_project::Project::create(&proj, police("car")).unwrap();
    p.save().unwrap();
    let depth0 = p.undo_depth();
    drop(p);
    let ps = s(&proj);

    // list: the native Mod kits built-in first, then the built-ins by id (ULC among them)
    let v = js(&["addon", "--addons-dir", &ad, "list"], 0);
    assert_eq!(v["addons"][0]["id"], "modkits");
    let ulc = v["addons"].as_array().unwrap().iter().find(|a| a["id"] == "ulc").expect("ulc listed");
    assert_eq!(ulc["source"], "builtin");
    // install the example from a folder, info, data defaults
    let v = js(&["addon", "--addons-dir", &ad, "install", &s(&repo().join("addons/_example"))], 0);
    assert_eq!(v["installed"]["id"], "hello");
    let v = js(&["addon", "--addons-dir", &ad, "info", "hello"], 0);
    assert_eq!(v["addon"]["forms"][0]["id"], "hello");
    assert!(v["addon"]["load_error"].is_null());
    // same id again: failure (3) with a JSON error document
    let v = js(&["addon", "--addons-dir", &ad, "install", &s(&repo().join("addons/_example"))], 3);
    assert_eq!(v["ok"], false);
    let v = js(&["addon", "--addons-dir", &ad, "data", "ulc", &ps], 0);
    assert_eq!(v["stored"], false);
    assert_eq!(v["data"]["ulc"]["location"], "root");

    // import the golden ulc.lua into the project: one undo step, journaled + saved
    let golden = repo().join("crates/upfit-addons/tests/golden/ulc_basic.lua");
    let v = js(&["addon", "--addons-dir", &ad, "import", "ulc", &ps, &s(&golden)], 0);
    assert_eq!(v["changed"], true);
    assert_eq!(v["data"]["ulc"]["buttons"][1]["label"], "STG 2");
    let p = upfit_project::Project::open(&proj).unwrap();
    assert_eq!(p.undo_depth(), depth0 + 1);
    drop(p);

    // run-export writes exactly the golden text back (names stay "upfcar")
    let out = root.join("export");
    let v = js(&["addon", "--addons-dir", &ad, "run-export", "ulc", &ps, "--layout", "fivem", "--out", &s(&out)], 0);
    assert_eq!(v["files"][0]["path"], "ulc.lua");
    let written = std::fs::read_to_string(out.join("fivem/ulc.lua")).unwrap();
    assert_eq!(written, std::fs::read_to_string(&golden).unwrap().replace("\r\n", "\n"));
    let v = js(&["addon", "--addons-dir", &ad, "run-export", "ulc", &ps, "--layout", "lml"], 0);
    assert_eq!(v["files"], serde_json::json!([]));

    // validate: warnings only (loose siren5) -> 0, with --strict -> 1
    let v = js(&["addon", "--addons-dir", &ad, "validate", "ulc", &ps], 0);
    assert_eq!(v["errors"], 0);
    assert!(v["findings"].as_array().unwrap().iter().any(|f| f["code"] == "ULC/W6"));
    js(&["--strict", "addon", "--addons-dir", &ad, "validate", "ulc", &ps], 1);
    // the example add-on reports an error -> 3
    let v = js(&["addon", "--addons-dir", &ad, "preview-states", "ulc", &ps], 0);
    let ids: Vec<&str> = v["states"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids[..4], ["off", "button_1", "button_2", "button_3"]);
    assert_eq!(v["states"][2]["sirens_lit"], serde_json::json!([1, 2, 3]));

    // enable / disable: user level and per project (journaled)
    let v = js(&["addon", "--addons-dir", &ad, "disable", "hello"], 0);
    assert_eq!(v["scope"], "user");
    let v = js(&["addon", "--addons-dir", &ad, "list"], 0);
    assert_eq!(v["addons"].as_array().unwrap().iter().find(|a| a["id"] == "hello").unwrap()["enabled"], false);
    let v = js(&["addon", "--addons-dir", &ad, "disable", "ulc", "--project", &ps], 0);
    assert_eq!((v["scope"].as_str(), v["changed"].as_bool()), (Some("project"), Some(true)));
    let p = upfit_project::Project::open(&proj).unwrap();
    assert_eq!(p.scene().prop(upfit_sdk::PROJECT_ENABLE_PROP), Some("{\"ulc\":false}"));
    drop(p);
    js(&["addon", "--addons-dir", &ad, "enable", "ulc", "--project", &ps], 0);

    // uninstall parks; built-ins refuse
    let v = js(&["addon", "--addons-dir", &ad, "uninstall", "hello"], 0);
    assert!(Path::new(v["parked"].as_str().unwrap()).join("main.lua").is_file());
    js(&["addon", "--addons-dir", &ad, "uninstall", "ulc"], 3);
    js(&["addon", "--addons-dir", &ad, "validate", "nope", &ps], 3);
    // new: scaffold loads, installs from a zip-less folder
    let nd = root.join("mine");
    let v = js(&["addon", "new", "my-addon", &s(&nd), "--name", "My \"quoted\" add-on"], 0);
    assert_eq!(v["id"], "my-addon");
    let v = js(&["addon", "--addons-dir", &ad, "install", &s(&nd)], 0);
    assert_eq!(v["installed"]["name"], "My \"quoted\" add-on");
    js(&["addon", "new", "Bad Id", &s(&root.join("bad"))], 3);
    // usage error
    let (c, _, _) = cli(&["addon", "--addons-dir", &ad, "frobnicate"]);
    assert_eq!(c, 2);
}

#[test]
fn package_with_addon_from_a_project() {
    let sample = repo().join("samples/basevertex.z3d");
    if !sample.is_file() {
        eprintln!("SKIP: samples/basevertex.z3d not present");
        return;
    }
    let root = scratch("pkg");
    let ad = s(&root.join("addons"));
    let z = upfit_z3d::Z3dFile::read(&sample).unwrap();
    let pz = upfit_z3d::Project::load(&z);
    let scene = upfit_z3d::project_to_scene(&z, &pz);
    let proj = root.join("bv.upfit");
    let mut p = upfit_project::Project::create(&proj, scene).unwrap();
    p.save().unwrap();
    drop(p);
    let ps = s(&proj);
    let cfg = root.join("ulc.lua");
    std::fs::write(&cfg, "return {names = {'bv'}, parkConfig = {}, brakeConfig = {}, hornConfig = {}, buttons = {{label = 'STG 1', key = 1, extra = 1}}}").unwrap();
    js(&["addon", "--addons-dir", &ad, "import", "ulc", &ps, &s(&cfg)], 0);
    let out = root.join("out");
    let v = js(&["package", &ps, "--name", "bv", "--out", &s(&out), "--addons-dir", &ad], 0);
    assert!(out.join("fivem/bv/ulc.lua").is_file(), "{v}");
    assert!(!out.join("lml/bv/ulc.lua").exists());
    assert!(v.to_string().contains("add-on ulc: error ULC/E1"), "basevertex has no extra_1: {v}");
    let out2 = root.join("out2");
    js(&["package", &ps, "--name", "bv", "--out", &s(&out2), "--no-addons"], 0);
    assert!(!out2.join("fivem/bv/ulc.lua").exists());
    for f in ["fxmanifest.lua", "data/vehicles.meta", "CREDITS.txt"] {
        assert_eq!(std::fs::read(out.join("fivem/bv").join(f)).unwrap(), std::fs::read(out2.join("fivem/bv").join(f)).unwrap(), "{f}");
    }
}

#[test]
fn cli_docs_cover_addon_commands() {
    let doc = std::fs::read_to_string(repo().join("docs/cli.md")).unwrap();
    for c in ["list", "info", "install", "uninstall", "enable", "disable", "run-export", "validate", "preview-states", "data", "import", "new"] {
        assert!(doc.contains(&format!("`upfit-cli addon {c}`")), "docs/cli.md lacks addon {c}");
    }
    assert!(doc.contains("--no-addons"));
}
