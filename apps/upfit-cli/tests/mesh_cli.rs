//! `upfit-cli mesh info|weld|recalc-normals|flip|detach|attach` on a synthetic project
//! (fixture cube): `--json` documents, exit codes (0 ok / 1 strict findings / 2 usage / 3
//! failure), one undo step per changing command, `--dry-run` writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

fn cli(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).output().unwrap();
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
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mesh_cli_{tag}_{}_{t}", std::process::id()));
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


fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn project(tag: &str) -> Proj {
    let g = scratch(tag);
    let d = g.join("cube.upfit");
    upfit_project::Project::create(&d, upfit_mesh::fixtures::cube_scene()).unwrap();
    Proj(g, d)
}
/// A project path that keeps its scratch folder alive (deleted with it).
struct Proj(#[allow(dead_code)] TmpDir, PathBuf);
impl std::ops::Deref for Proj {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.1
    }
}
impl AsRef<Path> for Proj {
    fn as_ref(&self) -> &Path {
        &self.1
    }
}


#[test]
fn mesh_cli_usage_and_failure_codes() {
    let d = scratch("codes");
    let p = project("codes");
    let ps = s(&p);
    assert_eq!(cli(&["mesh"]).0, 2, "missing subcommand");
    assert_eq!(js(&["mesh", "info", &ps, "--node", "nope"], 2)["ok"], false);
    assert_eq!(cli(&["mesh", "weld", &ps, "--node", "cube", "--tolerance", "0"]).0, 2, "bad tolerance");
    assert_eq!(cli(&["mesh", "flip", &ps, "--node", "cube"]).0, 2, "flip needs a face choice");
    assert_eq!(cli(&["mesh", "flip", &ps, "--node", "cube", "--faces", "0-99"]).0, 2, "face out of range");
    assert_eq!(cli(&["mesh", "flip", &ps, "--node", "cube", "--faces", "0", "--all"]).0, 2, "two face choices");
    assert_eq!(cli(&["mesh", "recalc-normals", &ps, "--node", "cube", "--weighting", "heavy"]).0, 2);
    assert_eq!(cli(&["mesh", "detach", &ps, "--node", "cube", "--material", "chrome"]).0, 2, "unknown material");
    // a .z3d / missing folder is a failure, nothing written
    let v = js(&["mesh", "weld", &s(&d.join("car.z3d")), "--node", "x"], 3);
    assert!(v["error"].as_str().unwrap().contains("not an Upfit project"), "{v}");
}

#[test]
fn mesh_cli_end_to_end_on_a_cube_project() {
    let p = project("e2e");
    let ps = s(&p);
    let v = js(&["mesh", "info", &ps], 0);
    assert_eq!(v["nodes"][0]["logical_vertices"], 8);
    assert_eq!(v["nodes"][0]["render_vertices"], 24);
    assert_eq!(v["nodes"][0]["hard_edges"], 12);
    assert_eq!(js(&["--strict", "mesh", "info", &ps, "--node", "#1"], 0)["findings"], 0);

    // dry run: reported, not written
    let v = js(&["mesh", "recalc-normals", &ps, "--node", "cube", "--angle", "180", "--dry-run"], 0);
    assert_eq!(v["changed"], true);
    assert_eq!(v["undo_steps"], 0);
    assert_eq!(js(&["mesh", "info", &ps], 0)["nodes"][0]["hard_edges"], 12);

    let v = js(&["mesh", "recalc-normals", &ps, "--node", "cube", "--angle", "180"], 0);
    assert_eq!(v["undo_steps"], 1);
    assert_eq!(v["after"]["hard_edges"], 0);
    assert!(v["geometry_payload_bytes"].as_u64().unwrap() > 0);

    let v = js(&["mesh", "flip", &ps, "--node", "cube", "--faces", "0-1"], 0);
    assert_eq!(v["label"], "Flip 2 faces");
    let v = js(&["mesh", "flip", &ps, "--node", "cube", "--faces", "0-1"], 0);
    assert_eq!(v["undo_steps"], 1);

    let v = js(&["mesh", "detach", &ps, "--node", "cube", "--material", "glass", "--name", "side"], 0);
    assert_eq!(v["after"]["faces"], 10);
    assert_eq!(v["detail"]["new_node"], 2);
    let v = js(&["mesh", "info", &ps, "--node", "side"], 0);
    assert_eq!(v["nodes"][0]["faces"], 2);

    let v = js(&["mesh", "attach", &ps, "--node", "cube", "--other", "side"], 0);
    assert_eq!(v["after"]["faces"], 12);
    assert_eq!(js(&["mesh", "info", &ps], 0)["nodes"].as_array().unwrap().len(), 1);

    // weld joins the attached side to the cube again (attach keeps it a separate piece)
    let v = js(&["mesh", "weld", &ps, "--node", "cube"], 0);
    assert_eq!(v["changed"], true);
    assert_eq!(v["before"]["logical_vertices"], 12);
    assert_eq!(v["after"]["logical_vertices"], 8);
    assert_eq!(v["after"]["border_edges"], 0);
    // nothing left to weld -> unchanged, exit 0
    let v = js(&["mesh", "weld", &ps, "--node", "cube"], 0);
    assert_eq!(v["changed"], false);

    // the project journal holds one step per changing command
    let (pr, _) = upfit_project::Project::open_with(&p, upfit_project::OpenOptions::default()).unwrap();
    assert_eq!(pr.undo_depth(), 6);
    assert_eq!(pr.scene().nodes.len(), 2);
}
