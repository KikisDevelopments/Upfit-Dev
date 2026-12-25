//! Wavefront OBJ + MTL -> Scene.
//!
//! Read: `v` (with optional `r g b` vertex colours), `vt`, `vn`, `f` (any polygon size, `v`,
//! `v/vt`, `v//vn`, `v/vt/vn`, negative indices), `o` / `g` (nodes), `usemtl`, `mtllib`.
//! MTL: `newmtl`, `Kd`, `d` / `Tr`, `map_Kd`, `map_Bump` / `bump` / `norm`, `map_Ks`.
//! N-gons are triangulated by ear clipping (`upfit_mesh::create::triangulate_polygon`);
//! missing normals are computed with the smoothing angle. Dropped (reported): `l`, `p`, free-form
//! curves / surfaces, smoothing groups (`s`), MTL parameters other than the above.
//!
//! Coordinates: the file's frame is given by [`ImportOptions`] (default +Y up, -Z front,
//! right-handed, as Blender writes OBJ) and converted to ZModeler space; V is flipped to the
//! DirectX convention (OBJ's V origin is bottom-left).

use crate::frame::{generic_to_zm, smooth_normals};
use crate::{ImportError, ImportOptions, ImportReport, Result};
use glam::Vec3;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use upfit_scene::{Material, Mesh, Node, NodeKind, Scene, Space, SubMesh, TextureRef, TextureSlot};

#[derive(Default)]
struct Piece {
    /// face corners: (v, vt, vn) zero-based, per polygon, with its material
    polys: Vec<(Vec<(usize, Option<usize>, Option<usize>)>, usize)>,
}

fn bad(path: &Path, line: usize, why: impl Into<String>) -> ImportError {
    ImportError::Malformed { path: path.to_path_buf(), format: "obj", reason: format!("line {line}: {}", why.into()) }
}

/// Material library entry (before texture loading).
#[derive(Default, Clone)]
struct MtlDef {
    kd: Option<[f32; 3]>,
    alpha: Option<f32>,
    maps: Vec<(TextureSlot, String)>,
}

fn parse_mtl(path: &Path, rep: &mut ImportReport) -> BTreeMap<String, MtlDef> {
    let mut out: BTreeMap<String, MtlDef> = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        rep.warn(format!("material library {} not found: materials get a default grey", path.display()));
        return out;
    };
    rep.files.push(path.to_path_buf());
    let mut cur: Option<String> = None;
    let mut ignored: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (k, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let rest = rest.trim();
        let nums = || -> Vec<f32> { rest.split_whitespace().filter_map(|x| x.parse().ok()).collect() };
        let map_path = || -> String {
            // options (-bm 1.0, -s 1 1 1 ...) precede the file name: keep the last token(s) that
            // are not option values; file names with spaces survive when no options are used
            let toks: Vec<&str> = rest.split_whitespace().collect();
            let mut i = 0;
            let mut last = 0;
            while i < toks.len() {
                if toks[i].starts_with('-') {
                    let n = match toks[i] {
                        "-o" | "-s" | "-t" => 3,
                        "-mm" => 2,
                        _ => 1,
                    };
                    i += 1 + n;
                    last = i;
                } else {
                    break;
                }
            }
            toks[last.min(toks.len())..].join(" ")
        };
        match k {
            "newmtl" => {
                cur = Some(rest.to_string());
                out.entry(rest.to_string()).or_default();
            }
            _ if cur.is_none() => {}
            "Kd" => {
                let n = nums();
                if n.len() >= 3 {
                    out.get_mut(cur.as_ref().unwrap()).unwrap().kd = Some([n[0], n[1], n[2]]);
                }
            }
            "d" => {
                if let Some(&a) = nums().first() {
                    out.get_mut(cur.as_ref().unwrap()).unwrap().alpha = Some(a);
                }
            }
            "Tr" => {
                if let Some(&a) = nums().first() {
                    out.get_mut(cur.as_ref().unwrap()).unwrap().alpha = Some(1.0 - a);
                }
            }
            "map_Kd" => out.get_mut(cur.as_ref().unwrap()).unwrap().maps.push((TextureSlot::Diffuse, map_path())),
            "map_Bump" | "map_bump" | "bump" | "norm" | "map_Kn" => out.get_mut(cur.as_ref().unwrap()).unwrap().maps.push((TextureSlot::Normal, map_path())),
            "map_Ks" => out.get_mut(cur.as_ref().unwrap()).unwrap().maps.push((TextureSlot::Specular, map_path())),
            other => *ignored.entry(other.to_string()).or_insert(0) += 1,
        }
    }
    for (k, n) in ignored {
        rep.drop_item("MTL statement", k, format!("{n} line(s): not used by GTA vehicle shaders"));
    }
    out
}

