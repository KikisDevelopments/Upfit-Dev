//! UV editing core: what Upfit needs so a ZModeler user never has to go back to
//! ZModeler to fix stretched textures, map a new part onto an existing texture, or set up the
//! second UV channel used by liveries / dirt. UI-free; the app's UV editor builds on
//! this API.
//!
//! # Model
//! * A **UV channel** is one entry of [`upfit_scene::Mesh::uvs`] (one `[u, v]` per render
//!   vertex). Render vertices are already split wherever ANY attribute differs (UV seams of any
//!   channel, hard normals, colours).
//! * A **UV vertex** ([`UvTopology`]) = the render vertices of ONE logical vertex
//!   ([`crate::Topology::for_node`]: same position within [`crate::LOGICAL_EPS`] and same split
//!   group) whose UV on the channel is the same (within [`UV_EPS`] per component). Render
//!   vertices that differ only in normal / colour / another channel collapse into one UV vertex.
//! * **UV faces** are the mesh triangles (same ids as the 3D face selection). **UV edges** are
//!   unordered pairs of UV vertices used by a triangle side; each knows its logical (3D) edge.
//! * **Islands** are groups of faces connected through shared UV EDGES (two charts touching at a
//!   single point stay separate islands).
//! * A **seam** (UV split) is a logical edge whose faces use different UV edges (the two sides
//!   differ in UV); a **boundary** UV edge has one face. A UV vertex is on a seam when one of its
//!   UV edges is a seam.
//!
//! # Stored state (node properties, follow the geometry through every mesh edit)
//! * **Pins** `upfit.uv.pins.<channel>`: per render vertex run list (1 = pinned). A UV vertex is
//!   pinned when any of its render vertices is. Exporters ignore it.
//! * **Marked seams** `upfit.uv.seams`: per triangle run list of side bits (bit k = side corner k
//!   -> corner k+1 is marked). A logical edge is marked when any adjacent triangle marks it.
//!   Marking a seam does NOT change UVs (zero cost, exports unchanged); unwrap cuts along marked
//!   seams (and, unless `continuous`, along existing UV splits). Seams are per mesh, not per
//!   channel (Blender's convention).
//!
//! # Edits
//! Every operation takes the scene by shared reference and returns a [`UvEdit`] whose `edit` is
//! ONE undoable [`SceneEdit`] (a compact `MeshEdit` + property changes, journal op
//! `Op::MeshEdit`). Positions, normals, colours, light ids and every OTHER UV channel are kept
//! bit-for-bit; render vertices are split where one UV vertex gets different UVs on different
//! faces, and merged where two render vertices become identical in every attribute. Tangents
//! are recomputed (only for the vertices whose UV changed) when the edited channel is 0, the
//! channel the normal map reads on every vehicle shader. Face ids never change.
//!
//! Generated LODs: auto LODs hash the L0 mesh including UVs (`upfit_lod::l0_hash`), so a UV edit
//! on an L0 part marks its auto LODs stale through the existing rule; regenerate them.

pub mod channels;
mod apply;
mod edit_impl;
pub mod layout;
pub mod pack;
mod pack_impl;
pub mod project;
pub mod query;
pub mod topology;
pub mod unwrap;
pub mod lods;
mod unwrap_impl;

pub use apply::with_faces;
pub use channels::{channel_requirements, node_channels, shader_uv, ChannelFinding, ChannelInfo, SamplerUse, ShaderUv, UvRole};
pub mod template;
pub use layout::{layout_png, layout_rgba, layout_svg, LayoutOptions};
pub use pack::{average_island_scale, fit_islands, pack, PackOptions};
pub use project::{project, Projection, ProjectOptions};
pub use query::{clockwise_faces, face_stretch, flipped_faces, island_stats, overlaps, FaceStretch, IslandStats, Overlap, StretchSummary};
pub use topology::{uv_from_3d, uv_to_3d, Island, Sticky, UvElement, UvSelection, UvTopology};
pub use unwrap::{smart_project, unwrap, Distortion, InPlaceFit, SmartOptions, UnwrapMethod, UnwrapOptions, UnwrapPlacement};
pub use query::{stretch_range, Percentiles, StretchRange};
pub use lods::{lod_uvs, LodUvs};

use std::collections::BTreeSet;

use upfit_scene::edit::SceneEdit;

use crate::MeshError;

/// UVs closer than this per component are the same UV (one UV vertex).
pub const UV_EPS: f32 = 1e-6;

/// Node property prefix of per-render-vertex pins; full key = prefix + channel number.
pub const PIN_PROP_PREFIX: &str = "upfit.uv.pins.";

/// Node property of marked seams (per triangle side bits, see module docs).
pub const SEAM_PROP: &str = "upfit.uv.seams";

/// Pin property key of `channel`.
pub fn pin_prop(channel: u8) -> String {
    format!("{PIN_PROP_PREFIX}{channel}")
}

