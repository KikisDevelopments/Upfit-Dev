//! AO tracing (texture and vertex bakes) and render-to-texture.
//!
//! Per point: `samples` cosine-weighted hemisphere rays (a Fibonacci spiral turned by a per-point
//! angle from a hash of the seed and the point's key, so neighbouring texels do not band), each
//! counted open when nothing in the occluder BVH is hit within `max_distance`. Visibility =
//! open / samples. Points are traced on worker threads pulling fixed-size chunks; each point's
//! result depends only on its own inputs, so the output is identical for any thread count.

use crate::bvh::{expand_targets, occluder_triangles, Bvh};
use crate::image::RgbaImage;
use crate::raster::{dilate, rasterise};
use crate::vertex::safe_vertex_colour_channel;
use crate::{AoOptions, BakeError, BakeStats, Progress, TextureBake, VertexBake};
use glam::{Mat3, Vec3};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;
use upfit_scene::edit::SceneEdit;
use upfit_scene::vcol::VcolDelta;
use upfit_scene::{Mesh, Scene, TextureSlot};

/// Marker: render-to-texture (diffuse x AO) instead of plain AO.
#[derive(Debug, Clone, Copy)]
pub struct Diffuse;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn check(opts: &AoOptions) -> Result<(), BakeError> {
    let bad = |s: &str| Err(BakeError::Invalid(s.into()));
    if !(16..=8192).contains(&opts.resolution) {
        return bad("resolution must be between 16 and 8192 pixels");
    }
    if !(1..=4096).contains(&opts.samples) {
        return bad("samples must be between 1 and 4096");
    }
    if !(opts.max_distance.is_finite() && opts.max_distance > 0.0) {
        return bad("max distance must be a positive number (metres)");
    }
    if !(opts.bias.is_finite() && opts.bias >= 0.0) {
        return bad("bias must be zero or a positive number (metres)");
    }
    if opts.padding > 256 {
        return bad("padding must be at most 256 pixels");
    }
    Ok(())
}

/// Fibonacci hemisphere, cosine-weighted, around +Z.
fn directions(samples: u32) -> Vec<Vec3> {
    (0..samples)
        .map(|i| {
            let u = (i as f32 + 0.5) / samples as f32;
            let r = u.sqrt();
            let phi = i as f32 * 2.399_963_1;
            Vec3::new(r * phi.cos(), r * phi.sin(), (1.0 - u).max(0.0).sqrt())
        })
        .collect()
}

struct Tracer<'a> {
    bvh: &'a Bvh,
    dirs: Vec<Vec3>,
    opts: &'a AoOptions,
}

impl Tracer<'_> {
    /// Visibility 0..1 of point `p` with unit normal `n`; `key` seeds the pattern rotation.
    fn visibility(&self, p: Vec3, n: Vec3, key: u64) -> f32 {
        let n = n.try_normalize().unwrap_or(Vec3::Y);
        let a = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let t0 = a.cross(n).normalize();
        let b0 = n.cross(t0);
        let ang = (splitmix(self.opts.seed ^ splitmix(key)) >> 40) as f32 / (1u64 << 24) as f32 * std::f32::consts::TAU;
        let (s, c) = ang.sin_cos();
        let t = t0 * c + b0 * s;
        let b = n.cross(t);
        let o = p + n * self.opts.bias;
        let mut open = 0u32;
        for d in &self.dirs {
            let w = t * d.x + b * d.y + n * d.z;
            if !self.bvh.occluded(o.to_array(), w.to_array(), 0.0, self.opts.max_distance) {
                open += 1;
            }
        }
        open as f32 / self.dirs.len() as f32
    }
}

