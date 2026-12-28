//! Seams between parts.
//!
//! The first version only treated vertices that *coincide* (0.5 mm) with another part's vertex as joins.
//! Real car panels rarely share vertices: a door edge runs a few millimetres beside the body
//! shell's flange, a wheel-arch lip sits on the wing. When such an outline is simplified, the
//! panel edge pulls back and the dark interior shows through: the "gap at the fender / door seam
//! and wheel arches" seen in the app at L1, while the old crack metric said 0.
//!
//! * A **seam vertex** is an open-border vertex of a part (after welding by position) that lies
//!   within [`SEAM_DIST`] of the L0 surface of another part present at that level.
//! * A part reduced on its own keeps its seam vertices in place at L1/L2 (every open border is
//!   locked there) and at L3 (locked); only L4 may move them (within
//!   [`crate::workflow::L4_JOIN_GAP`]). Parts reduced together ([`crate::far`], most of them from
//!   L2 on) move a seam on both sides at once.
//! * The **seam gap** metric is what the eye sees: for each L0 seam vertex, the distance to the
//!   union of the LOD surfaces actually present at that level (the part's own LOD and every other
//!   part's LOD). 0 = the seam region is still covered; a positive value is an opening of that
//!   width (metres).

use crate::metrics::{border_edges, weld_by_position, SurfaceGrid};
use glam::Vec3;
use upfit_scene::{Mesh, Scene};

/// Largest distance (metres) between a part's open outline and another part's surface for the
/// outline to count as a seam (panel gaps on the samples are 2-6 mm; 1.5 cm keeps arch lips and
/// flanges that sit slightly off the shell).
pub const SEAM_DIST: f32 = 0.015;

/// World-space triangles of a mesh node.
pub fn world_tris(scene: &Scene, node: usize, mesh: &Mesh) -> Vec<[Vec3; 3]> {
    let w = scene.world_transform(node);
    let p: Vec<Vec3> = mesh.positions.iter().map(|q| w.transform_point3(Vec3::from(*q))).collect();
    mesh.indices.chunks_exact(3).map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]]).collect()
}

/// Per vertex: lies on an open border (after welding by position).
pub fn border_mask(m: &Mesh) -> Vec<bool> {
    let weld = weld_by_position(&m.positions);
    let mut on = vec![false; m.positions.len()];
    for (a, b) in border_edges(m) {
        on[a as usize] = true;
        on[b as usize] = true;
    }
    (0..m.positions.len()).map(|v| on[weld[v] as usize]).collect()
}

struct PartSurf {
    grid: SurfaceGrid,
    lo: Vec3,
    hi: Vec3,
}

