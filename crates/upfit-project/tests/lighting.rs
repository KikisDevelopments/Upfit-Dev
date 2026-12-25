//! Lighting editor persistence: the project's carcols siren + light setting live in
//! `Scene::props` (`upfit.carcols.sirens` / `upfit.carcols.lights` JSON, `upfit.siren_limit`).
//! App `SetSceneProp` edits are journaled through `Project::execute_scene_edit`; a value change
//! becomes a compact `PatchSceneProp` (changed JSON leaves only), survives a crash (journal
//! replay), undoes/redoes through the persisted stack and is saved in scene.json.

mod common;
use common::*;
use upfit_meta::carcols::{seq_set, vanilla_presets, SirenSetting};
use upfit_project::*;
use upfit_scene::edit::SceneEdit;

const KEY: &str = "upfit.carcols.sirens";

fn prop_json(p: &Project) -> Option<SirenSetting> {
    p.scene().prop(KEY).map(|s| serde_json::from_str(s).unwrap())
}

fn set(doc: &mut upfit_scene::Scene, p: &mut Project, to: &SirenSetting) {
    let e = SceneEdit::SetSceneProp { key: KEY.into(), from: doc.prop(KEY).map(str::to_string), to: Some(serde_json::to_string(to).unwrap()) };
    e.apply(doc).unwrap();
    p.execute_scene_edit(&e).unwrap();
}

#[test]
fn siren_setting_journal_replay_undo_and_save() {
    let dir = tmp("lighting.upfit");
    let mut p = Project::create(&dir, synthetic("l")).unwrap();
    let mut doc = p.scene().clone();
    let (sirens, _) = vanilla_presets();
    let mut s = sirens.into_iter().find(|s| s.id == 13).unwrap();
    s.id = 150;
    set(&mut doc, &mut p, &s); // 1: create (whole value)
    let v1 = s.clone();
    s.sirens[2].flashiness.sequencer = seq_set(s.sirens[2].flashiness.sequencer, 0, true);
    s.sequencer_bpm = 300;
    set(&mut doc, &mut p, &s); // 2: patch (two leaves)
    let v2 = s.clone();
    // the second journal line is a patch, much smaller than the setting
    let journal = std::fs::read_to_string(dir.join("history/journal.log")).unwrap();
    let last = journal.lines().last().unwrap();
    assert!(last.contains("patch_scene_prop"), "{last}");
    assert!(last.len() < 1500, "patch line is {} bytes", last.len());
    assert_eq!(prop_json(&p), Some(v2.clone()));
    std::mem::forget(p); // crash without saving

    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 2, "{rep:?}");
    assert_eq!(prop_json(&q), Some(v2.clone()));
    assert!(q.undo().unwrap());
    assert_eq!(prop_json(&q), Some(v1.clone()));
    assert!(q.undo().unwrap());
    assert_eq!(prop_json(&q), None);
    assert!(q.redo().unwrap());
    assert!(q.redo().unwrap());
    assert_eq!(prop_json(&q), Some(v2.clone()));
    q.save().unwrap();
    drop(q);
    let (r, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!(prop_json(&r), Some(v2));
}

#[test]
fn stale_patch_is_refused() {
    let dir = tmp("lighting_stale.upfit");
    let mut p = Project::create(&dir, synthetic("s")).unwrap();
    let mut doc = p.scene().clone();
    let s = SirenSetting { id: 7, ..Default::default() };
    set(&mut doc, &mut p, &s);
    // an edit recorded against another value must not apply
    let mut other = s.clone();
    other.sequencer_bpm = 999;
    let mut newer = s.clone();
    newer.sequencer_bpm = 100;
    let e = SceneEdit::SetSceneProp { key: KEY.into(), from: Some(serde_json::to_string(&other).unwrap()), to: Some(serde_json::to_string(&newer).unwrap()) };
    assert!(p.execute_scene_edit(&e).is_err());
    assert_eq!(prop_json(&p), Some(s));
}
