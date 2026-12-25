//! One-click facing presets in a journaled project: one undo step per click;
//! undo / redo, crash replay and save / reopen give the exact document.

use std::path::{Path, PathBuf};

use upfit_mesh::axis::AxisOptions;
use upfit_mesh::facing::*;
use upfit_mesh::fixtures::vehicle_scene;
use upfit_project::doc::NodeDoc;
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
    let mut out = String::new();
    for (i, n) in s.nodes.iter().enumerate() {
        out += &serde_json::to_string(&NodeDoc::from_node(n, ids[i], ids)).unwrap();
        out.push('\n');
    }
    for m in &s.meshes {
        out += &format!("mesh {} {}\n", m.name, upfit_project::BlobHash::of(&upfit_project::blob::encode_payload(m)));
    }
    out
}

#[test]
fn facing_presets_journal_replay_save_reopen() {
    let dir = tmp("facing.upfit");
    let mut p = Project::create(&dir, vehicle_scene()).unwrap();
    let find = |p: &Project, n: &str| p.scene().nodes.iter().position(|x| x.name == n).unwrap();
    let mut docs = vec![doc(&p)];
    let si = find(&p, "siren1");
    let bon = find(&p, "bonnet_L0");
    let o = AxisOptions::default();
    for (nodes, op) in [(vec![si], FacingOp::SetYaw(90.0)), (vec![si, bon], FacingOp::AddYaw(-45.0)), (vec![si], FacingOp::SetPitch(-90.0)), (vec![si], FacingOp::SetRoll(180.0))] {
        let e = facing_edit(p.scene(), &nodes, op, o).unwrap().unwrap();
        p.execute_scene_edit(&e).unwrap();
        docs.push(doc(&p));
    }
    let steps = docs.len() - 1;
    assert_eq!(p.undo_depth(), steps);
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(doc(&p), docs[k], "undo to {k}");
    }
    for k in 1..=steps {
        assert!(p.redo().unwrap());
        assert_eq!(doc(&p), docs[k], "redo to {k}");
    }
    std::mem::forget(p);
    let (mut p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.undo_depth, steps);
    assert_eq!(doc(&p), docs[steps], "journal replay");
    p.save().unwrap();
    drop(p);
    let (mut p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(doc(&p), docs[steps], "save / reopen");
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(doc(&p), docs[k], "undo {k} after reopen");
    }
}
