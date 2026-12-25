//! Transforms of a sub-selection: translate / rotate / scale about a pivot, in local or world
//! axes, with optional soft selection, plus snapping helpers for the gizmo.
//!
//! Positions are edited in mesh-local space; `world` is the node's world matrix
//! (`Scene::world_transform`). A motion given in [`Axes::World`] is conjugated into local space,
//! so it is exact for any node transform (rotated, mirrored, scaled parents included).
//!
//! **Soft selection** gives every logical vertex within `radius` of the selection a weight
//! `w = falloff(1 - d / radius)` and moves it by `w` x its full motion (`p' = p + w (A p - p)`).
//! `d` is measured either straight through space ([`SoftMetric::Distance`], fast, can jump
//! across gaps such as a door shut line) or along the surface edges ([`SoftMetric::Surface`],
//! shortest path over mesh edges, stays on connected geometry). Distances are in mesh-local
//! units.
//!
//! After moving, the normals of every render vertex of every face that touches a moved vertex
//! are recomputed with the stored smoothing groups kept ([`crate::normals`], hard edges stay
//! hard, UV-seam splits stay smooth); stored tangents are re-orthogonalised. Nothing else
//! changes.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use glam::{Affine3A, Mat4, Quat, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::{Mesh, Scene};

use crate::build::{scene_edit, Channels, Rebuilt};
use crate::select::{face_islands, vertex_islands, ElementKind, SubSelection};
use crate::topo::Topology;
use crate::{node_mesh, MeshError};

/// Centre of rotation / scaling.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Pivot {
    /// Average of the selected logical vertices.
    #[default]
    SelectionCenter,
    /// Centre of the selection's bounding box.
    BoundsCenter,
    /// Each connected island of the selection about its own centre.
    IndividualOrigins,
    /// A given point in mesh-local space.
    Local(Vec3),
    /// A given point in world space.
    World(Vec3),
}

/// Frame the motion's vectors / axes are expressed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Axes {
    /// Node-local axes.
    #[default]
    Local,
    World,
}

/// The motion itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motion {
    Translate(Vec3),
    Rotate(Quat),
    Scale(Vec3),
}

/// Soft-selection falloff curve over `x = 1 - d / radius` in 0..1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Falloff {
    /// `x`
    Linear,
    /// smoothstep `3x^2 - 2x^3` (default; like Blender's "Smooth")
    #[default]
    Smooth,
    /// `x^2` (tight)
    Sharp,
    /// `sqrt(x)` (wide)
    Root,
    /// `1` inside the radius
    Constant,
}

