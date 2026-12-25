#![allow(dead_code)]
//! Shared test helpers.

use glam::{Mat4, Quat, Vec3};
use std::path::{Path, PathBuf};
use upfit_project::doc::NodeDoc;
use upfit_project::Project;
use upfit_scene::*;

/// Fresh empty directory under cargo's per-test tmp dir.
pub fn tmp(name: &str) -> TmpDir {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-project").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.parent().unwrap()).unwrap();
    TmpDir(d)
}
/// Scratch folder deleted when the test ends (test helpers no longer leak folders
/// under the target's tmp dir).
pub struct TmpDir(pub PathBuf);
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


#[path = "../../../upfit-limits/support/samples.rs"]
mod samples;

pub fn sample(name: &str) -> Option<PathBuf> {
    samples::file(name)
}

pub fn load_z3d(path: &Path) -> Scene {
    let z = upfit_z3d::Z3dFile::read(path).unwrap();
    Scene::from(&z)
}

/// Fake DDS: 128-byte header-ish prefix + deterministic payload.
pub fn fake_dds(seed: u8, len: usize) -> Vec<u8> {
    let mut v = b"DDS ".to_vec();
    v.extend((0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)));
    v
}

#[allow(clippy::needless_update)] // keeps compiling if upfit-scene adds Mesh fields
pub fn quad_mesh(name: &str, material: usize, offset: f32, rich: bool) -> Mesh {
    let positions = vec![[offset, 0.0, 0.0], [offset + 1.0, 0.0, 0.0], [offset + 1.0, 1.0, -0.0], [offset, 1.0, 1e-30]];
    Mesh {
        name: name.into(),
        normals: rich.then(|| vec![[0.0, 0.0, 1.0]; 4]),
        tangents: rich.then(|| vec![[1.0, 0.0, 0.0, -1.0]; 4]),
        uvs: if rich { vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], vec![[0.5, 0.5]; 4]] } else { vec![] },
        colors: if rich { vec![vec![[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [1, 2, 3, 4]]] } else { vec![] },
        indices: vec![0, 1, 2, 0, 2, 3],
        submeshes: vec![SubMesh { material, start: 0, count: 6 }],
        source_id: Some(1000 + material as u32),
        positions,
        ..Default::default()
    }
}

/// Synthetic scene exercising every field: layers, compound LOD slots with
/// stored matrices, props, NaN/-0.0 in matrices, textures with and without
/// DDS data.
pub fn synthetic(name: &str) -> Scene {
    let mut s = Scene { name: name.into(), space: Space::ZModeler, ..Default::default() };
    s.textures.push(Texture {
        name: "vehicle_generic_glasswindows2".into(),
        dds: Some(fake_dds(1, 5000)),
        width: 64,
        height: 64,
        mip_levels: 7,
        format: "DXT5".into(),
        dictionary: "vehshare.ytd".into(),
        source_id: Some(7),
    });
    s.textures.push(Texture { name: "nodata".into(), dds: None, width: 4, height: 4, mip_levels: 1, format: "D3D:A8R8G8B8".into(), dictionary: "x.ytd".into(), source_id: None });
    let mut m0 = Material::named("paint");
    m0.shader = Some("vehicle_paint1".into());
    m0.params = vec![("specularIntensity".into(), "0.5".into()), ("matDiffuseColor".into(), "1 1 1 1".into())];
    m0.textures = vec![TextureRef { slot: TextureSlot::Diffuse, texture: Some(0), name: "vehicle_generic_glasswindows2".into() }, TextureRef { slot: TextureSlot::Other(99), texture: None, name: "missing_tex".into() }];
    m0.base_color = Some([0.1, 0.2, 0.3, 1.0]);
    m0.bucket = RenderBucket::Opaque;
    m0.source_id = Some(55);
    s.materials.push(m0);
    let mut m1 = Material::named("glass");
    m1.shader = Some("vehicle_vehglass".into());
    m1.textures = vec![TextureRef { slot: TextureSlot::Normal, texture: Some(1), name: "nodata".into() }];
    m1.bucket = RenderBucket::Alpha;
    s.materials.push(m1);
    s.meshes.push(quad_mesh("body_mesh", 0, 0.0, true));
    s.meshes.push(quad_mesh("glass_mesh", 1, 2.0, false));
    s.meshes.push(quad_mesh("body_l1", 0, 0.0, false));

    let layer = s.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let mut root = Node::new("#Root_0", NodeKind::Group);
    root.local = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 1.0, -1.0), Quat::from_rotation_y(0.3), Vec3::new(0.1, 0.2, 0.3));
    let root = s.add_node(root, Some(layer));
    let mut comp = Node::new("chassis", NodeKind::Compound);
    comp.props = vec![("bone".into(), "chassis".into()), ("flags".into(), "a b".into())];
    comp.source_id = Some(12);
    comp.source_class = Some("scene::CCompoundNode".into());
    comp.flags = 0x80;
    let comp = s.add_node(comp, Some(root));
    for (i, mask) in [(0usize, 1u32), (2, 2)] {
        let mut n = Node::new(format!("chassis_L{mask}"), NodeKind::Mesh);
        n.mesh = Some(i);
        n.lod = Some(LodSlot::from_mask(mask));
        n.stored_matrix = Some(Mat4::from_translation(Vec3::new(0.0, -0.0, 5.0)));
        s.add_node(n, Some(comp));
    }
    let mut glass = Node::new("windscreen", NodeKind::Mesh);
    glass.mesh = Some(1);
    let mut m = Mat4::IDENTITY.to_cols_array();
    m[3] = f32::NAN; // unusual but must survive bit-exactly
    m[7] = f32::INFINITY;
    glass.local = Mat4::from_cols_array(&m);
    s.add_node(glass, Some(root));
    let mut d = Node::new("extra_1", NodeKind::Dummy);
    d.lod = Some(LodSlot::from_mask(0));
    s.add_node(d, Some(root));
    for k in 1..4 {
        s.add_node(Node::new(format!("Layer {k}"), NodeKind::Layer), None);
    }
    s
}

