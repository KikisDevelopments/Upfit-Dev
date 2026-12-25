//! Patch tools: Break vertex, Connect, Fill hole, Bridge.
//!
//! All ids are those of `Topology::for_node` on the scene passed in (logical vertices / edges,
//! face ids = triangle indices). Every function returns ONE undoable edit (compact `MeshEdit`
//! deltas + node-property channels), or `Ok(None)` when nothing changes, or a
//! `MeshError::Invalid` whose text is a plain-language refusal the UI can show.

use std::collections::BTreeSet;

use glam::Vec3;
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use crate::{MeshError, OpOutcome};

/// Break (ZModeler `Modify > Break`): every face using a selected logical vertex gets its own
/// copy of it, in a fresh split group, so the faces can be pulled apart. Positions do not move
/// and every attribute is kept. (Same engine as `ops::split` on a vertex selection.)
pub fn break_vertices(scene: &Scene, node: usize, verts: &BTreeSet<u32>) -> Result<Option<SceneEdit>, MeshError> {
    crate::patch_impl::break_vertices(scene, node, verts)
}

/// Connect (ZModeler `Modify > Connect`): join logical vertices `a` and `b` with a new edge by
/// splitting the face(s) between them. Works when `a` and `b` are corners of one polygon: the
/// triangles of that polygon (triangles of the same material that are coplanar within 1 degree,
/// joined across shared edges, as the edge-loop code reads quads) are re-triangulated so that
/// `a`-`b` is an edge. Refused with a reason when they share no polygon, already share an edge,
/// or the cut would leave a degenerate piece.
pub fn connect_vertices(scene: &Scene, node: usize, a: u32, b: u32) -> Result<Option<OpOutcome>, MeshError> {
    crate::patch_impl::connect_vertices(scene, node, a, b)
}

/// Options of [`fill_hole`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillOptions {
    /// Material of the new faces (None = the material of the faces around the hole, the most
    /// common one).
    pub material: Option<usize>,
    /// Refuse loops whose non-planarity (largest distance of a loop vertex from the best-fit
    /// plane, divided by half the loop's largest width) exceeds this. Default 0.35 (a 30 cm
    /// hole may bulge 5 cm); `f32::INFINITY` = always try (the quality is reported).
    pub max_non_planarity: f32,
    /// Refuse loops with more vertices than this (default 2,000).
    pub max_vertices: usize,
    /// Normals of the new faces: true = smooth with the surrounding surface where the angle is
    /// below 45 degrees (default); false = flat patch (hard border).
    pub smooth: bool,
}

impl Default for FillOptions {
    fn default() -> Self {
        FillOptions { material: None, max_non_planarity: 0.35, max_vertices: 2000, smooth: true }
    }
}

/// How good a fill is.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
pub struct FillQuality {
    pub loops: usize,
    pub loop_vertices: usize,
    pub triangles: usize,
    /// Largest non-planarity of the filled loops (0 = flat; see [`FillOptions`]).
    pub non_planarity: f32,
    /// Smallest triangle corner angle in degrees (slivers < 5).
    pub min_angle_deg: f32,
    /// Triangles whose normal points against the surrounding surface (0 is good).
    pub against_surface: usize,
    /// True when ear clipping failed (self-intersecting projection) and a fan was used.
    pub fan_fallback: bool,
}

/// Result of [`fill_hole`].
#[derive(Debug, Clone)]
pub struct FillOutcome {
    pub outcome: OpOutcome,
    pub quality: FillQuality,
    pub notes: Vec<String>,
}

/// Open boundary loops of `node`'s mesh: each loop is the ordered logical vertices of a hole /
/// open border, in the direction its bordering faces run (a fill runs the other way).
pub fn boundary_loops(scene: &Scene, node: usize) -> Result<Vec<Vec<u32>>, MeshError> {
    crate::patch_impl::boundary_loops(scene, node)
}

/// Fill hole: every open boundary loop touched by `edges` (logical edge ids; a vertex or a
/// single border edge of the loop is enough: pass `edges_of_vertex`) is triangulated by ear
/// clipping in its best-fit plane and closed with new faces wound like the surrounding surface.
/// New corners copy the border vertices' attributes; UVs come from the border (the hole is
/// filled with the texture the border UVs span). One undo step for all loops.
pub fn fill_hole(scene: &Scene, node: usize, edges: &BTreeSet<u32>, opts: &FillOptions) -> Result<Option<FillOutcome>, MeshError> {
    crate::patch_impl::fill_hole(scene, node, edges, opts)
}

/// Options of [`bridge_loops`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BridgeOptions {
    pub material: Option<usize>,
}

/// Bridge two open edge loops (closed boundary loops with the same or different vertex
/// counts) with a band of quads (two triangles each): the loops are matched by nearest start
/// and direction. `loop_a` / `loop_b` are any edges of each loop.
pub fn bridge_loops(scene: &Scene, node: usize, loop_a: &BTreeSet<u32>, loop_b: &BTreeSet<u32>, opts: &BridgeOptions) -> Result<Option<OpOutcome>, MeshError> {
    crate::patch_impl::bridge_loops(scene, node, loop_a, loop_b, opts)
}

/// Best-fit plane (centroid, unit normal by Newell's method) of a closed point loop.
pub fn loop_plane(pts: &[Vec3]) -> (Vec3, Vec3) {
    crate::patch_impl::loop_plane(pts)
}