impl Falloff {
    pub fn eval(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Falloff::Linear => x,
            Falloff::Smooth => x * x * (3.0 - 2.0 * x),
            Falloff::Sharp => x * x,
            Falloff::Root => x.sqrt(),
            Falloff::Constant => {
                if x > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

/// How soft-selection distance is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoftMetric {
    /// Straight-line distance to the nearest selected vertex.
    Distance,
    /// Shortest path along mesh edges from the selection.
    #[default]
    Surface,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoftSelection {
    pub radius: f32,
    pub falloff: Falloff,
    pub metric: SoftMetric,
}

/// A complete transform request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub motion: Motion,
    pub pivot: Pivot,
    pub axes: Axes,
    pub soft: Option<SoftSelection>,
}

impl Transform {
    pub fn translate(v: Vec3) -> Transform {
        Transform { motion: Motion::Translate(v), pivot: Pivot::SelectionCenter, axes: Axes::Local, soft: None }
    }
    pub fn rotate(q: Quat) -> Transform {
        Transform { motion: Motion::Rotate(q), pivot: Pivot::SelectionCenter, axes: Axes::Local, soft: None }
    }
    pub fn scale(s: Vec3) -> Transform {
        Transform { motion: Motion::Scale(s), pivot: Pivot::SelectionCenter, axes: Axes::Local, soft: None }
    }
}

/// Soft-selection weights: selected vertices 1, others by distance (only `w > 0` returned), each
/// with the selected vertex it was reached from.
pub fn soft_weights(t: &Topology, selected: &BTreeSet<u32>, soft: Option<&SoftSelection>) -> BTreeMap<u32, (f32, u32)> {
    let mut out: BTreeMap<u32, (f32, u32)> = selected.iter().filter(|&&v| (v as usize) < t.vertex_count()).map(|&v| (v, (1.0, v))).collect();
    let Some(s) = soft.filter(|s| s.radius > 0.0) else { return out };
    match s.metric {
        SoftMetric::Surface => {
            #[derive(PartialEq)]
            struct Item(f32, u32, u32);
            impl Eq for Item {}
            impl PartialOrd for Item {
                fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
                    Some(self.cmp(o))
                }
            }
            impl Ord for Item {
                fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                    o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
                }
            }
            let mut dist: BTreeMap<u32, (f32, u32)> = BTreeMap::new();
            let mut heap = BinaryHeap::new();
            for &v in out.keys() {
                dist.insert(v, (0.0, v));
                heap.push(Item(0.0, v, v));
            }
            while let Some(Item(d, v, seed)) = heap.pop() {
                if dist.get(&v).is_some_and(|x| x.0 < d) {
                    continue;
                }
                for n in t.neighbours(v) {
                    let nd = d + (t.positions[n as usize] - t.positions[v as usize]).length();
                    if nd >= s.radius {
                        continue;
                    }
                    if dist.get(&n).is_none_or(|x| nd < x.0) {
                        dist.insert(n, (nd, seed));
                        heap.push(Item(nd, n, seed));
                    }
                }
            }
            for (v, (d, seed)) in dist {
                if !out.contains_key(&v) {
                    let w = s.falloff.eval(1.0 - d / s.radius);
                    if w > 0.0 {
                        out.insert(v, (w, seed));
                    }
                }
            }
        }
        SoftMetric::Distance => {
            let sel: Vec<(u32, Vec3)> = out.keys().map(|&v| (v, t.positions[v as usize])).collect();
            if sel.is_empty() {
                return out;
            }
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for (_, p) in &sel {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
            lo -= Vec3::splat(s.radius);
            hi += Vec3::splat(s.radius);
            for (v, p) in t.positions.iter().enumerate() {
                let v = v as u32;
                if out.contains_key(&v) || p.cmplt(lo).any() || p.cmpgt(hi).any() {
                    continue;
                }
                let (d, seed) = sel.iter().map(|(s, q)| ((*q - *p).length(), *s)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
                if d < s.radius {
                    let w = s.falloff.eval(1.0 - d / s.radius);
                    if w > 0.0 {
                        out.insert(v, (w, seed));
                    }
                }
            }
        }
    }
    out
}

/// Pivot of the selected logical vertices `verts` (mesh-local). `IndividualOrigins` returns the
/// selection centre (per-island pivots are applied by [`moved_positions`]).
pub fn pivot_point(t: &Topology, verts: &BTreeSet<u32>, pivot: Pivot, world: Mat4) -> Vec3 {
    let ps: Vec<Vec3> = verts.iter().filter_map(|&v| t.positions.get(v as usize).copied()).collect();
    let center = if ps.is_empty() { Vec3::ZERO } else { ps.iter().copied().sum::<Vec3>() / ps.len() as f32 };
    match pivot {
        Pivot::SelectionCenter | Pivot::IndividualOrigins => center,
        Pivot::BoundsCenter => {
            if ps.is_empty() {
                return Vec3::ZERO;
            }
            let lo = ps.iter().copied().fold(Vec3::splat(f32::MAX), Vec3::min);
            let hi = ps.iter().copied().fold(Vec3::splat(f32::MIN), Vec3::max);
            (lo + hi) * 0.5
        }
        Pivot::Local(p) => p,
        Pivot::World(p) => world.inverse().transform_point3(p),
    }
}

/// Local-space affine map of `motion` about local pivot `pivot`.
pub fn local_affine(motion: Motion, pivot: Vec3, axes: Axes, world: Mat4) -> Affine3A {
    let about = |pv: Vec3, lin: Affine3A| Affine3A::from_translation(pv) * lin * Affine3A::from_translation(-pv);
    match axes {
        Axes::Local => match motion {
            Motion::Translate(v) => Affine3A::from_translation(v),
            Motion::Rotate(q) => about(pivot, Affine3A::from_quat(q)),
            Motion::Scale(s) => about(pivot, Affine3A::from_scale(s)),
        },
        Axes::World => {
            let w = Affine3A::from_mat4(world);
            let wp = w.transform_point3(pivot);
            let a = match motion {
                Motion::Translate(v) => Affine3A::from_translation(v),
                Motion::Rotate(q) => about(wp, Affine3A::from_quat(q)),
                Motion::Scale(s) => about(wp, Affine3A::from_scale(s)),
            };
            w.inverse() * a * w
        }
    }
}

/// New local positions of every logical vertex the transform moves.
pub fn moved_positions(t: &Topology, world: Mat4, sel: &SubSelection, tr: &Transform) -> BTreeMap<u32, Vec3> {
    let verts = sel.vertex_set(t);
    let weights = soft_weights(t, &verts, tr.soft.as_ref());
    // pivot per seed vertex
    let mut seed_affine: BTreeMap<u32, Affine3A> = BTreeMap::new();
    let global = local_affine(tr.motion, pivot_point(t, &verts, tr.pivot, world), tr.axes, world);
    if tr.pivot == Pivot::IndividualOrigins {
        let islands = match sel.kind {
            ElementKind::Face => face_islands(t, &sel.face_set(t, Default::default())).into_iter().map(|fs| fs.iter().flat_map(|&f| t.faces[f as usize]).collect::<BTreeSet<u32>>()).collect::<Vec<_>>(),
            _ => vertex_islands(t, &verts).into_iter().map(|v| v.into_iter().collect()).collect(),
        };
        for isl in islands {
            let a = local_affine(tr.motion, pivot_point(t, &isl, Pivot::SelectionCenter, world), tr.axes, world);
            for v in isl {
                seed_affine.insert(v, a);
            }
        }
    }
    let mut out = BTreeMap::new();
    for (v, (w, seed)) in weights {
        let p = t.positions[v as usize];
        let a = seed_affine.get(&seed).unwrap_or(&global);
        let q = a.transform_point3(p);
        let np = if w >= 1.0 { q } else { p + (q - p) * w };
        if np != p {
            out.insert(v, np);
        }
    }
    out
}

/// Render positions after the transform (for live gizmo preview; no normals).
pub fn preview_positions(m: &Mesh, t: &Topology, world: Mat4, sel: &SubSelection, tr: &Transform) -> Vec<[f32; 3]> {
    let moved = moved_positions(t, world, sel, tr);
    let mut out = m.positions.clone();
    for (l, p) in moved {
        for &r in t.members(l) {
            out[r as usize] = p.to_array();
        }
    }
    out
}

/// Move logical vertices of mesh `m` to `moved` and recompute the affected normals; returns the
/// rebuilt mesh (same vertex / triangle numbering).
pub fn apply_moves(m: &Mesh, t: &Topology, moved: &BTreeMap<u32, Vec3>, ch: Channels) -> Rebuilt {
    let mut nm = m.clone();
    let mut touched = vec![false; m.positions.len()];
    for (&l, p) in moved {
        for &r in t.members(l) {
            nm.positions[r as usize] = p.to_array();
        }
        for &f in t.faces_of_vertex(l) {
            for k in 0..3 {
                touched[m.indices[f as usize * 3 + k] as usize] = true;
            }
        }
    }
    crate::normals::recompute_grouped(&mut nm, Some(&touched), crate::normals::NormalOptions::EDIT);
    Rebuilt::in_place(nm, ch)
}

/// The undoable transform of `sel` on mesh node `node` (None when nothing moves).
pub fn transform_edit(scene: &Scene, node: usize, sel: &SubSelection, tr: &Transform) -> Result<Option<SceneEdit>, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    let world = scene.world_transform(node);
    let moved = moved_positions(&t, world, sel, tr);
    if moved.is_empty() {
        return Ok(None);
    }
    let label = match tr.motion {
        Motion::Translate(_) => "Move vertices",
        Motion::Rotate(_) => "Rotate vertices",
        Motion::Scale(_) => "Scale vertices",
    };
    Ok(scene_edit(scene, node, mi, label, &apply_moves(m, &t, &moved, Channels::of_node(scene, node, m))))
}

/// Undoable edit setting render vertices of node `node` to new mesh-local positions (e.g. a
/// tool that computed them itself). Every render vertex of the same logical vertex moves with
/// the one given (seams never tear); the last entry wins for a logical vertex. Normals of the
/// affected faces are recomputed as for [`transform_edit`].
pub fn set_positions_edit(scene: &Scene, node: usize, positions: &[(u32, [f32; 3])]) -> Result<Option<SceneEdit>, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    let mut moved = BTreeMap::new();
    for &(r, p) in positions {
        let Some(&l) = t.vert_of.get(r as usize) else { return Err(MeshError::Invalid(format!("vertex {r} out of range ({} vertices)", m.positions.len()))) };
        if t.positions[l as usize] != Vec3::from(p) {
            moved.insert(l, Vec3::from(p));
        }
    }
    if moved.is_empty() {
        return Ok(None);
    }
    Ok(scene_edit(scene, node, mi, "Move vertices", &apply_moves(m, &t, &moved, Channels::of_node(scene, node, m))))
}

