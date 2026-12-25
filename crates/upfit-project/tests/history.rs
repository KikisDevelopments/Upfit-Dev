//! Autosave snapshots + recover, journal replay / persisted undo.

mod common;
use common::*;
use glam::{Mat4, Vec3};
use std::time::Duration;
use upfit_project::*;

#[test]
fn autosave_snapshots_rolling_and_recover() {
    let dir = tmp("autosave.upfit");
    let mut p = Project::create(&dir, synthetic("auto")).unwrap();
    p.manifest_mut().settings.history_keep = 3;
    p.save().unwrap();
    let saved = p.scene().clone();

    // clean project: nothing to do
    assert!(matches!(p.autosave(Duration::ZERO), AutosaveStatus::Idle));
    let id = p.node_id(1).unwrap();
    let mut states = Vec::new();
    let mut names = Vec::new();
    for k in 0..5 {
        p.set_transform(id, Mat4::from_translation(Vec3::new(k as f32, 0.0, 0.0))).unwrap();
        if k == 2 {
            // data edit: autosave must write the new mesh blob too
            p.mesh_mut(1).positions[0] = [9.0, 9.0, 9.0];
        }
        // interval not elapsed -> idle
        assert!(matches!(p.autosave(Duration::from_secs(3600)), AutosaveStatus::Idle));
        assert!(matches!(p.autosave(Duration::ZERO), AutosaveStatus::Started));
        // frame loop: poll until finished
        let name = loop {
            match p.autosave(Duration::ZERO) {
                AutosaveStatus::Finished(r) => break r.unwrap(),
                AutosaveStatus::Idle => std::thread::sleep(Duration::from_millis(1)),
                AutosaveStatus::Started => panic!("no changes since the last autosave"),
            }
        };
        assert!(name.ends_with("-auto") || name.contains("-auto"), "{name}");
        states.push(p.scene().clone());
        names.push(name);
    }
    let snaps = Project::snapshots(&dir);
    let autos: Vec<_> = snaps.iter().filter(|s| s.kind == Some(SnapshotKind::Autosave)).collect();
    assert_eq!(autos.len(), 3, "rolling: keep 3 autosaves, got {:?}", snaps.iter().map(|s| &s.name).collect::<Vec<_>>());
    assert_eq!(autos[0].name, names[4], "newest first");
    // autosave never touches the main scene.json
    drop(p);
    let (q, _) = Project::open_with(&dir, OpenOptions { replay_journal: false, ..Default::default() }).unwrap();
    assert_same(&saved, q.scene(), "main scene.json unchanged by autosaves");
    drop(q);
    // recover each retained snapshot
    for k in 2..5 {
        let (r, rep) = Project::recover(&dir, &names[k], OpenOptions::default()).unwrap();
        assert!(rep.integrity.is_ok());
        assert_same(&states[k], r.scene(), &format!("autosave #{k}"));
        assert!(r.is_dirty() && !r.can_undo());
    }
    // recover + save makes it the main state; the old journal is kept aside
    let (mut r, rep) = Project::recover(&dir, &names[3], OpenOptions::default()).unwrap();
    assert!(rep.journal_notes.iter().any(|n| n.contains(".log.bak")), "{:?}", rep.journal_notes);
    r.save().unwrap();
    drop(r);
    let q = Project::open(&dir).unwrap();
    assert_same(&states[3], q.scene(), "recovered + saved");
}

#[test]
fn autosave_after_crash_is_recoverable_even_without_journal() {
    let dir = tmp("autosave_crash.upfit");
    let mut p = Project::create(&dir, synthetic("ac")).unwrap();
    p.scene_mut().nodes[1].name = "unjournaled edit".into(); // not in the journal
    p.start_autosave();
    p.wait_autosave().unwrap().unwrap();
    let want = p.scene().clone();
    std::mem::forget(p); // crash
    let snap = Project::snapshots(&dir).into_iter().find(|s| s.kind == Some(SnapshotKind::Autosave)).unwrap();
    let (r, _) = Project::recover(&dir, &snap.name, OpenOptions::default()).unwrap();
    assert_same(&want, r.scene(), "autosave holds the unjournaled edit");
}

fn edit_session(p: &mut Project) {
    let chassis = p.node_id(2).unwrap();
    let root = p.node_id(1).unwrap();
    let glass = p.scene().nodes.iter().position(|n| n.name == "windscreen").and_then(|i| p.node_id(i)).unwrap();
    let extra = p.scene().nodes.iter().position(|n| n.name == "extra_1").and_then(|i| p.node_id(i)).unwrap();
    p.rename(chassis, "chassis_new").unwrap();
    p.set_transform(chassis, Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0))).unwrap();
    p.set_material_param(0, "specularIntensity", Some("0.9".into())).unwrap(); // change
    p.set_material_param(0, "newParam", Some("x".into())).unwrap(); // add
    p.set_material_param(0, "matDiffuseColor", None).unwrap(); // remove (position 1)
    p.reparent(extra, Some(chassis), Some(0)).unwrap();
    p.reparent(glass, None, None).unwrap(); // to top level
    p.delete_node(chassis).unwrap(); // whole subtree incl. extra_1
    p.undo().unwrap(); // restore
    p.undo().unwrap(); // un-reparent glass
    p.redo().unwrap(); // re-reparent glass
    let _ = root;
}