pub fn import(path: &Path, o: &ImportOptions) -> Result<(Scene, ImportReport)> {
    let text = std::fs::read(path).map_err(|e| ImportError::Io { path: path.to_path_buf(), msg: e.to_string() })?;
    let text = String::from_utf8_lossy(&text);
    let (frame, reflect) = generic_to_zm(o).map_err(|e| ImportError::Other(format!("{}: {e}", path.display())))?;
    if !(o.scale.is_finite() && o.scale > 0.0) {
        return Err(ImportError::Other(format!("scale must be a positive number (got {})", o.scale)));
    }
    let mut rep = ImportReport::default();
    rep.files.push(path.to_path_buf());
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "model".into());

    let mut v: Vec<[f32; 3]> = Vec::new();
    let mut vc: Vec<Option<[f32; 3]>> = Vec::new();
    let mut vt: Vec<[f32; 2]> = Vec::new();
    let mut vn: Vec<[f32; 3]> = Vec::new();
    let mut mtl: BTreeMap<String, MtlDef> = BTreeMap::new();
    let mut mat_names: Vec<String> = Vec::new();
    // pieces keyed by (object, group), in file order
    let mut order: Vec<(String, String)> = Vec::new();
    let mut pieces: HashMap<(String, String), Piece> = HashMap::new();
    let (mut object, mut group) = (String::new(), String::new());
    let mut cur_mat: Option<usize> = None;
    let mut dropped: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut smoothing = 0usize;
    for (ln, line) in text.lines().enumerate() {
        let ln = ln + 1;
        let mut l = line.trim();
        if let Some(i) = l.find('#') {
            l = l[..i].trim();
        }
        if l.is_empty() {
            continue;
        }
        let (k, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let rest = rest.trim();
        let floats = |n_min: usize| -> Result<Vec<f32>> {
            let f: std::result::Result<Vec<f32>, _> = rest.split_whitespace().map(|x| x.parse::<f32>()).collect();
            let f = f.map_err(|_| bad(path, ln, format!("bad number in '{l}'")))?;
            if f.len() < n_min || f.iter().any(|x| !x.is_finite()) {
                return Err(bad(path, ln, format!("expected {n_min} numbers in '{l}'")));
            }
            Ok(f)
        };
        match k {
            "v" => {
                let f = floats(3)?;
                v.push([f[0], f[1], f[2]]);
                vc.push((f.len() >= 6).then(|| [f[3], f[4], f[5]]));
            }
            "vt" => {
                let f = floats(1)?;
                vt.push([f[0], f.get(1).copied().unwrap_or(0.0)]);
            }
            "vn" => {
                let f = floats(3)?;
                vn.push([f[0], f[1], f[2]]);
            }
            "f" => {
                let mut poly = Vec::new();
                for tok in rest.split_whitespace() {
                    let mut it = tok.split('/');
                    let idx = |s: Option<&str>, n: usize| -> Result<Option<usize>> {
                        match s {
                            None | Some("") => Ok(None),
                            Some(s) => {
                                let i: i64 = s.parse().map_err(|_| bad(path, ln, format!("bad index '{tok}'")))?;
                                let r = if i > 0 { i - 1 } else { n as i64 + i };
                                if i == 0 || r < 0 || r as usize >= n {
                                    return Err(bad(path, ln, format!("index '{tok}' out of range")));
                                }
                                Ok(Some(r as usize))
                            }
                        }
                    };
                    let a = idx(it.next(), v.len())?.ok_or_else(|| bad(path, ln, "face corner without a position"))?;
                    let b = idx(it.next(), vt.len())?;
                    let c = idx(it.next(), vn.len())?;
                    poly.push((a, b, c));
                }
                if poly.len() < 3 {
                    *dropped.entry("degenerate faces (< 3 corners)").or_insert(0) += 1;
                    continue;
                }
                let m = match cur_mat {
                    Some(m) => m,
                    None => {
                        mat_names.push("default".into());
                        cur_mat = Some(mat_names.len() - 1);
                        mat_names.len() - 1
                    }
                };
                let key = (object.clone(), group.clone());
                if !pieces.contains_key(&key) {
                    order.push(key.clone());
                }
                pieces.entry(key).or_default().polys.push((poly, m));
            }
            "o" => {
                object = rest.to_string();
                group.clear();
            }
            "g" => group = rest.split_whitespace().collect::<Vec<_>>().join("_"),
            "usemtl" => {
                cur_mat = Some(match mat_names.iter().position(|n| n == rest) {
                    Some(i) => i,
                    None => {
                        mat_names.push(rest.to_string());
                        mat_names.len() - 1
                    }
                });
            }
            "mtllib" => {
                for f in rest.split_whitespace() {
                    let p = crate::tex::resolve(f, &base, &[]).unwrap_or_else(|| crate::tex::beside(f, &base));
                    mtl.extend(parse_mtl(&p, &mut rep));
                }
            }
            "s" => smoothing += 1,
            "l" => *dropped.entry("lines (l)").or_insert(0) += 1,
            "p" => *dropped.entry("points (p)").or_insert(0) += 1,
            "vp" | "cstype" | "deg" | "bmat" | "step" | "curv" | "curv2" | "surf" | "parm" | "trim" | "hole" | "scrv" | "sp" | "end" => *dropped.entry("free-form curves / surfaces").or_insert(0) += 1,
            _ => *dropped.entry("unknown statements").or_insert(0) += 1,
        }
    }
    for (k, n) in dropped {
        rep.drop_item(k, format!("{n}"), "not imported (only polygon faces become geometry)");
    }
    if smoothing > 0 {
        rep.approx("smoothing groups", format!("{smoothing} 's' lines"), format!("ignored: file normals are used, missing ones are computed with the {} degree smoothing angle", o.smoothing_angle_deg));
    }
    if pieces.is_empty() {
        return Err(ImportError::Malformed { path: path.to_path_buf(), format: "obj", reason: "no faces".into() });
    }

    // ---- materials + textures
    let mut scene = Scene { name: stem.clone(), space: Space::ZModeler, ..Default::default() };
    let dict = format!("{stem}.ytd");
    let mut tex_by_path: HashMap<PathBuf, usize> = HashMap::new();
    for name in &mat_names {
        let mut m = Material::named(name.clone());
        match mtl.get(name) {
            Some(d) => {
                if let Some(kd) = d.kd {
                    m.base_color = Some([kd[0], kd[1], kd[2], d.alpha.unwrap_or(1.0)]);
                }
                for (slot, raw) in &d.maps {
                    match crate::tex::resolve(raw, &base, &o.texture_dirs) {
                        Some(p) => {
                            let idx = match tex_by_path.get(&p) {
                                Some(&i) => Some(i),
                                None => match crate::tex::room(&scene.textures).and_then(|_| crate::tex::load(&p, &dict)) {
                                    Ok(t) => {
                                        rep.files.push(p.clone());
                                        scene.textures.push(t);
                                        tex_by_path.insert(p.clone(), scene.textures.len() - 1);
                                        Some(scene.textures.len() - 1)
                                    }
                                    Err(e) => {
                                        rep.warn(format!("texture {e}: kept as a name only"));
                                        None
                                    }
                                },
                            };
                            let tname = idx.map(|i| scene.textures[i].name.clone()).unwrap_or_else(|| Path::new(raw).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                            m.textures.push(TextureRef { slot: *slot, texture: idx, name: tname });
                        }
                        None => {
                            rep.warn(format!("material '{name}': texture '{raw}' not found next to the file or in the search folders: kept as a name only"));
                            let tname = Path::new(&raw.replace('\\', "/")).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                            m.textures.push(TextureRef { slot: *slot, texture: None, name: tname });
                        }
                    }
                }
            }
            None => {
                if name != "default" || !mtl.is_empty() {
                    rep.warn(format!("material '{name}' is not in the material library: plain grey"));
                }
                m.base_color = Some([0.6, 0.6, 0.6, 1.0]);
            }
        }
        scene.materials.push(m);
    }

    // ---- meshes, one node per (object, group)
    let flip = reflect != o.flip_winding;
    let mut obj_nodes: HashMap<String, usize> = HashMap::new();
    let mut computed = 0usize;
    let mut ngons = 0usize;
    for key in &order {
        let piece = &pieces[key];
        let (mesh, had_missing, ng) = build_mesh(piece, &v, &vc, &vt, &vn, frame, flip, o, &format!("{}", if key.1.is_empty() { &key.0 } else { &key.1 }));
        if had_missing {
            computed += 1;
        }
        ngons += ng;
        let mesh_name = if !key.1.is_empty() {
            key.1.clone()
        } else if !key.0.is_empty() {
            key.0.clone()
        } else {
            stem.clone()
        };
        let parent = if !key.0.is_empty() && !key.1.is_empty() {
            Some(*obj_nodes.entry(key.0.clone()).or_insert_with(|| scene.add_node(Node::new(key.0.clone(), NodeKind::Group), None)))
        } else {
            None
        };
        let mut mesh = mesh;
        mesh.name = mesh_name.clone();
        scene.meshes.push(mesh);
        let mut n = Node::new(mesh_name, NodeKind::Mesh);
        n.mesh = Some(scene.meshes.len() - 1);
        scene.add_node(n, parent);
    }
    if computed > 0 {
        rep.note(format!("{computed} mesh(es) had faces without normals: normals computed (smoothing angle {} degrees)", o.smoothing_angle_deg));
    }
    if ngons > 0 {
        rep.note(format!("{ngons} polygon(s) with more than 3 corners triangulated"));
    }
    if vc.iter().any(|c| c.is_some()) {
        rep.note("vertex colours (v x y z r g b) imported as colour set 0");
    }
    note_frame(&mut rep, o, reflect);
    Ok((scene, rep))
}

pub(crate) fn note_frame(rep: &mut ImportReport, o: &ImportOptions, reflect: bool) {
    rep.note(format!(
        "file axes: up {}, front {}, {}; scale {}{}{}",
        crate::frame::axis_label(o.up),
        crate::frame::axis_label(o.forward),
        if o.source_left_handed { "left-handed" } else { "right-handed (mirrored into ZModeler space)" },
        o.scale,
        if o.flip_winding { "; winding flipped" } else { "" },
        if o.flip_v { "; V flipped" } else { "" }
    ));
    let _ = reflect;
}

#[allow(clippy::too_many_arguments)]
fn build_mesh(
    piece: &Piece,
    v: &[[f32; 3]],
    vc: &[Option<[f32; 3]>],
    vt: &[[f32; 2]],
    vn: &[[f32; 3]],
    frame: glam::Mat3,
    flip: bool,
    o: &ImportOptions,
    _name: &str,
) -> (Mesh, bool, usize) {
    let xf = |p: [f32; 3]| (frame * Vec3::from(p) * o.scale).to_array();
    // triangles of corners
    let mut tris: Vec<([(usize, Option<usize>, Option<usize>); 3], usize)> = Vec::new();
    let mut ngons = 0;
    for (poly, m) in &piece.polys {
        if poly.len() == 3 {
            tris.push(([poly[0], poly[1], poly[2]], *m));
            continue;
        }
        ngons += 1;
        let pts: Vec<Vec3> = poly.iter().map(|c| Vec3::from(v[c.0])).collect();
        let (t, _) = upfit_mesh::create::triangulate_polygon(&pts);
        for t in t {
            tris.push(([poly[t[0] as usize], poly[t[1] as usize], poly[t[2] as usize]], *m));
        }
    }
    let missing = tris.iter().any(|(t, _)| t.iter().any(|c| c.2.is_none()));
    // converted triangle positions (for computed normals)
    let tpos: Vec<[f32; 3]> = tris.iter().flat_map(|(t, _)| t.iter().map(|c| xf(v[c.0]))).collect();
    let tidx: Vec<[u32; 3]> = (0..tris.len() as u32).map(|i| if flip { [3 * i, 3 * i + 2, 3 * i + 1] } else { [3 * i, 3 * i + 1, 3 * i + 2] }).collect();
    let computed = if missing { Some(smooth_normals(&tpos, &tidx, o.smoothing_angle_deg)) } else { None };
    let mut mesh = Mesh::default();
    let mut uv = Vec::new();
    let mut col = Vec::new();
    let mut nrm = Vec::new();
    let mut weld: HashMap<[u32; 8], u32> = HashMap::new();
    let mut by_mat: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for (ti, (t, m)) in tris.iter().enumerate() {
        let order = if flip { [0, 2, 1] } else { [0, 1, 2] };
        let mut out = [0u32; 3];
        for (k, &ci) in order.iter().enumerate() {
            let c = t[ci];
            let p = xf(v[c.0]);
            let n = match (&computed, c.2) {
                (Some(cn), _) if missing => {
                    // computed per triangle corner in the (possibly flipped) order
                    let slot = tidx[ti].iter().position(|&x| x == 3 * ti as u32 + ci as u32).unwrap_or(k);
                    cn[ti][slot]
                }
                (_, Some(ni)) => (frame * Vec3::from(vn[ni])).normalize_or_zero(),
                _ => Vec3::Y,
            };
            let mut tc = c.1.map(|i| vt[i]).unwrap_or([0.0, 0.0]);
            tc[1] = 1.0 - tc[1];
            if o.flip_v {
                tc[1] = 1.0 - tc[1];
            }
            let cl = vc.get(c.0).copied().flatten().map(|c| [(c[0].clamp(0.0, 1.0) * 255.0).round() as u8, (c[1].clamp(0.0, 1.0) * 255.0).round() as u8, (c[2].clamp(0.0, 1.0) * 255.0).round() as u8, 255]).unwrap_or([255; 4]);
            let key = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), n.x.to_bits(), n.y.to_bits(), n.z.to_bits(), tc[0].to_bits(), tc[1].to_bits() ^ u32::from_le_bytes(cl).rotate_left(7)];
            let idx = *weld.entry(key).or_insert_with(|| {
                mesh.positions.push(p);
                nrm.push(n.to_array());
                uv.push(tc);
                col.push(cl);
                mesh.positions.len() as u32 - 1
            });
            out[k] = idx;
        }
        by_mat.entry(*m).or_default().extend_from_slice(&out);
    }
    for (m, idx) in by_mat {
        mesh.submeshes.push(SubMesh { material: m, start: mesh.indices.len() as u32, count: idx.len() as u32 });
        mesh.indices.extend(idx);
    }
    mesh.normals = Some(nrm);
    mesh.uvs = vec![uv];
    if vc.iter().any(|c| c.is_some()) {
        mesh.colors = vec![col];
    }
    (mesh, missing, ngons)
}
