//! Collision + joint edits persistence: a generated `[COL]` mesh node
//! (`SceneEdit::Collision` -> `Op::AddMeshNode`, geometry in a mesh blob), a surface assignment
//! (`upfit.col_surfaces`) and a joint limit (`upfit.joint`) are journaled through
//! `Project::execute_scene_edit`, survive a crash (journal replay), undo/redo through the
//! persisted stack and save/reopen.

mod common;
use common::*;
use upfit_project::*;
use upfit_scene::edit_collision::{self as ec, GenMode, Surface};
use upfit_scene::edit_rig;
use upfit_scene::glam::Vec3;
use upfit_scene::joint::PROP_JOINT;

#[test]
fn collision_and_joint_edits_journal_replay_and_undo() {
    let dir = tmp("collision.upfit");
    let mut p = Project::create(&dir, synthetic("c")).unwrap();
    let original = canonical(&p);
    let mut doc = p.scene().clone();
    let (n0, m0) = (doc.nodes.len(), doc.meshes.len());
    // 1. generated hull under node 0
    let pts: Vec<Vec3> = (0..8).map(|i| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32 * 0.5, ((i >> 2) & 1) as f32 * 0.25)).collect();
    let (v, t) = ec::generate(&pts, &[], GenMode::Hull, 64).unwrap();
    let e = ec::add_col_mesh_edit(&doc, 0, "door_dside_f", &v, &t, ec::default_surface("door_dside_f"), GenMode::Hull).unwrap();
    e.apply(&mut doc).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!(p.scene().nodes.len(), n0 + 1);
    assert_eq!(p.scene().meshes.len(), m0 + 1);
    // 2. surfaces on its first two faces
    let e = ec::set_face_surfaces(&doc, n0, [0, 1], Surface::new(142, 0x0C)).unwrap();
    e.apply(&mut doc).unwrap();
    p.execute_scene_edit(&e).unwrap();
    // 3. joint limit on node 0
    let e = edit_rig::set_prop(&doc, 0, PROP_JOINT, Some("Z,-80,0".into())).unwrap();
    e.apply(&mut doc).unwrap();
    p.execute_scene_edit(&e).unwrap();
    let after = canonical(&p);
    let mesh_after = p.scene().meshes[m0].positions.clone();
    std::mem::forget(p); // crash without saving

    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 3, "{rep:?}");
    assert_eq!(canonical(&q), after);
    assert_eq!(q.scene().meshes[m0].positions, mesh_after, "mesh reloaded from its blob");
    assert_eq!(ec::faces_with_id(q.scene(), n0, "door_dside_f", 142), vec![0, 1]);
    assert_eq!(edit_rig::prop(&q.scene().nodes[0], PROP_JOINT), Some("Z,-80,0"));
    for _ in 0..3 {
        assert!(q.undo().unwrap());
    }
    assert_eq!(canonical(&q), original);
    for _ in 0..3 {
        assert!(q.redo().unwrap());
    }
    assert_eq!(canonical(&q), after);
    q.save().unwrap();
    drop(q);
    let (q2, rep2) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep2.replayed, 0);
    assert_eq!(canonical(&q2), after);
    assert_eq!(q2.scene().meshes[m0].positions, mesh_after, "mesh saved");
}
