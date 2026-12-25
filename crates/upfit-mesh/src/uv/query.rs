//! Read-only UV queries: island statistics, texel density, winding, overlaps, stretch.

use serde::Serialize;

use super::topology::UvTopology;

/// Statistics of one island.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IslandStats {
    pub island: u32,
    pub faces: usize,
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    /// Unsigned UV area (sum of |triangle areas|).
    pub area_uv: f32,
    /// 3D surface area in mesh units (metres).
    pub area_3d: f32,
    /// Texture pixels per metre along one side (`sqrt(area_uv * w * h / area_3d)`) for the
    /// given texture size; `None` without a size or for a zero-area island.
    pub texel_density: Option<f32>,
    /// Faces whose UV winding is opposite to the island's majority (folded / flipped faces; a
    /// whole mirrored island counts 0 here and shows as `mirrored`).
    pub flipped: usize,
    /// Faces with zero UV area.
    pub degenerate: usize,
    /// Majority winding is clockwise (island is mirrored).
    pub mirrored: bool,
}

/// Statistics of island `island`; `texture` = (width, height) for the texel density.
pub fn island_stats(t: &UvTopology, island: u32, texture: Option<[u32; 2]>) -> Option<IslandStats> {
    let isl = t.islands.get(island as usize)?;
    let (lo, hi) = t.bounds(isl.verts.iter().copied())?;
    let mut area_uv = 0.0f64;
    let mut area_3d = 0.0f64;
    let mut degenerate = 0;
    let mut signed = 0.0f64;
    for &f in &isl.faces {
        let a = t.face_area_uv(f) as f64;
        area_uv += a.abs();
        signed += a;
        area_3d += t.face_area_3d(f) as f64;
        if a.abs() < 1e-12 {
            degenerate += 1;
        }
    }
    let flipped = isl.faces.iter().filter(|&&f| (t.face_area_uv(f) as f64) * signed.signum() < -1e-12).count();
    let texel_density = texture.and_then(|[w, h]| (area_3d > 0.0 && area_uv > 0.0).then(|| (area_uv * w as f64 * h as f64 / area_3d).sqrt() as f32));
    Some(IslandStats { island, faces: isl.faces.len(), uv_min: lo, uv_max: hi, area_uv: area_uv as f32, area_3d: area_3d as f32, texel_density, flipped, degenerate, mirrored: signed < 0.0 })
}

/// Signed UV area sum per island (the island's majority winding).
fn island_winding(t: &UvTopology) -> Vec<f64> {
    let mut w = vec![0.0f64; t.island_count()];
    for f in 0..t.face_count() as u32 {
        w[t.island_of_face[f as usize] as usize] += t.face_area_uv(f) as f64;
    }
    w
}

/// Faces whose UV winding is opposite to their island's majority (Blender's select by
/// winding: folded-over / flipped faces; zero-area faces excluded). A wholly mirrored island
/// (normal for mirrored parts in ZModeler space) has none.
pub fn flipped_faces(t: &UvTopology) -> Vec<u32> {
    let w = island_winding(t);
    (0..t.face_count() as u32).filter(|&f| (t.face_area_uv(f) as f64) * w[t.island_of_face[f as usize] as usize].signum() < -1e-12).collect()
}

/// Faces with clockwise UV winding (absolute, regardless of the island).
pub fn clockwise_faces(t: &UvTopology) -> Vec<u32> {
    (0..t.face_count() as u32).filter(|&f| t.face_area_uv(f) < -1e-12).collect()
}

/// Distortion of one face between 3D and UV.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct FaceStretch {
    /// Angle distortion 0..1: mean |UV corner angle - 3D corner angle| / pi.
    pub angle: f32,
    /// Area distortion: (UV area share / 3D area share) of the face's island; 1 = even, <1 =
    /// texture stretched (less texture per metre), >1 = squashed. 0 for degenerate faces.
    pub area: f32,
    /// Conformal error: ratio of the larger to the smaller singular value of the 3D -> UV map
    /// (1 = no shear / anisotropic stretch). f32::INFINITY for a degenerate UV face.
    pub conformal: f32,
}

/// Summary of stretch over a set of faces (area-weighted).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct StretchSummary {
    pub faces: usize,
    /// Area-weighted mean of [`FaceStretch::angle`].
    pub mean_angle: f32,
    pub max_angle: f32,
    /// Area-weighted mean of |ln(area)| (0 = even texel density).
    pub mean_area_log: f32,
    /// Area-weighted mean conformal error (1 = perfect).
    pub mean_conformal: f32,
    pub flipped: usize,
}

