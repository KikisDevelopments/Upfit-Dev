//! `upfit-cli mesh axis center|reset-world|reset-parent|copy-from|set|to-dummy` on a
//! synthetic project (fixture vehicle): `--json` documents, exit codes (0 ok / 2 usage / 3
//! refused), one undo step per changing command, `--dry-run` writes nothing, world geometry
//! unchanged; and auto LODs stay fresh across an axis edit (`keep_fresh_after_axis_edit`).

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
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("axis_cli_{tag}_{}_{t}", std::process::id()));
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

fn world_points(sc: &Scene, name: &str) -> Vec<Vec3> {
    let i = sc.nodes.iter().position(|n| n.name == name).unwrap();
    let w = sc.world_transform(i);
    sc.meshes[sc.nodes[i].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect()
}

fn same_world(a: &[Vec3], b: &[Vec3]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (*x - *y).abs().max_element() < 1e-5)
}

#[test]
fn axis_cli_codes() {
    let p = project("codes");
    let ps = s(&p);
    assert_eq!(cli(&["mesh", "axis"]).0, 2, "missing subcommand");
    assert_eq!(js(&["mesh", "axis", "center", &ps, "--node", "nope"], 2)["ok"], false);
    assert_eq!(cli(&["mesh", "axis", "center", &ps, "--node", "siren1", "--mode", "middle"]).0, 2);
    assert_eq!(cli(&["mesh", "axis", "center", &ps, "--node", "siren1", "--hinge", "sideways"]).0, 2);
    assert_eq!(cli(&["mesh", "axis", "set", &ps, "--node", "siren1"]).0, 2, "set needs --to / --move / --rotate");
    assert_eq!(cli(&["mesh", "axis", "set", &ps, "--node", "siren1", "--to", "1,2"]).0, 2, "bad vector");
    assert_eq!(cli(&["mesh", "axis", "center", &ps, "--node", "siren1", "--faces", "0-99"]).0, 2, "faces out of range");
    // a shared mesh is refused with the reason (exit 3), nothing written
    let v = js(&["mesh", "axis", "center", &ps, "--node", "shared_a"], 3);
    // typed (MeshError::SharedMesh): the instance count, and how to proceed
    assert!(v["error"].as_str().unwrap().contains("shared with 1 other part") && v["error"].as_str().unwrap().contains("make it unique"), "{v}");
    assert_eq!(open(&p).undo_depth(), 0);
    // not a project
    let d = scratch("codes2");
    assert_eq!(js(&["mesh", "axis", "reset-world", &s(&d.join("x.z3d")), "--node", "a"], 3)["ok"], false);
}

