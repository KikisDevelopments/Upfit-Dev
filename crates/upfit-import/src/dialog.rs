//! Helpers for an import dialog: a cheap [`probe`] of a file and its
//! companions, a light [`preview`] of an imported scene (bounds, materials, decimated mesh) and
//! [`reapply_options`] to change scale / axes / flips on an already imported generic model
//! without reading the file again.

use crate::frame::generic_to_zm;
use crate::{detect, FormatKind, ImportOptions};
use glam::{Mat3, Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use upfit_scene::{LodLevel, Scene};

/// What a companion file is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The base `<name>.yft` (when a `_hi.yft` was opened).
    Model,
    /// `<name>_hi.yft`: supplies L0.
    HighDetail,
    /// `<name>.ytd`.
    Textures,
    /// `<name>+hi.ytd`: full-size copies of large textures.
    HighTextures,
    /// `.mtl` of an OBJ.
    MaterialLibrary,
    /// external `.bin` buffer of a `.gltf`.
    Buffer,
    /// image file referenced by a material.
    Image,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Companion {
    pub path: PathBuf,
    pub role: Role,
    pub exists: bool,
}

/// Result of [`probe`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    pub format: FormatKind,
    pub companions: Vec<Companion>,
    /// Plain-words reason when the file cannot be imported (locked / encrypted / malformed /
    /// not a model / unsupported); None = looks importable.
    pub refusal: Option<String>,
    /// What kind of refusal it is; Some exactly when `refusal` is.
    #[serde(default)]
    pub refusal_kind: Option<RefusalKind>,
}

/// Why a file is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// Its author locked it.
    Protected,
    /// Its lock information cannot be read.
    Unverified,
    /// Damaged, cut short, or not what its name says.
    Malformed,
    /// Not something this importer opens.
    Unsupported,
}

/// Permission refusal of a `.yft` and its `_hi.yft` (reads and decompresses both).
fn permission_refusal(files: [Option<&Path>; 2]) -> Option<(RefusalKind, String)> {
    use crate::ImportPermission as P;
    for (i, f) in files.into_iter().flatten().enumerate() {
        let Ok(bytes) = std::fs::read(f) else { continue };
        match crate::check_import_permission(&bytes) {
            P::Allowed => {}
            P::Protected { message, .. } => return Some((RefusalKind::Protected, message)),
            P::Unverified { reason } => return Some((RefusalKind::Unverified, reason)),
            P::Malformed { reason } if i == 0 => return Some((RefusalKind::Malformed, format!("not a valid yft file: {reason}"))),
            // a damaged _hi.yft is a warning of the import, which then goes on without it
            P::Malformed { .. } => {}
        }
    }
    None
}