fn corner_angles2(p: [[f64; 2]; 3]) -> [f64; 3] {
    std::array::from_fn(|k| {
        let a = p[k];
        let b = p[(k + 1) % 3];
        let c = p[(k + 2) % 3];
        let u = [b[0] - a[0], b[1] - a[1]];
        let v = [c[0] - a[0], c[1] - a[1]];
        let d = (u[0] * v[0] + u[1] * v[1]) / ((u[0].hypot(u[1]) * v[0].hypot(v[1])).max(1e-30));
        d.clamp(-1.0, 1.0).acos()
    })
}

/// Face triangle flattened into its own plane: `[(0,0), (|ab|,0), (x,y)]`.
pub(crate) fn flat3(t: &UvTopology, f: u32) -> [[f64; 2]; 3] {
    let [a, b, c] = t.topo.faces[f as usize].map(|v| t.topo.positions[v as usize].as_dvec3());
    let e1 = b - a;
    let l = e1.length();
    if l < 1e-30 {
        return [[0.0; 2]; 3];
    }
    let x = e1 / l;
    let n = e1.cross(c - a);
    let y = n.cross(e1).normalize_or_zero();
    let ac = c - a;
    [[0.0, 0.0], [l, 0.0], [ac.dot(x), ac.dot(y)]]
}

/// Angle distortion (0..1) and conformal error of the map from flat 3D triangle `p` to UV `q`.
pub(crate) fn tri_stretch(p: [[f64; 2]; 3], q: [[f64; 2]; 3]) -> (f32, f32) {
    let a3 = corner_angles2(p);
    let a2 = corner_angles2(q);
    let angle = ((0..3).map(|k| (a3[k] - a2[k]).abs()).sum::<f64>() / 3.0 / std::f64::consts::PI) as f32;
    let (p1, p2) = ([p[1][0] - p[0][0], p[1][1] - p[0][1]], [p[2][0] - p[0][0], p[2][1] - p[0][1]]);
    let (q1, q2) = ([q[1][0] - q[0][0], q[1][1] - q[0][1]], [q[2][0] - q[0][0], q[2][1] - q[0][1]]);
    let det = p1[0] * p2[1] - p2[0] * p1[1];
    let conformal = if det.abs() < 1e-30 {
        f32::INFINITY
    } else {
        let inv = [[p2[1] / det, -p2[0] / det], [-p1[1] / det, p1[0] / det]];
        let j = [[q1[0] * inv[0][0] + q2[0] * inv[1][0], q1[0] * inv[0][1] + q2[0] * inv[1][1]], [q1[1] * inv[0][0] + q2[1] * inv[1][0], q1[1] * inv[0][1] + q2[1] * inv[1][1]]];
        let (a, b, c, d) = (j[0][0], j[0][1], j[1][0], j[1][1]);
        let s = a * a + b * b + c * c + d * d;
        let dj = (a * d - b * c).abs();
        let disc = (s * s - 4.0 * dj * dj).max(0.0).sqrt();
        let s1 = ((s + disc) / 2.0).sqrt();
        let s2 = ((s - disc) / 2.0).max(0.0).sqrt();
        if s2 < 1e-30 { f32::INFINITY } else { (s1 / s2) as f32 }
    };
    (angle, conformal)
}

/// Stretch of every face (index = face id).
pub fn face_stretch(t: &UvTopology) -> Vec<FaceStretch> {
    // per island area totals
    let ni = t.island_count();
    let mut tot_uv = vec![0.0f64; ni];
    let mut tot_3d = vec![0.0f64; ni];
    for f in 0..t.face_count() as u32 {
        let i = t.island_of_face[f as usize] as usize;
        tot_uv[i] += (t.face_area_uv(f) as f64).abs();
        tot_3d[i] += t.face_area_3d(f) as f64;
    }
    (0..t.face_count() as u32)
        .map(|f| {
            let i = t.island_of_face[f as usize] as usize;
            let p = flat3(t, f);
            let q: [[f64; 2]; 3] = t.faces[f as usize].map(|u| [t.uv[u as usize][0] as f64, t.uv[u as usize][1] as f64]);
            let (angle, conformal) = tri_stretch(p, q);
            let auv = (t.face_area_uv(f) as f64).abs();
            let a3d = t.face_area_3d(f) as f64;
            let area = if auv > 0.0 && a3d > 0.0 && tot_uv[i] > 0.0 && tot_3d[i] > 0.0 { ((auv / tot_uv[i]) / (a3d / tot_3d[i])) as f32 } else { 0.0 };
            FaceStretch { angle, area, conformal }
        })
        .collect()
}

