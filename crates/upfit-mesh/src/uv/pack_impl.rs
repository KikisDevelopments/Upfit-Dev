//! Packing: a pure chart packer (used by pack, unwrap, smart project, projections) and the
//! island-level operations built on it.
//!
//! Method: optional per-chart scale to equal texel density, optional rotation of each chart to
//! its minimum-area bounding rectangle (convex hull + rotating calipers) laid landscape, then
//! bounding-box shelf packing (tallest first) into the 0..1 square with a pixel margin around
//! every chart and the border; the global scale is the largest that fits (binary search).
//! Bounding-box packing wastes the space inside L-shaped charts; it never overlaps.

use std::collections::{BTreeMap, BTreeSet};

use upfit_scene::Scene;

use super::apply::{apply_corners, Corners};
use super::pack::PackOptions;
use super::topology::UvTopology;
use super::UvEdit;
use crate::MeshError;

/// 2D similarity + rotation applied to a chart: `p' = rot(p) * scale + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Place {
    pub cos: f64,
    pub sin: f64,
    pub scale: f64,
    pub offset: [f64; 2],
}

impl Place {
    pub fn apply(&self, p: [f32; 2]) -> [f32; 2] {
        let (x, y) = (p[0] as f64, p[1] as f64);
        [((x * self.cos - y * self.sin) * self.scale + self.offset[0]) as f32, ((x * self.sin + y * self.cos) * self.scale + self.offset[1]) as f32]
    }
}

fn hull(pts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut p: Vec<[f64; 2]> = pts.to_vec();
    p.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut lower: Vec<[f64; 2]> = Vec::new();
    for &q in &p {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], q) <= 0.0 {
            lower.pop();
        }
        lower.push(q);
    }
    let mut upper: Vec<[f64; 2]> = Vec::new();
    for &q in p.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], q) <= 0.0 {
            upper.pop();
        }
        upper.push(q);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Angle that turns `pts` so their bounding rectangle is smallest and wider than tall.
pub(super) fn best_angle(pts: &[[f64; 2]]) -> f64 {
    let h = hull(pts);
    if h.len() < 3 {
        return 0.0;
    }
    let mut best = (f64::MAX, 0.0f64, 0.0f64, 0.0f64);
    for i in 0..h.len() {
        let (a, b) = (h[i], h[(i + 1) % h.len()]);
        let ang = -(b[1] - a[1]).atan2(b[0] - a[0]);
        let (c, s) = (ang.cos(), ang.sin());
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in &h {
            let r = [q[0] * c - q[1] * s, q[0] * s + q[1] * c];
            for k in 0..2 {
                lo[k] = lo[k].min(r[k]);
                hi[k] = hi[k].max(r[k]);
            }
        }
        let (w, hh) = (hi[0] - lo[0], hi[1] - lo[1]);
        let area = w * hh;
        if area < best.0 - 1e-12 {
            best = (area, ang, w, hh);
        }
    }
    let mut ang = best.1;
    if best.3 > best.2 {
        ang += std::f64::consts::FRAC_PI_2;
    }
    // prefer the smallest turn among equivalent ones (keeps axis-aligned charts unturned)
    let q = std::f64::consts::FRAC_PI_2;
    let mut k = (ang / q).round();
    if (ang - k * q).abs() < 1e-9 {
        // a multiple of 90: choose 0 or 90 depending on landscape need
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &h {
            for j in 0..2 {
                lo[j] = lo[j].min(p[j]);
                hi[j] = hi[j].max(p[j]);
            }
        }
        k = if hi[1] - lo[1] > hi[0] - lo[0] + 1e-12 { 1.0 } else { 0.0 };
        return k * q;
    }
    ang
}

