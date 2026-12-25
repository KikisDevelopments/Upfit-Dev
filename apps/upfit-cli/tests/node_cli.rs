//! `upfit-cli node copy|mirror` and `upfit-cli mesh to-compound` on a synthetic
//! project (fixture vehicle): `--json` documents, exit codes (0 ok / 2 usage / 3 refused), one
//! undo step per changing command, `--dry-run` writes nothing, world geometry checks; and
//! copied auto LODs stay fresh (`upfit_lod::keep_fresh_after_copy`).

use std::path::{Path, PathBuf};
use std::process::Command;

use upfit_scene::glam::Vec3;
use upfit_scene::Scene;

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
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("node_cli_{tag}_{}_{t}", std::process::id()));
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
    let d = g.join("car.upfit");
    upfit_project::Project::create(&d, upfit_mesh::fixtures::vehicle_scene()).unwrap();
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


fn open(p: &Path) -> upfit_project::Project {
    upfit_project::Project::open(p).unwrap()
}

fn find(sc: &Scene, name: &str) -> usize {
    sc.nodes.iter().position(|n| n.name == name).unwrap_or_else(|| panic!("no {name}"))
}

fn world_points(sc: &Scene, name: &str) -> Vec<Vec3> {
    let i = find(sc, name);
    let w = sc.world_transform(i);
    sc.meshes[sc.nodes[i].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect()
}

#[test]
fn node_cli_codes() {
    let p = project("codes");
    let ps = s(&p);
    assert_eq!(cli(&["node"]).0, 2, "missing subcommand");
    assert_eq!(js(&["node", "copy", &ps, "--node", "nope"], 2)["ok"], false);
    assert_eq!(cli(&["node", "copy", &ps, "--node", "siren1", "--offset", "1,2"]).0, 2, "bad vector");
    assert_eq!(cli(&["node", "copy", &ps, "--node", "siren1", "--mirror", "w"]).0, 2, "bad axis");
    assert_eq!(cli(&["node", "copy", &ps, "--node", "siren1", "--mirror", "x", "--mirror-what", "all"]).0, 2);
    assert_eq!(cli(&["node", "copy", &ps, "--node", "siren1", "--parent", "a", "--top-level"]).0, 2, "conflicting");
    // refused (exit 3) with the reason, nothing written
    let v = js(&["node", "copy", &ps, "--node", "siren1", "--name", "bonnet"], 3);
    assert!(v["error"].as_str().unwrap().contains("already used"), "{v}");
    let v = js(&["node", "copy", &ps, "--node", "wheel_lf", "--instance", "--mirror", "x"], 3);
    assert!(v["error"].as_str().unwrap().contains("instance"), "{v}");
    let v = js(&["mesh", "to-compound", &ps, "--node", "bonnet_L0"], 3);
    assert!(v["error"].as_str().unwrap().contains("already"), "{v}");
    assert_eq!(cli(&["mesh", "to-compound", &ps, "--node", "bonnet", "--slot", "wheel_lf=L9"]).0, 2);
    let v = js(&["node", "mirror", &ps, "--node", "shared_a"], 3);
    // typed (MeshError::SharedMesh): the instance count, and how to proceed
    assert!(v["error"].as_str().unwrap().contains("shared with 1 other part") && v["error"].as_str().unwrap().contains("make it unique"), "{v}");
    assert_eq!(open(&p).undo_depth(), 0);
}

#[test]
fn node_cli_end_to_end() {
    let p = project("e2e");
    let ps = s(&p);
    let s0 = open(&p).scene().clone();
    // dry run writes nothing
    let v = js(&["node", "copy", &ps, "--node", "door_dside_f", "--with-children", "--mirror", "x", "--dry-run"], 0);
    assert_eq!(v["dry_run"], true);
    assert_eq!(open(&p).undo_depth(), 0);
    // mirrored copy of the door with its window
    let v = js(&["node", "copy", &ps, "--node", "door_dside_f", "--with-children", "--mirror", "x"], 0);
    assert_eq!(v["undo_steps"], 1, "{v}");
    assert_eq!(v["result"]["top"]["name"], "door_pside_f");
    assert_eq!(v["result"]["nodes"][1]["to"], "window_rf");
    let sc = open(&p).scene().clone();
    for (a, b) in [("door_dside_f", "door_pside_f"), ("window_lf", "window_rf")] {
        for (x, y) in world_points(&sc, a).iter().zip(world_points(&sc, b)) {
            assert!((y - Vec3::new(-x.x, x.y, x.z)).length() < 1e-5);
        }
    }
    assert_eq!(upfit_scene::edit_rig::prop(&sc.nodes[find(&sc, "door_pside_f")], "upfit.joint"), Some("Z,0,72"));
    // copy of the siren -> siren2, offset 10 cm up; then a custom name and a suffix
    let v = js(&["node", "copy", &ps, "--node", "siren1", "--offset", "0,0.1,0"], 0);
    assert_eq!(v["result"]["top"]["name"], "siren2");
    assert!(v["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("siren setting")), "{v}");
    let v = js(&["node", "copy", &ps, "--node", "bonnet", "--suffix", "_b", "--parent", "door_dside_f"], 0);
    assert_eq!(v["result"]["top"]["name"], "bonnet_b");
    let sc = open(&p).scene().clone();
    assert_eq!(sc.nodes[sc.nodes[find(&sc, "bonnet_b")].parent.unwrap()].name, "door_dside_f");
    for (a, b) in [("bonnet_L0", "bonnet_b_L0"), ("bonnet [COL]", "bonnet_b [COL]")] {
        for (x, y) in world_points(&sc, a).iter().zip(world_points(&sc, b)) {
            assert!((y - *x).length() < 1e-4, "kept in the world under another parent");
        }
    }
    // siren recipe on the copy: reset to world, centre, to dummy, to compound
    assert_eq!(js(&["mesh", "axis", "reset-world", &ps, "--node", "siren2"], 0)["undo_steps"], 1);
    assert_eq!(js(&["mesh", "axis", "center", &ps, "--node", "siren2"], 0)["undo_steps"], 1);
    assert_eq!(js(&["mesh", "axis", "to-dummy", &ps, "--node", "siren2"], 0)["undo_steps"], 1);
    let v = js(&["mesh", "to-compound", &ps, "--node", "siren2"], 0);
    assert_eq!(v["result"]["slots"][0]["name"], "siren2_L0", "{v}");
    // and back to a dummy (compound): slots become plain _L children
    let v = js(&["mesh", "axis", "to-dummy", &ps, "--node", "siren2"], 0);
    assert_eq!(v["undo_steps"], 1);
    // mirror in place
    let v = js(&["node", "mirror", &ps, "--node", "wheel_lf", "--what", "axes"], 0);
    assert_eq!(v["undo_steps"], 1);
    let pr = open(&p);
    assert_eq!(pr.undo_depth(), 9);
    drop(pr);
    // undo everything through the project: back to the start
    let mut pr = open(&p);
    while pr.undo_depth() > 0 {
        pr.undo().unwrap();
    }
    assert_eq!(format!("{:?}", pr.scene().nodes), format!("{:?}", s0.nodes));
}

#[test]
fn copied_auto_lods_stay_fresh() {
    let p = project("lod");
    let ps = s(&p);
    // generate auto LODs for the door, then copy it (mirrored): the copy's LODs are fresh too
    let v = js(&["lod", "generate", &ps], 0);
    let _ = v;
    let st = js(&["lod", "status", &ps], 0);
    let stale0 = st["stale"].as_array().map_or(0, |a| a.len());
    let pr = open(&p);
    let autos = pr.scene().nodes.iter().filter(|n| n.props.iter().any(|(k, _)| k == "upfit.lod.auto")).count();
    drop(pr);
    assert!(autos > 0, "the fixture got generated LODs");
    js(&["node", "copy", &ps, "--node", "door_dside_f", "--with-children", "--mirror", "x"], 0);
    js(&["node", "copy", &ps, "--node", "bonnet", "--offset", "0,0,1"], 0);
    let st = js(&["lod", "status", &ps], 0);
    assert_eq!(st["stale"].as_array().map_or(0, |a| a.len()), stale0, "copies do not add stale LODs: {st}");
    let pr = open(&p);
    let autos2 = pr.scene().nodes.iter().filter(|n| n.props.iter().any(|(k, _)| k == "upfit.lod.auto")).count();
    assert!(autos2 > autos, "auto LODs were copied ({autos} -> {autos2})");
}
