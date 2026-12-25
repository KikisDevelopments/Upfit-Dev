//! Instances through a real project: an instance copy of a compound part, make
//! unique (LOD + collision slots handled like a deep copy), undo / redo / save / reopen, replace
//! with an instance, all journaled and exact.

use std::path::{Path, PathBuf};
use upfit_mesh::copy::{copy_node, CopyMesh, CopyOptions};
use upfit_mesh::instance::*;
use upfit_project::{OpenOptions, Project};
use upfit_scene::Scene;

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn doc(s: &Scene) -> String {
    serde_json::to_string(s).unwrap()
}

#[test]
fn make_unique_and_replace_through_the_journal() {
    let t = Tmp(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("upfit-instance-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&t.0);
    let s = upfit_mesh::fixtures::vehicle_scene();
    // a compound part with mesh slots
    let part = (0..s.nodes.len()).find(|&i| s.nodes[i].kind == upfit_scene::NodeKind::Compound && s.nodes[i].children.iter().filter(|&&c| s.nodes[c].mesh.is_some()).count() >= 1).expect("fixture has a compound part");
    let slots = s.nodes[part].children.iter().filter(|&&c| s.nodes[c].mesh.is_some()).count();
    let pre = instance_groups(&s).len();
    let mut p = Project::create(t.0.join("p.upfit"), s).unwrap();
    let out = copy_node(p.scene(), part, &CopyOptions { mesh: CopyMesh::Instance, ..Default::default() }).unwrap();
    p.execute_scene_edit(&out.edit).unwrap();
    let copy = out.top;
    assert!(part_groups(p.scene()).contains(&vec![part, copy]));
    assert_eq!(instances_of(p.scene(), copy), vec![part, copy]);
    assert_eq!(instance_groups(p.scene()).len(), pre + slots);
    let shared = doc(p.scene());
    let meshes_before = p.scene().meshes.len();
    // make the copy unique: every slot gets its own mesh, one undo step
    let mu = make_unique(p.scene(), &[copy]).unwrap();
    assert_eq!(mu.changed.len(), slots);
    p.execute_scene_edit(mu.edit.as_ref().unwrap()).unwrap();
    assert_eq!(instance_groups(p.scene()).len(), pre);
    assert_eq!(p.scene().meshes.len(), meshes_before + slots);
    let unique = doc(p.scene());
    p.undo().unwrap();
    assert_eq!(doc(p.scene()), shared, "undo keeps the scene byte for byte");
    p.redo().unwrap();
    assert_eq!(doc(p.scene()), unique);
    p.save().unwrap();
    drop(p);
    let (mut p, _) = Project::open_with(t.0.join("p.upfit"), OpenOptions::default()).unwrap();
    assert_eq!(doc(p.scene()), unique, "save / reopen");
    // replace with an instance again (slots matched by LOD level), orphans reported
    let r = replace_with_instance(p.scene(), &[copy], part).unwrap();
    assert_eq!(r.changed.len(), slots);
    assert_eq!(r.orphaned.len(), slots);
    p.execute_scene_edit(r.edit.as_ref().unwrap()).unwrap();
    assert_eq!(instances_of(p.scene(), copy), vec![part, copy]);
    drop(p);
    // journal replay after a crash (no save)
    let (p, rep) = Project::open_with(t.0.join("p.upfit"), OpenOptions::default()).unwrap();
    assert!(rep.replayed > 0);
    assert_eq!(instances_of(p.scene(), copy), vec![part, copy]);
}
