//! glTF / GLB import on a hand-made fixture (tests/fixtures/quad.gltf, embedded buffer) and on
//! Upfit's own GLB export; plus the dialog helpers (probe, preview, re-applying options) and
//! progress / cancel.

use glam::Vec3;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use upfit_import::*;
use upfit_scene::Scene;

fn fixture(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(n)
}

fn tmp(name: &str) -> TmpDir {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-import").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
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


fn node(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap_or_else(|| panic!("no node {n}"))
}

fn world_bounds(s: &Scene, i: usize) -> (Vec3, Vec3) {
    let w = s.world_transform(i);
    let m = &s.meshes[s.nodes[i].mesh.unwrap()];
    let mut mn = Vec3::splat(f32::MAX);
    let mut mx = Vec3::splat(f32::MIN);
    for p in &m.positions {
        let q = w.transform_point3(Vec3::from(*p));
        mn = mn.min(q);
        mx = mx.max(q);
    }
    (mn, mx)
}

fn faces_agree_with_normals(m: &upfit_scene::Mesh) -> bool {
    let ns = m.normals.as_ref().unwrap();
    m.indices.chunks_exact(3).all(|t| {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        (b - a).cross(c - a).dot(Vec3::from(ns[t[0] as usize])) > 0.0
    })
}

#[test]
fn gltf_hierarchy_attributes_and_notes() {
    assert_eq!(detect(&fixture("quad.gltf")), FormatKind::Gltf);
    let (s, rep) = import_to_scene(&[fixture("quad.gltf")], &ImportOptions::default()).unwrap();
    assert_eq!(rep.format, Some(FormatKind::Gltf));
    let root = node(&s, "root");
    let kids: Vec<&str> = s.nodes[root].children.iter().map(|&c| s.nodes[c].name.as_str()).collect();
    assert_eq!(kids, ["quad", "lonely_joint", "tri"]);
    // root at +1 Y, quad scaled 2x; X mirrored into ZModeler space
    let q = node(&s, "quad");
    let (mn, mx) = world_bounds(&s, q);
    assert!((mn - Vec3::new(-2.0, 1.0, 0.0)).length() < 1e-5 && (mx - Vec3::new(0.0, 3.0, 0.0)).length() < 1e-5, "{mn:?} {mx:?}");
    let m = &s.meshes[s.nodes[q].mesh.unwrap()];
    assert_eq!(m.triangle_count(), 2);
    assert_eq!(m.uvs.len(), 2, "two UV sets");
    assert_eq!(m.uvs[1][2], [0.5, 0.5]);
    assert_eq!(m.colors[0][0], [255, 0, 0, 255]);
    assert!(m.normals.as_ref().unwrap().iter().all(|n| (Vec3::from(*n) - Vec3::Z).length() < 1e-6));
    assert!(faces_agree_with_normals(m), "winding follows the mirror");
    let paint = &s.materials[m.submeshes[0].material];
    assert_eq!(paint.name, "paint");
    assert_eq!(paint.base_color, Some([0.2, 0.4, 0.6, 1.0]));
    // no normals in the file -> computed; skins dropped with a note
    let t = &s.meshes[s.nodes[node(&s, "tri")].mesh.unwrap()];
    assert!(faces_agree_with_normals(t));
    assert!(rep.notes.iter().any(|n| n.contains("no normals")));
    assert!(rep.dropped.iter().any(|d| d.what == "skins"));
    assert!(rep.to_text().contains("Not imported:"));
}

#[test]
fn upfit_glb_export_comes_back_in_place() {
    let (s, _) = import_to_scene(&[fixture("box.obj")], &ImportOptions::default()).unwrap();
    let (glb, _) = upfit_scene::gltf::export_glb(&s, &upfit_scene::gltf::ExportOptions::default()).unwrap();
    let d = tmp("glb_rt");
    let p = d.join("box.glb");
    std::fs::write(&p, &glb).unwrap();
    assert_eq!(detect(&p), FormatKind::Glb);
    let (back, rep) = import_to_scene(&[p], &ImportOptions::default()).unwrap();
    assert_eq!(back.stats().triangles, 12, "{:?}", rep);
    for name in ["top", "sides"] {
        let (a, b) = (world_bounds(&s, node(&s, name)), world_bounds(&back, node(&back, name)));
        assert!((a.0 - b.0).length() < 1e-5 && (a.1 - b.1).length() < 1e-5, "{name}: {a:?} vs {b:?}");
        assert!(faces_agree_with_normals(&back.meshes[back.nodes[node(&back, name)].mesh.unwrap()]));
    }
}

#[test]
fn broken_gltf_is_refused_without_panic() {
    let d = tmp("gltf_bad");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("trunc.glb", b"glTF\x02\x00\x00\x00\x40\x00\x00\x00".to_vec()),
        ("bad.gltf", b"{ \"asset\": { \"version\": \"2.0\" }, \"nodes\": [ {\"mesh\": 9} ] }".to_vec()),
        ("garbage.gltf", b"not json at all".to_vec()),
        ("req.gltf", b"{ \"asset\": { \"version\": \"2.0\" }, \"extensionsUsed\": [\"KHR_draco_mesh_compression\"], \"extensionsRequired\": [\"KHR_draco_mesh_compression\"] }".to_vec()),
        ("empty.gltf", b"{ \"asset\": { \"version\": \"2.0\" } }".to_vec()),
    ];
    for (n, b) in cases {
        let p = d.join(n);
        std::fs::write(&p, b).unwrap();
        let e = import_to_scene(&[p], &ImportOptions::default()).unwrap_err().to_string();
        assert!(!e.is_empty(), "{n}");
        if n == "req.gltf" {
            assert!(e.contains("KHR_draco_mesh_compression"), "{e}");
        }
    }
}

