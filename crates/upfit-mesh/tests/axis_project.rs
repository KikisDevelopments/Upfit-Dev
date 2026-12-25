//! Local axis edits in a journaled project: each edit is ONE journaled op (an
//! `Op::Batch` of existing ops: SetTransform + MeshEdit with the compact affine step +
//! SetNodeProps); undo / redo, crash replay and save / reopen give the exact document.

use std::path::{Path, PathBuf};

use glam::{Quat, Vec3};
use upfit_mesh::axis::*;
use upfit_mesh::fixtures::vehicle_scene;
use upfit_mesh::Axes;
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
    out
}

fn find(p: &Project, name: &str) -> usize {
    p.scene().nodes.iter().position(|n| n.name == name).unwrap()
}

fn journal_len(dir: &Path) -> u64 {
    std::fs::metadata(dir.join("history").join("journal.log")).map(|m| m.len()).unwrap_or(0)
}

#[test]
fn axis_edits_journal_replay_save_reopen_undo() {
    let dir = tmp("axis.upfit");
    let mut p = Project::create(&dir, vehicle_scene()).unwrap();
    let mut docs = vec![doc(&p)];
    let o = AxisOptions::default();
    let j0 = journal_len(&dir);
    // 1 centre the bonnet (three slot meshes)
    let n = find(&p, "bonnet_L0");
    let e = center_axis(p.scene(), n, CenterMode::BoundsCenter, o).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let j1 = journal_len(&dir);
    // 2 move + turn the door's axes (rewrites the hinge)
    let n = find(&p, "door_dside_f");
    let e = move_axis(p.scene(), n, AxisDelta { translate: Vec3::new(0.0, 0.0, -0.05), rotate: Quat::from_rotation_x(1.5707964), space: Axes::Local }, o).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    // 3 reset the siren to world, 4 centre it
    let n = find(&p, "siren1");
    let e = reset_axis_to_world(p.scene(), n, AxisReset::Full, o).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let e = center_axis(p.scene(), n, CenterMode::BoundsCenter, o).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    // 5 copy the wheel's axes from the siren, 6 reset to parent
    let w = find(&p, "wheel_lf");
    let e = copy_axis_from(p.scene(), w, n, o).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let e = reset_axis_to_parent(p.scene(), w, o).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    // 7 convert the siren to a dummy (mesh kept as child), 8 the door to a dummy (discarded)
    let e = convert_to_dummy(p.scene(), n, DummyMesh::KeepAsChild).unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let d = find(&p, "door_dside_f");
    let e = convert_to_dummy(p.scene(), d, DummyMesh::Discard).unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(doc(&p));
    let steps = docs.len() - 1;
    assert_eq!(p.undo_depth(), steps, "one undo step per edit");
    eprintln!("journal growth for centring the bonnet (3 slot meshes): {} bytes", j1 - j0);

    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(doc(&p), docs[k], "undo to step {k}");
    }
    for k in 1..=steps {
        assert!(p.redo().unwrap());
        assert_eq!(doc(&p), docs[k], "redo to step {k}");
    }
    std::mem::forget(p);
    let (p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.undo_depth, steps, "{rep:?}");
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
