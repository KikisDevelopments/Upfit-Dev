//! glTF 2.0 / GLB -> Scene (crate `gltf`, MIT OR Apache-2.0).
//!
//! Read: node hierarchy with transforms (default scene), meshes (triangles, strips and fans;
//! one sub-mesh per primitive), positions, normals, tangents, every TEXCOORD_n, COLOR_0/1,
//! materials (base colour factor + texture, normal texture), embedded (GLB / data URI) and
//! external images (PNG / JPEG). Dropped with a note: skins (meshes stay at their node's
//! rest transform), animations, morph targets, cameras, lights, points / lines primitives,
//! PBR channels GTA shaders have no slot for. Files that REQUIRE an extension (Draco /
//! meshopt compression, ...) are refused with the extension's name.
//!
//! Frame: the model is read in its own coordinates, then converted with the same rules as OBJ
//! ([`crate::dialog::reapply_options`]); the defaults (+Y up, -Z front, right-handed) are the
//! exact inverse of Upfit's own GLB export. glTF's UV origin is top-left like DirectX: no V flip.

use crate::dialog::reapply_options;
use crate::frame::smooth_normals;
use crate::{Axis, ImportError, ImportOptions, ImportReport, Result};
use glam::Mat4;
use std::collections::BTreeMap;
use std::path::Path;
use upfit_limits::{Budget, Limits};
use upfit_scene::{Material, Mesh, Node, NodeKind, Scene, Space, SubMesh, TextureRef, TextureSlot};

/// Percent-decoding of a relative URI (`my%20file.bin`).
pub fn uri_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            // on bytes: a cut through a two-byte character of the text would panic
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

fn load_uri(uri: &str, dir: &Path) -> std::result::Result<Vec<u8>, String> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest.split_once(";base64,").ok_or("data URI without base64")?;
        return base64(data).ok_or_else(|| "bad base64 data".to_string());
    }
    let p = crate::tex::beside(&uri_decode(uri), dir);
    std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))
}

/// The frame in which the model is first built: no conversion at all.
fn raw_frame(o: &ImportOptions) -> ImportOptions {
    ImportOptions { scale: 1.0, up: Axis::PosY, forward: Axis::NegZ, source_left_handed: true, flip_winding: false, flip_v: false, ..o.clone() }
}

pub fn import(path: &Path, o: &ImportOptions) -> Result<(Scene, ImportReport)> {
    // the `gltf` crate panics on some damaged files (an image without a source, for example)
    std::panic::catch_unwind(|| import_file(path, o)).unwrap_or_else(|_| Err(ImportError::Malformed { path: path.to_path_buf(), format: "glTF", reason: "corrupt data".into() }))
}

