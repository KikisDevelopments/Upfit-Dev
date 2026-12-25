//! Local axis (object pivot) tools: move / rotate / centre / reset / copy a node's
//! own axes WITHOUT moving its geometry, ZModeler's `Local Axes` branch (`Center to Object`,
//! `Copy`, `Reset to World`, `Reset to Parent`) plus Exact Transform's "local axes only" mode.
//!
//! Every function returns ONE undoable [`SceneEdit`] (a `Batch` labelled `Local axis: ...`) or
//! `Ok(None)` when the axes are already there. The scene is never modified here. What the edit
//! does, for a node `N` whose world axes go from `W0` to `W1`:
//!
//! * `N.local` becomes `parent_world^-1 * W1`;
//! * `N`'s own mesh and the meshes of its LOD / collision slot children (compound parts) are
//!   re-expressed in the new axes (`D = W1^-1 * W0`: positions, normals by the inverse
//!   transpose, tangents with their handedness) so the world-space geometry stays where it was;
//!   the journal stores the matrix and only the few vertices whose undo would not round-trip
//!   bit-exactly (`upfit_scene::edit_axis::AffineStep`), not the mesh;
//! * every other child keeps its world transform (its local is compensated);
//! * the hinge rule: the joint pivot is the node origin, so moving the axes moves
//!   the hinge point (that is what the tool is for). When the axes ROTATE, the opening axis is
//!   kept in world space where it lines up with one of the new axes ([`HingeRule::KeepWorldHinge`],
//!   default) and `upfit.joint` is rewritten to that axis; [`HingeRule::FollowAxes`] keeps the
//!   joint text, so the hinge turns with the axes (ZModeler's behaviour: its `RotX/RotY/RotZ`
//!   limits are per local axis).
//!
//! The axes of a LOD slot child (`bonnet_L0`, `bonnet [COL]`) belong to its part: the edit is
//! redirected to the compound ([`axis_owner`]) and every slot mesh is compensated together, so
//! L0..L4 and the collision stay aligned. A mesh shared with a node outside that set is refused
//! (moving its data would move the other user).

use glam::{Mat4, Quat, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use crate::select::SubSelection;
use crate::xform::Axes;
use crate::MeshError;

/// How a centre of geometry is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CenterMode {
    /// Centre of the axis-aligned bounding box, measured in the node's CURRENT axes (default;
    /// matches ZModeler's `Center to Object`, which the siren recipe describes as "its own
    /// volumetric centre").
    #[default]
    BoundsCenter,
    /// Average of the vertex positions (weighted by vertex count, so dense areas pull it).
    VertexAverage,
}

/// What happens to a hinge (`upfit.joint`) when the axes rotate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HingeRule {
    /// Keep the opening axis in world space when it lines up (within 0.1 degree) with one of the
    /// new axes: `upfit.joint` is rewritten to that axis (limits negated / swapped if the axis
    /// now points the other way). When it lines up with none, the joint is left as it is and
    /// the plan says so in its notes.
    #[default]
    KeepWorldHinge,
    /// Leave `upfit.joint` untouched: the hinge axis turns with the node's axes.
    FollowAxes,
}

/// Options shared by every axis edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AxisOptions {
    pub hinge: HingeRule,
}

/// What [`reset_axis_to_world`] resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AxisReset {
    /// Orientation (and scale) only: axes parallel to the world, origin stays.
    Orientation,
    /// Origin at the world origin AND world orientation (ZModeler `Reset to World`; default).
    #[default]
    Full,
}

/// An explicit move of the axes (Exact Transform with "local axes only").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisDelta {
    pub translate: Vec3,
    pub rotate: Quat,
    /// `Local`: translate / rotate in the node's current axes, rotation about its origin;
    /// `World`: world-space offset, rotation about the node origin with world-space axes.
    pub space: Axes,
}

/// What an axis edit will do (for a confirmation line in the UI and for tests).
#[derive(Debug, Clone, PartialEq)]
pub struct AxisPlan {
    /// Node whose axes change (a LOD / collision slot child is redirected to its part).
    pub owner: usize,
    /// World axes before / after.
    pub from_world: Mat4,
    pub to_world: Mat4,
    /// New local transform of `owner`.
    pub to_local: Mat4,
    /// Compensated meshes: (mesh index, nodes using it).
    pub meshes: Vec<(usize, Vec<usize>)>,
    /// Children whose local transform is compensated (they keep their world transform).
    pub children: Vec<usize>,
    /// `upfit.joint` text before / after when the hinge rule rewrites it.
    pub joint: Option<(Option<String>, String)>,
    /// Plain-language consequences ("siren1 light source moves 0.12 m", "hinge follows ...").
    pub notes: Vec<String>,
}

