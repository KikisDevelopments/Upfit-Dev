//! AO bake on a hand-made scene: a 1 m box standing on a 10 m ground plane.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use upfit_bake::*;
use upfit_scene::{Material, Mesh, Node, NodeKind, Scene, SubMesh};

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Tmp {
        let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("upfit-bake-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// n x n grid plane, 10 m wide at y = 0, UV0 spanning 0..1 (u = x, v = z), normals +Y.
fn plane(n: usize) -> Mesh {
    let mut m = Mesh { name: "ground".into(), ..Default::default() };
    let mut uv = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
            m.positions.push([u * 10.0 - 5.0, 0.0, v * 10.0 - 5.0]);
            uv.push([u, v]);
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = (j * (n + 1) + i) as u32;
            let (b, c, d) = (a + 1, a + n as u32 + 1, a + n as u32 + 2);
            // CCW seen from +Y
            m.indices.extend([a, c, b, b, c, d]);
        }
    }
    m.normals = Some(vec![[0.0, 1.0, 0.0]; m.positions.len()]);
    m.uvs = vec![uv];
    m.submeshes = vec![SubMesh { material: 0, start: 0, count: m.indices.len() as u32 }];
    m
}

/// Unit box (0..1 high), each face its own 4 vertices, outward normals.
fn cube() -> Mesh {
    let mut m = Mesh { name: "box".into(), ..Default::default() };
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let mut uv = Vec::new();
    let mut nrm = Vec::new();
    for (f, (n, a, b)) in faces.iter().enumerate() {
        let base = m.positions.len() as u32;
        for (k, (s, t)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().enumerate() {
            let p = [0, 1, 2].map(|i| n[i] * 0.5 + a[i] * 0.5 * s + b[i] * 0.5 * t + if i == 1 { 0.5 } else { 0.0 });
            m.positions.push(p);
            nrm.push(*n);
            uv.push([(f as f32 + [0.0, 1.0, 1.0, 0.0][k]) / 6.0, [0.0, 0.0, 1.0, 1.0][k]]);
        }
        m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m.normals = Some(nrm);
    m.uvs = vec![uv];
    m.submeshes = vec![SubMesh { material: 0, start: 0, count: 36 }];
    m
}

fn scene(grid: usize) -> Scene {
    let mut s = Scene::default();
    let mut mat = Material::named("paint");
    mat.shader = Some("vehicle_paint1".into());
    s.materials.push(mat);
    let mut lamp = Material::named("lamp");
    lamp.shader = Some("vehicle_lightsemissive".into());
    s.materials.push(lamp);
    s.meshes.push(plane(grid));
    s.meshes.push(cube());
    let mut g = Node::new("ground", NodeKind::Mesh);
    g.mesh = Some(0);
    s.add_node(g, None);
    let mut b = Node::new("box", NodeKind::Mesh);
    b.mesh = Some(1);
    s.add_node(b, None);
    s
}

fn grey(img: &RgbaImage, u: f32, v: f32) -> u8 {
    img.get((u * img.width as f32) as u32, (v * img.height as f32) as u32)[0]
}

fn opts() -> AoOptions {
    AoOptions { resolution: 64, samples: 96, max_distance: 1.5, padding: 2, ..Default::default() }
}

#[test]
fn texture_bake_darker_near_contact_and_deterministic() {
    let s = scene(1);
    let a = bake_ao_texture(&s, &[0], &AoOptions { threads: 1, ..opts() }, &Progress::none()).unwrap();
    let b = bake_ao_texture(&s, &[0], &AoOptions { threads: 4, ..opts() }, &Progress::none()).unwrap();
    assert_eq!(a.image, b.image, "same seed -> identical pixels whatever the thread count");
    assert!(a.overlaps.is_empty());
    assert!(a.covered.iter().all(|&c| c), "the ground covers the whole tile");
    // box spans x -0.5..0.5 -> u 0.45..0.55; just outside its edge vs far away
    let near = grey(&a.image, 0.57, 0.5);
    let far = grey(&a.image, 0.92, 0.5);
    let under = grey(&a.image, 0.5, 0.5);
    assert!(near < far, "near {near} far {far}");
    assert!(far > 240, "open ground stays bright: {far}");
    assert!(under < 20, "under the box is dark: {under}");
    assert!(a.stats.rays > 0 && a.stats.occluder_triangles == 2 + 12);
    // a different seed changes the noise but not the picture
    let c = bake_ao_texture(&s, &[0], &AoOptions { seed: 7, ..opts() }, &Progress::none()).unwrap();
    assert_ne!(a.image, c.image);
    assert!(grey(&c.image, 0.57, 0.5) < grey(&c.image, 0.92, 0.5));
    // selection-only occluders: the box does not shade the ground
    let d = bake_ao_texture(&s, &[0], &AoOptions { occluders: Occluders::Selection, ..opts() }, &Progress::none()).unwrap();
    assert!(grey(&d.image, 0.57, 0.5) > 250);
    // render to texture: no diffuse texture -> grey x AO
    let r = render_to_texture(&s, &[0], &opts(), &Progress::none()).unwrap();
    assert!(r.notes.iter().any(|n| n.contains("no readable diffuse")));
    assert!(grey(&r.image, 0.57, 0.5) < grey(&r.image, 0.92, 0.5));
    // PNG / DDS writers
    let png = image::encode_png(&a.image).unwrap();
    assert_eq!(image::decode(&png).unwrap(), a.image);
    assert_eq!(image::decode(&image::encode_dds(&a.image)).unwrap(), a.image);
}

#[test]
fn overlaps_refused_cancel_and_bad_input() {
    let mut s = scene(1);
    // box UVs all on the same square -> its 6 faces overlap
    for (k, uv) in s.meshes[1].uvs[0].iter_mut().enumerate() {
        *uv = [[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]][k % 4];
    }
    match bake_ao_texture(&s, &[1], &opts(), &Progress::none()) {
        Err(BakeError::OverlappingUvs(o)) => assert!(o[0].texels > 100 && o[0].name == "box"),
        other => panic!("expected overlap refusal, got {other:?}"),
    }
    assert!(bake_ao_texture(&s, &[1], &AoOptions { allow_overlap: true, ..opts() }, &Progress::none()).unwrap().notes.iter().any(|n| n.contains("overlap")));
    let stop = AtomicBool::new(true);
    let p = Progress { report: &|_, _| {}, cancel: Some(&stop) };
    assert!(matches!(bake_ao_texture(&s, &[0], &opts(), &p), Err(BakeError::Cancelled)));
    assert!(matches!(bake_ao_texture(&s, &[0], &AoOptions { uv_channel: 3, ..opts() }, &Progress::none()), Err(BakeError::NoUv { channel: 3, .. })));
    assert!(matches!(bake_ao_texture(&s, &[], &opts(), &Progress::none()), Err(BakeError::NoTargets)));
    assert!(matches!(bake_ao_texture(&s, &[0], &AoOptions { samples: 0, ..opts() }, &Progress::none()), Err(BakeError::Invalid(_))));
}

#[test]
fn vertex_bake_safe_channel_refusals_and_exact_undo() {
    let t = Tmp::new("vtx");
    let mut s = scene(40);
    let mut p = upfit_project::Project::create(t.0.join("p.upfit"), s.clone()).unwrap();
    let before = serde_json::to_string(p.scene()).unwrap();
    let vb = bake_ao_vertex(p.scene(), &[0], &AoOptions { samples: 64, ..opts() }, &Progress::none()).unwrap();
    let (_, ch, vals) = &vb.per_node[0];
    assert_eq!((ch.set, ch.component, ch.add_set), (0, 0, true));
    // vertex next to the box edge (x = 0.75, z = 0) darker than one far away (x = 4, z = 0)
    let ground = p.scene().meshes[0].positions.clone();
    let idx = |x: f32, z: f32| ground.iter().position(|q| (q[0] - x).abs() < 1e-3 && (q[2] - z).abs() < 1e-3).unwrap();
    assert!(vals[idx(0.75, 0.0)] < vals[idx(4.0, 0.0)], "{} vs {}", vals[idx(0.75, 0.0)], vals[idx(4.0, 0.0)]);
    p.execute_scene_edit(&vb.edit).unwrap();
    assert_eq!(p.scene().meshes[0].colors.len(), 1);
    assert_eq!(p.undo_label().unwrap(), vb.edit.label());
    p.undo().unwrap();
    assert_eq!(serde_json::to_string(p.scene()).unwrap(), before, "undo restores the scene byte for byte");
    p.redo().unwrap();
    p.save().unwrap();
    drop(p);
    let (p2, _) = upfit_project::Project::open_with(t.0.join("p.upfit"), Default::default()).unwrap();
    assert_eq!(p2.scene().meshes[0].colors[0][idx(4.0, 0.0)][0], vals[idx(4.0, 0.0)]);
    drop(p2);
    // emissive shader: refused with the reason, nothing baked
    s.meshes[1].submeshes[0].material = 1;
    match bake_ao_vertex(&s, &[1], &opts(), &Progress::none()) {
        Err(BakeError::UnsafeChannel { reason, .. }) => assert!(reason.contains("brightness"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // partly glass: only the paint faces' vertices are written, the glass ones keep their colour
    let mut s3 = scene(4);
    let mut glass = Material::named("glass");
    glass.shader = Some("vehicle_vehglass".into());
    s3.materials.push(glass);
    s3.meshes[1].submeshes = vec![SubMesh { material: 0, start: 0, count: 18 }, SubMesh { material: 2, start: 18, count: 18 }];
    let vb = bake_ao_vertex(&s3, &[1], &opts(), &Progress::none()).unwrap();
    assert!(vb.notes.iter().any(|n| n.contains("left untouched") && n.contains("glass")), "{:?}", vb.notes);
    let mut s4 = s3.clone();
    vb.edit.apply(&mut s4).unwrap();
    let cols = &s4.meshes[1].colors[0];
    assert!(cols[12..24].iter().all(|c| *c == [255; 4]), "glass vertices untouched");
    assert!(cols[0..12].iter().any(|c| c[0] < 255), "paint vertices baked (the bottom face touches the ground)");
    // shared mesh: refused
    let mut s2 = scene(4);
    let mut n = Node::new("box2", NodeKind::Mesh);
    n.mesh = Some(1);
    s2.add_node(n, None);
    assert!(matches!(bake_ao_vertex(&s2, &[1], &opts(), &Progress::none()), Err(BakeError::SharedMesh { users: 2, .. })));
}

#[test]
fn keep_texture_bake_in_project_one_undo_step() {
    let t = Tmp::new("keep");
    let mut p = upfit_project::Project::create(t.0.join("p.upfit"), scene(1)).unwrap();
    let before = serde_json::to_string(p.scene()).unwrap();
    let tb = bake_ao_texture(p.scene(), &[0], &opts(), &Progress::none()).unwrap();
    let (e, id) = store::keep_image(&mut p, "ground AO", store::BakedKind::AmbientOcclusion, &tb.image, &[0], &opts()).unwrap();
    p.execute_scene_edit(&e).unwrap();
    let list = store::BakedImages::from_scene(p.scene()).unwrap();
    assert_eq!(list.images.len(), 1);
    assert_eq!(store::load_image(&p, &list.images[0]).unwrap(), tb.image);
    p.save().unwrap();
    let (mut p, _) = upfit_project::Project::open_with(t.0.join("p.upfit"), Default::default()).unwrap();
    assert_eq!(store::BakedImages::from_scene(p.scene()).unwrap().images[0].id, id);
    p.undo().unwrap();
    assert_eq!(serde_json::to_string(p.scene()).unwrap(), before);
}
