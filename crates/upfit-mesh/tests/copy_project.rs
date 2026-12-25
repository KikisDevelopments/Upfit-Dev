//! Copy / mirrored copy / mirror / Convert to Compound / compound Convert to Dummy through a
//! journaled project: each is ONE journaled op built from existing ops (plus the
//! new `SetNodeKind`); undo / redo, crash replay and save / reopen give the exact document.

use std::path::{Path, PathBuf};

use glam::Vec3;
use upfit_mesh::axis::{center_axis, convert_to_dummy, reset_axis_to_world, AxisOptions, AxisReset, CenterMode, DummyMesh};
use upfit_mesh::compound::{convert_to_compound, CompoundOptions};
use upfit_mesh::copy::*;
use upfit_mesh::fixtures::vehicle_scene;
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
    p.scene().nodes.iter().position(|n| n.name == name).unwrap_or_else(|| panic!("no {name}"))
}

fn journal_len(dir: &Path) -> u64 {
    std::fs::metadata(dir.join("history").join("journal.log")).map(|m| m.len()).unwrap_or(0)
}

#[test]
fn copy_edits_journal_replay_save_reopen_undo() {
    let dir = tmp("copy.upfit");
    let mut sc = vehicle_scene();
    // add-on data and a joint: copies must leave the add-on data alone
    sc.props.push(("upfit.addon.ulc".into(), "{\"buttons\":[]}".into()));
    let mut p = Project::create(&dir, sc).unwrap();
    let mut docs = vec![doc(&p)];
    let mut sizes = Vec::new();
    let mut run = |p: &mut Project, e: upfit_scene::edit::SceneEdit, what: &str, docs: &mut Vec<String>| {
        let j = journal_len(&dir);
        p.execute_scene_edit(&e).unwrap_or_else(|x| panic!("{what}: {x}"));
        sizes.push((what.to_string(), journal_len(&dir) - j));
        docs.push(doc(p));
    };
    // 1 copy the bonnet part with children (L0 / L1 / COL slots + handle), moved 0.5 m
    let o = copy_node(p.scene(), find(&p, "bonnet"), &CopyOptions { with_children: true, offset: Vec3::new(0.0, 0.0, 0.5), ..Default::default() }).unwrap();
    run(&mut p, o.edit, "copy bonnet with children", &mut docs);
    // 2 mirrored copy of the door with its window
    let o = mirrored_copy(p.scene(), find(&p, "door_dside_f"), &CopyOptions { with_children: true, ..Default::default() }).unwrap();
    run(&mut p, o.edit, "mirrored copy of the door", &mut docs);
    // 3 instance copy of the wheel
    let o = copy_node(p.scene(), find(&p, "wheel_lf"), &CopyOptions { mesh: CopyMesh::Instance, offset: Vec3::new(0.0, 0.0, 2.6), ..Default::default() }).unwrap();
    run(&mut p, o.edit, "instance copy of the wheel", &mut docs);
    // 4 mirror the copied bonnet in place (geometry + axes + children)
    let e = mirror_object(p.scene(), find(&p, "bonnet_copy"), &MirrorSpec::default()).unwrap().unwrap();
    run(&mut p, e, "mirror the copied bonnet in place", &mut docs);
    // 5..9 siren recipe: copy, reset to world, centre, convert to dummy, convert to compound
    let o = copy_node(p.scene(), find(&p, "siren1"), &CopyOptions::default()).unwrap();
    run(&mut p, o.edit, "copy siren1 -> siren2", &mut docs);
    let n = find(&p, "siren2");
    let e = reset_axis_to_world(p.scene(), n, AxisReset::Full, AxisOptions::default()).unwrap().unwrap();
    run(&mut p, e, "reset siren2 to world", &mut docs);
    let e = center_axis(p.scene(), n, CenterMode::BoundsCenter, AxisOptions::default()).unwrap().unwrap();
    run(&mut p, e, "centre siren2", &mut docs);
    let e = convert_to_dummy(p.scene(), n, DummyMesh::KeepAsChild).unwrap();
    run(&mut p, e, "siren2 to dummy", &mut docs);
    let e = convert_to_compound(p.scene(), find(&p, "siren2"), &CompoundOptions::default()).unwrap();
    run(&mut p, e, "siren2 to compound", &mut docs);
    // 10 a compound part to a dummy (slots become _L0/_L1/[COL] children), 11 the copied one discarded
    let e = convert_to_dummy(p.scene(), find(&p, "bonnet"), DummyMesh::KeepAsChild).unwrap();
    run(&mut p, e, "bonnet compound to dummy", &mut docs);
    let e = convert_to_dummy(p.scene(), find(&p, "siren2"), DummyMesh::Discard).unwrap();
    run(&mut p, e, "siren2 compound to dummy (discard)", &mut docs);
    let steps = docs.len() - 1;
    assert_eq!(p.undo_depth(), steps, "one undo step per edit");
    for (w, b) in &sizes {
        eprintln!("journal growth: {w}: {b} bytes");
    }
    assert!(p.scene().props.iter().any(|(k, v)| k == "upfit.addon.ulc" && v == "{\"buttons\":[]}"), "add-on data untouched");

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
