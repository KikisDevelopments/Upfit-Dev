//! Mesh edits in a journaled project: every operation is ONE journaled op; undo /
//! redo, crash replay from the journal and save / reopen give a byte-identical document.

use std::path::{Path, PathBuf};

use glam::Vec3;
use upfit_mesh::fixtures::cube_scene;
use upfit_mesh::*;
use upfit_project::doc::{MaterialDoc, NodeDoc};
use upfit_project::{OpenOptions, Project};

fn tmp(name: &str) -> TmpDir {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-mesh").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.parent().unwrap()).unwrap();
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


/// The scene document in node / mesh order (what scene.json + mesh blobs hold).
fn doc(p: &Project) -> String {
    let s = p.scene();
    let ids = p.node_ids();
    let mut out = format!("roots {:?}\n", s.roots.iter().map(|&r| ids[r]).collect::<Vec<_>>());
    for (i, n) in s.nodes.iter().enumerate() {
        out += &serde_json::to_string(&NodeDoc::from_node(n, ids[i], ids)).unwrap();
        out.push('\n');
    }
    for m in &s.meshes {
        out += &format!("mesh {} {} {:?}\n", m.name, upfit_project::BlobHash::of(&upfit_project::blob::encode_payload(m)), m.submeshes);
    }
    for m in &s.materials {
        out += &serde_json::to_string(&MaterialDoc::from_material(m)).unwrap();
        out.push('\n');
    }
    out += &format!("props {:?}\n", s.props);
    out
}

#[test]
fn mesh_ops_journal_replay_save_reopen_undo() {
    let dir = tmp("ops.upfit");
    let mut p = Project::create(&dir, cube_scene()).unwrap();
    let mut docs = vec![doc(&p)];
    // 1 move a corner
    let e = transform_edit(p.scene(), 1, &SubSelection::vertices([0]), &Transform::translate(Vec3::new(0.0, 0.3, 0.0))).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    // 2 extrude the +Y side
    let e = extrude(p.scene(), 1, &SubSelection::faces([4, 5]), ExtrudeOptions { distance: 0.25, direction: ExtrudeDirection::RegionNormal }).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    // 3 detach the +X side to a new node
    let out = detach_with_outcome(p.scene(), 1, &SubSelection::faces([0, 1]), &DetachOptions::default()).unwrap().unwrap();
    p.execute_scene_edit(&out.edit).unwrap();
    let nn = out.new_node.unwrap();
    assert_eq!(p.scene().nodes[nn].name, "cube_detached");
    docs.push(doc(&p));
    // 4 split + weld back
    let g = node_geometry(p.scene(), 1).unwrap();
    let e = split(p.scene(), 1, &SubSelection::vertices([g.topo.vert_of[8]])).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let g = node_geometry(p.scene(), 1).unwrap();
    let e = weld(p.scene(), 1, &SubSelection::all(&g.topo, ElementKind::Vertex), WeldOptions { tolerance: 1e-4 }).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    // 5 attach the detached side back
    let e = attach(p.scene(), 1, nn).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    // 6 flip + recalc normals + mirror copy
    let e = flip(p.scene(), 1, &SubSelection::faces([0])).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let e = recalc_normals(p.scene(), 1, &SubSelection::default(), RecalcOptions { angle_deg: 30.0, ..Default::default() }).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let e = mirror(p.scene(), 1, &SubSelection::faces([2, 3]), MirrorOptions { plane: Plane { point: Vec3::new(3.0, 0.0, 0.0), normal: Vec3::X, world: true }, copy: true, weld_seam: None }).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let steps = docs.len() - 1;
    assert_eq!(p.undo_depth(), steps, "one undo step per operation");

    // undo / redo walk the exact documents
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(doc(&p), docs[k], "undo to step {k}");
    }
    for k in 1..=steps {
        assert!(p.redo().unwrap());
        assert_eq!(doc(&p), docs[k], "redo to step {k}");
    }

    // crash without saving: the journal replays every step
    std::mem::forget(p);
    let (p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 3 * steps, "ops + undos + redos: {rep:?}");
    assert_eq!(rep.undo_depth, steps);
    assert_eq!(doc(&p), docs[steps], "journal replay");
    let mut p = p;
    p.save().unwrap();
    drop(p);
    let (mut p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!(doc(&p), docs[steps], "save / reopen");
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap(), "undo {k} after reopen");
        assert_eq!(doc(&p), docs[k]);
    }
    p.save().unwrap();
    drop(p);
    let (p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(doc(&p), docs[0], "fully undone document saved and reopened");
}
