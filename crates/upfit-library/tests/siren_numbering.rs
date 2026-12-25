//! Number sirens in a journaled project: one undo step; undo / redo, crash replay
//! and save / reopen give the exact names and scene properties.

use std::path::{Path, PathBuf};

use glam::{Mat4, Vec3};
use upfit_library::siren_numbering::*;
use upfit_meta::carcols::SirenSetting;
use upfit_project::{OpenOptions, Project};
use upfit_scene::{Node, NodeKind, Scene};

fn tmp(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-library").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.parent().unwrap()).unwrap();
    d
}

fn state(p: &Project) -> String {
    let s = p.scene();
    format!("{:?}\n{:?}", s.nodes.iter().map(|n| &n.name).collect::<Vec<_>>(), s.props)
}

#[test]
fn number_sirens_journal_replay_save_reopen() {
    let mut s = Scene { name: "t".into(), ..Default::default() };
    let root = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
    for (n, x) in [("siren1", -0.5f32), ("siren2", 0.5), ("lens_c", 0.0), ("siren4", 0.0)] {
        let mut d = Node::new(n, NodeKind::Dummy);
        d.local = Mat4::from_translation(Vec3::new(x, 1.0, if n == "siren4" { 1.0 } else { 0.0 }));
        s.add_node(d, Some(root));
    }
    let mut set = SirenSetting::default();
    for (i, r) in set.sirens.iter_mut().enumerate() {
        r.flashiness.sequencer = i as u32 + 1;
    }
    s.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&set).unwrap()));
    s.props.push((PROP_GRID.into(), r#"{"order":[1,2,0,4]}"#.into()));
    let dir = tmp("number.upfit");
    let mut p = Project::create(&dir, s).unwrap();
    let mut docs = vec![state(&p)];
    // 1: driver -> passenger over siren1/siren2/lens_c (swap + a new name)
    let plan = plan_numbering(p.scene(), &[1, 2, 3], NumberOptions::default()).unwrap();
    let e = numbering_edit(p.scene(), &plan, "Number sirens").unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(state(&p));
    // ZModeler space: +X = driver side, so siren2 (x +0.5) -> siren1, lens_c -> siren2, siren1 -> siren3
    assert!(docs[1].starts_with(r#"["chassis", "siren3", "siren1", "siren2", "siren4"]"#), "{}", &docs[1][..80]);
    assert!(docs[1].ends_with(r#"{\"order\":[3,1,0,4]}")]"#), "grid follows its lights");
    // 2: close gaps (nothing to close here -> None), then numbering from 5 with a clash on siren4 shifted
    assert!(numbering_edit(p.scene(), &plan_close_gaps(p.scene()).unwrap(), "Close gaps").is_none());
    let plan = plan_numbering(p.scene(), &[1, 2], NumberOptions { start: 4, shift_others: true, ..Default::default() }).unwrap();
    let e = numbering_edit(p.scene(), &plan, "Number sirens").unwrap();
    p.execute_scene_edit(&e).unwrap();
    docs.push(state(&p));
    let steps = docs.len() - 1;
    assert_eq!(p.undo_depth(), steps, "one undo step per numbering");
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(state(&p), docs[k], "undo to {k}");
    }
    for k in 1..=steps {
        assert!(p.redo().unwrap());
        assert_eq!(state(&p), docs[k], "redo to {k}");
    }
    std::mem::forget(p); // crash: no save
    let (mut p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.undo_depth, steps);
    assert_eq!(state(&p), docs[steps], "journal replay");
    p.save().unwrap();
    drop(p);
    let (mut p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(state(&p), docs[steps], "save / reopen");
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(state(&p), docs[k], "undo {k} after reopen");
    }
}
