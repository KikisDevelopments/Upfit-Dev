//! UV edits in a journaled project: every UV operation is ONE journaled op; undo /
//! redo, crash replay from the journal and save / reopen give a byte-identical document.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use upfit_mesh::fixtures::cube_scene;
use upfit_mesh::uv::*;
use upfit_project::doc::{MaterialDoc, NodeDoc};
use upfit_project::{OpenOptions, Project};

fn tmp(name: &str) -> TmpDir {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-mesh-uv").join(name);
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
    out += &format!("props {:?}\n", s.props);
    out
}

fn step(p: &mut Project, docs: &mut Vec<String>, e: UvEdit) {
    p.execute_scene_edit(e.edit.as_ref().expect("a change")).unwrap();
    docs.push(doc(p));
}

#[test]
fn uv_ops_journal_replay_save_reopen_undo() {
    let dir = tmp("uv.upfit");
    let mut p = Project::create(&dir, cube_scene()).unwrap();
    let mut docs = vec![doc(&p)];
    let all: BTreeSet<u32> = (0..12).collect();
    { let e = add_channel(p.scene(), 1, None, ChannelInit::CopyOf(0)).unwrap(); step(&mut p, &mut docs, e); }
    let t = UvTopology::build(p.scene(), 1, 0).unwrap();
    { let e = transform(p.scene(), 1, 0, &UvSelection::islands([0]), &UvTransform { motion: UvMotion::Rotate(0.4), pivot: UvPivot::BoundsCenter }).unwrap(); step(&mut p, &mut docs, e); }
    { let e = set_pins(p.scene(), 1, 0, &BTreeSet::from([t.uv_of_render[0], t.uv_of_render[2]]), true).unwrap(); step(&mut p, &mut docs, e); }
    { let e = seams_from_angle(p.scene(), 1, 30.0, false).unwrap(); step(&mut p, &mut docs, e); }
    { let e = unwrap(p.scene(), 1, 0, &all, &UnwrapOptions { continuous: true, ..Default::default() }).unwrap(); step(&mut p, &mut docs, e); }
    { let e = project(p.scene(), 1, 1, &all, Projection::Box, ProjectOptions::default()).unwrap(); step(&mut p, &mut docs, e); }
    { let e = pack(p.scene(), 1, 1, None, &PackOptions::default()).unwrap(); step(&mut p, &mut docs, e); }
    { let e = copy_channel(p.scene(), 1, 1, 2, None).unwrap(); step(&mut p, &mut docs, e); }
    { let e = remove_channel(p.scene(), 1, 0).unwrap(); step(&mut p, &mut docs, e); }
    let t = UvTopology::build(p.scene(), 1, 0).unwrap();
    { let e = split(p.scene(), 1, 0, &UvSelection::faces([0, 1]), [2.0, 0.0]).unwrap(); step(&mut p, &mut docs, e); }
    let _ = t;
    let steps = docs.len() - 1;
    assert_eq!(p.undo_depth(), steps, "one undo step per operation");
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
    assert_eq!(rep.undo_depth, steps);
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
}
