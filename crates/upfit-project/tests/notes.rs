//! `notes.json` beside the project files: round trip, old builds, damage, links.

mod common;

use common::*;
use upfit_project::notes::{self, Item, Link, Notes, PartRef, Session};
use upfit_project::Project;

fn sample_notes(id: u64) -> Notes {
    let mut n = Notes { text: "Rear lightbar\nstill crooked, é ü".into(), ..Default::default() };
    n.items.push(Item { text: "check the bonnet".into(), link: Some(Link::Part { id, name: "bonnet".into() }), ..Default::default() });
    n.items.push(Item { text: "fix LOD names".into(), done: true, link: Some(Link::Finding { check: "lod.names".into(), subject: "bonnet".into(), message: "m".into() }), ..Default::default() });
    n.session = Some(Session { worked_at: "2026-12-20T10:00:00.000Z".into(), machine: "PC-1".into(), changes: vec!["Add a".into()], depth: 1, selected: Some(PartRef { id, name: "bonnet".into() }), view: serde_json::json!({"workspace": "ZModeler", "cam": [0.1, 2.5]}), ..Default::default() });
    n
}

#[test]
fn notes_round_trip_and_leave_the_project_alone() {
    let d = tmp("notes_rt");
    let mut p = Project::create(d.join("a.upfit"), synthetic("a")).unwrap();
    let root = p.root().to_path_buf();
    assert_eq!(notes::load(&root).unwrap(), Notes::default(), "a project without notes has empty ones");
    let files = |r: &std::path::Path| ["project.json", "scene.json"].map(|f| std::fs::read(r.join(f)).unwrap());
    let before = files(&root);
    let n = sample_notes(p.node_id(0).unwrap().0);
    notes::save(&root, &n).unwrap();
    assert_eq!(notes::load(&root).unwrap(), n);
    assert_eq!(files(&root), before, "the project's own files do not change");
    // saving and cleaning up keep the file
    p.save().unwrap();
    p.gc().unwrap();
    drop(p);
    Project::open(&root).unwrap();
    assert_eq!(notes::load(&root).unwrap(), n);
}

#[test]
fn fields_of_a_newer_build_survive_and_a_newer_version_is_not_touched() {
    let d = tmp("notes_new");
    std::fs::create_dir_all(&*d).unwrap();
    let f = d.join(notes::NOTES_FILE);
    std::fs::write(&f, r#"{"version":1,"text":"x","colour":"red","items":[{"text":"a","due":"monday"}]}"#).unwrap();
    let mut n = notes::load(&d).unwrap();
    n.items[0].done = true;
    notes::save(&d, &n).unwrap();
    let t = std::fs::read_to_string(&f).unwrap();
    assert!(t.contains("\"colour\": \"red\"") && t.contains("\"due\": \"monday\"") && t.contains("\"done\": true"), "{t}");
    std::fs::write(&f, r#"{"version":2,"items":"other"}"#).unwrap();
    assert!(notes::load(&d).unwrap_err().contains("newer Upfit"));
    std::fs::write(&f, "{\"text\": \"torn").unwrap();
    assert!(notes::load(&d).unwrap_err().contains("damaged"));
}

/// The id a link keeps: gone while the part is deleted, the same again after undo, also reopened.
#[test]
fn a_link_follows_its_part_through_delete_and_undo() {
    let d = tmp("notes_link");
    let mut p = Project::create(d.join("a.upfit"), synthetic("a")).unwrap();
    let root = p.root().to_path_buf();
    let i = (0..p.scene().nodes.len()).rev().find(|&i| p.scene().nodes[i].children.is_empty()).unwrap();
    let (id, name) = (p.node_id(i).unwrap(), p.scene().nodes[i].name.clone());
    p.rename(id, "renamed").unwrap();
    assert_eq!(p.node_index(id), Some(i));
    p.delete_node(id).unwrap();
    assert_eq!(p.node_index(id), None);
    p.save().unwrap();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    assert_eq!(p.node_index(id), None);
    p.undo().unwrap();
    p.undo().unwrap();
    assert_eq!(p.node_index(id).map(|i| p.scene().nodes[i].name.clone()), Some(name));
}
