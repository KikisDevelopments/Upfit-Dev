//! Quality metrics: geometric error (one-sided Hausdorff, source vertices -> result surface),
//! crack metric on open borders, degenerate triangles / unused vertices, position welding.

use crate::CrackMetric;
use glam::Vec3;
use std::collections::HashMap;
use upfit_scene::Mesh;

/// Triangles with a repeated index or zero area.
pub fn degenerate_triangles(m: &Mesh) -> usize {
    m.indices
        .chunks_exact(3)
        .filter(|t| {
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                return true;
            }
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length_squared() == 0.0
        })
        .count()
}

/// Vertices not referenced by any index.
pub fn unused_vertices(m: &Mesh) -> usize {
    let mut used = vec![false; m.positions.len()];
    for &i in &m.indices {
        used[i as usize] = true;
    }
    used.iter().filter(|u| !**u).count()
}

fn key(p: &[f32; 3]) -> [u32; 3] {
    p.map(|x| if x == 0.0 { 0 } else { x.to_bits() })
}

/// For each vertex, the first vertex with a bit-identical position (its weld representative).
pub fn weld_by_position(pos: &[[f32; 3]]) -> Vec<u32> {
    let mut first: HashMap<[u32; 3], u32> = HashMap::with_capacity(pos.len());
    pos.iter().enumerate().map(|(i, p)| *first.entry(key(p)).or_insert(i as u32)).collect()
}

/// Open-border edges of a mesh after welding by position: (a, b) representative vertices.
pub fn border_edges(m: &Mesh) -> Vec<(u32, u32)> {
    let w = weld_by_position(&m.positions);
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (w[t[k] as usize], w[t[(k + 1) % 3] as usize]);
            if a == b {
                continue;
            }
            *count.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let mut e: Vec<(u32, u32)> = count.into_iter().filter(|(_, c)| *c == 1).map(|(k, _)| k).collect();
    e.sort_unstable();
    e
}

/// Crack metric: open-border vertices of `src` whose exact position no longer exists in `out`,
/// and the largest distance from such a vertex to `out`'s border (0 = sealed).
pub fn crack_metric(src: &Mesh, out: &Mesh) -> CrackMetric {
    let be = border_edges(src);
    let mut bv: Vec<u32> = be.iter().flat_map(|e| [e.0, e.1]).collect();
    bv.sort_unstable();
    bv.dedup();
    let present: std::collections::HashSet<[u32; 3]> = out.positions.iter().map(key).collect();
    let moved: Vec<Vec3> = bv.iter().map(|&v| src.positions[v as usize]).filter(|p| !present.contains(&key(p))).map(Vec3::from).collect();
    let mut max_gap = 0.0f32;
    if !moved.is_empty() {
        let ob = border_edges(out);
        let segs: Vec<(Vec3, Vec3)> = ob.iter().map(|&(a, b)| (Vec3::from(out.positions[a as usize]), Vec3::from(out.positions[b as usize]))).collect();
        for p in &moved {
            let d = if segs.is_empty() {
                out.positions.iter().map(|q| p.distance(Vec3::from(*q))).fold(f32::MAX, f32::min)
            } else {
                segs.iter().map(|(a, b)| point_segment(*p, *a, *b)).fold(f32::MAX, f32::min)
            };
            if d.is_finite() && d != f32::MAX {
                max_gap = max_gap.max(d);
            }
        }
    }
    CrackMetric { border_vertices: bv.len(), moved: moved.len(), max_gap, ..Default::default() }
}

fn point_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let l = ab.length_squared();
    let t = if l > 0.0 { ((p - a).dot(ab) / l).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + ab * t)
}

/// Closest distance from `p` to triangle `abc` (Ericson, Real-Time Collision Detection 5.1.5).
pub fn point_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return p.distance(a);
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return p.distance(b);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return p.distance(a + ab * v);
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return p.distance(c);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return p.distance(a + ac * w);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return p.distance(b + (c - b) * w);
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    p.distance(a + ab * v + ac * w)
}