#[test]
fn probe_preview_reapply_and_cancel() {
    let p = probe(&fixture("box.obj"));
    assert_eq!(p.format, FormatKind::Obj);
    assert!(p.refusal.is_none());
    assert_eq!(p.companions.len(), 1);
    assert_eq!(p.companions[0].role, dialog::Role::MaterialLibrary);
    assert!(p.companions[0].exists);
    assert!(probe(&fixture("nope.yft")).refusal.is_some());
    let d = tmp("probe");
    std::fs::write(d.join("locked.yft"), b"\x01\x02\x03\x04encrypted-looking-bytes").unwrap();
    assert!(probe(&d.join("locked.yft")).refusal.unwrap().contains("encrypted"));

    let o = ImportOptions::default();
    let (mut s, _) = import_to_scene(&[fixture("box.obj")], &o).unwrap();
    let pv = preview(&s, 4);
    assert_eq!(pv.triangles, 12);
    assert!(pv.indices.len() / 3 <= 4);
    assert!((Vec3::from(pv.size) - Vec3::ONE).length() < 1e-5);
    assert_eq!(pv.materials.len(), 2);
    assert_eq!(pv.materials[0].default_shader, "vehicle_mesh");
    // re-apply other options without reading again == a fresh import with them
    let o2 = ImportOptions { scale: 0.5, up: Axis::PosZ, forward: Axis::PosY, flip_v: true, ..Default::default() };
    assert!(reapply_options(&mut s, &o, &o2).unwrap());
    let (fresh, _) = import_to_scene(&[fixture("box.obj")], &o2).unwrap();
    let (a, b) = (preview(&s, 100), preview(&fresh, 100));
    assert!((Vec3::from(a.min) - Vec3::from(b.min)).length() < 1e-5 && (Vec3::from(a.max) - Vec3::from(b.max)).length() < 1e-5);
    for name in ["top", "sides"] {
        let (x, y) = (&s.meshes[s.nodes[node(&s, name)].mesh.unwrap()], &fresh.meshes[fresh.nodes[node(&fresh, name)].mesh.unwrap()]);
        assert!(faces_agree_with_normals(x));
        let mut ux: Vec<[i32; 2]> = x.uvs[0].iter().map(|u| [(u[0] * 1000.0) as i32, (u[1] * 1000.0) as i32]).collect();
        let mut uy: Vec<[i32; 2]> = y.uvs[0].iter().map(|u| [(u[0] * 1000.0) as i32, (u[1] * 1000.0) as i32]).collect();
        ux.sort();
        uy.sort();
        assert_eq!(ux, uy);
    }
    // a changed smoothing angle needs the file again
    assert!(!reapply_options(&mut s, &o2, &ImportOptions { smoothing_angle_deg: 10.0, ..o2.clone() }).unwrap());

    // progress + cancel
    let stages = std::sync::Mutex::new(Vec::new());
    let report = |s: &str, f: f32| stages.lock().unwrap().push((s.to_string(), f));
    let ok = import_to_scene_with(&[fixture("box.obj")], &o, &Progress { report: &report, cancel: None });
    assert!(ok.is_ok());
    assert_eq!(stages.lock().unwrap().last().unwrap().1, 1.0);
    let stop = AtomicBool::new(true);
    let e = import_to_scene_with(&[fixture("box.obj")], &o, &Progress { report: &report, cancel: Some(&stop) }).unwrap_err();
    assert!(matches!(e, ImportError::Cancelled));
}

#[test]
fn material_map_picks_shaders() {
    let o = ImportOptions {
        material_map: vec![MaterialMap { source: "red".into(), choice: MaterialChoice::Shader("vehicle_paint1".into()) }, MaterialMap { source: "ghost".into(), choice: MaterialChoice::Shader("vehicle_mesh".into()) }],
        ..Default::default()
    };
    let (s, rep) = import_to_scene(&[fixture("box.obj")], &o).unwrap();
    assert_eq!(s.materials.iter().find(|m| m.name == "red").unwrap().shader.as_deref(), Some("vehicle_paint1"));
    assert!(rep.warnings.iter().any(|w| w.contains("ghost")));
    // options survive JSON (the app stores them), partial JSON fills defaults
    let j = serde_json::to_string(&o).unwrap();
    assert_eq!(serde_json::from_str::<ImportOptions>(&j).unwrap(), o);
    let partial: ImportOptions = serde_json::from_str("{\"scale\": 0.01}").unwrap();
    assert_eq!(partial.scale, 0.01);
    assert_eq!(partial.smoothing_angle_deg, 45.0);
}
