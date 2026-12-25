//! `upfit-cli mesh primitive|polygon|fill-hole|bridge|break|connect|align|select-info`
//! and `upfit-cli node align|disable` on a synthetic project (fixture cube): `--json`
//! documents, exit codes (0 ok / 1 strict findings / 2 usage / 3 failure or refusal), one undo
//! step per changing command, `--dry-run` writes nothing.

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

/// A project path whose scratch folder is deleted with it.
struct Proj(PathBuf, PathBuf);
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
impl Drop for Proj {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn project(tag: &str) -> Proj {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("create_cli_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("cube.upfit");
    upfit_project::Project::create(&p, upfit_mesh::fixtures::cube_scene()).unwrap();
    Proj(d, p)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn depth(p: &Path) -> usize {
    upfit_project::Project::open(p).unwrap().undo_depth()
}

#[test]
fn create_cli_codes() {
    let p = project("codes");
    let ps = s(&p);
    assert_eq!(cli(&["mesh", "primitive", &ps, "--shape", "pyramid", "--parent", "root"]).0, 2, "unknown shape");
    assert_eq!(cli(&["mesh", "primitive", &ps, "--shape", "box", "--parent", "nope"]).0, 2, "unknown parent");
    assert_eq!(cli(&["mesh", "primitive", &ps, "--shape", "box", "--parent", "root", "--size", "0,1,1"]).0, 2, "zero size");
    assert_eq!(cli(&["mesh", "primitive", &ps, "--shape", "box", "--parent", "root", "--surface", "116"]).0, 2, "--surface without --collision");
    assert_eq!(cli(&["mesh", "polygon", &ps, "--node", "cube", "--points", "v0;v1"]).0, 2, "two points");
    assert_eq!(cli(&["mesh", "polygon", &ps, "--node", "cube", "--points", "v0;v1;v2", "--mode", "zigzag"]).0, 2);
    assert_eq!(cli(&["mesh", "fill-hole", &ps, "--node", "cube"]).0, 2, "no hole choice");
    let v = js(&["mesh", "fill-hole", &ps, "--node", "cube", "--all"], 0);
    assert_eq!(v["changed"], false, "a closed cube has no hole: nothing to do");
    let v = js(&["mesh", "fill-hole", &ps, "--node", "cube", "--edges", "0"], 3);
    assert!(v["error"].as_str().unwrap().contains("no open boundary"), "{v}");
    assert_eq!(cli(&["mesh", "align", &ps, "--node", "cube", "--vertices", "0", "--axis", "y"]).0, 2, "--axis needs --value");
    assert_eq!(cli(&["mesh", "align", &ps, "--node", "cube", "--vertices", "0", "--axis", "y", "--value", "1", "--line", "0,0,0:1,0,0"]).0, 2, "two targets");
    assert_eq!(cli(&["mesh", "select-info", &ps, "--list", "open-edges"]).0, 2, "--list needs --node");
    assert_eq!(cli(&["node", "align", &ps, "--node", "cube"]).0, 2, "no target");
    assert_eq!(depth(&p), 0, "nothing written");
}

#[test]
fn create_cli_end_to_end() {
    let p = project("e2e");
    let ps = s(&p);
    // select-info on the closed cube: 0 open edges, 12 hard edges, 6 smoothing regions
    let v = js(&["--strict", "mesh", "select-info", &ps, "--node", "cube"], 0);
    assert_eq!(v["nodes"][0]["open_edges"], 0);
    assert_eq!(v["nodes"][0]["hard_edges"], 12);
    assert_eq!(v["nodes"][0]["smoothing_regions"], 6);

    // primitive: dry run first, then for real (one undo step)
    let v = js(&["mesh", "primitive", &ps, "--shape", "cylinder", "--parent", "root", "--radius", "0.05", "--height", "0.3", "--sides", "10", "--at", "0,1.5,0", "--dry-run"], 0);
    assert_eq!(v["undo_steps"], 0);
    assert_eq!(v["detail"]["triangles"], 40);
    let v = js(&["mesh", "primitive", &ps, "--shape", "cylinder", "--parent", "root", "--radius", "0.05", "--height", "0.3", "--sides", "10", "--at", "0,1.5,0", "--material", "glass"], 0);
    assert_eq!(v["undo_steps"], 1);
    assert_eq!(v["detail"]["name"], "cylinder");
    assert_eq!(v["detail"]["material"], 1);
    assert_eq!(v["after"]["border_edges"], 0, "closed");
    let v = js(&["mesh", "primitive", &ps, "--shape", "box", "--parent", "cube", "--size", "0.2,0.2,0.2", "--collision"], 0);
    assert_eq!(v["detail"]["name"], "cube [COL]");
    let v = js(&["mesh", "primitive", &ps, "--shape", "sphere", "--parent", "root", "--radius", "0.1", "--rings", "6", "--sides", "8", "--rotate", "90,0,0"], 0);
    assert_eq!(v["detail"]["triangles"], 8 * 2 * 4 + 16);
    for shape in ["cone", "capsule", "plane"] {
        assert_eq!(js(&["mesh", "primitive", &ps, "--shape", shape, "--parent", "root"], 0)["undo_steps"], 1, "{shape}");
    }
    assert_eq!(depth(&p), 6);

    // a hole: delete via polygon? delete is not a CLI command, so detach two faces (+X side)
    let v = js(&["mesh", "detach", &ps, "--node", "cube", "--faces", "0-1"], 0);
    assert_eq!(v["undo_steps"], 1);
    let v = js(&["mesh", "select-info", &ps, "--node", "cube", "--list", "loops"], 0);
    assert_eq!(v["nodes"][0]["open_edges"], 4);
    assert_eq!(v["nodes"][0]["boundary_loops"], 1);
    assert_eq!(v["list"][0].as_array().unwrap().len(), 4);
    let v = js(&["mesh", "select-info", &ps, "--node", "cube", "--list", "open-edges"], 0);
    let edges = v["list"].as_str().unwrap().to_string();
    let v = js(&["mesh", "fill-hole", &ps, "--node", "cube", "--edges", &edges], 0);
    assert_eq!(v["undo_steps"], 1);
    assert_eq!(v["detail"]["quality"]["triangles"], 2);
    assert_eq!(v["after"]["border_edges"], 0, "closed again");

    // break a corner, connect is refused on a cube corner pair that shares no polygon
    let v = js(&["mesh", "break", &ps, "--node", "cube", "--vertices", "0"], 0);
    assert_eq!(v["undo_steps"], 1);
    assert!(v["after"]["logical_vertices"].as_u64().unwrap() > v["before"]["logical_vertices"].as_u64().unwrap());
    let v = js(&["mesh", "connect", &ps, "--node", "cube", "--a", "1", "--b", "1"], 3);
    assert!(v["error"].as_str().unwrap().contains("two different"));

    // polygon from new points (world), fan
    let v = js(&["mesh", "polygon", &ps, "--node", "cube", "--points", "0,3,0;0,3,1;1,3,1;1,3,0", "--mode", "fan", "--world"], 0);
    assert_eq!(v["undo_steps"], 1);
    assert_eq!(v["detail"]["new_faces"].as_array().unwrap().len(), 2);

    // align: every vertex of the new fan to world Y = 2.5
    let info = js(&["mesh", "info", &ps, "--node", "cube"], 0);
    let n = info["nodes"][0]["logical_vertices"].as_u64().unwrap();
    let v = js(&["mesh", "align", &ps, "--node", "cube", "--vertices", &format!("{}-{}", n - 4, n - 1), "--axis", "y", "--value", "2.5"], 0);
    assert_eq!(v["detail"]["moved"], 4);
    let v = js(&["mesh", "align", &ps, "--node", "cube", "--vertices", &format!("{}-{}", n - 4, n - 1), "--plane", "0,2,0:0,1,0", "--along", "0,-1,0"], 0);
    assert_eq!(v["detail"]["moved"], 4);

    // node align + disable
    let v = js(&["node", "align", &ps, "--node", "sphere", "--to", "cylinder", "--what", "x,z"], 0);
    assert_eq!(v["undo_steps"], 1);
    let v = js(&["node", "disable", &ps, "--node", "root", "--subtree"], 0);
    assert_eq!(v["undo_steps"], 1);
    assert!(v["disabled_nodes"].as_array().unwrap().len() > 5);
    let v = js(&["node", "disable", &ps, "--node", "root", "--subtree", "--clear"], 0);
    assert_eq!(v["disabled_nodes"].as_array().unwrap().len(), 0);
    let total = depth(&p);
    assert_eq!(total, 6 + 1 + 1 + 1 + 1 + 2 + 3);
}