fn head(path: &Path, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let mut got = 0;
    while got < n {
        match f.read(&mut b[got..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => got += k,
        }
    }
    b.truncate(got);
    b
}

/// Cheap look at a file: its kind, the companion files that would be used, and whether it would
/// be refused. Reads only headers (and the text of an OBJ / the JSON of a glTF for references),
/// except for a `.yft`, which is decompressed to look for the author's lock.
pub fn probe(path: &Path) -> Probe {
    let mut p = probe_file(path);
    if p.refusal.is_some() && p.refusal_kind.is_none() {
        p.refusal_kind = Some(match p.format {
            FormatKind::Yft | FormatKind::Gltf | FormatKind::Fbx => RefusalKind::Malformed,
            _ => RefusalKind::Unsupported,
        });
    }
    p
}

fn probe_file(path: &Path) -> Probe {
    let format = detect(path);
    let mut p = Probe { format, companions: Vec::new(), refusal: None, refusal_kind: None };
    if format != FormatKind::Project && !path.is_file() {
        p.refusal = Some("file not found".into());
        return p;
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    match format {
        FormatKind::Yft => {
            let h = head(path, 16);
            if h.len() < 16 {
                p.refusal = Some("the file is truncated".into());
            } else if &h[0..4] != b"RSC7" {
                p.refusal = Some("not an unpacked GTA V resource: encrypted, damaged or not a .yft".into());
            } else if u32::from_le_bytes([h[4], h[5], h[6], h[7]]) != upfit_rage::versions::YFT {
                p.refusal = Some("this resource is not a .yft".into());
            }
            let f = crate::yft::companions(&[path.to_path_buf()]);
            if p.refusal.is_none() {
                if let Some((k, r)) = permission_refusal([Some(&f.yft), f.hi.as_deref()]) {
                    p.refusal = Some(r);
                    p.refusal_kind = Some(k);
                }
            }
            if f.yft != path {
                p.companions.push(Companion { exists: f.yft.is_file(), path: f.yft.clone(), role: Role::Model });
            }
            for (o, role) in [(f.hi, Role::HighDetail), (f.ytd, Role::Textures), (f.ytd_hi, Role::HighTextures)] {
                if let Some(x) = o {
                    if x != path {
                        p.companions.push(Companion { exists: x.is_file(), path: x, role });
                    }
                }
            }
        }
        FormatKind::Obj => {
            if let Ok(text) = std::fs::read(path) {
                let text = String::from_utf8_lossy(&text);
                for l in text.lines() {
                    if let Some(rest) = l.trim().strip_prefix("mtllib ") {
                        for f in rest.split_whitespace() {
                            let x = crate::tex::resolve(f, &dir, &[]).unwrap_or_else(|| crate::tex::beside(f, &dir));
                            p.companions.push(Companion { exists: x.is_file(), path: x, role: Role::MaterialLibrary });
                        }
                    }
                }
            }
        }
        FormatKind::Gltf => {
            if let Ok(text) = std::fs::read(path) {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&text) {
                    for (key, role) in [("buffers", Role::Buffer), ("images", Role::Image)] {
                        for b in v.get(key).and_then(|x| x.as_array()).into_iter().flatten() {
                            if let Some(uri) = b.get("uri").and_then(|u| u.as_str()).filter(|u| !u.starts_with("data:")) {
                                let x = crate::tex::beside(&crate::gltf_in::uri_decode(uri), &dir);
                                p.companions.push(Companion { exists: x.is_file(), path: x, role });
                            }
                        }
                    }
                } else {
                    p.refusal = Some("not valid glTF JSON".into());
                }
            }
        }
        FormatKind::Glb => {}
        FormatKind::Ytd => p.refusal = Some("a .ytd holds only textures; open the .yft next to it".into()),
        FormatKind::Fbx => {
            if let Err(e) = crate::fbx::peek(path) {
                p.refusal = Some(match e {
                    crate::ImportError::Refused { reason, .. } => reason,
                    crate::ImportError::Malformed { reason, .. } => format!("not a valid FBX file: {reason}"),
                    other => other.to_string(),
                });
            }
        }
        FormatKind::Z3d | FormatKind::Project => {}
        FormatKind::Rpf => p.refusal = Some("an .rpf archive can hold several cars; choose one of them".into()),
        FormatKind::Ydr => p.refusal = Some(".ydr drawables are not importable yet".into()),
        FormatKind::Unknown => p.refusal = Some("unknown file type".into()),
    }
    p
}

/// Import options read from the file itself, for the dialog to pre-fill (and say so): FBX
/// carries its unit scale and axis system in its global settings. `None` = the format has no
/// such information (OBJ, glTF are always metres / +Y up / -Z front) or the file is unreadable.
pub fn file_options(path: &Path) -> Option<ImportOptions> {
    match detect(path) {
        FormatKind::Fbx => crate::fbx::suggested_options(path),
        _ => None,
    }
}

/// One incoming material as the dialog shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialInfo {
    pub name: String,
    /// Texture names (file stems) per slot.
    pub textures: Vec<String>,
    /// Shader the core uses by default (the file's vehicle shader, else `vehicle_mesh`).
    pub default_shader: String,
    pub triangles: usize,
}

/// Light summary of an imported scene for a dialog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Preview {
    /// Bounds in metres, ZModeler space (Y up, nose toward -Z).
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Width (X), height (Y), length (Z) in metres.
    pub size: [f32; 3],
    pub triangles: usize,
    pub materials: Vec<MaterialInfo>,
    /// Decimated preview mesh in world space (every k-th triangle of the L0 / plain meshes).
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

fn previewed(scene: &Scene, i: usize) -> bool {
    let n = &scene.nodes[i];
    n.mesh.is_some() && !n.name.contains("[COL]") && n.lod.map(|l| l.is_l0_or_none() && l.level != LodLevel::Collision).unwrap_or(true)
}

