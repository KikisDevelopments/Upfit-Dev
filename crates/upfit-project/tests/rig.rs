//! Rig edits persistence: app-level `edit_rig` edits (add dummy at an index, rename,
//! reparent, transform, bone properties, delete empty helper, mirror) are journaled through
//! `Project::execute_scene_edit`, keep the project index-aligned with the app document, survive a
//! crash (journal replay) and undo/redo through the persisted stack.

mod common;
use common::*;
use upfit_project::*;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_rig::{self, RigEdit, PROP_BONE_FLAGS};
use upfit_scene::glam::{Mat4, Vec3};
use upfit_scene::{Node, NodeKind};

fn names(s: &upfit_scene::Scene) -> Vec<String> {
    s.nodes.iter().map(|n| format!("{}<{:?}", n.name, n.parent)).collect()
}

#[test]
fn rig_edits_journal_replay_and_undo() {
    let dir = tmp("rig.upfit");
    let mut p = Project::create(&dir, synthetic("r")).unwrap();
    let original = canonical(&p);
    let mut doc = p.scene().clone(); // the app's document
    let n0 = doc.nodes.len();
    // 1. a batch: insert a helper in the MIDDLE of the node list (index 1) under node 0, then
    //    rename it, move it and give it bone flags - later steps address the inserted index
    let mut d = Node::new("dummy", NodeKind::Dummy);
    d.local = Mat4::from_translation(Vec3::new(0.5, 0.0, 0.0));
    let e = SceneEdit::Batch {
        label: "Add siren1".into(),
        edits: vec![
            SceneEdit::Rig(Box::new(RigEdit::InsertNode { index: 1, parent: Some(0), pos: 0, node: Box::new(d) })),
            SceneEdit::Rig(Box::new(RigEdit::Rename { node: 1, from: "dummy".into(), to: "siren1".into() })),
            SceneEdit::Rig(Box::new(RigEdit::SetTransform { node: 1, from: Mat4::from_translation(Vec3::new(0.5, 0.0, 0.0)), to: Mat4::from_translation(Vec3::new(0.4, 1.2, 0.1)) })),
            SceneEdit::Rig(Box::new(RigEdit::SetProps { node: 1, from: vec![], to: vec![(PROP_BONE_FLAGS.into(), "0x7".into())] })),
        ],
    };
    e.apply(&mut doc).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!(names(p.scene()), names(&doc), "project index-aligned with the document");
    assert_eq!(p.scene().nodes.len(), n0 + 1);
    // 2. mirror-free reparent keeping the world transform (to the top level)
    let e = edit_rig::reparent_keep_world(&doc, 1, None).unwrap();
    e.apply(&mut doc).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!(names(p.scene()), names(&doc));
    let after = canonical(&p);
    std::mem::forget(p); // crash without saving

    // journal replay restores both edits and the undo stack
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 2, "{rep:?}");
    assert_eq!(canonical(&q), after);
    assert_eq!(names(q.scene()), names(&doc));
    assert_eq!(edit_rig::prop(&q.scene().nodes[1], PROP_BONE_FLAGS), Some("0x7"));
    // undo both -> original; redo -> after
    assert!(q.undo().unwrap());
    assert!(q.undo().unwrap());
    assert_eq!(canonical(&q), original);
    assert!(q.redo().unwrap());
    assert!(q.redo().unwrap());
    assert_eq!(canonical(&q), after);
    // 3. delete the (empty) helper again; refused while it is not empty
    q.save().unwrap();
    let mut doc2 = q.scene().clone();
    let del = edit_rig::delete_helper(&doc2, 1).unwrap();
    del.apply(&mut doc2).unwrap();
    q.execute_scene_edit(&del).unwrap();
    assert_eq!(names(q.scene()), names(&doc2));
    assert_eq!(q.scene().nodes.len(), n0);
    q.save().unwrap();
    drop(q);
    let (q2, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(canonical(&q2), original);
}

/// Delete a whole part (view / tree menu) = ONE journaled step; the journal replays
/// it after a crash and undo restores the scene exactly (meshes and their order included).
#[test]
fn delete_parts_journal_replay_and_undo() {
    let dir = tmp("rig_delete.upfit");
    let mut p = Project::create(&dir, synthetic("d")).unwrap();
    let original = canonical(&p);
    let mut doc = p.scene().clone();
    let (m0, n0) = (doc.meshes.len(), doc.nodes.len());
    // the windscreen (own mesh, index 1: later meshes shift down) and the extra_1 helper
    let w = edit_rig::find_by_name(&doc, "windscreen").unwrap();
    let x = edit_rig::find_by_name(&doc, "extra_1").unwrap();
    assert!(edit_rig::delete_parts(&doc, &[edit_rig::find_by_name(&doc, "chassis").unwrap()]).is_err());
    let e = edit_rig::delete_parts(&doc, &[w, x]).unwrap();
    e.apply(&mut doc).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!(names(p.scene()), names(&doc));
    assert_eq!((p.scene().nodes.len(), p.scene().meshes.len()), (n0 - 2, m0 - 1));
    let after = canonical(&p);
    std::mem::forget(p); // crash without saving
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 1, "{rep:?}");
    assert_eq!(canonical(&q), after);
    assert!(q.undo().unwrap());
    assert_eq!(canonical(&q), original);
}

#[test]
fn stale_rig_ops_are_refused() {
    let dir = tmp("rig_stale.upfit");
    let mut p = Project::create(&dir, synthetic("s")).unwrap();
    let id = p.node_id(0).unwrap();
    // wrong recorded props
    assert!(p.execute(Op::SetNodeProps { node: id, from: vec![("x".into(), "1".into())], to: vec![] }).is_err());
    // removing a node that has children is refused
    let doc = p.scene().clone();
    let busy = (0..doc.nodes.len()).find(|&i| !doc.nodes[i].children.is_empty()).unwrap();
    let mut nd = doc::NodeDoc::from_node(&Node::new(doc.nodes[busy].name.clone(), NodeKind::Dummy), p.node_id(busy).unwrap(), &[]);
    nd.parent = doc.nodes[busy].parent.map(|q| p.node_id(q).unwrap());
    let pos = match doc.nodes[busy].parent {
        Some(q) => doc.nodes[q].children.iter().position(|&c| c == busy).unwrap(),
        None => doc.roots.iter().position(|&c| c == busy).unwrap(),
    };
    assert!(p.execute(Op::RemoveNode { index: busy, pos, node: Box::new(nd) }).is_err());
    assert_eq!(p.scene().nodes.len(), doc.nodes.len());
}
