//! Per-polygon material assignment persistence: `Op::SetFaceMaterial` is journaled,
//! replays after a crash, survives save/reopen (the mesh blob is rewritten with the re-ordered
//! index buffer) and undoes through the persisted stack.

mod common;
use common::*;
use std::collections::BTreeSet;
use upfit_project::*;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_faces::set_face_material;

#[test]
fn face_material_journal_replay_save_undo() {
    let dir = tmp("faces.upfit");
    let mut p = Project::create(&dir, synthetic("f")).unwrap();
    let original = canonical(&p);
    let orig_mesh = p.scene().meshes[0].clone();
    assert!(orig_mesh.indices.len() >= 6, "body mesh has at least 2 triangles");
    // move face 1 of mesh 0 (paint) to material 1 (glass): new sub-mesh appended
    let e = set_face_material(p.scene(), 0, &BTreeSet::from([1]), 1).unwrap().unwrap();
    p.execute(Op::from_scene_edit(&SceneEdit::SetFaceMaterial(Box::new(e.clone())))).unwrap();
    let after = canonical(&p);
    let m = &p.scene().meshes[0];
    assert_eq!(m.submeshes.last().unwrap().material, 1);
    assert_eq!(m.submeshes.iter().map(|s| s.count).sum::<u32>() as usize, m.indices.len());
    let after_indices = m.indices.clone();
    // a stale replay of the same op is refused (layout precondition)
    assert!(p.execute(Op::SetFaceMaterial { edit: Box::new(e.clone()) }).is_err());
    std::mem::forget(p); // crash without saving

    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 1, "{rep:?}");
    assert_eq!(canonical(&q), after);
    assert_eq!(q.scene().meshes[0].indices, after_indices);
    // save rewrites the mesh blob; a clean reopen has the new index order
    q.save().unwrap();
    drop(q);
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!(q.scene().meshes[0].indices, after_indices);
    assert_eq!(q.undo_label().as_deref(), Some("Assign material to 1 face"));
    assert!(q.undo().unwrap());
    assert_eq!(canonical(&q), original);
    assert_eq!(q.scene().meshes[0].indices, orig_mesh.indices);
    assert!(q.redo().unwrap());
    assert_eq!(q.scene().meshes[0].indices, after_indices);
    // the journal line is small (ranges + layouts, not the index buffer)
    let j = serde_json::to_string(&Op::SetFaceMaterial { edit: Box::new(e) }).unwrap();
    assert!(j.len() < 400, "{j}");
    assert!(j.contains("\"op\":\"set_face_material\""));
}
