//! Import/merge: blob dedupe, name collisions, undo/redo, crash replay,
//! and the real samples.

mod common;
use common::*;
use upfit_project::*;

#[test]
fn import_twice_dedupes_and_renames() {
    let dir = tmp("import.upfit");
    let mut p = Project::create(&dir, synthetic("base")).unwrap();
    let before_import = canonical(&p);
    let chassis = p.node_id(2).unwrap();
    let lb = lightbar();

    let r1 = p.import_scene(&lb, Some(chassis)).unwrap();
    assert_eq!((r1.nodes_added, r1.meshes_added, r1.materials_added, r1.textures_added), (2, 1, 1, 1));
    assert_eq!((r1.textures_reused, r1.materials_reused, r1.mesh_blobs_deduped), (0, 0, 0));
    assert!(r1.renamed.is_empty(), "{:?}", r1.renamed);
    assert!(r1.blob_bytes_written > 3000);
    let lb_idx = p.node_index(r1.roots[0]).unwrap();
    assert_eq!(p.scene().nodes[lb_idx].name, "lightbar");
    assert_eq!(p.scene().nodes[lb_idx].parent, Some(2), "under the chosen parent, layer flattened");
    let after_first = canonical(&p);
    let tex_files = count_files(&dir.join("textures"));
    let mesh_files = count_files(&dir.join("meshes"));

    // dropping the same lightbar again costs nothing on disk
    let r2 = p.import_scene(&lb, None).unwrap();
    assert_eq!(r2.blob_bytes_written, 0);
    assert_eq!((r2.textures_reused, r2.materials_reused, r2.mesh_blobs_deduped), (1, 1, 1));
    assert_eq!((r2.textures_added, r2.materials_added, r2.meshes_added), (0, 0, 1));
    assert_eq!(count_files(&dir.join("textures")), tex_files);
    assert_eq!(count_files(&dir.join("meshes")), mesh_files);
    let names: Vec<_> = r2.renamed.iter().filter(|r| r.kind == "node").map(|r| (r.from.as_str(), r.to.as_str())).collect();
    assert_eq!(names, vec![("lightbar", "lightbar_2"), ("siren1", "siren1_2")]);
    // the second copy's mesh uses the deduped material
    let m = &p.scene().meshes.last().unwrap();
    assert_eq!(p.scene().materials[m.submeshes[0].material].name, "lb_emissive");
    assert_eq!(p.scene().materials.len(), 3);
    let after_second = canonical(&p);

    // undo / redo of imports
    p.undo().unwrap();
    assert_eq!(canonical(&p), after_first);
    p.undo().unwrap();
    assert_eq!(canonical(&p), before_import);
    p.redo().unwrap();
    p.redo().unwrap(); // reloads data from the blobs
    assert_eq!(canonical(&p), after_second);
    let want = p.scene().clone();

    // crash before saving: the imports replay from the journal + blobs
    std::mem::forget(p);
    let (q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 6);
    assert_same(&want, q.scene(), "imports replayed after crash");
    let mut q = q;
    q.save().unwrap();
    drop(q);
    let q = Project::open(&dir).unwrap();
    assert_same(&want, q.scene(), "imports saved");
}

#[test]
fn import_texture_name_collision_with_different_content() {
    let dir = tmp("import_collide.upfit");
    let mut p = Project::create(&dir, synthetic("base")).unwrap();
    let mut lb = lightbar();
    // same name as a project texture, different pixels
    lb.textures[0].name = "VEHICLE_generic_glasswindows2".into();
    lb.materials[0].textures[0].name = lb.textures[0].name.clone();
    let r = p.import_scene(&lb, None).unwrap();
    let t = r.renamed.iter().find(|r| r.kind == "texture").unwrap();
    assert_eq!(t.to, "VEHICLE_generic_glasswindows2_2");
    // the imported material's texture ref follows the rename
    let mat = p.scene().materials.iter().find(|m| m.name == "lb_emissive").unwrap();
    assert_eq!(mat.textures[0].name, "VEHICLE_generic_glasswindows2_2");
    assert_eq!(p.scene().textures[mat.textures[0].texture.unwrap()].name, mat.textures[0].name);
}

#[test]
fn import_real_sample_into_real_sample() {
    let Some(base) = sample("basevertex.z3d") else { return };
    let Some(radio) = sample("radio.z3d") else { return };
    let base = load_z3d(&base);
    let radio = load_z3d(&radio);
    let dir = tmp("import_samples.upfit");
    let mut p = Project::create(&dir, radio.clone()).unwrap();
    let r = p.import_scene(&base, None).unwrap();
    eprintln!("[import] basevertex into radio: {r:?}");
    assert_eq!(r.meshes_added, base.meshes.len());
    // dropping basevertex in again: zero new bytes
    let r2 = p.import_scene(&base, None).unwrap();
    eprintln!("[import] again: {} renamed, {} bytes written, {} textures reused, {} mesh blobs deduped", r2.renamed.len(), r2.blob_bytes_written, r2.textures_reused, r2.mesh_blobs_deduped);
    assert_eq!(r2.blob_bytes_written, 0);
    assert_eq!(r2.textures_reused, base.textures.len());
    p.save().unwrap();
    let want = p.scene().clone();
    drop(p);
    let q = Project::open(&dir).unwrap();
    assert_same(&want, q.scene(), "merged samples");
    // geometry of the second copy equals the source
    let n = q.scene().meshes.len();
    for (k, m) in base.meshes.iter().enumerate() {
        let got = &q.scene().meshes[n - base.meshes.len() + k];
        assert_eq!(got.positions, m.positions);
        assert_eq!(got.indices, m.indices);
    }
}

#[test]
fn gc_removes_only_unreferenced_blobs() {
    let dir = tmp("gc.upfit");
    let mut p = Project::create(&dir, synthetic("g")).unwrap();
    p.import_scene(&lightbar(), None).unwrap();
    // still referenced by the journal (undo can bring it back)
    p.undo().unwrap();
    assert_eq!(p.gc().unwrap().files_removed, 0);
    // a stray blob nobody references
    std::fs::write(dir.join(format!("textures/{}.dds", BlobHash(0xabc).hex())), b"junk").unwrap();
    let st = p.gc().unwrap();
    assert_eq!(st.files_removed, 1);
    p.redo().unwrap();
    p.save().unwrap();
    drop(p);
    Project::open(&dir).unwrap();
}
