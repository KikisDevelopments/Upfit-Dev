//! Align: ZModeler's `Modify > Align` for vertices, and object alignment.
//!
//! Vertex align moves selected logical vertices onto a target (an axis value, a line, a plane)
//! either by the shortest way (nearest point) or along a fixed direction. Object align moves /
//! turns a node onto another node or a face. One undo step each; untouched vertices stay
//! bit-for-bit; normals of the faces around moved vertices are recomputed (same rule as a
//! gizmo move).

use std::collections::BTreeSet;

use glam::Vec3;
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use crate::MeshError;

/// A coordinate axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Axis3 {
    #[default]
    X,
    Y,
    Z,
}

impl Axis3 {
    pub fn unit(self) -> Vec3 {
        match self {
            Axis3::X => Vec3::X,
            Axis3::Y => Vec3::Y,
            Axis3::Z => Vec3::Z,
        }
    }
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Space a target is given in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignSpace {
    /// World coordinates.
    #[default]
    World,
    /// The edited node's own (mesh-local) coordinates.
    Local,
}

/// What to align to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AlignTarget {
    /// `axis` coordinate := `value` (e.g. every selected vertex to world Y = 0.82, or to the
    /// min / max / centre of the selection computed by the caller).
    AxisValue { axis: Axis3, value: f32, space: AlignSpace },
    /// The infinite line through `a` and `b`.
    Line { a: Vec3, b: Vec3, space: AlignSpace },
    /// The plane through `point` with `normal`.
    Plane { point: Vec3, normal: Vec3, space: AlignSpace },
    /// The plane through three points (refused when they are collinear).
    Plane3 { a: Vec3, b: Vec3, c: Vec3, space: AlignSpace },
}

/// How a vertex reaches the target.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AlignProjection {
    /// Shortest way (perpendicular foot on the line / plane; for `AxisValue` the same as
    /// moving along that axis).
    #[default]
    Nearest,
    /// Along this direction (in the target's space): the vertex slides along the direction
    /// until it meets the plane (for a line: the closest approach along the direction). A
    /// vertex whose direction is parallel to the plane is left where it is and reported.
    Along(Vec3),
}

/// Result of [`align_vertices`].
#[derive(Debug, Clone)]
pub struct AlignOutcome {
    pub edit: Option<SceneEdit>,
    pub moved: usize,
    /// Vertices that could not reach the target (direction parallel to the plane).
    pub skipped: usize,
    pub max_distance: f32,
}

/// Align the logical vertices `verts` of `node` to `target` (one undo step).
pub fn align_vertices(scene: &Scene, node: usize, verts: &BTreeSet<u32>, target: &AlignTarget, how: AlignProjection) -> Result<AlignOutcome, MeshError> {
    crate::align_impl::align_vertices(scene, node, verts, target, how)
}

/// What object align changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObjectAlign {
    /// Move the node's origin onto the target's position.
    pub position: bool,
    /// Turn the node's axes onto the target's orientation.
    pub orientation: bool,
}

impl ObjectAlign {
    pub const BOTH: ObjectAlign = ObjectAlign { position: true, orientation: true };
    pub const POSITION: ObjectAlign = ObjectAlign { position: true, orientation: false };
}

/// Align node `node` (its local transform; children follow) to node `other`'s world position /
/// orientation (scale of `node` kept). One undo step; `Ok(None)` when nothing changes. LOD /
/// collision slots are redirected to their compound part (a part moves as one).
pub fn align_object_to_node(scene: &Scene, node: usize, other: usize, what: ObjectAlign) -> Result<Option<SceneEdit>, MeshError> {
    crate::align_impl::align_object_to_node(scene, node, other, what)
}

/// Align node `node` to node `other` per world axis (ZModeler's per-axis align): the node's
/// origin takes `other`'s world X / Y / Z where `position_axes` says so, and its orientation
/// when `orientation`. One undo step; `Ok(None)` when nothing changes.
pub fn align_object_axes(scene: &Scene, node: usize, other: usize, position_axes: [bool; 3], orientation: bool) -> Result<Option<SceneEdit>, MeshError> {
    crate::align_impl::align_object_axes(scene, node, other, position_axes, orientation)
}

/// Align node `node` to face `face` of `other`'s mesh: position = the face centre (plus
/// `offset` metres along the face normal), orientation = `up` axis of the node along the face
/// normal (the other axes turned the least from where they are).
pub fn align_object_to_face(scene: &Scene, node: usize, other: usize, face: u32, up: Axis3, offset: f32, what: ObjectAlign) -> Result<Option<SceneEdit>, MeshError> {
    crate::align_impl::align_object_to_face(scene, node, other, face, up, offset, what)
}