#[test]
fn axis_cli_end_to_end() {
    let p = project("e2e");
    let ps = s(&p);
    let s0 = open(&p).scene().clone();
    // dry run writes nothing
    let v = js(&["mesh", "axis", "center", &ps, "--node", "bonnet_L0", "--dry-run"], 0);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["plan"]["meshes"].as_array().unwrap().len(), 3, "{v}");
    assert_eq!(open(&p).undo_depth(), 0);
    // centre the bonnet through its L0 slot
    let v = js(&["mesh", "axis", "center", &ps, "--node", "bonnet_L0"], 0);
    assert_eq!(v["undo_steps"], 1);
    assert_eq!(v["name"], "bonnet");
    assert!(v["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("hinge point moves")), "{v}");
    // siren: reset to world, then centre on its +X side (faces 0-1)
    let v = js(&["mesh", "axis", "reset-world", &ps, "--node", "siren1"], 0);
    assert!(v["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("siren light source")), "{v}");
    js(&["mesh", "axis", "center", &ps, "--node", "siren1", "--faces", "0-1"], 0);
    // door: new hinge point, axes turned 90 degrees about X: the hinge text is rewritten
    let v = js(&["mesh", "axis", "set", &ps, "--node", "door_dside_f", "--move", "0,0,-0.05", "--rotate", "90,0,0"], 0);
    assert!(v["plan"]["joint"]["to"].as_str().is_some_and(|j| j.starts_with('Y')), "{v}");
    // wheel: copy the chassis axes, then back to its parent
    js(&["mesh", "axis", "copy-from", &ps, "--node", "wheel_lf", "--from", "siren1"], 0);
    js(&["mesh", "axis", "reset-parent", &ps, "--node", "wheel_lf"], 0);
    // a no-op says so
    let v = js(&["mesh", "axis", "reset-parent", &ps, "--node", "wheel_lf"], 0);
    assert_eq!(v["changed"], false);
    // world point
    js(&["mesh", "axis", "set", &ps, "--node", "wheel_lf", "--to", "0.8,0.35,-1.3", "--space", "world"], 0);
    let pr = open(&p);
    assert_eq!(pr.undo_depth(), 7, "one undo step per changing command");
    let s1 = pr.scene().clone();
    for name in ["bonnet_L0", "bonnet_L1", "bonnet [COL]", "door_dside_f", "window_lf", "siren1", "wheel_lf", "shared_a", "shared_b"] {
        assert!(same_world(&world_points(&s0, name), &world_points(&s1, name)), "{name} moved in the world");
    }
    let w = s1.nodes.iter().position(|n| n.name == "wheel_lf").unwrap();
    assert!((s1.world_transform(w).w_axis.truncate() - Vec3::new(0.8, 0.35, -1.3)).length() < 1e-5);
    drop(pr);
    // convert the siren to a dummy (mesh kept as a child)
    let v = js(&["mesh", "axis", "to-dummy", &ps, "--node", "siren1"], 0);
    assert_eq!(v["undo_steps"], 1);
    let pr = open(&p);
    let sc = pr.scene();
    let d = sc.nodes.iter().position(|n| n.name == "siren1").unwrap();
    assert_eq!(sc.nodes[d].kind, upfit_scene::NodeKind::Dummy);
    assert!(sc.nodes.iter().any(|n| n.name == "siren1_mesh" && n.parent == Some(d)));
}

/// A compound part whose L0 is a 16x16 grid (enough triangles for auto LODs).
fn lod_scene() -> Scene {
    use upfit_scene::*;
    let mut s = Scene::default();
    s.materials.push(Material::named("paint"));
    let root = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
    let mut c = Node::new("bumper_f", NodeKind::Compound);
    c.local = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.4, -2.0));
    let c = s.add_node(c, Some(root));
    let mut m = Mesh { name: "bumper_f_L0".into(), normals: Some(Vec::new()), uvs: vec![Vec::new()], ..Default::default() };
    let n = 16;
    for z in 0..=n {
        for x in 0..=n {
            let (fx, fz) = (x as f32 / n as f32, z as f32 / n as f32);
            m.positions.push([fx * 1.6 - 0.3, (fx * 3.0).sin() * 0.05 + fz * 0.3, fz * 0.4]);
            m.normals.as_mut().unwrap().push([0.0, 1.0, 0.0]);
            m.uvs[0].push([fx, fz]);
        }
    }
    for z in 0..n {
        for x in 0..n {
            let i = (z * (n + 1) + x) as u32;
            let w = (n + 1) as u32;
            m.indices.extend([i, i + w, i + 1, i + 1, i + w, i + w + 1]);
        }
    }
    m.submeshes = vec![SubMesh { material: 0, start: 0, count: m.indices.len() as u32 }];
    let mut l0 = Node::new("bumper_f_L0", NodeKind::Mesh);
    l0.lod = Some(LodSlot::from_mask(1));
    l0.mesh = Some(0);
    s.meshes.push(m);
    s.add_node(l0, Some(c));
    s
}

#[test]
fn axis_edit_keeps_auto_lods_fresh_and_a_real_edit_does_not() {
    let g = scratch("lod");
    let d = g.join("lod.upfit");
    let mut p = upfit_project::Project::create(&d, lod_scene()).unwrap();
    let plan = upfit_lod::plan_lods(p.scene(), &upfit_lod::LodOptions::default()).unwrap();
    upfit_lod::generate_lods(&mut p, &plan, &upfit_lod::Control::none()).unwrap();
    let autos = upfit_lod::auto_lods(p.scene());
    assert!(!autos.is_empty(), "the grid gets auto LODs");
    assert!(upfit_lod::stale_lods(p.scene()).is_empty());
    drop(p);
    let v = js(&["mesh", "axis", "center", &s(&d), "--node", "bumper_f"], 0);
    assert_eq!(v["undo_steps"], 1);
    assert_eq!(v["plan"]["meshes"].as_array().unwrap().len(), 1 + autos.len(), "L0 and every auto LOD re-expressed together");
    let mut p = open(&d);
    assert!(upfit_lod::stale_lods(p.scene()).is_empty(), "an axis-only edit leaves the LODs fresh");
    // without the helper the same edit would have made them stale (the hash covers placement)
    let raw = upfit_mesh::axis::reset_axis_to_world(p.scene(), 1, upfit_mesh::axis::AxisReset::Full, Default::default()).unwrap().unwrap();
    let mut sim = p.scene().clone_without_textures();
    raw.apply(&mut sim).unwrap();
    assert!(!upfit_lod::stale_lods(&sim).is_empty());
    // a real geometry edit of L0 makes them stale
    let l0 = p.scene().nodes.iter().position(|n| n.name == "bumper_f_L0").unwrap();
    let e = upfit_mesh::transform_edit(p.scene(), l0, &upfit_mesh::SubSelection::vertices([0]), &upfit_mesh::Transform::translate(Vec3::new(0.0, 0.05, 0.0))).unwrap().unwrap();
    let e = upfit_lod::keep_fresh_after_axis_edit(p.scene(), e);
    p.execute_scene_edit(&e).unwrap();
    assert!(!upfit_lod::stale_lods(p.scene()).is_empty(), "a real edit still makes LODs stale");
    // undo both: fresh again
    p.undo().unwrap();
    assert!(upfit_lod::stale_lods(p.scene()).is_empty());
    p.undo().unwrap();
    assert!(upfit_lod::stale_lods(p.scene()).is_empty());
}
