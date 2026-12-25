//! Round trip Scene -> project -> Scene (synthetic + real samples) and the
//! save/load measurements.

mod common;
use common::*;
use std::time::Instant;
use upfit_project::{MeshCodec, OpenOptions, Project};

#[test]
fn synthetic_round_trip_is_bit_exact() {
    let dir = tmp("rt_synth.upfit");
    let scene = synthetic("synth");
    let p = Project::create(&dir, scene.clone()).unwrap();
    assert!(!p.is_dirty());
    drop(p);
    let (p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert!(rep.integrity.is_ok());
    assert_same(&scene, p.scene(), "synthetic");
    // the on-disk files are what the spec says
    for f in ["project.json", "scene.json", "history/journal.log"] {
        assert!(dir.join(f).is_file(), "{f}");
    }
    assert_eq!(count_files(&dir.join("meshes")), 3);
    assert_eq!(count_files(&dir.join("textures")), 1, "texture without DDS data has no blob");
    let txt = std::fs::read_to_string(dir.join("scene.json")).unwrap();
    assert!(txt.contains("\"f32:7fc00000\""), "NaN stored as bit string");
    // matrices stay on one line (git-friendly)
    assert!(txt.lines().any(|l| l.trim_start().starts_with("\"local\": [") && l.trim_end().ends_with("],")));
}

#[test]
fn resave_writes_no_blobs_and_is_stable() {
    let dir = tmp("rt_resave.upfit");
    let mut p = Project::create(&dir, synthetic("s")).unwrap();
    let st = p.save().unwrap();
    assert_eq!(st.blobs_written, 0, "content-addressed blobs are not rewritten");
    let a = std::fs::read_to_string(dir.join("scene.json")).unwrap();
    p.save().unwrap();
    let b = std::fs::read_to_string(dir.join("scene.json")).unwrap();
    // only the saved_at line may differ
    let strip = |s: &str| s.lines().filter(|l| !l.contains("saved_at")).collect::<Vec<_>>().join("\n");
    assert_eq!(strip(&a), strip(&b));
}

fn sample_round_trip(name: &str, label: &str) {
    let Some(path) = sample(name) else { return };
    let t = Instant::now();
    let scene = load_z3d(&path);
    let t_z3d = t.elapsed();
    let st = scene.stats();
    let dds: usize = scene.textures.iter().filter_map(|t| t.dds.as_ref()).map(|d| d.len()).sum();

    let dir = tmp(&format!("rt_{label}.upfit"));
    let t = Instant::now();
    let p = Project::create(&dir, scene.clone()).unwrap();
    let t_save = t.elapsed();
    drop(p);
    let (size, files) = dir_size(&dir);
    let (msize, _) = dir_size(&dir.join("meshes"));
    let (tsize, tfiles) = dir_size(&dir.join("textures"));
    let scene_json = std::fs::metadata(dir.join("scene.json")).unwrap().len();

    let t = Instant::now();
    let (p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    let t_load = t.elapsed();
    assert!(rep.integrity.is_ok());
    assert_same(&scene, p.scene(), label);

    // second save of an unchanged project (the common case)
    let mut p = p;
    let t = Instant::now();
    let st2 = p.save().unwrap();
    let t_resave = t.elapsed();
    assert_eq!(st2.blobs_written, 0);

    // after a whole-scene invalidation (scene_mut) only hashing happens
    p.scene_mut();
    let t = Instant::now();
    let st3 = p.save().unwrap();
    let t_rehash = t.elapsed();
    assert_eq!(st3.blobs_written, 0);

    // autosave: main-thread cost of starting the background job
    let id = p.node_id(0).unwrap();
    p.rename(id, "autosave probe").unwrap();
    let t = Instant::now();
    assert!(p.start_autosave());
    let t_auto_start = t.elapsed();
    p.wait_autosave().unwrap().unwrap();
    let t_auto_total = t.elapsed();
    p.scene_mut(); // worst case: every blob cache invalidated -> data is cloned
    let t = Instant::now();
    assert!(p.start_autosave());
    let t_auto_start_dirty = t.elapsed();
    p.wait_autosave().unwrap().unwrap();
    let t_auto_total_dirty = t.elapsed();
    eprintln!(
        "[{label}] autosave: main-thread {:.2} ms (total {:.0} ms); after scene_mut main-thread {:.1} ms (total {:.0} ms)",
        t_auto_start.as_secs_f64() * 1e3,
        t_auto_total.as_secs_f64() * 1e3,
        t_auto_start_dirty.as_secs_f64() * 1e3,
        t_auto_total_dirty.as_secs_f64() * 1e3
    );
    eprintln!(
        "[{label}] {} nodes, {} meshes, {} verts, {} tris, {} materials, {} textures ({:.1} MB DDS, {} unique files {:.1} MB)\n\
         [{label}] z3d decode {:.0} ms | first save {:.0} ms | open+verify {:.0} ms | resave (no changes) {:.0} ms | resave after scene_mut {:.0} ms\n\
         [{label}] on disk {:.1} MB in {files} files: meshes {:.1} MB, textures {:.1} MB, scene.json {:.0} KB",
        st.nodes,
        st.meshes,
        st.vertices,
        st.triangles,
        st.materials,
        st.textures,
        dds as f64 / 1e6,
        tfiles,
        tsize as f64 / 1e6,
        t_z3d.as_secs_f64() * 1e3,
        t_save.as_secs_f64() * 1e3,
        t_load.as_secs_f64() * 1e3,
        t_resave.as_secs_f64() * 1e3,
        t_rehash.as_secs_f64() * 1e3,
        size as f64 / 1e6,
        msize as f64 / 1e6,
        tsize as f64 / 1e6,
        scene_json as f64 / 1e3,
    );
}

#[test]
fn basevertex_round_trip() {
    sample_round_trip("basevertex.z3d", "basevertex");
}

#[test]
fn sample_car_round_trip() {
    sample_round_trip("car.z3d", "car");
}

#[test]
fn radio_round_trip() {
    sample_round_trip("radio.z3d", "radio");
}

/// Mesh codec comparison on the sample car (informational; asserts only
/// that every codec round-trips).
#[test]
fn measure_mesh_codecs() {
    let Some(path) = sample("car.z3d") else { return };
    let scene = load_z3d(&path);
    let raw: usize = scene.meshes.iter().map(|m| upfit_project::blob::encode_payload(m).len()).sum();
    eprintln!("[codecs] raw geometry payload {:.1} MB in {} meshes", raw as f64 / 1e6, scene.meshes.len());
    for codec in [MeshCodec::None, MeshCodec::Lz4, MeshCodec::Zstd { level: 1 }, MeshCodec::Zstd { level: 3 }, MeshCodec::Zstd { level: 9 }] {
        let t = Instant::now();
        let files: Vec<_> = scene.meshes.iter().map(|m| upfit_project::blob::encode_mesh_blob(m, codec)).collect();
        let t_enc = t.elapsed();
        let size: usize = files.iter().map(|(_, f)| f.len()).sum();
        let t = Instant::now();
        for (h, f) in &files {
            upfit_project::blob::decode_mesh_blob(f, *h).unwrap();
        }
        let t_dec = t.elapsed();
        eprintln!(
            "[codecs] {codec:?}: {:.1} MB ({:.0}%), encode {:.0} ms, decode+verify {:.0} ms (single thread)",
            size as f64 / 1e6,
            100.0 * size as f64 / raw as f64,
            t_enc.as_secs_f64() * 1e3,
            t_dec.as_secs_f64() * 1e3
        );
    }
}