/// Node that owns the axes of `node`: its compound part for a LOD / collision slot child,
/// else the node itself.
pub fn axis_owner(scene: &Scene, node: usize) -> usize {
    crate::axis_impl::axis_owner(scene, node)
}

/// Current world axes of [`axis_owner`]`(node)`.
pub fn axis_world(scene: &Scene, node: usize) -> Mat4 {
    scene.world_transform(axis_owner(scene, node))
}

/// Centre of the geometry the axes carry (the owner's mesh and its L0 slot children; not the
/// lower LODs or collision), in world space. `None` when there is no geometry.
pub fn geometry_center(scene: &Scene, node: usize, mode: CenterMode) -> Option<Vec3> {
    crate::axis_impl::geometry_center(scene, node, mode)
}

/// What [`set_axis`] would do; refusals are errors with the reason.
pub fn plan_axis(scene: &Scene, node: usize, to_world: Mat4, opts: AxisOptions) -> Result<AxisPlan, MeshError> {
    crate::axis_impl::plan_axis(scene, node, to_world, opts)
}

/// Put the axes of `node` (its owner) at world transform `to_world`, geometry and children
/// staying where they are in the world.
pub fn set_axis(scene: &Scene, node: usize, to_world: Mat4, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::set_axis(scene, node, to_world, opts, None)
}

/// As [`set_axis`] with the verb of the undo label (`Local axis: <verb> <node>`), for tools
/// that compute the target themselves (the CLI, a numeric dialog).
pub fn set_axis_labeled(scene: &Scene, node: usize, to_world: Mat4, opts: AxisOptions, verb: &str) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::set_axis(scene, node, to_world, opts, Some(verb))
}

/// As [`set_axis`] with a new LOCAL transform (relative to the parent).
pub fn set_axis_local(scene: &Scene, node: usize, to_local: Mat4, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    let o = axis_owner(scene, node);
    let pw = scene.nodes[o].parent.map(|p| scene.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    crate::axis_impl::set_axis(scene, o, pw * to_local, opts, Some("Set"))
}

/// Centre to Object: origin to the centre of the geometry, orientation kept.
pub fn center_axis(scene: &Scene, node: usize, mode: CenterMode, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::center_axis(scene, node, mode, opts)
}

/// Origin to the centre (bounding box in the node's axes) of a sub-selection of `node`'s mesh.
pub fn center_axis_on(scene: &Scene, node: usize, sel: &SubSelection, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::center_axis_on(scene, node, sel, opts)
}

/// Origin to a world point (the pivot helper, a picked vertex, the 3D cursor), orientation kept.
pub fn axis_to_point(scene: &Scene, node: usize, world_point: Vec3, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::axis_to_point(scene, node, world_point, opts)
}

/// Reset to World: axes parallel to the world (`Orientation`), or world origin + orientation
/// (`Full`).
pub fn reset_axis_to_world(scene: &Scene, node: usize, what: AxisReset, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::reset_axis_to_world(scene, node, what, opts)
}

/// Reset to Parent: axes equal to the parent's (local = identity).
pub fn reset_axis_to_parent(scene: &Scene, node: usize, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::reset_axis_to_parent(scene, node, opts)
}

/// Copy: axes equal to node `from`'s world axes.
pub fn copy_axis_from(scene: &Scene, node: usize, from: usize, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::copy_axis_from(scene, node, from, opts)
}

/// Move / rotate the axes by a delta (Exact Transform, "local axes only").
pub fn move_axis(scene: &Scene, node: usize, delta: AxisDelta, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::axis_impl::move_axis(scene, node, delta, opts)
}

/// What [`convert_to_dummy`] does with the geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DummyMesh {
    /// The mesh moves into a child node `<name>_mesh` under the new dummy (default: step 5 + 8
    /// of the siren recipe in one go; the light source is the dummy).
    #[default]
    KeepAsChild,
    /// The mesh node is removed (the recipe's step 5 on a COPY of the lens mesh).
    Discard,
}

/// Convert to Dummy: an empty helper takes the node's name, axes, parent slot, children and bone
/// properties (`upfit.bone_*`, `upfit.light_id`, `upfit.joint`, `upfit.extra_flags`, ZModeler
/// options); the geometry is kept as a child or discarded. One undo step.
///
/// On a COMPOUND part the part node itself becomes the dummy (same index, name,
/// axes, properties); its L0..L4 slots become plain mesh children `<part>_L0`..`_L4` (the
/// exporter takes the level from that suffix and draws them on the dummy's bone) and its
/// collision slot `<part> [COL]`; `Discard` removes the slot meshes instead. Refused when the
/// part has property / effect slots (no dummy equivalent).
pub fn convert_to_dummy(scene: &Scene, node: usize, mesh: DummyMesh) -> Result<SceneEdit, MeshError> {
    crate::axis_impl::convert_to_dummy(scene, node, mesh)
}