#[test]
fn journal_replay_restores_unsaved_edits_and_undo_stack() {
    let dir = tmp("journal.upfit");
    let mut p = Project::create(&dir, synthetic("j")).unwrap();
    let original = canonical(&p);
    edit_session(&mut p);
    let after = canonical(&p);
    let after_scene = p.scene().clone();
    let (u, r) = (p.undo_depth(), p.redo_depth());
    assert_eq!((u, r), (7, 1));
    std::mem::forget(p); // crash without saving

    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 11, "{rep:?}");
    assert_eq!(canonical(&q), after);
    assert_same(&after_scene, q.scene(), "replayed scene identical incl. node order");
    assert_eq!((q.undo_depth(), q.redo_depth()), (u, r));
    assert!(q.is_dirty());
    // the persisted stack still undoes everything
    while q.undo().unwrap() {}
    assert_eq!(canonical(&q), original);
    for _ in 0..u {
        assert!(q.redo().unwrap());
    }
    assert_eq!(canonical(&q), after);
    assert_eq!((q.undo_depth(), q.redo_depth()), (u, r));
    // save compacts the journal; undo survives a clean reopen too
    q.save().unwrap();
    drop(q);
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!((q.undo_depth(), q.redo_depth()), (u, r), "compacted journal keeps both stacks");
    assert!(q.redo().unwrap()); // the pending redo (delete) still works
    assert!(q.undo().unwrap());
    while q.undo().unwrap() {}
    assert_eq!(canonical(&q), original);
}

#[test]
fn torn_journal_tail_is_dropped_not_fatal() {
    let dir = tmp("journal_torn.upfit");
    let mut p = Project::create(&dir, synthetic("t")).unwrap();
    let id = p.node_id(2).unwrap();
    p.rename(id, "one").unwrap();
    p.rename(id, "two").unwrap();
    drop(p);
    // simulate a crash in the middle of appending a third entry
    use std::io::Write;
    let jp = dir.join("history/journal.log");
    let mut f = std::fs::OpenOptions::new().append(true).open(&jp).unwrap();
    f.write_all(b"0123456789abcdef {\"t\":\"do\",\"seq\":3,\"op\":{\"op\":\"ren").unwrap();
    drop(f);
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 2);
    assert!(rep.journal_notes.iter().any(|n| n.contains("torn")), "{:?}", rep.journal_notes);
    assert_eq!(q.scene().nodes[2].name, "two");
    // appending after the repaired tail works and replays
    q.rename(id, "three").unwrap();
    std::mem::forget(q);
    let (q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 3);
    assert_eq!(q.scene().nodes[2].name, "three");
}

#[test]
fn diverged_journal_entry_stops_replay_safely() {
    let dir = tmp("journal_diverged.upfit");
    let mut p = Project::create(&dir, synthetic("d")).unwrap();
    let id = p.node_id(2).unwrap();
    p.rename(id, "one").unwrap();
    std::mem::forget(p);
    // hand-edit scene.json so the journal's precondition no longer holds
    // (scene says "zzz", journal expects "chassis"); keep the same state id
    let path = dir.join("scene.json");
    let txt = std::fs::read_to_string(&path).unwrap().replacen("\"name\": \"chassis\"", "\"name\": \"zzz\"", 1);
    std::fs::write(&path, txt).unwrap();
    let (q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!(q.scene().nodes[2].name, "zzz");
    assert!(rep.journal_notes.iter().any(|n| n.contains("could not be applied")), "{:?}", rep.journal_notes);
}

#[test]
fn ops_invert_and_serialize() {
    let dir = tmp("ops.upfit");
    let mut p = Project::create(&dir, synthetic("o")).unwrap();
    let before = canonical(&p);
    // a Batch is one undo step
    let a = p.node_id(2).unwrap();
    let b = p.node_id(1).unwrap();
    let op = Op::Batch {
        label: "rename two".into(),
        ops: vec![
            Op::Rename { node: a, from: "chassis".into(), to: "x".into() },
            Op::Rename { node: b, from: "#Root_0".into(), to: "y".into() },
        ],
    };
    let json = serde_json::to_string(&op).unwrap();
    let back: Op = serde_json::from_str(&json).unwrap();
    assert_eq!(back, op);
    assert_eq!(op.invert().invert(), op);
    p.execute(op).unwrap();
    assert_eq!(p.undo_label().as_deref(), Some("rename two"));
    p.undo().unwrap();
    assert_eq!(canonical(&p), before);
    // a failing batch is rolled back completely
    let bad = Op::Batch {
        label: "bad".into(),
        ops: vec![Op::Rename { node: a, from: "chassis".into(), to: "x".into() }, Op::Rename { node: b, from: "WRONG".into(), to: "y".into() }],
    };
    assert!(p.execute(bad).is_err());
    assert_eq!(canonical(&p), before);
    // reparenting into its own subtree is refused
    let child = p.node_id(3).unwrap();
    assert!(p.reparent(a, Some(child), None).is_err());
}
