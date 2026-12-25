//! Import into an open project: one undo step through the Asset Library's merge
//! path; unique names, texture dedupe, default shader + second UV, face direction; undo / redo,
//! crash replay and save / reopen give the exact document.

use std::path::{Path, PathBuf};

use glam::Vec3;
use upfit_import::*;
use upfit_mesh::fixtures::vehicle_scene;
use upfit_project::doc::NodeDoc;
use upfit_project::{OpenOptions, Project};

fn fixture(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(n)
}

fn tmp(name: &str) -> TmpDir {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-import").join(name);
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
    let mut out = String::new();
    for (i, n) in s.nodes.iter().enumerate() {
        out += &serde_json::to_string(&NodeDoc::from_node(n, ids[i], ids)).unwrap();
        out.push('\n');
    }
    for m in &s.meshes {
        out += &format!("mesh {} {}\n", m.name, upfit_project::BlobHash::of(&upfit_project::blob::encode_payload(m)));
    }
    for m in &s.materials {
        out += &format!("mat {} {:?} {:?}\n", m.name, m.shader, m.textures.iter().map(|t| (&t.name, t.texture)).collect::<Vec<_>>());
    }
    for t in &s.textures {
        out += &format!("tex {} {}x{} {}\n", t.name, t.width, t.height, t.dds.as_ref().map(|d| d.len()).unwrap_or(0));
    }
    out
}

/// The box fixture with a real 2x2 texture next to it.
fn box_with_texture(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::copy(fixture("box.obj"), dir.join("box.obj")).unwrap();
    std::fs::copy(fixture("box.mtl"), dir.join("box.mtl")).unwrap();
    let mut png_bytes = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png_bytes, 2, 2);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&[200; 12]).unwrap();
    }
    std::fs::write(dir.join("checker.png"), png_bytes).unwrap();
    dir.join("box.obj")
}