/// Pack charts (`pts[i]` = the UVs of chart i, `area3d[i]` its 3D area) into 0..1. Returns one
/// placement per chart and notes.
pub(crate) fn pack_charts(pts: &[Vec<[f32; 2]>], area3d: &[f64], opts: &PackOptions) -> (Vec<Place>, Vec<String>) {
    let n = pts.len();
    let mut notes = Vec::new();
    let m = if opts.texture_px > 0 { (opts.margin_px.max(0.0) / opts.texture_px as f32) as f64 } else { 0.0 };
    // per-chart pre-scale + rotation, rect size in pre-scaled units
    let mut pre: Vec<(f64, f64, f64, [f64; 2], f64, f64)> = Vec::with_capacity(n); // (cos, sin, s, lo, w, h)
    for i in 0..n {
        let p: Vec<[f64; 2]> = pts[i].iter().map(|q| [q[0] as f64, q[1] as f64]).collect();
        let area_uv = polygon_area_sum(&p);
        let s = if opts.average_scale && !opts.keep_scale && area_uv > 1e-30 && area3d.get(i).copied().unwrap_or(0.0) > 0.0 { (area3d[i] / area_uv).sqrt() } else { 1.0 };
        let ang = if opts.rotate { best_angle(&p) } else { 0.0 };
        let (c, sn) = (ang.cos(), ang.sin());
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in &p {
            let r = [(q[0] * c - q[1] * sn) * s, (q[0] * sn + q[1] * c) * s];
            for k in 0..2 {
                lo[k] = lo[k].min(r[k]);
                hi[k] = hi[k].max(r[k]);
            }
        }
        if p.is_empty() {
            lo = [0.0; 2];
            hi = [0.0; 2];
        }
        pre.push((c, sn, s, lo, hi[0] - lo[0], hi[1] - lo[1]));
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| pre[b].5.partial_cmp(&pre[a].5).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
    let shelf = |g: f64| -> Option<Vec<[f64; 2]>> {
        let mut pos = vec![[0.0f64; 2]; n];
        let (mut x, mut y, mut row) = (m, m, 0.0f64);
        for &i in &order {
            let (w, h) = (pre[i].4 * g, pre[i].5 * g);
            if x + w > 1.0 - m + 1e-12 && x > m {
                x = m;
                y += row + m;
                row = 0.0;
            }
            if x + w > 1.0 - m + 1e-12 || y + h > 1.0 - m + 1e-12 {
                return None;
            }
            pos[i] = [x, y];
            x += w + m;
            row = row.max(h);
        }
        Some(pos)
    };
    let g;
    let pos;
    if opts.keep_scale {
        g = 1.0;
        // shelf without failing: overflowing charts continue below the square
        let mut p = vec![[0.0f64; 2]; n];
        let (mut x, mut y, mut row) = (m, m, 0.0f64);
        let mut overflow = 0;
        for &i in &order {
            let (w, h) = (pre[i].4, pre[i].5);
            if x + w > 1.0 - m && x > m {
                x = m;
                y += row + m;
                row = 0.0;
            }
            p[i] = [x, y];
            if x + w > 1.0 - m + 1e-9 || y + h > 1.0 - m + 1e-9 {
                overflow += 1;
            }
            x += w + m;
            row = row.max(h);
        }
        if overflow > 0 {
            notes.push(format!("{overflow} island(s) do not fit in 0..1 at their current size (keep scale): they lie outside the square"));
        }
        pos = p;
    } else {
        let maxd = pre.iter().map(|p| p.4.max(p.5)).fold(0.0f64, f64::max).max(1e-30);
        let mut lo = 0.0f64;
        let mut hi = (1.0 - 2.0 * m).max(1e-9) / maxd;
        if shelf(hi).is_some() {
            lo = hi;
        } else {
            for _ in 0..40 {
                let mid = 0.5 * (lo + hi);
                if shelf(mid).is_some() {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
        }
        g = lo;
        pos = shelf(g).unwrap_or_else(|| vec![[m, m]; n]);
        if g <= 0.0 {
            notes.push("margin too large for the number of islands: nothing fits".into());
        }
    }
    let places = (0..n)
        .map(|i| {
            let (c, sn, s, lo, _, _) = pre[i];
            let sc = s * g;
            Place { cos: c, sin: sn, scale: sc, offset: [pos[i][0] - lo[0] * g, pos[i][1] - lo[1] * g] }
        })
        .collect();
    (places, notes)
}

fn polygon_area_sum(_p: &[[f64; 2]]) -> f64 {
    // charts are passed as point clouds; the caller's areas are better, but the bounding box of
    // the hull is a stable stand-in for the density ratio when no triangles are known
    let h = hull(_p);
    let mut a = 0.0;
    for i in 0..h.len() {
        let (p, q) = (h[i], h[(i + 1) % h.len()]);
        a += p[0] * q[1] - q[0] * p[1];
    }
    (a * 0.5).abs()
}

/// Corner targets placing each island of `islands` with `places[i]`.
fn corners_for(t: &UvTopology, islands: &[u32], places: &[Place]) -> Corners {
    let mut c = Corners::new();
    for (k, &i) in islands.iter().enumerate() {
        for &f in &t.islands[i as usize].faces {
            let uv = t.faces[f as usize].map(|u| Some(places[k].apply(t.uv[u as usize])));
            c.insert(f, uv);
        }
    }
    c
}

fn island_list(t: &UvTopology, islands: Option<&BTreeSet<u32>>) -> Vec<u32> {
    match islands {
        Some(s) => s.iter().copied().filter(|&i| (i as usize) < t.island_count()).collect(),
        None => (0..t.island_count() as u32).collect(),
    }
}

/// UVs of an island's vertices (hull input) and its 3D area; uses face-area-weighted density.
fn island_input(t: &UvTopology, i: u32) -> (Vec<[f32; 2]>, f64, f64) {
    let isl = &t.islands[i as usize];
    let pts = isl.verts.iter().map(|&u| t.uv[u as usize]).collect();
    let a3: f64 = isl.faces.iter().map(|&f| t.face_area_3d(f) as f64).sum();
    let auv: f64 = isl.faces.iter().map(|&f| (t.face_area_uv(f) as f64).abs()).sum();
    (pts, a3, auv)
}

/// Pack with true triangle areas for the density (hull area of a concave chart overstates it).
pub(crate) fn pack_with_areas(pts: &[Vec<[f32; 2]>], area3d: &[f64], area_uv: &[f64], opts: &PackOptions) -> (Vec<Place>, Vec<String>) {
    // pre-scale each chart so hull-based density == triangle density
    let mut scaled = Vec::with_capacity(pts.len());
    let mut a3 = Vec::with_capacity(pts.len());
    for i in 0..pts.len() {
        let hp: Vec<[f64; 2]> = pts[i].iter().map(|q| [q[0] as f64, q[1] as f64]).collect();
        let hull_a = polygon_area_sum(&hp);
        // density target: area3d / area_uv; packer uses area3d' / hull_a => area3d' = area3d * hull_a / area_uv
        let f = if area_uv[i] > 1e-30 { hull_a / area_uv[i] } else { 1.0 };
        scaled.push(pts[i].clone());
        a3.push(area3d[i] * f);
    }
    pack_charts(&scaled, &a3, opts)
}

pub(super) fn pack(scene: &Scene, node: usize, channel: u8, islands: Option<&BTreeSet<u32>>, opts: &PackOptions) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let list = island_list(&t, islands);
    if list.is_empty() {
        return Ok(UvEdit::default());
    }
    let mut pts = Vec::new();
    let mut a3 = Vec::new();
    let mut auv = Vec::new();
    for &i in &list {
        let (p, a, u) = island_input(&t, i);
        pts.push(p);
        a3.push(a);
        auv.push(u);
    }
    let (places, notes) = pack_with_areas(&pts, &a3, &auv, opts);
    let mut e = apply_corners(scene, node, channel, &corners_for(&t, &list, &places), "UV pack")?;
    e.notes.extend(notes);
    Ok(e)
}

pub(super) fn fit_islands(scene: &Scene, node: usize, channel: u8, islands: Option<&BTreeSet<u32>>, keep_aspect: bool) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let list = island_list(&t, islands);
    let mut c = Corners::new();
    for &i in &list {
        let isl = &t.islands[i as usize];
        let Some((lo, hi)) = t.bounds(isl.verts.iter().copied()) else { continue };
        let (w, h) = ((hi[0] - lo[0]) as f64, (hi[1] - lo[1]) as f64);
        let (sx, sy) = if keep_aspect {
            let s = 1.0 / w.max(h).max(1e-30);
            (s, s)
        } else {
            (1.0 / w.max(1e-30), 1.0 / h.max(1e-30))
        };
        let (ox, oy) = ((1.0 - w * sx) * 0.5, (1.0 - h * sy) * 0.5);
        let map: BTreeMap<u32, [f32; 2]> = isl.verts.iter().map(|&u| (u, [((t.uv[u as usize][0] - lo[0]) as f64 * sx + ox) as f32, ((t.uv[u as usize][1] - lo[1]) as f64 * sy + oy) as f32])).collect();
        for &f in &isl.faces {
            c.insert(f, t.faces[f as usize].map(|u| Some(map[&u])));
        }
    }
    apply_corners(scene, node, channel, &c, "UV fit to 0..1")
}

pub(super) fn average_island_scale(scene: &Scene, node: usize, channel: u8, islands: Option<&BTreeSet<u32>>) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let list = island_list(&t, islands);
    let inputs: Vec<(Vec<[f32; 2]>, f64, f64)> = list.iter().map(|&i| island_input(&t, i)).collect();
    let tot_uv: f64 = inputs.iter().map(|x| x.2).sum();
    let tot_s: f64 = inputs.iter().map(|x| if x.2 > 0.0 { x.1 } else { 0.0 }).sum();
    if tot_uv <= 0.0 || tot_s <= 0.0 {
        return Ok(UvEdit::default());
    }
    // density d_i = auv_i / a3_i; target: all equal, total UV area kept => scale_i = sqrt(k * a3_i / auv_i), k = tot_uv / tot_a3
    let k = tot_uv / tot_s;
    let mut c = Corners::new();
    for (j, &i) in list.iter().enumerate() {
        let (_, a3, auv) = inputs[j];
        if auv <= 0.0 || a3 <= 0.0 {
            continue;
        }
        let s = (k * a3 / auv).sqrt();
        let isl = &t.islands[i as usize];
        let Some((lo, hi)) = t.bounds(isl.verts.iter().copied()) else { continue };
        let cx = 0.5 * (lo[0] + hi[0]) as f64;
        let cy = 0.5 * (lo[1] + hi[1]) as f64;
        for &f in &isl.faces {
            c.insert(f, t.faces[f as usize].map(|u| {
                let p = t.uv[u as usize];
                Some([((p[0] as f64 - cx) * s + cx) as f32, ((p[1] as f64 - cy) * s + cy) as f32])
            }));
        }
    }
    apply_corners(scene, node, channel, &c, "UV average island scale")
}