/// Trace `points` (position, normal, key) in parallel; deterministic.
fn trace(tr: &Tracer, points: &[(Vec3, Vec3, u64)], progress: &Progress, threads: usize) -> Result<Vec<f32>, BakeError> {
    const CHUNK: usize = 256;
    let n_chunks = points.len().div_ceil(CHUNK);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let mut out = vec![0f32; points.len()];
    let results: std::sync::Mutex<Vec<(usize, Vec<f32>)>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let c = next.fetch_add(1, Ordering::Relaxed);
                if c >= n_chunks {
                    break;
                }
                let r = &points[c * CHUNK..((c + 1) * CHUNK).min(points.len())];
                let v: Vec<f32> = r.iter().map(|(p, n, k)| tr.visibility(*p, *n, *k)).collect();
                results.lock().unwrap().push((c, v));
                done.fetch_add(1, Ordering::Relaxed);
            });
        }
        loop {
            let d = done.load(Ordering::Relaxed);
            let frac = if n_chunks == 0 { 1.0 } else { d as f32 / n_chunks as f32 };
            if progress.step("tracing", 0.1 + 0.85 * frac).is_err() {
                stop.store(true, Ordering::Relaxed);
                break;
            }
            if d >= n_chunks {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
    if stop.load(Ordering::Relaxed) {
        return Err(BakeError::Cancelled);
    }
    for (c, v) in results.into_inner().unwrap() {
        out[c * CHUNK..c * CHUNK + v.len()].copy_from_slice(&v);
    }
    Ok(out)
}

fn threads(opts: &AoOptions) -> usize {
    if opts.threads > 0 {
        opts.threads
    } else {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
    }
    .clamp(1, 64)
}

/// Per-vertex normals of `m` (stored, else area-weighted face normals).
fn normals_of(m: &Mesh) -> Vec<Vec3> {
    if let Some(ns) = &m.normals {
        if ns.len() == m.positions.len() {
            return ns.iter().map(|n| Vec3::from(*n)).collect();
        }
    }
    let mut acc = vec![Vec3::ZERO; m.positions.len()];
    for t in m.indices.chunks_exact(3) {
        let p = [t[0], t[1], t[2]].map(|i| Vec3::from(m.positions[i as usize]));
        let f = (p[1] - p[0]).cross(p[2] - p[0]);
        for &i in t {
            acc[i as usize] += f;
        }
    }
    acc.into_iter().map(|v| v.normalize_or(Vec3::Y)).collect()
}

fn tri_material(m: &Mesh) -> Vec<usize> {
    let mut v = vec![usize::MAX; m.indices.len() / 3];
    for sm in &m.submeshes {
        for t in (sm.start / 3)..((sm.start + sm.count) / 3) {
            if let Some(x) = v.get_mut(t as usize) {
                *x = sm.material;
            }
        }
    }
    v
}

fn quant_key(p: Vec3) -> u64 {
    let q = |v: f32| ((v * 1e4).round() as i64) as u64;
    splitmix(q(p.x) ^ splitmix(q(p.y) ^ splitmix(q(p.z))))
}

fn value(v: f32, darkest: u8) -> f32 {
    (darkest as f32 + (255.0 - darkest as f32) * v.clamp(0.0, 1.0)) / 255.0
}

pub(crate) fn bake_texture(scene: &Scene, nodes: &[usize], opts: &AoOptions, progress: &Progress, diffuse: Option<Diffuse>) -> Result<TextureBake, BakeError> {
    let t_all = Instant::now();
    check(opts)?;
    progress.step("preparing", 0.0)?;
    let targets = expand_targets(scene, nodes);
    if targets.is_empty() {
        return Err(BakeError::NoTargets);
    }
    let mut tri_uvs = Vec::new();
    for &n in &targets {
        let m = &scene.meshes[scene.nodes[n].mesh.unwrap()];
        let Some(uv) = m.uvs.get(opts.uv_channel).filter(|u| u.len() == m.positions.len()) else {
            return Err(BakeError::NoUv { node: n, name: scene.nodes[n].name.clone(), channel: opts.uv_channel });
        };
        let tris: Vec<[[f32; 2]; 3]> = m.indices.chunks_exact(3).map(|t| [uv[t[0] as usize], uv[t[1] as usize], uv[t[2] as usize]]).collect();
        tri_uvs.push((n, scene.nodes[n].name.clone(), tris));
    }
    let res = opts.resolution;
    let cov = rasterise(res, res, &tri_uvs, opts.allow_overlap)?;
    if !cov.overlaps.is_empty() && !opts.allow_overlap {
        return Err(BakeError::OverlappingUvs(cov.overlaps));
    }
    progress.step("building BVH", 0.05)?;
    let t_bvh = Instant::now();
    let occ = occluder_triangles(scene, &targets, opts.occluders);
    let n_occ = occ.len();
    let bvh = Bvh::new(occ);
    let ms_bvh = ms(t_bvh);
    // world data per target
    struct Tw {
        pos: Vec<Vec3>,
        nrm: Vec<Vec3>,
        idx: Vec<u32>,
        mat: Vec<usize>,
        uv0: Vec<[f32; 2]>,
    }
    let tw: Vec<Tw> = targets
        .iter()
        .map(|&n| {
            let m = &scene.meshes[scene.nodes[n].mesh.unwrap()];
            let w = scene.world_transform(n);
            let nm = Mat3::from_mat4(w).inverse().transpose();
            Tw {
                pos: m.positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect(),
                nrm: normals_of(m).into_iter().map(|v| (nm * v).normalize_or(Vec3::Y)).collect(),
                idx: m.indices.clone(),
                mat: tri_material(m),
                uv0: m.uvs.first().cloned().unwrap_or_default(),
            }
        })
        .collect();
    let all_hits: Vec<(u32, crate::raster::Hit)> = cov.first.iter().enumerate().filter_map(|(i, h)| h.map(|h| (i as u32, h))).chain(cov.extra.iter().copied()).collect();
    let point = |texel: u32, h: &crate::raster::Hit| {
        let t = &tw[h.target as usize];
        let i = &t.idx[h.tri as usize * 3..h.tri as usize * 3 + 3];
        let p = t.pos[i[0] as usize] * h.bary[0] + t.pos[i[1] as usize] * h.bary[1] + t.pos[i[2] as usize] * h.bary[2];
        let n = t.nrm[i[0] as usize] * h.bary[0] + t.nrm[i[1] as usize] * h.bary[1] + t.nrm[i[2] as usize] * h.bary[2];
        (p, n, texel as u64 ^ ((h.target as u64) << 40))
    };
    let pts: Vec<(Vec3, Vec3, u64)> = all_hits.iter().map(|(t, h)| point(*t, h)).collect();
    let th = threads(opts);
    let t_trace = Instant::now();
    let vis = trace(&Tracer { bvh: &bvh, dirs: directions(opts.samples), opts }, &pts, progress, th)?;
    let ms_trace = ms(t_trace);
    progress.step("writing", 0.96)?;
    // diffuse sources (decoded once per texture, only for render-to-texture)
    let mut decoded: std::collections::BTreeMap<usize, Option<RgbaImage>> = Default::default();
    let mut mat_tex: std::collections::BTreeMap<usize, usize> = Default::default();
    if diffuse.is_some() {
        for t in &tw {
            for &mat in &t.mat {
                if mat_tex.contains_key(&mat) {
                    continue;
                }
                let Some(ti) = scene.materials.get(mat).and_then(|m| m.textures.iter().find(|t| t.slot == TextureSlot::Diffuse)).and_then(|t| t.texture) else { continue };
                mat_tex.insert(mat, ti);
                decoded.entry(ti).or_insert_with(|| scene.textures.get(ti).and_then(|t| t.dds.as_ref()).and_then(|d| crate::image::decode(d).ok()));
            }
        }
    }
    let n = (res * res) as usize;
    let mut acc = vec![[0f32; 4]; n];
    let mut cnt = vec![0u32; n];
    let mut notes = Vec::new();
    let mut missing_diffuse = 0usize;
    for ((texel, h), v) in all_hits.iter().zip(&vis) {
        let g = value(*v, opts.darkest);
        let c = if diffuse.is_some() {
            let t = &tw[h.target as usize];
            let mat = t.mat.get(h.tri as usize).copied().unwrap_or(usize::MAX);
            let i = &t.idx[h.tri as usize * 3..h.tri as usize * 3 + 3];
            let base = match (mat_tex.get(&mat), t.uv0.len() == t.pos.len()) {
                (Some(ti), true) => match decoded.get(ti).and_then(|x| x.as_ref()) {
                    Some(img) => {
                        let uv = [0, 1].map(|k| t.uv0[i[0] as usize][k] * h.bary[0] + t.uv0[i[1] as usize][k] * h.bary[1] + t.uv0[i[2] as usize][k] * h.bary[2]);
                        img.sample(uv[0], uv[1])
                    }
                    None => {
                        missing_diffuse += 1;
                        [0.5, 0.5, 0.5, 1.0]
                    }
                },
                _ => {
                    missing_diffuse += 1;
                    [0.5, 0.5, 0.5, 1.0]
                }
            };
            [base[0] * g, base[1] * g, base[2] * g, base[3]]
        } else {
            [g, g, g, 1.0]
        };
        let k = *texel as usize;
        for j in 0..4 {
            acc[k][j] += c[j];
        }
        cnt[k] += 1;
    }
    if missing_diffuse > 0 {
        notes.push(format!("{missing_diffuse} texel(s) had no readable diffuse texture: mid grey x AO used"));
    }
    let mut covered: Vec<bool> = cnt.iter().map(|&c| c > 0).collect();
    let mut px: Vec<[f32; 4]> = acc.iter().zip(&cnt).map(|(a, &c)| if c > 0 { a.map(|v| v / c as f32) } else { [0.0; 4] }).collect();
    let covered_before = covered.clone();
    dilate(&mut px, &mut covered, res, res, opts.padding);
    let mut image = RgbaImage::new(res, res, if diffuse.is_some() { [0, 0, 0, 0] } else { [255, 255, 255, 255] });
    for (i, p) in px.iter().enumerate() {
        if covered[i] {
            let c = p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            image.pixels[i * 4..i * 4 + 4].copy_from_slice(&c);
        }
    }
    for (name, n) in &cov.tiled {
        notes.push(format!("{name}: {n} face(s) skipped: their UVs repeat the texture (span more than one tile)"));
    }
    if !cov.overlaps.is_empty() {
        notes.push(format!("UVs overlap on {} part(s): shared texels hold the average", cov.overlaps.len()));
    }
    let stats = BakeStats { targets: targets.len(), occluder_triangles: n_occ, points: pts.len(), rays: pts.len() as u64 * opts.samples as u64, threads: th, ms_bvh, ms_trace, ms_total: ms(t_all) };
    progress.step("done", 1.0)?;
    Ok(TextureBake { image, covered: covered_before, overlaps: cov.overlaps, stats, notes })
}

pub(crate) fn bake_vertex(scene: &Scene, nodes: &[usize], opts: &AoOptions, progress: &Progress) -> Result<VertexBake, BakeError> {
    let t_all = Instant::now();
    check(opts)?;
    progress.step("preparing", 0.0)?;
    let targets = expand_targets(scene, nodes);
    if targets.is_empty() {
        return Err(BakeError::NoTargets);
    }
    let mut chans = Vec::new();
    for &n in &targets {
        let name = scene.nodes[n].name.clone();
        let users = upfit_mesh::instance::instance_count(scene, n);
        if users > 1 {
            return Err(BakeError::SharedMesh { node: n, name, users });
        }
        let ch = safe_vertex_colour_channel(scene, n).map_err(|reason| BakeError::UnsafeChannel { node: n, name, reason })?;
        chans.push(ch);
    }
    let t_bvh = Instant::now();
    let occ = occluder_triangles(scene, &targets, opts.occluders);
    let n_occ = occ.len();
    let bvh = Bvh::new(occ);
    let ms_bvh = ms(t_bvh);
    let mut pts = Vec::new();
    let mut ranges = Vec::new();
    for &n in &targets {
        let m = &scene.meshes[scene.nodes[n].mesh.unwrap()];
        let w = scene.world_transform(n);
        let nm = Mat3::from_mat4(w).inverse().transpose();
        let start = pts.len();
        for (p, nr) in m.positions.iter().zip(normals_of(m)) {
            let wp = w.transform_point3(Vec3::from(*p));
            pts.push((wp, (nm * nr).normalize_or(Vec3::Y), quant_key(wp)));
        }
        ranges.push(start..pts.len());
    }
    let th = threads(opts);
    let t_trace = Instant::now();
    let vis = trace(&Tracer { bvh: &bvh, dirs: directions(opts.samples), opts }, &pts, progress, th)?;
    let ms_trace = ms(t_trace);
    let mut edits = Vec::new();
    let mut per_node = Vec::new();
    let mut notes = Vec::new();
    for ((&n, ch), r) in targets.iter().zip(&chans).zip(ranges) {
        let mi = scene.nodes[n].mesh.unwrap();
        let m = &scene.meshes[mi];
        let vals: Vec<u8> = vis[r].iter().map(|&v| (value(v, opts.darkest) * 255.0).round() as u8).collect();
        let mut colors = if ch.add_set {
            edits.push(SceneEdit::AddColorSet { mesh: mi, set: 0, fill: [255; 4] });
            vec![[255u8; 4]; m.positions.len()]
        } else {
            m.colors[ch.set].clone()
        };
        let before_painted = colors.iter().filter(|c| c[ch.component] != 255).count();
        if before_painted > 0 {
            notes.push(format!("{}: {before_painted} vertices already had AO in {}; replaced", scene.nodes[n].name, ch.label()));
        }
        let (safe, skipped) = crate::vertex::safe_vertices(scene, n);
        if !skipped.is_empty() {
            let kept = safe.iter().filter(|&&x| !x).count();
            notes.push(format!("{}: {kept} vertices left untouched ({})", scene.nodes[n].name, skipped.join("; ")));
        }
        let changes: Vec<(u32, [u8; 4])> = vals
            .iter()
            .enumerate()
            .filter(|(v, _)| safe.get(*v).copied().unwrap_or(false))
            .filter_map(|(v, &x)| {
                let mut c = colors[v];
                c[ch.component] = x;
                (c != colors[v]).then_some((v as u32, c))
            })
            .collect();
        let delta = VcolDelta::between(&colors, changes.iter().copied());
        for (v, c) in &changes {
            colors[*v as usize] = *c;
        }
        if !delta.is_empty() {
            edits.push(SceneEdit::SetVertexColors { mesh: mi, set: ch.set, delta });
        }
        per_node.push((n, *ch, vals));
    }
    let label = format!("Bake AO into Colour0 R ({} part(s), {} rays)", targets.len(), opts.samples);
    let stats = BakeStats { targets: targets.len(), occluder_triangles: n_occ, points: pts.len(), rays: pts.len() as u64 * opts.samples as u64, threads: th, ms_bvh, ms_trace, ms_total: ms(t_all) };
    progress.step("done", 1.0)?;
    Ok(VertexBake { per_node, edit: SceneEdit::Batch { label, edits }, stats, notes })
}