/// Result of a UV operation.
#[derive(Debug, Clone, Default)]
pub struct UvEdit {
    /// The undoable edit; `None` when the operation changes nothing.
    pub edit: Option<SceneEdit>,
    /// Render vertices added by splits.
    pub split_vertices: usize,
    /// Render vertices removed by merges.
    pub merged_vertices: usize,
    /// Render vertices whose tangent was recomputed.
    pub tangents_recomputed: usize,
    /// Distortion of the result (unwrap / projections), when measured.
    pub distortion: Option<Distortion>,
    /// Human-readable notes (refusals of parts of the selection, clamps, ...).
    pub notes: Vec<String>,
}

/// What an edit does to a UV selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UvMotion {
    /// Offset in UV units.
    Translate([f32; 2]),
    /// Counter-clockwise angle in radians (U right, V up as numbers grow).
    Rotate(f32),
    /// Per-axis factor (negative = mirror).
    Scale([f32; 2]),
}

/// Pivot of rotate / scale / mirror.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum UvPivot {
    /// Average of the selected UV vertices.
    #[default]
    SelectionCenter,
    /// Centre of the selection's UV bounding box.
    BoundsCenter,
    /// Each island of the selection about its own bounds centre.
    IndividualOrigins,
    /// A given UV point (the UI's 2D cursor).
    Point([f32; 2]),
}

/// A UV transform (same conventions as `crate::xform::Transform`, in 2D).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvTransform {
    pub motion: UvMotion,
    pub pivot: UvPivot,
}

/// U or V axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UvAxis {
    U,
    V,
}

/// Where [`align`] puts the selected UVs on the chosen axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignMode {
    Min,
    Max,
    #[default]
    Center,
}

/// Pixel snapping target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PixelSnap {
    /// Pixel corners (texel edges).
    #[default]
    Corner,
    /// Pixel centres.
    Center,
}

/// How [`stitch`] joins two islands along shared 3D edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StitchMode {
    /// Move (rotate + scale + translate) the OTHER island so its edge lands on the first
    /// island's edge, then weld (ZModeler's Stitch: charts attach like objects).
    #[default]
    MoveIsland,
    /// Weld the matching UV vertices at their midpoints; nothing else moves.
    Average,
}

/// How a new channel is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChannelInit {
    /// All `(0, 0)`.
    #[default]
    Zero,
    /// A copy of an existing channel.
    CopyOf(u8),
}

// ---------------------------------------------------------------------------------------------
// Channel management

/// Add a UV channel at index `at` (None = append; existing channels at `at..` move up).
pub fn add_channel(scene: &upfit_scene::Scene, node: usize, at: Option<u8>, init: ChannelInit) -> Result<UvEdit, MeshError> {
    edit_impl::add_channel(scene, node, at, init)
}

/// Remove UV channel `channel` (ZModeler's Remove UV); later channels move down. Pins of the
/// channel are dropped, pins of later channels renamed.
pub fn remove_channel(scene: &upfit_scene::Scene, node: usize, channel: u8) -> Result<UvEdit, MeshError> {
    edit_impl::remove_channel(scene, node, channel)
}

/// Copy channel `from` onto channel `to` (`to` may be one past the last channel: it is added).
/// `faces` = only the render vertices of these triangles (None = whole mesh).
pub fn copy_channel(scene: &upfit_scene::Scene, node: usize, from: u8, to: u8, faces: Option<&BTreeSet<u32>>) -> Result<UvEdit, MeshError> {
    edit_impl::copy_channel(scene, node, from, to, faces)
}

// ---------------------------------------------------------------------------------------------
// Seams and pins

/// Logical edges (ids of [`crate::Topology::for_node`]) marked as seams on `node`.
pub fn marked_seams(scene: &upfit_scene::Scene, node: usize) -> Result<BTreeSet<u32>, MeshError> {
    edit_impl::marked_seams(scene, node)
}

/// Mark (`mark = true`) or clear seams on logical edges `edges`.
pub fn mark_seams(scene: &upfit_scene::Scene, node: usize, edges: &BTreeSet<u32>, mark: bool) -> Result<UvEdit, MeshError> {
    edit_impl::mark_seams(scene, node, edges, mark)
}

/// Clear every marked seam of `node`.
pub fn clear_all_seams(scene: &upfit_scene::Scene, node: usize) -> Result<UvEdit, MeshError> {
    edit_impl::clear_all_seams(scene, node)
}

/// Mark the current UV splits (island borders) of `channel` as seams (Blender's Seams from
/// Islands). `replace` = clear other marks first.
pub fn seams_from_islands(scene: &upfit_scene::Scene, node: usize, channel: u8, replace: bool) -> Result<UvEdit, MeshError> {
    edit_impl::seams_from_islands(scene, node, channel, replace)
}

/// Mark seams on edges whose faces meet at more than `angle_deg` (0 = off) and, when
/// `hard_edges`, on the mesh's hard (normal-split) edges and open borders.
pub fn seams_from_angle(scene: &upfit_scene::Scene, node: usize, angle_deg: f32, hard_edges: bool) -> Result<UvEdit, MeshError> {
    edit_impl::seams_from_angle(scene, node, angle_deg, hard_edges)
}

