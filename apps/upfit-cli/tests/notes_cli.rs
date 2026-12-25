//! `upfit-cli project notes`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn cli(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

fn project(tag: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("notes104_{tag}_{}_{t}", std::process::id())).join("car.upfit");
    let mut s = upfit_scene::Scene::default();
    s.add_node(upfit_scene::Node::new("bonnet", upfit_scene::NodeKind::Dummy), None);
    upfit_project::Project::create(&d, s).unwrap();
    d
}

#[test]
fn notes_are_printed_added_and_ticked() {
    let d = project("cmd");
    let p = d.to_str().unwrap();
    let (c, out, _) = cli(&["project", "notes", p]);
    assert_eq!((c, out.trim()), (0, "0 item(s), 0 open"));
    assert!(!d.join("notes.json").exists(), "looking writes nothing");
    let (c, _, e) = cli(&["project", "notes", p, "--add", "fix the bonnet", "--add", "sirens"]);
    assert_eq!(c, 0, "{e}");
    let (c, out, _) = cli(&["project", "notes", p, "--done", "2"]);
    assert_eq!(c, 0);
    assert!(out.contains("  1 [ ] fix the bonnet") && out.contains("  2 [x] sirens") && out.contains("2 item(s), 1 open"), "{out}");
    let (c, out, _) = cli(&["--json", "project", "notes", p]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((c, v["items"][1]["done"].as_bool(), v["items"][0]["text"].as_str()), (0, Some(true), Some("fix the bonnet")));
}

#[test]
fn wrong_input_is_refused_and_writes_nothing() {
    let d = project("bad");
    let p = d.to_str().unwrap();
    for a in [["--done", "1"], ["--done", "0"], ["--add", "  "]] {
        let (c, _, e) = cli(&["project", "notes", p, a[0], a[1]]);
        assert_eq!(c, 3, "{a:?}: {e}");
    }
    assert!(!d.join("notes.json").exists());
    assert_eq!(cli(&["project", "notes", d.parent().unwrap().to_str().unwrap()]).0, 3);
}