// ---------------------------------------------------------------- snapping --

/// Round `x` to a multiple of `step` (`step <= 0`: unchanged).
pub fn snap_value(x: f32, step: f32) -> f32 {
    if step > 0.0 {
        (x / step).round() * step
    } else {
        x
    }
}

/// Round every component to the grid.
pub fn snap_grid(v: Vec3, step: f32) -> Vec3 {
    Vec3::new(snap_value(v.x, step), snap_value(v.y, step), snap_value(v.z, step))
}

/// Round an angle (radians) to a multiple of `step_deg` degrees.
pub fn snap_angle(rad: f32, step_deg: f32) -> f32 {
    if step_deg > 0.0 {
        snap_value(rad.to_degrees(), step_deg).to_radians()
    } else {
        rad
    }
}

/// Nearest logical vertex to world point `p` within world `radius`, skipping `exclude`
/// (typically the vertices being dragged). Returns the vertex and its world position.
pub fn nearest_vertex(t: &Topology, world: Mat4, p: Vec3, radius: f32, exclude: &BTreeSet<u32>) -> Option<(u32, Vec3)> {
    let mut best: Option<(u32, Vec3, f32)> = None;
    for (v, q) in t.positions.iter().enumerate() {
        if exclude.contains(&(v as u32)) {
            continue;
        }
        let w = world.transform_point3(*q);
        let d = (w - p).length();
        if d <= radius && best.is_none_or(|b| d < b.2) {
            best = Some((v as u32, w, d));
        }
    }
    best.map(|b| (b.0, b.1))
}