fn import_file(path: &Path, o: &ImportOptions) -> Result<(Scene, ImportReport)> {
    let bytes = std::fs::read(path).map_err(|e| ImportError::Io { path: path.to_path_buf(), msg: e.to_string() })?;
    let mal = |r: String| ImportError::Malformed { path: path.to_path_buf(), format: "glTF", reason: r };
    let g = match gltf::Gltf::from_slice(&bytes) {
        Ok(g) => g,
        Err(e) => return Err(mal(e.to_string())),
    };
    let doc = &g.document;
    let req: Vec<&str> = doc.extensions_required().collect();
    if !req.is_empty() {
        return Err(ImportError::Refused { path: path.to_path_buf(), reason: format!("the file requires extension(s) Upfit cannot read: {}", req.join(", ")) });
    }
    let mut rep = ImportReport::default();
    rep.files.push(path.to_path_buf());
    let used: Vec<&str> = doc.extensions_used().collect();
    if !used.is_empty() {
        rep.approx("glTF extensions", used.join(", "), "optional extensions are ignored");
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "model".into());

    // buffers
    let budget = Budget::new(Limits::MODEL, bytes.len());
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for b in doc.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => g.blob.clone().ok_or_else(|| mal("GLB buffer without a BIN chunk".into()))?,
            gltf::buffer::Source::Uri(u) => {
                if !u.starts_with("data:") {
                    rep.files.push(crate::tex::beside(&uri_decode(u), &dir));
                }
                load_uri(u, &dir).map_err(|e| mal(format!("buffer {}: {e}", b.index())))?
            }
        };
        if data.len() < b.length() {
            return Err(mal(format!("buffer {} is {} bytes, the file says {}", b.index(), data.len(), b.length())));
        }
        budget.charge("glTF buffers", data.len() as u64).map_err(|e| mal(e.to_string()))?;
        buffers.push(data);
    }
    // an accessor may come without data (all zeros), so its count is only a number
    let held: u64 = buffers.iter().map(|b| b.len() as u64).sum();
    for a in doc.accessors() {
        let need = a.count() as u64;
        if need > held {
            return Err(mal(format!("accessor {} lists {need} items, more than the file holds", a.index())));
        }
    }

    let mut scene = Scene { name: stem.clone(), space: Space::ZModeler, ..Default::default() };
    let dict = format!("{stem}.ytd");
    // images -> textures (on demand)
    let mut image_tex: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    let mut texture_of = |img: gltf::Image, scene: &mut Scene, rep: &mut ImportReport| -> Option<usize> {
        if let Some(t) = image_tex.get(&img.index()) {
            return *t;
        }
        let (data, name) = match img.source() {
            gltf::image::Source::View { view, .. } => {
                let b = &buffers[view.buffer().index()];
                let end = (view.offset() + view.length()).min(b.len());
                (Ok(b[view.offset().min(end)..end].to_vec()), img.name().map(str::to_string).unwrap_or_else(|| format!("{stem}_image{}", img.index())))
            }
            gltf::image::Source::Uri { uri, .. } => {
                let n = if uri.starts_with("data:") {
                    img.name().map(str::to_string).unwrap_or_else(|| format!("{stem}_image{}", img.index()))
                } else {
                    rep.files.push(crate::tex::beside(&uri_decode(uri), &dir));
                    Path::new(&uri_decode(uri)).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
                };
                (load_uri(uri, &dir), n)
            }
        };
        let t = match crate::tex::room(&scene.textures).and(data).and_then(|d| crate::tex::from_bytes(&name, &d, &dict)) {
            Ok(t) => {
                scene.textures.push(t);
                Some(scene.textures.len() - 1)
            }
            Err(e) => {
                rep.warn(format!("image '{name}': {e}: kept as a name only"));
                None
            }
        };
        image_tex.insert(img.index(), t);
        t
    };
    // materials
    for m in doc.materials() {
        let name = m.name().map(str::to_string).unwrap_or_else(|| format!("material{}", m.index().unwrap_or(0)));
        let mut mat = Material::named(name.clone());
        let pbr = m.pbr_metallic_roughness();
        mat.base_color = Some(pbr.base_color_factor());
        let mut slots: Vec<(TextureSlot, gltf::texture::Texture, u32)> = Vec::new();
        if let Some(t) = pbr.base_color_texture() {
            slots.push((TextureSlot::Diffuse, t.texture(), t.tex_coord()));
        }
        if let Some(t) = m.normal_texture() {
            slots.push((TextureSlot::Normal, t.texture(), t.tex_coord()));
        }
        for (slot, t, set) in slots {
            if set != 0 {
                rep.approx("texture coordinates", format!("{name}"), format!("{slot:?} texture uses TEXCOORD_{set}: GTA shaders sample it with their own channel"));
            }
            let img = t.source();
            let idx = texture_of(img.clone(), &mut scene, &mut rep);
            let tname = idx.map(|i| scene.textures[i].name.clone()).unwrap_or_else(|| img.name().unwrap_or("image").to_string());
            mat.textures.push(TextureRef { slot, texture: idx, name: tname });
        }
        let mut lost = Vec::new();
        if pbr.metallic_roughness_texture().is_some() {
            lost.push("metallic-roughness texture");
        }
        if m.occlusion_texture().is_some() {
            lost.push("occlusion texture");
        }
        if m.emissive_texture().is_some() {
            lost.push("emissive texture");
        }
        if !lost.is_empty() {
            rep.drop_item("material channels", name.clone(), format!("{}: no GTA vehicle shader slot", lost.join(", ")));
        }
        if m.alpha_mode() != gltf::material::AlphaMode::Opaque {
            rep.approx("alpha mode", name.clone(), "pick a GTA glass / decal / cutout shader for see-through parts");
        }
        scene.materials.push(mat);
    }
    let default_mat = std::cell::OnceCell::new();

    // meshes (built per glTF mesh, cloned per instance)
    let mut built: BTreeMap<usize, Option<Mesh>> = BTreeMap::new();
    let mut morph = 0usize;
    let mut other_modes = 0usize;
    let mut computed = 0usize;
    let mut build = |gm: gltf::Mesh, scene: &mut Scene, rep: &mut ImportReport| -> Option<Mesh> {
        if let Some(m) = built.get(&gm.index()) {
            return m.clone();
        }
        let mut mesh = Mesh { name: gm.name().map(str::to_string).unwrap_or_else(|| format!("mesh{}", gm.index())), ..Default::default() };
        let mut uvsets = 0usize;
        let mut colsets = 0usize;
        let mut parts: Vec<(Vec<[f32; 3]>, Option<Vec<[f32; 3]>>, Option<Vec<[f32; 4]>>, Vec<Vec<[f32; 2]>>, Vec<Vec<[u8; 4]>>, Vec<u32>, usize)> = Vec::new();
        for p in gm.primitives() {
            use gltf::mesh::Mode;
            let r = p.reader(|b| buffers.get(b.index()).map(|v| &v[..]));
            let Some(pos) = r.read_positions() else { continue };
            let pos: Vec<[f32; 3]> = pos.collect();
            let n = pos.len();
            let idx: Vec<u32> = match r.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..n as u32).collect(),
            };
            if idx.iter().any(|&i| i as usize >= n) {
                rep.warn(format!("mesh '{}': index out of range: primitive skipped", mesh.name));
                continue;
            }
            let tris: Vec<u32> = match p.mode() {
                Mode::Triangles => idx.chunks_exact(3).flatten().copied().collect(),
                Mode::TriangleStrip => (2..idx.len()).flat_map(|k| if k % 2 == 0 { [idx[k - 2], idx[k - 1], idx[k]] } else { [idx[k - 1], idx[k - 2], idx[k]] }).collect(),
                Mode::TriangleFan => (2..idx.len()).flat_map(|k| [idx[0], idx[k - 1], idx[k]]).collect(),
                _ => {
                    other_modes += 1;
                    continue;
                }
            };
            if p.morph_targets().len() > 0 {
                morph += 1;
            }
            let nrm: Option<Vec<[f32; 3]>> = r.read_normals().map(|x| x.collect());
            let tan: Option<Vec<[f32; 4]>> = r.read_tangents().map(|x| x.collect());
            let mut uvs = Vec::new();
            while let Some(t) = r.read_tex_coords(uvs.len() as u32) {
                uvs.push(t.into_f32().collect::<Vec<_>>());
            }
            let mut cols = Vec::new();
            while cols.len() < 2 {
                match r.read_colors(cols.len() as u32) {
                    Some(c) => cols.push(c.into_rgba_u8().collect::<Vec<_>>()),
                    None => break,
                }
            }
            uvsets = uvsets.max(uvs.len());
            colsets = colsets.max(cols.len());
            let mat = match p.material().index() {
                Some(i) => i,
                None => *default_mat.get_or_init(|| {
                    let mut m = Material::named("default");
                    m.base_color = Some([1.0; 4]);
                    scene.materials.push(m);
                    scene.materials.len() - 1
                }),
            };
            parts.push((pos, nrm, tan, uvs, cols, tris, mat));
        }
        if parts.is_empty() {
            built.insert(gm.index(), None);
            return None;
        }
        let all_tan = parts.iter().all(|p| p.2.is_some());
        let mut any_missing = false;
        let mut normals = Vec::new();
        let mut tangents = Vec::new();
        let mut by_mat: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        mesh.uvs = vec![Vec::new(); uvsets.max(1)];
        mesh.colors = vec![Vec::new(); colsets];
        for (pos, nrm, tan, uvs, cols, tris, mat) in parts {
            let base = mesh.positions.len() as u32;
            let n = pos.len();
            match &nrm {
                Some(ns) => normals.extend(ns.iter().copied()),
                None => {
                    any_missing = true;
                    // per-vertex: average of the corner normals the smoothing pass gives
                    let tri: Vec<[u32; 3]> = tris.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
                    let cn = smooth_normals(&pos, &tri, o.smoothing_angle_deg);
                    let mut acc = vec![glam::Vec3::ZERO; n];
                    for (t, c) in tri.iter().zip(&cn) {
                        for k in 0..3 {
                            acc[t[k] as usize] += c[k];
                        }
                    }
                    normals.extend(acc.iter().map(|v| v.normalize_or(glam::Vec3::Y).to_array()));
                }
            }
            if all_tan {
                tangents.extend(tan.unwrap());
            }
            for (k, set) in mesh.uvs.iter_mut().enumerate() {
                match uvs.get(k).or(uvs.last()) {
                    Some(u) => set.extend(u.iter().copied()),
                    None => set.extend(std::iter::repeat_n([0.0, 0.0], n)),
                }
            }
            for (k, set) in mesh.colors.iter_mut().enumerate() {
                match cols.get(k) {
                    Some(c) => set.extend(c.iter().copied()),
                    None => set.extend(std::iter::repeat_n([255u8; 4], n)),
                }
            }
            mesh.positions.extend(pos);
            by_mat.entry(mat).or_default().extend(tris.iter().map(|&i| i + base));
        }
        if any_missing {
            computed += 1;
        }
        for (m, idx) in by_mat {
            mesh.submeshes.push(SubMesh { material: m, start: mesh.indices.len() as u32, count: idx.len() as u32 });
            mesh.indices.extend(idx);
        }
        mesh.normals = Some(normals);
        mesh.tangents = all_tan.then_some(tangents);
        built.insert(gm.index(), Some(mesh.clone()));
        Some(mesh)
    };

    // node hierarchy of the default scene
    let roots: Vec<gltf::Node> = match doc.default_scene().or_else(|| doc.scenes().next()) {
        Some(s) => s.nodes().collect(),
        None => doc.nodes().collect(),
    };
    if doc.scenes().len() > 1 {
        rep.drop_item("scenes", format!("{}", doc.scenes().len() - 1), "only the default scene is imported");
    }
    let mut stack: Vec<(gltf::Node, Option<usize>, usize)> = roots.into_iter().rev().map(|n| (n, None, 0)).collect();
    let mut seen = std::collections::HashSet::new();
    let mut instanced = 0usize;
    let mut used_meshes = std::collections::HashSet::new();
    while let Some((gn, parent, depth)) = stack.pop() {
        if !seen.insert(gn.index()) || depth > 256 {
            continue;
        }
        let name = gn.name().map(str::to_string).unwrap_or_else(|| format!("node{}", gn.index()));
        let has_kids = gn.children().len() > 0;
        let mesh = gn.mesh().and_then(|m| {
            if !used_meshes.insert(m.index()) {
                instanced += 1;
            }
            build(m, &mut scene, &mut rep)
        });
        let kind = if mesh.is_some() {
            NodeKind::Mesh
        } else if has_kids {
            NodeKind::Group
        } else {
            NodeKind::Dummy
        };
        let mut node = Node::new(name, kind);
        let m = Mat4::from_cols_array_2d(&gn.transform().matrix());
        node.local = if m.is_finite() { m } else { Mat4::IDENTITY };
        if let Some(mut me) = mesh {
            me.name = node.name.clone();
            scene.meshes.push(me);
            node.mesh = Some(scene.meshes.len() - 1);
        }
        if gn.camera().is_some() {
            rep.drop_item("camera", node.name.clone(), "cameras are not imported");
        }
        let me = scene.add_node(node, parent);
        for c in gn.children().collect::<Vec<_>>().into_iter().rev() {
            stack.push((c, Some(me), depth + 1));
        }
    }
    if scene.meshes.is_empty() {
        return Err(mal("no triangle meshes in the default scene".into()));
    }
    let skins = doc.skins().len();
    if skins > 0 {
        rep.drop_item("skins", format!("{skins}"), "skinning is ignored: meshes stay at their node's rest transform, joints are plain nodes");
    }
    let anims = doc.animations().len();
    if anims > 0 {
        rep.drop_item("animations", format!("{anims}"), "animations are not imported");
    }
    if morph > 0 {
        rep.drop_item("morph targets", format!("{morph} primitive(s)"), "morph targets are not imported (base shape kept)");
    }
    if other_modes > 0 {
        rep.drop_item("points / lines", format!("{other_modes} primitive(s)"), "only triangles become geometry");
    }
    if instanced > 0 {
        rep.note(format!("{instanced} mesh instance(s) copied (each node gets its own editable mesh)"));
    }
    if computed > 0 {
        rep.note(format!("{computed} mesh(es) had no normals: computed (smoothing angle {} degrees)", o.smoothing_angle_deg));
    }
    // convert from the file's frame
    let raw = raw_frame(o);
    match reapply_options(&mut scene, &raw, o) {
        Ok(true) => {}
        Ok(false) => unreachable!("raw frame differs only in axes / scale / flips"),
        Err(e) => return Err(ImportError::Other(format!("{}: {e}", path.display()))),
    }
    let (_, reflect) = crate::frame::generic_to_zm(o).map_err(ImportError::Other)?;
    crate::obj::note_frame(&mut rep, o, reflect);
    Ok((scene, rep))
}