/// Small "lightbar" scene to import (own texture, material, mesh, layer).
pub fn lightbar() -> Scene {
    let mut s = Scene { name: "lightbar".into(), ..Default::default() };
    s.textures.push(Texture { name: "lightbar_d".into(), dds: Some(fake_dds(9, 3000)), width: 32, height: 32, mip_levels: 6, format: "DXT1".into(), dictionary: "lb.ytd".into(), source_id: None });
    let mut m = Material::named("lb_emissive");
    m.shader = Some("vehicle_lightsemissive".into());
    m.textures = vec![TextureRef { slot: TextureSlot::Diffuse, texture: Some(0), name: "lightbar_d".into() }];
    s.materials.push(m);
    s.meshes.push(quad_mesh("lb", 0, 9.0, true));
    let layer = s.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let mut lb = Node::new("lightbar", NodeKind::Group);
    lb.local = Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0));
    let lb = s.add_node(lb, Some(layer));
    let mut sm = Node::new("siren1", NodeKind::Mesh);
    sm.mesh = Some(0);
    s.add_node(sm, Some(lb));
    s
}

/// Index-independent canonical form of a project's scene: pre-order walk
/// with stable ids (so delete+restore, which re-appends nodes, compares
/// equal), plus materials/meshes/textures metadata.
pub fn canonical(p: &Project) -> String {
    let s = p.scene();
    let ids = p.node_ids();
    let mut out = String::new();
    s.walk(|i, depth| {
        let d = NodeDoc::from_node(&s.nodes[i], ids[i], ids);
        out += &format!("{depth} {}\n", serde_json::to_string(&d).unwrap());
    });
    for m in &s.materials {
        out += &serde_json::to_string(&upfit_project::doc::MaterialDoc::from_material(m)).unwrap();
        out.push('\n');
    }
    for m in &s.meshes {
        out += &format!("mesh {} {} {} {:?}\n", m.name, m.positions.len(), upfit_project::BlobHash::of(&upfit_project::blob::encode_payload(m)), m.submeshes);
    }
    for t in &s.textures {
        out += &format!("tex {} {:?}\n", t.name, t.dds.as_ref().map(|d| upfit_project::BlobHash::of(d)));
    }
    out
}

pub fn assert_same(a: &Scene, b: &Scene, what: &str) {
    let d = upfit_project::compare::diff_scenes(a, b);
    assert!(d.is_empty(), "{what}: {} difference(s):\n{}", d.len(), d.iter().take(10).cloned().collect::<Vec<_>>().join("\n"));
}

pub fn dir_size(p: &Path) -> (u64, usize) {
    let mut total = 0;
    let mut files = 0;
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let md = e.metadata().unwrap();
            if md.is_dir() {
                let (t, f) = dir_size(&e.path());
                total += t;
                files += f;
            } else {
                total += md.len();
                files += 1;
            }
        }
    }
    (total, files)
}

pub fn count_files(p: &Path) -> usize {
    std::fs::read_dir(p).map(|r| r.flatten().count()).unwrap_or(0)
}