#[test]
fn import_into_project_one_step_journal_replay_save_reopen() {
    let dir = tmp("merge.upfit");
    let src = tmp("merge_src");
    let model = box_with_texture(&src);
    let mut p = Project::create(&dir, vehicle_scene()).unwrap();
    let chassis = p.scene().nodes.iter().position(|n| n.name == "chassis").unwrap();
    let chassis_id = p.node_id(chassis).unwrap();
    let mut docs = vec![doc(&p)];
    let into = IntoProject { parent: Some(chassis_id), ..Default::default() };

    // 1st import
    let r = import_into_project(&mut p, &[model.clone()], &ImportOptions::default(), &into).unwrap();
    assert_eq!(r.undo_depth_after, r.undo_depth_before + 1, "one undo step");
    assert_eq!(r.roots.len(), 1);
    assert_eq!(r.nodes.len(), 3, "box group + top + sides");
    docs.push(doc(&p));
    let s = p.scene();
    let root = p.node_index(r.roots[0]).unwrap();
    assert_eq!(s.nodes[root].name, "box");
    assert_eq!(s.nodes[root].parent, Some(chassis));
    // default GTA shader on the generic materials, texture imported once
    let red = s.materials.iter().find(|m| m.name == "red").unwrap();
    assert_eq!(red.shader.as_deref(), Some("vehicle_mesh"));
    let tex_count = s.textures.len();
    assert!(s.textures.iter().any(|t| t.name == "checker"));
    // vehicle_mesh's vanilla layout has a second UV channel when the template says so
    let top = s.nodes.iter().position(|n| n.name == "top").unwrap();
    let tm = &s.meshes[s.nodes[top].mesh.unwrap()];
    let needs_uv1 = upfit_export::templates::templates().shader("vehicle_mesh").unwrap().layout_flags & (1 << 7) != 0;
    assert_eq!(tm.uvs.len(), if needs_uv1 { 2 } else { 1 });
    // faces still outward after the merge
    let ns = tm.normals.as_ref().unwrap();
    for t in tm.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(tm.positions[t[k] as usize]));
        assert!((b - a).cross(c - a).dot(Vec3::from(ns[t[0] as usize])) > 0.0);
    }

    // 2nd import of the same file: unique names by the naming rule, texture + materials reused
    let r2 = import_into_project(&mut p, &[model.clone()], &ImportOptions::default(), &into).unwrap();
    docs.push(doc(&p));
    let s = p.scene();
    assert_eq!(s.nodes[p.node_index(r2.roots[0]).unwrap()].name, "box_2");
    assert!(s.nodes.iter().any(|n| n.name == "top_2"));
    assert_eq!(s.textures.len(), tex_count, "texture deduped by content");
    assert!(r2.merge.materials_reused >= 2);
    assert!(r2.report.notes.iter().any(|n| n.contains("renamed")));

    // 3rd: every face onto an existing project material
    let r3 = import_into_project(&mut p, &[fixture("ngon.obj")], &ImportOptions::default(), &IntoProject { parent: None, materials: MaterialPolicy::UseExisting("paint".into()), label: Some("Import hex".into()), ..Default::default() }).unwrap();
    docs.push(doc(&p));
    let s = p.scene();
    let paint = s.materials.iter().position(|m| m.name == "paint").unwrap();
    for &id in &r3.nodes {
        let i = p.node_index(id).unwrap();
        if let Some(m) = s.nodes[i].mesh {
            assert!(s.meshes[m].submeshes.iter().all(|sm| sm.material == paint));
        }
    }
    assert!(import_into_project(&mut p, &[fixture("ngon.obj")], &ImportOptions::default(), &IntoProject { materials: MaterialPolicy::UseExisting("nope".into()), ..Default::default() }).is_err());
    assert_eq!(doc(&p), docs[3], "a refused import changes nothing");

    let steps = docs.len() - 1;
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(doc(&p), docs[k], "undo to {k}");
    }
    for k in 1..=steps {
        assert!(p.redo().unwrap());
        assert_eq!(doc(&p), docs[k], "redo to {k}");
    }
    // crash: no drop, no save -> the journal replays
    std::mem::forget(p);
    let (mut p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.undo_depth, steps);
    assert_eq!(doc(&p), docs[steps], "journal replay");
    p.save().unwrap();
    drop(p);
    let (mut p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(doc(&p), docs[steps], "save / reopen");
    for k in (0..steps).rev() {
        assert!(p.undo().unwrap());
        assert_eq!(doc(&p), docs[k], "undo {k} after reopen");
    }
}

#[test]
fn inward_closed_mesh_is_turned_outward() {
    // the box written with every face reversed (and no normals): imported inward-facing,
    // the merge turns it outward to the project's convention
    let src = std::fs::read_to_string(fixture("box.obj")).unwrap();
    let rev: String = src
        .lines()
        .map(|l| if let Some(r) = l.strip_prefix("f ") { format!("f {}\n", r.split_whitespace().rev().collect::<Vec<_>>().join(" ")) } else { format!("{l}\n") })
        .collect::<String>()
        .replace("g top", "")
        .replace("g sides", "");
    let d = tmp("inward_src");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("inv.obj"), rev).unwrap();
    let dir = tmp("inward.upfit");
    let mut p = Project::create(&dir, vehicle_scene()).unwrap();
    let r = import_into_project(&mut p, &[d.join("inv.obj")], &ImportOptions::default(), &IntoProject::default()).unwrap();
    assert!(r.report.notes.iter().any(|n| n.contains("turned outward")), "{:?}", r.report.notes);
    let s = p.scene();
    let i = s.nodes.iter().position(|n| n.name == "box").unwrap();
    let m = &s.meshes[s.nodes[i].mesh.unwrap()];
    let vol: f32 = m.indices.chunks_exact(3).map(|t| Vec3::from(m.positions[t[0] as usize]).dot(Vec3::from(m.positions[t[1] as usize]).cross(Vec3::from(m.positions[t[2] as usize]))) / 6.0).sum();
    assert!(vol > 0.99, "{vol}");
}