/// Area-weighted summary of `stretch` over `faces`.
pub fn summarize(t: &UvTopology, stretch: &[FaceStretch], faces: impl IntoIterator<Item = u32>) -> StretchSummary {
    let mut s = StretchSummary::default();
    let mut w = 0.0f64;
    let (mut ang, mut ar, mut co) = (0.0f64, 0.0f64, 0.0f64);
    let wind = island_winding(t);
    for f in faces {
        let x = stretch[f as usize];
        let a = t.face_area_3d(f) as f64;
        s.faces += 1;
        if (t.face_area_uv(f) as f64) * wind[t.island_of_face[f as usize] as usize].signum() < -1e-12 {
            s.flipped += 1;
        }
        s.max_angle = s.max_angle.max(x.angle);
        if a <= 0.0 {
            continue;
        }
        w += a;
        ang += a * x.angle as f64;
        ar += a * if x.area > 0.0 { (x.area as f64).ln().abs() } else { 10.0 };
        co += a * if x.conformal.is_finite() { (x.conformal as f64).min(10.0) } else { 10.0 };
    }
    if w > 0.0 {
        s.mean_angle = (ang / w) as f32;
        s.mean_area_log = (ar / w) as f32;
        s.mean_conformal = (co / w) as f32;
    }
    s
}

/// Two islands (or one island with itself, `a == b`) whose triangles overlap in UV.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Overlap {
    pub a: u32,
    pub b: u32,
    /// Overlapping face pairs found (capped at 10,000 per pair).
    pub face_pairs: u32,
}

fn tri_overlap(a: [[f32; 2]; 3], b: [[f32; 2]; 3]) -> bool {
    // separating axis test on the 6 edge normals, strict (touching = no overlap)
    const EPS: f32 = 1e-7;
    for tri in [&a, &b] {
        for k in 0..3 {
            let p = tri[k];
            let q = tri[(k + 1) % 3];
            let n = [q[1] - p[1], p[0] - q[0]];
            let proj = |t: &[[f32; 2]; 3]| {
                let v: [f32; 3] = std::array::from_fn(|i| t[i][0] * n[0] + t[i][1] * n[1]);
                (v[0].min(v[1]).min(v[2]), v[0].max(v[1]).max(v[2]))
            };
            let (a0, a1) = proj(&a);
            let (b0, b1) = proj(&b);
            let scale = (n[0].abs() + n[1].abs()).max(1e-20);
            if a1 <= b0 + EPS * scale || b1 <= a0 + EPS * scale {
                return false; // separated
            }
        }
    }
    true
}