/// Pin (`pin = true`) or unpin UV vertices of `channel`.
pub fn set_pins(scene: &upfit_scene::Scene, node: usize, channel: u8, uv_verts: &BTreeSet<u32>, pin: bool) -> Result<UvEdit, MeshError> {
    edit_impl::set_pins(scene, node, channel, uv_verts, pin)
}

// ---------------------------------------------------------------------------------------------
// Editing (`sel` ids refer to `UvTopology::build(scene, node, channel)` of the same scene)

/// Translate / rotate / scale the selection about a pivot (one undo step).
pub fn transform(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, t: &UvTransform) -> Result<UvEdit, MeshError> {
    edit_impl::transform(scene, node, channel, sel, t)
}

/// Live drag preview: the UV of every UV vertex after `t` (no edit is built).
pub fn preview_transform(topo: &UvTopology, sel: &UvSelection, t: &UvTransform) -> Vec<[f32; 2]> {
    edit_impl::preview_transform(topo, sel, t)
}

/// Set the selected UV vertices to absolute values: per axis `Some(x)` = set, `None` = keep
/// (numeric entry).
pub fn set_uv(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, u: Option<f32>, v: Option<f32>) -> Result<UvEdit, MeshError> {
    edit_impl::set_uv(scene, node, channel, sel, u, v)
}

/// Snap selected UV vertices to the pixel grid of a `texture` (width, height).
pub fn snap_to_pixels(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, texture: [u32; 2], mode: PixelSnap) -> Result<UvEdit, MeshError> {
    edit_impl::snap_to_pixels(scene, node, channel, sel, texture, mode)
}

/// Snap a UV value to a grid of `step` (helper for interactive snapping).
pub fn snap_value(uv: [f32; 2], step: [f32; 2]) -> [f32; 2] {
    [if step[0] > 0.0 { (uv[0] / step[0]).round() * step[0] } else { uv[0] }, if step[1] > 0.0 { (uv[1] / step[1]).round() * step[1] } else { uv[1] }]
}

/// Weld (merge by distance): selected UV vertices of the same logical vertex closer than
/// `distance` in UV get their average UV. With `any_vertex`, also UVs of different logical
/// vertices (Blender's merge by distance) are clustered.
pub fn weld(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, distance: f32, any_vertex: bool) -> Result<UvEdit, MeshError> {
    edit_impl::weld(scene, node, channel, sel, distance, any_vertex)
}

/// Target weld: every selected UV vertex goes to `target`.
pub fn weld_to(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, target: [f32; 2]) -> Result<UvEdit, MeshError> {
    edit_impl::weld_to(scene, node, channel, sel, target)
}

/// Stitch islands along shared 3D edges: the selection's seam edges (or the seam edges between
/// selected UV vertices) are joined. With [`StitchMode::MoveIsland`] the island NOT containing
/// the lowest selected face moves onto the other.
pub fn stitch(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, mode: StitchMode) -> Result<UvEdit, MeshError> {
    edit_impl::stitch(scene, node, channel, sel, mode)
}

/// Split: detach the selected faces from the rest of their island(s) and move them by
/// `offset` (a non-zero offset is required: UV vertices are defined by position, so a split
/// left in place would join again).
pub fn split(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, offset: [f32; 2]) -> Result<UvEdit, MeshError> {
    edit_impl::split(scene, node, channel, sel, offset)
}

/// Mirror (flip) the selection along U or V about a pivot.
pub fn mirror(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, axis: UvAxis, pivot: UvPivot) -> Result<UvEdit, MeshError> {
    edit_impl::transform(scene, node, channel, sel, &UvTransform { motion: UvMotion::Scale(if axis == UvAxis::U { [-1.0, 1.0] } else { [1.0, -1.0] }), pivot })
}

/// Rotate the selection by 90 degrees (exact: no float drift).
pub fn rotate90(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, clockwise: bool, pivot: UvPivot) -> Result<UvEdit, MeshError> {
    edit_impl::rotate90(scene, node, channel, sel, clockwise, pivot)
}

/// Align the selected UVs on `axis` (all get the same U for `UvAxis::U`).
pub fn align(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, axis: UvAxis, mode: AlignMode) -> Result<UvEdit, MeshError> {
    edit_impl::align(scene, node, channel, sel, axis, mode)
}

/// Straighten: put the selected UV vertices on the straight line through the two that are
/// farthest apart (keeps their order along the line).
pub fn straighten(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection) -> Result<UvEdit, MeshError> {
    edit_impl::straighten(scene, node, channel, sel)
}

/// Relax (minimise stretch, cheap): `iterations` of area-weighted smoothing of unpinned,
/// non-border UV vertices of the selection toward the conformal position of their neighbours.
pub fn relax(scene: &upfit_scene::Scene, node: usize, channel: u8, sel: &UvSelection, iterations: u32) -> Result<UvEdit, MeshError> {
    edit_impl::relax(scene, node, channel, sel, iterations)
}

/// Reset: every selected face fills the 0..1 square on its own (Blender's Reset).
pub fn reset_faces(scene: &upfit_scene::Scene, node: usize, channel: u8, faces: &BTreeSet<u32>) -> Result<UvEdit, MeshError> {
    edit_impl::reset_faces(scene, node, channel, faces)
}

#[cfg(test)]
mod tests;
