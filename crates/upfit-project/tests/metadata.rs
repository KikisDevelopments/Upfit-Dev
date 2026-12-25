//! Project-owned metadata: police template init, journaled edits, crash replay,
//! persisted undo/redo, save + reopen, rename across files.

mod common;
use common::*;
use upfit_meta::template::{self, CARVARIATIONS, HANDLING, VEHICLES};
use upfit_meta::vehicles::VehiclesMeta;
use upfit_project::*;

fn game_name(p: &Project) -> Option<String> {
    VehiclesMeta::parse(p.metadata().get(VEHICLES)?).ok()?.get(0, "gameName")
}

#[test]
fn metadata_init_edit_replay_undo_save() {
    let dir = tmp("meta.upfit");
    let mut p = Project::create(&dir, synthetic("m")).unwrap();
    assert!(p.metadata().is_empty());
    assert!(p.ensure_metadata("vsint", 113).unwrap());
    assert!(!p.ensure_metadata("vsint", 113).unwrap(), "idempotent");
    let m = p.metadata();
    assert_eq!(m.len(), 3);
    assert_eq!(m[VEHICLES], template::police_set("vsint", 113)[VEHICLES]);
    // form edit: gameName
    let mut v = VehiclesMeta::parse(&m[VEHICLES]).unwrap();
    v.set(0, "gameName", "CAR");
    assert!(p.set_metadata(VEHICLES, &v.to_string()).unwrap());
    assert!(!p.set_metadata(VEHICLES, &v.to_string()).unwrap());
    // rename across the three files (one step)
    let e = upfit_project::meta::rename_edit(p.scene(), "vsint2").unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!(template::model_name(&p.metadata()).as_deref(), Some("vsint2"));
    assert!(p.metadata()[HANDLING].contains("<handlingName>VSINT2</handlingName>"));
    assert!(p.metadata()[CARVARIATIONS].contains("<modelName>vsint2</modelName>"));
    std::mem::forget(p); // crash without saving

    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 3, "{rep:?}");
    assert_eq!(template::model_name(&q.metadata()).as_deref(), Some("vsint2"));
    assert!(q.undo().unwrap()); // rename
    assert_eq!(template::model_name(&q.metadata()).as_deref(), Some("vsint"));
    assert_eq!(game_name(&q).as_deref(), Some("CAR"));
    assert!(q.undo().unwrap()); // gameName
    assert_eq!(game_name(&q).as_deref(), Some("VSINT"));
    assert!(q.undo().unwrap()); // init (one step for three files)
    assert!(q.metadata().is_empty());
    assert!(q.redo().unwrap());
    assert!(q.redo().unwrap());
    assert_eq!(game_name(&q).as_deref(), Some("CAR"));
    q.save().unwrap();
    drop(q);
    let (r, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!(game_name(&r).as_deref(), Some("CAR"));
    // scene.json carries the files
    let sj = std::fs::read_to_string(dir.join("scene.json")).unwrap();
    assert!(sj.contains("upfit.meta.vehicles"));
}