/// Overlapping islands (and islands overlapping themselves: folded / flipped areas). Faces
/// sharing a UV vertex are not compared; zero-area faces are skipped.
///
/// Method: the faces are rasterised (pixel centres) into a grid over their UV bounds
/// (resolution ~6 x sqrt(faces) per side, 128..2048); where a pixel is already owned by another
/// face, that face pair is confirmed with an exact triangle test. Fast on heavily stacked car
/// layouts (36k-triangle chassis: well under a second); a pair of stacked islands is always
/// found, but with several islands stacked on one spot only neighbours in drawing order are
/// paired (each island that overlaps anything is reported at least once). `face_pairs` is an
/// approximate count.
pub fn overlaps(t: &UvTopology) -> Vec<Overlap> {
    use std::collections::BTreeMap;
    let nf = t.face_count();
    let tri = |f: usize| t.faces[f].map(|u| t.uv[u as usize]);
    let live: Vec<usize> = (0..nf).filter(|&f| t.face_area_uv(f as u32).abs() > 1e-12).collect();
    if live.is_empty() {
        return Vec::new();
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for &f in &live {
        for p in tri(f) {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-9);
    let n = ((live.len() as f32).sqrt() * 6.0).ceil().clamp(128.0, 2048.0);
    let cell = span / n;
    let w = (((hi[0] - lo[0]) / cell).ceil() as usize).max(1);
    let h = (((hi[1] - lo[1]) / cell).ceil() as usize).max(1);
    let mut owner = vec![u32::MAX; w * h];
    let mut last = vec![u32::MAX; nf];
    let mut pairs: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    let mut hit = |f: usize, pix: usize, owner: &mut Vec<u32>, pairs: &mut BTreeMap<(u32, u32), u32>| {
        let g = owner[pix];
        owner[pix] = f as u32;
        if g == u32::MAX || g as usize == f || last[f] == g {
            return;
        }
        last[f] = g;
        let (ia, ib) = (t.island_of_face[f], t.island_of_face[g as usize]);
        let key = (ia.min(ib), ia.max(ib));
        if pairs.get(&key).is_some_and(|&c| c >= 10_000) {
            return;
        }
        let (ca, cb) = (t.faces[f], t.faces[g as usize]);
        if ca.iter().any(|u| cb.contains(u)) {
            return;
        }
        if tri_overlap(tri(f), tri(g as usize)) {
            *pairs.entry(key).or_insert(0) += 1;
        }
    };
    let e = |a: [f32; 2], b: [f32; 2], x: f32, y: f32| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
    for &f in &live {
        let p = tri(f);
        let area = e(p[0], p[1], p[2][0], p[2][1]);
        let s = area.signum();
        let px = |x: f32| ((x - lo[0]) / cell).floor().clamp(0.0, (w - 1) as f32) as usize;
        let py = |y: f32| ((y - lo[1]) / cell).floor().clamp(0.0, (h - 1) as f32) as usize;
        let (x0, x1) = (px(p.iter().map(|q| q[0]).fold(f32::MAX, f32::min)), px(p.iter().map(|q| q[0]).fold(f32::MIN, f32::max)));
        let (y0, y1) = (py(p.iter().map(|q| q[1]).fold(f32::MAX, f32::min)), py(p.iter().map(|q| q[1]).fold(f32::MIN, f32::max)));
        let mut any = false;
        for y in y0..=y1 {
            let cy = lo[1] + (y as f32 + 0.5) * cell;
            for x in x0..=x1 {
                let cx = lo[0] + (x as f32 + 0.5) * cell;
                if e(p[1], p[2], cx, cy) * s > 0.0 && e(p[2], p[0], cx, cy) * s > 0.0 && e(p[0], p[1], cx, cy) * s > 0.0 {
                    any = true;
                    hit(f, y * w + x, &mut owner, &mut pairs);
                }
            }
        }
        if !any {
            // smaller than a pixel: its centroid's pixel
            let c = [(p[0][0] + p[1][0] + p[2][0]) / 3.0, (p[0][1] + p[1][1] + p[2][1]) / 3.0];
            hit(f, py(c[1]) * w + px(c[0]), &mut owner, &mut pairs);
        }
    }
    pairs.into_iter().map(|((a, b), face_pairs)| Overlap { a, b, face_pairs }).collect()
}

/// Distribution of one stretch measure over faces (unweighted, per face;
/// the numbers for a stretch legend).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Percentiles {
    pub min: f32,
    pub p05: f32,
    pub p25: f32,
    pub median: f32,
    pub p75: f32,
    pub p95: f32,
    pub max: f32,
}

impl Percentiles {
    /// Percentiles of `v` (nearest rank; all zero when empty).
    pub fn of(mut v: Vec<f32>) -> Percentiles {
        v.retain(|x| x.is_finite());
        if v.is_empty() {
            return Percentiles::default();
        }
        v.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f32| v[(((v.len() - 1) as f32) * q).round() as usize];
        Percentiles { min: v[0], p05: at(0.05), p25: at(0.25), median: at(0.5), p75: at(0.75), p95: at(0.95), max: v[v.len() - 1] }
    }
}

/// Stretch value ranges of a set of faces, per measure of [`FaceStretch`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct StretchRange {
    /// Faces measured (degenerate faces excluded).
    pub faces: usize,
    /// Faces with zero 3D or UV area (not in the ranges).
    pub degenerate: usize,
    /// [`FaceStretch::angle`] (0 = perfect, 1 = worst).
    pub angle: Percentiles,
    /// [`FaceStretch::area`] (1 = even texel density; < 1 stretched, > 1 squashed).
    pub area: Percentiles,
    /// |ln(area)| (0 = even; the measure behind `StretchSummary::mean_area_log`).
    pub area_log: Percentiles,
    /// [`FaceStretch::conformal`] (1 = no shear), capped at 10 like the summary.
    pub conformal: Percentiles,
}

/// Ranges / percentiles of the stretch of `faces` (ids into `stretch`, the output of
/// [`face_stretch`]) for a legend with real numbers.
pub fn stretch_range(stretch: &[FaceStretch], faces: impl IntoIterator<Item = u32>) -> StretchRange {
    let (mut an, mut ar, mut al, mut co) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut degenerate = 0;
    for f in faces {
        let Some(x) = stretch.get(f as usize) else { continue };
        if x.area <= 0.0 || !x.conformal.is_finite() {
            degenerate += 1;
            continue;
        }
        an.push(x.angle);
        ar.push(x.area);
        al.push(x.area.ln().abs());
        co.push(x.conformal.min(10.0));
    }
    StretchRange { faces: an.len(), degenerate, angle: Percentiles::of(an), area: Percentiles::of(ar), area_log: Percentiles::of(al), conformal: Percentiles::of(co) }
}