fn surf(tris: Vec<[Vec3; 3]>) -> PartSurf {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for t in &tris {
        for p in t {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
    }
    PartSurf { grid: SurfaceGrid::new(tris), lo, hi }
}

/// Seam vertices of every part: `nodes[k]` = the part's L0 mesh node, `present[k]` = the part
/// has geometry at the level. Returns per part, per L0 vertex: true = seam vertex.
pub fn seam_vertices(scene: &Scene, nodes: &[usize], present: &[bool], dist: f32) -> Vec<Vec<bool>> {
    seam_neighbours(scene, nodes, present, dist).into_iter().map(|p| p.iter().map(|v| v.is_some()).collect()).collect()
}

/// [`seam_vertices`] with the part (index into `nodes`) each seam vertex lies closest to, and how
/// close.
pub fn seam_neighbours(scene: &Scene, nodes: &[usize], present: &[bool], dist: f32) -> Vec<Vec<Option<(usize, f32)>>> {
    let meshes: Vec<&Mesh> = nodes.iter().map(|&n| &scene.meshes[scene.nodes[n].mesh.expect("part mesh")]).collect();
    let mut surfs: Vec<Option<PartSurf>> = nodes.iter().enumerate().map(|(k, &n)| present[k].then(|| surf(world_tris(scene, n, meshes[k])))).collect();
    let mut out = Vec::with_capacity(nodes.len());
    for (k, &n) in nodes.iter().enumerate() {
        let m = meshes[k];
        let on = border_mask(m);
        let w = scene.world_transform(n);
        let mut seam = vec![None; m.positions.len()];
        for v in 0..m.positions.len() {
            if !on[v] {
                continue;
            }
            let p = w.transform_point3(Vec3::from(m.positions[v]));
            for (j, s) in surfs.iter_mut().enumerate() {
                if j == k {
                    continue;
                }
                let Some(s) = s else { continue };
                if p.cmplt(s.lo - Vec3::splat(dist)).any() || p.cmpgt(s.hi + Vec3::splat(dist)).any() {
                    continue;
                }
                let d = s.grid.distance_within(p, dist);
                if d <= dist && seam[v].is_none_or(|(_, b)| d < b) {
                    seam[v] = Some((j, d));
                }
            }
        }
        out.push(seam);
    }
    out
}

/// Honest seam gap of one level: `seams` = (world-space L0 seam vertex positions), `lod_tris` =
/// every triangle present at the level (all parts, world space). Returns (seam vertices
/// measured, vertices with a gap > 5 mm, largest gap in metres, 95th percentile gap).
pub fn seam_gap(seams: &[Vec3], lod_tris: Vec<[Vec3; 3]>) -> SeamGap {
    let mut g = SurfaceGrid::new(lod_tris);
    SeamGap::of(seams.iter().map(|p| g.distance_within(*p, 1.0).min(1.0)).collect())
}

/// One finished part for [`opening`]: its surface and its open edges.
pub struct Finished {
    surface: SurfaceGrid,
    edges: SurfaceGrid,
}

impl Finished {
    pub fn new(scene: &Scene, node: usize, m: &Mesh) -> Finished {
        let w = scene.world_transform(node);
        let p = |v: u32| w.transform_point3(Vec3::from(m.positions[v as usize]));
        Finished { surface: SurfaceGrid::new(world_tris(scene, node, m)), edges: SurfaceGrid::new(border_edges(m).into_iter().map(|(a, b)| [p(a), p(b), p(b)]).collect()) }
    }
}

/// How wide is the seam at `p` where two parts were reduced together ([`crate::far`])? The seam
/// itself may have moved, both sides at once, so the distance from `p` says nothing. Measured is
/// how far the part's open edge there is from the other part, less the `before` metres it had at
/// L0. Where one side has nothing left within `lost`, the distance to what is left counts.
pub fn opening(p: Vec3, before: f32, own: &mut Finished, other: &mut Finished, lost: f32) -> f32 {
    let there = other.surface.distance_within(p, lost);
    match own.edges.closest_within(p, lost) {
        Some(e) if there <= lost => (other.surface.distance_within(e, 1.0).min(1.0) - before).max(0.0),
        _ => own.surface.distance_within(p, lost).min(there).min(lost),
    }
}

impl SeamGap {
    /// From the width at every seam vertex.
    pub fn of(mut d: Vec<f32>) -> SeamGap {
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let n = d.len();
        SeamGap {
            seam_vertices: n,
            open: d.iter().filter(|x| **x > 0.005).count(),
            max_gap: d.last().copied().unwrap_or(0.0),
            p95_gap: if n == 0 { 0.0 } else { d[((n - 1) as f32 * 0.95) as usize] },
        }
    }
}

/// Thin a per-vertex seam mask to anchors at least `spacing` apart (greedy Poisson-disk on the
/// positions; coincident wedges share the decision). Locking every seam vertex sets
/// the L3 triangle floor (a door outline has ~700); anchors every few centimetres keep the seam
/// within the chord error between anchors.
pub fn thin_seams(m: &Mesh, mask: &[bool], spacing: f32) -> Vec<bool> {
    if mask.len() != m.positions.len() || spacing <= 0.0 {
        return mask.to_vec();
    }
    let cell = spacing;
    let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64, i64), Vec<Vec3>> = std::collections::HashMap::new();
    let mut out = vec![false; mask.len()];
    for v in 0..mask.len() {
        if !mask[v] {
            continue;
        }
        let p = Vec3::from(m.positions[v]);
        let (x, y, z) = key(p);
        if grid.get(&(x, y, z)).is_some_and(|c| c.contains(&p)) {
            // a wedge of an anchor: anchor too
            out[v] = true;
            continue;
        }
        let mut near = false;
        'n: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(c) = grid.get(&(x + dx, y + dy, z + dz)) {
                        if c.iter().any(|q| q.distance(p) < spacing) {
                            near = true;
                            break 'n;
                        }
                    }
                }
            }
        }
        if !near {
            out[v] = true;
            grid.entry((x, y, z)).or_default().push(p);
        }
    }
    out
}

/// Result of [`seam_gap`] (also stored per level in [`crate::LevelReport::seams`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeamGap {
    /// L0 seam vertices measured (open-border vertices within [`SEAM_DIST`] of another part).
    pub seam_vertices: usize,
    /// Seam vertices no longer covered by any LOD surface within 5 mm (a visible opening).
    pub open: usize,
    /// Largest opening (metres; capped at 1 m).
    pub max_gap: f32,
    /// 95th percentile opening (metres).
    pub p95_gap: f32,
}
