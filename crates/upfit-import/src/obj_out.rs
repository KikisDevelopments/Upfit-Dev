//! Scene -> Wavefront OBJ + MTL.
//!
//! One `o` per mesh node (world transform applied), `usemtl` per sub-mesh, the material's
//! diffuse colour (`Kd`) and texture maps (`map_Kd`, `map_Bump`, `map_Ks`) in the `.mtl`.
//! Textures are written next to the `.mtl` as `.dds` (the form Upfit keeps them in; Blender
//! and most tools read DDS) when `copy_textures`, else only referenced by name.
//! The inverse of [`crate::obj::import`] with the same axis options.

use crate::frame::generic_to_zm;
use crate::{ImportError, ImportOptions, ObjExportOptions, ObjExportReport, ObjLods, Result};
use glam::{Mat3, Vec3};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use upfit_scene::{LodLevel, NodeKind, Scene, TextureSlot};

fn io(path: &Path, e: impl std::fmt::Display) -> ImportError {
    ImportError::Io { path: path.to_path_buf(), msg: e.to_string() }
}

fn clean(s: &str) -> String {
    let t: String = s.trim().chars().map(|c| if c.is_whitespace() || c == '#' { '_' } else { c }).collect();
    if t.is_empty() {
        "unnamed".into()
    } else {
        t
    }
}

fn fmt_f(v: f32) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

/// Mesh nodes written for `roots` (all of the scene when empty) under the LOD filter.
pub fn exported_nodes(scene: &Scene, roots: &[usize], lods: ObjLods) -> Vec<usize> {
    let start: Vec<usize> = if roots.is_empty() { scene.roots.clone() } else { roots.to_vec() };
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stack: Vec<usize> = start.into_iter().rev().collect();
    while let Some(i) = stack.pop() {
        if !seen.insert(i) || i >= scene.nodes.len() {
            continue;
        }
        let n = &scene.nodes[i];
        let keep = match (lods, n.lod) {
            (ObjLods::All, _) | (_, None) => true,
            (ObjLods::L0, Some(l)) => l.is_l0_or_none() && l.level != LodLevel::Collision,
        };
        let is_col = n.name.contains("[COL]") || n.lod.is_some_and(|l| l.level == LodLevel::Collision);
        if n.mesh.is_some() && keep && (lods == ObjLods::All || !is_col) {
            out.push(i);
        }
        for &c in n.children.iter().rev() {
            stack.push(c);
        }
    }
    out
}