/// Uniform grid over triangle AABBs for nearest-triangle queries.
struct Grid {
    min: Vec3,
    cell: f32,
    dims: [usize; 3],
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn build(tris: &[[Vec3; 3]]) -> Grid {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for t in tris {
            for p in t {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
        }
        let ext = (hi - lo).max(Vec3::splat(1e-6));
        let per_axis = ((tris.len() as f32).cbrt() * 1.5).clamp(1.0, 96.0);
        let cell = ext.max_element() / per_axis;
        let dims = [0, 1, 2].map(|k| ((ext[k] / cell).ceil() as usize).clamp(1, 256));
        let g = Grid { min: lo, cell, dims, cells: vec![Vec::new(); dims[0] * dims[1] * dims[2]] };
        let mut cells = vec![Vec::new(); dims[0] * dims[1] * dims[2]];
        for (i, t) in tris.iter().enumerate() {
            let a = g.idx(t[0].min(t[1]).min(t[2]));
            let b = g.idx(t[0].max(t[1]).max(t[2]));
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        cells[(z * dims[1] + y) * dims[0] + x].push(i as u32);
                    }
                }
            }
        }
        Grid { cells, ..g }
    }
    fn idx(&self, p: Vec3) -> [usize; 3] {
        let q = (p - self.min) / self.cell;
        [0, 1, 2].map(|k| (q[k].floor().max(0.0) as usize).min(self.dims[k] - 1))
    }
    /// Exact nearest distance: rings of cells around the point's (clamped) cell; a cell at
    /// Chebyshev ring r+1 is at least r cells away, so the search stops once best <= r * cell.
    fn nearest(&self, p: Vec3, tris: &[[Vec3; 3]], stamp: &mut [u32], tick: u32) -> f32 {
        self.nearest_bounded(p, tris, stamp, tick, f32::MAX).0
    }
    /// [`Grid::nearest`] that gives up (returns f32::MAX) once nothing within `bound` can exist;
    /// with the triangle.
    fn nearest_bounded(&self, p: Vec3, tris: &[[Vec3; 3]], stamp: &mut [u32], tick: u32, bound: f32) -> (f32, u32) {
        let c = self.idx(p);
        let mut best = f32::MAX;
        let mut which = 0;
        let maxr = self.dims.iter().copied().max().unwrap_or(1);
        for r in 0..=maxr {
            if r > 0 && best <= (r - 1) as f32 * self.cell {
                break;
            }
            if r > 1 && (r - 1) as f32 * self.cell > bound + self.cell {
                break;
            }
            let lo = c.map(|x| x.saturating_sub(r));
            let hi = [0, 1, 2].map(|k| (c[k] + r).min(self.dims[k] - 1));
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        let ring = x.abs_diff(c[0]).max(y.abs_diff(c[1])).max(z.abs_diff(c[2]));
                        if ring != r {
                            continue;
                        }
                        for &t in &self.cells[(z * self.dims[1] + y) * self.dims[0] + x] {
                            if stamp[t as usize] == tick {
                                continue;
                            }
                            stamp[t as usize] = tick;
                            let tr = &tris[t as usize];
                            let d = point_triangle(p, tr[0], tr[1], tr[2]);
                            if d < best {
                                best = d;
                                which = t;
                            }
                        }
                    }
                }
            }
        }
        (best, which)
    }
}

/// One-sided Hausdorff distance: max over `src` positions of the distance to `out`'s surface.
pub fn hausdorff(src: &[[f32; 3]], out: &Mesh) -> f32 {
    let tris: Vec<[Vec3; 3]> = out.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| Vec3::from(out.positions[t[k] as usize]))).collect();
    if tris.is_empty() {
        return 0.0;
    }
    let g = Grid::build(&tris);
    let mut stamp = vec![0u32; tris.len()];
    let mut worst = 0.0f32;
    for (i, p) in src.iter().enumerate() {
        let d = g.nearest(Vec3::from(*p), &tris, &mut stamp, i as u32 + 1);
        if d.is_finite() && d != f32::MAX {
            worst = worst.max(d);
        }
    }
    worst
}

/// Exact point-to-surface distance queries against a triangle soup (uniform grid;
/// seam metric: "is the L0 seam still covered by some LOD surface").
pub struct SurfaceGrid {
    tris: Vec<[Vec3; 3]>,
    grid: Option<Grid>,
    stamp: Vec<u32>,
    tick: u32,
}

impl SurfaceGrid {
    pub fn new(tris: Vec<[Vec3; 3]>) -> SurfaceGrid {
        let grid = (!tris.is_empty()).then(|| Grid::build(&tris));
        let stamp = vec![0u32; tris.len()];
        SurfaceGrid { tris, grid, stamp, tick: 0 }
    }
    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }
    /// Distance from `p` to the nearest triangle (f32::MAX when empty).
    pub fn distance(&mut self, p: Vec3) -> f32 {
        self.distance_within(p, f32::MAX)
    }
    /// Like [`SurfaceGrid::distance`] but may return f32::MAX for anything farther than `bound`
    /// (fast for points far from the surface).
    pub fn distance_within(&mut self, p: Vec3, bound: f32) -> f32 {
        self.find(p, bound).0
    }
    /// The nearest point of the surface, if one lies within `bound`.
    pub fn closest_within(&mut self, p: Vec3, bound: f32) -> Option<Vec3> {
        let (d, t) = self.find(p, bound);
        (d <= bound).then(|| {
            let t = self.tris[t as usize];
            let b = crate::far::closest(p, t);
            t[0] * b[0] + t[1] * b[1] + t[2] * b[2]
        })
    }
    fn find(&mut self, p: Vec3, bound: f32) -> (f32, u32) {
        let Some(g) = &self.grid else { return (f32::MAX, 0) };
        self.tick = self.tick.wrapping_add(1);
        if self.tick == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.tick = 1;
        }
        // outside the grid box by more than the bound: nothing can be that close
        let lo = g.min - Vec3::splat(bound.min(1e9));
        let hi = g.min + Vec3::new(g.dims[0] as f32, g.dims[1] as f32, g.dims[2] as f32) * g.cell + Vec3::splat(bound.min(1e9));
        if bound < f32::MAX && (p.cmplt(lo).any() || p.cmpgt(hi).any()) {
            return (f32::MAX, 0);
        }
        g.nearest_bounded(p, &self.tris, &mut self.stamp, self.tick, bound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn point_triangle_basics() {
        let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
        assert!((point_triangle(Vec3::new(0.2, 0.2, 1.0), a, b, c) - 1.0).abs() < 1e-6);
        assert!((point_triangle(Vec3::new(-1.0, 0.0, 0.0), a, b, c) - 1.0).abs() < 1e-6);
        assert!((point_triangle(Vec3::new(1.0, 1.0, 0.0), a, b, c) - 0.5f32.sqrt()).abs() < 1e-6);
    }
}