/// Preview of `scene` with at most `max_triangles` preview triangles.
pub fn preview(scene: &Scene, max_triangles: usize) -> Preview {
    let mut p = Preview::default();
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let nodes: Vec<usize> = (0..scene.nodes.len()).filter(|&i| previewed(scene, i)).collect();
    let total: usize = nodes.iter().map(|&i| scene.meshes[scene.nodes[i].mesh.unwrap()].triangle_count()).sum();
    let step = total.div_ceil(max_triangles.max(1)).max(1);
    let mut tri_per_mat = vec![0usize; scene.materials.len()];
    let mut k = 0usize;
    for &i in &nodes {
        let m = &scene.meshes[scene.nodes[i].mesh.unwrap()];
        let w = scene.world_transform(i);
        let wp: Vec<Vec3> = m.positions.iter().map(|q| w.transform_point3(Vec3::from(*q))).collect();
        for q in &wp {
            mn = mn.min(*q);
            mx = mx.max(*q);
        }
        for sm in &m.submeshes {
            if let Some(c) = tri_per_mat.get_mut(sm.material) {
                *c += sm.count as usize / 3;
            }
        }
        for t in m.indices.chunks_exact(3) {
            if k % step == 0 {
                for &v in t {
                    p.indices.push(p.positions.len() as u32);
                    p.positions.push(wp[v as usize].to_array());
                }
            }
            k += 1;
        }
    }
    if total > 0 {
        p.min = mn.to_array();
        p.max = mx.to_array();
        p.size = (mx - mn).to_array();
    }
    p.triangles = total;
    let tpl = upfit_export::templates::templates();
    p.materials = scene
        .materials
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let raw = m.shader.clone().unwrap_or_default().to_ascii_lowercase();
            MaterialInfo {
                name: m.name.clone(),
                textures: m.textures.iter().map(|t| t.name.clone()).collect(),
                default_shader: if tpl.shader(&raw).is_some() { raw } else { "vehicle_mesh".into() },
                triangles: tri_per_mat[i],
            }
        })
        .collect();
    p
}

/// Change scale / axes / handedness / winding / V flip of a generic import (OBJ / glTF)
/// in place, from the options it was imported with (`old`) to `new`, without reading the file.
/// Returns false (and changes nothing) when `new` differs in something that needs the file
/// again: smoothing angle, texture folders or material map.
pub fn reapply_options(scene: &mut Scene, old: &ImportOptions, new: &ImportOptions) -> Result<bool, String> {
    if old.smoothing_angle_deg != new.smoothing_angle_deg || old.texture_dirs != new.texture_dirs || old.material_map != new.material_map {
        return Ok(false);
    }
    if !(new.scale.is_finite() && new.scale > 0.0) {
        return Err(format!("scale must be a positive number (got {})", new.scale));
    }
    let (mo, _) = generic_to_zm(old)?;
    let (mn, _) = generic_to_zm(new)?;
    let r: Mat3 = mn * mo.transpose();
    let s = new.scale / old.scale;
    let a = Mat4::from_mat3(r * s);
    let ai = a.inverse();
    let det_neg = r.determinant() < 0.0;
    let reverse = det_neg != (old.flip_winding != new.flip_winding);
    let flip_v = old.flip_v != new.flip_v;
    for n in &mut scene.nodes {
        n.local = a * n.local * ai;
        if let Some(sm) = n.stored_matrix.as_mut() {
            *sm = a * *sm * ai;
        }
    }
    for m in &mut scene.meshes {
        for p in &mut m.positions {
            *p = (r * Vec3::from(*p) * s).to_array();
        }
        if let Some(ns) = m.normals.as_mut() {
            for n in ns {
                *n = (r * Vec3::from(*n)).normalize_or_zero().to_array();
            }
        }
        if let Some(ts) = m.tangents.as_mut() {
            for t in ts {
                let v = r * Vec3::new(t[0], t[1], t[2]);
                *t = [v.x, v.y, v.z, if det_neg { -t[3] } else { t[3] }];
            }
        }
        if reverse {
            for t in m.indices.chunks_exact_mut(3) {
                t.swap(1, 2);
            }
        }
        if flip_v {
            for set in &mut m.uvs {
                for uv in set {
                    uv[1] = 1.0 - uv[1];
                }
            }
        }
    }
    Ok(true)
}