pub fn export(scene: &Scene, roots: &[usize], path: &Path, o: &ObjExportOptions) -> Result<ObjExportReport> {
    if !(o.scale.is_finite() && o.scale > 0.0) {
        return Err(ImportError::Other(format!("scale must be a positive number (got {})", o.scale)));
    }
    let io_opts = ImportOptions { up: o.up, forward: o.forward, source_left_handed: !o.right_handed, ..Default::default() };
    let (to_zm, reflect) = generic_to_zm(&io_opts).map_err(ImportError::Other)?;
    let to_file: Mat3 = to_zm.transpose();
    let nodes = exported_nodes(scene, roots, o.lods);
    if nodes.is_empty() {
        return Err(ImportError::Other("nothing to export: no mesh nodes under the chosen nodes".into()));
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "model".into());
    let mtl_path = dir.join(format!("{stem}.mtl"));
    let mut rep = ObjExportReport { obj: path.to_path_buf(), mtl: Some(mtl_path.clone()), ..Default::default() };
    let mut s = String::new();
    let _ = writeln!(s, "# Upfit OBJ export: {} ({} object(s))", scene.name, nodes.len());
    let _ = writeln!(s, "mtllib {stem}.mtl");
    let (mut base_v, mut base_t, mut base_n) = (1usize, 1usize, 1usize);
    let mut used_mats = BTreeSet::new();
    let mut names = BTreeSet::new();
    for &ni in &nodes {
        let node = &scene.nodes[ni];
        let m = &scene.meshes[node.mesh.unwrap()];
        let w = scene.world_transform(ni);
        let nm = Mat3::from_mat4(w).inverse().transpose();
        let mut name = clean(&node.name);
        let mut k = 2;
        while !names.insert(name.to_ascii_lowercase()) {
            name = format!("{}_{k}", clean(&node.name));
            k += 1;
        }
        let _ = writeln!(s, "o {name}");
        let colours = m.colors.first().filter(|c| c.len() == m.positions.len() && c.iter().any(|x| x[..3] != [255, 255, 255]));
        for (vi, p) in m.positions.iter().enumerate() {
            let q = to_file * w.transform_point3(Vec3::from(*p)) / o.scale;
            match colours {
                Some(c) => {
                    let c = c[vi];
                    let _ = writeln!(s, "v {} {} {} {} {} {}", fmt_f(q.x), fmt_f(q.y), fmt_f(q.z), fmt_f(c[0] as f32 / 255.0), fmt_f(c[1] as f32 / 255.0), fmt_f(c[2] as f32 / 255.0));
                }
                None => {
                    let _ = writeln!(s, "v {} {} {}", fmt_f(q.x), fmt_f(q.y), fmt_f(q.z));
                }
            }
        }
        let uv = m.uvs.first().filter(|u| u.len() == m.positions.len());
        if let Some(uv) = uv {
            for t in uv {
                let v = if o.flip_v { t[1] } else { 1.0 - t[1] };
                let _ = writeln!(s, "vt {} {}", fmt_f(t[0]), fmt_f(v));
            }
        }
        let normals = m.normals.as_ref().filter(|n| n.len() == m.positions.len());
        if let Some(ns) = normals {
            for n in ns {
                let q = (to_file * (nm * Vec3::from(*n))).normalize_or_zero();
                let _ = writeln!(s, "vn {} {} {}", fmt_f(q.x), fmt_f(q.y), fmt_f(q.z));
            }
        }
        for sm in &m.submeshes {
            let mat = scene.materials.get(sm.material).map(|x| clean(&x.name)).unwrap_or_else(|| "default".into());
            used_mats.insert(sm.material);
            let _ = writeln!(s, "usemtl {mat}");
            let st = sm.start as usize;
            for t in m.indices[st..(st + sm.count as usize).min(m.indices.len())].chunks_exact(3) {
                let t = if reflect { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] };
                let corner = |i: u32| -> String {
                    let i = i as usize;
                    match (uv.is_some(), normals.is_some()) {
                        (true, true) => format!("{}/{}/{}", base_v + i, base_t + i, base_n + i),
                        (true, false) => format!("{}/{}", base_v + i, base_t + i),
                        (false, true) => format!("{}//{}", base_v + i, base_n + i),
                        (false, false) => format!("{}", base_v + i),
                    }
                };
                let _ = writeln!(s, "f {} {} {}", corner(t[0]), corner(t[1]), corner(t[2]));
                rep.triangles += 1;
            }
        }
        base_v += m.positions.len();
        rep.vertices += m.positions.len();
        if uv.is_some() {
            base_t += m.positions.len();
        }
        if normals.is_some() {
            base_n += m.positions.len();
        }
        rep.objects += 1;
    }
    // materials
    let mut mt = String::new();
    let _ = writeln!(mt, "# Upfit material library for {stem}.obj");
    let mut written_tex = BTreeSet::new();
    for &mi in &used_mats {
        let Some(m) = scene.materials.get(mi) else { continue };
        let _ = writeln!(mt, "\nnewmtl {}", clean(&m.name));
        let c = m.base_color.unwrap_or([0.8, 0.8, 0.8, 1.0]);
        let _ = writeln!(mt, "Kd {} {} {}", fmt_f(c[0]), fmt_f(c[1]), fmt_f(c[2]));
        if c[3] < 1.0 {
            let _ = writeln!(mt, "d {}", fmt_f(c[3]));
        }
        if let Some(sh) = &m.shader {
            let _ = writeln!(mt, "# GTA shader: {sh}");
        }
        for tr in &m.textures {
            let key = match tr.slot {
                TextureSlot::Diffuse => "map_Kd",
                TextureSlot::Normal => "map_Bump",
                TextureSlot::Specular => "map_Ks",
                _ => continue,
            };
            let file = format!("{}.dds", clean(&tr.name));
            let tex = tr.texture.and_then(|i| scene.textures.get(i));
            match (o.copy_textures, tex.and_then(|t| t.dds.as_ref())) {
                (true, Some(dds)) => {
                    let p = dir.join(&file);
                    if written_tex.insert(file.to_ascii_lowercase()) {
                        std::fs::write(&p, dds).map_err(|e| io(&p, e))?;
                        rep.textures.push(p);
                    }
                }
                (true, None) => rep.warnings.push(format!("texture '{}' has no pixel data in the project (shared game texture?): referenced by name only", tr.name)),
                _ => {}
            }
            let _ = writeln!(mt, "{key} {file}");
        }
        rep.materials += 1;
    }
    if scene.nodes.iter().any(|n| n.kind == NodeKind::Compound) && o.lods == ObjLods::L0 {
        rep.warnings.push("compound parts: only L0 (and non-LOD) slots written; collision and L1..L4 left out".into());
    }
    std::fs::write(path, s).map_err(|e| io(path, e))?;
    std::fs::write(&mtl_path, mt).map_err(|e| io(&mtl_path, e))?;
    Ok(rep)
}
