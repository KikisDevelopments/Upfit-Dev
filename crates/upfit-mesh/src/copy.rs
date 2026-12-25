//! Copy objects: ZModeler's `Create > Copy` (options `With children`, `Instance`)
//! and the object-level `Mirror` tool (`Mirror Geometry`, `Mirror Matrix`, `Affect Children`,
//! `Base to pivot`), plus the combination "mirrored copy" in one undo step.
//!
//! Every function returns ONE undoable [`SceneEdit`] built from existing journaled edits
//! (LOD-node inserts for mesh nodes, rig inserts for helpers, property and transform changes),
//! so undo / redo / crash replay / save-reopen are exact and no new journal op is needed. The
//! scene is never modified here.
//!
//! # What a copy contains
//! * The node (and with [`CopyOptions::with_children`] its whole subtree, in the same child
//!   order). A compound part ALWAYS travels with its LOD / collision slots (L0..L4, `[COL]`,
//!   property slots): a part is one thing in game. Copying a slot child (`bonnet_L0`) copies its
//!   part.
//! * Placement: the copy keeps the original's world transform (also under another parent), then
//!   [`CopyOptions::offset`] (world units) is added; a mirror is applied before the offset.
//! * Geometry: a deep copy (new mesh with identical data; project blobs are content-addressed,
//!   so an unmirrored deep copy costs no new mesh file), or [`CopyMesh::Instance`] (the copy
//!   points at the same mesh; see its docs for when that is refused).
//! * Materials are shared, never duplicated. Textures are untouched.
//! * Node properties are copied: joints, light ids, extra flags, ZModeler options, per-vertex
//!   ids, collision surfaces, split groups, auto-LOD markers. Exceptions: an explicit bone tag
//!   override (`upfit.bone_tag`) is dropped (two bones must not share a tag; the tag is derived
//!   from the new name); a joint that the original only had because of its NAME (vanilla
//!   default for `door_dside_f`) is written explicitly so the copy still opens the same way.
//! * Document properties (siren setting, add-on data, library credits, metadata) are not
//!   changed: see [`CopyOutcome::notes`] for what that means for the copy.
//!
//! # Names (see [`copy_name`])
//! GTA bone names must be unique: the exporter merges nodes whose bone names are equal into ONE
//! bone. A copy therefore never reuses a name, compared the way the exporter compares bones
//! (case-insensitive, LOD suffix `_L0`..`_L4` and `[ ]` ignored). The [`CopyNaming::Auto`] rule:
//! 1. an explicit [`CopyOptions::name`] for the top node (refused when taken);
//! 2. mirrored copies take the left / right counterpart (`door_dside_f` -> `door_pside_f`,
//!    `window_lf` -> `window_rf`) when it is free;
//! 3. a name ending in a number steps to the next free number with the same stem (`siren1` ->
//!    `siren2`, `extra_1` -> `extra_2`, `wheel_lm1` -> `wheel_lm2`): a copied siren / extra
//!    must become a new numbered bone to do anything in game;
//! 4. anything else gets `_copy`, `_copy2`, ... (`bonnet` -> `bonnet_copy`).
//!
//! Children and slots whose name starts with the original top node's name are renamed by
//! replacing that prefix (`bonnet_L0` -> `bonnet_copy_L0`, `siren1_mesh` -> `siren2_mesh`);
//! other children follow the rule on their own. LOD suffixes and `[COL]` are kept.
//! [`CopyNaming::Suffix`] skips steps 2-3. A generated name that is a GTA bone name
//! (`siren2`, `door_pside_f`) makes the copy THAT bone in game; the outcome's notes say so.

use glam::Vec3;
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use crate::ops::{MirrorAxis, PlaneBase};
use crate::MeshError;

/// How the copy's geometry relates to the original's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CopyMesh {
    /// New mesh with identical data (default).
    #[default]
    Deep,
    /// Linked copy (ZModeler `Instance`): the copy uses the SAME mesh. Editing either edits
    /// both, and the local-axis tools and auto-LOD refuse shared meshes. The exporter writes
    /// each user as its own part, so the package is correct. Refused together with a
    /// geometry mirror (a mirrored shape needs its own data).
    Instance,
}

/// Naming rule for copies (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CopyNaming {
    /// Counterpart / next number / `_copy` (default).
    #[default]
    Auto,
    /// Always `<name><suffix>` (made unique with a number: `_copy`, `_copy2`, ...).
    Suffix(String),
}

/// Where the copy goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CopyParent {
    /// Same parent as the original (default). A mirrored copy goes under the left / right
    /// counterpart of the parent when that exists (`window_lf` under `door_dside_f` ->
    /// `window_rf` under `door_pside_f`), like `edit_rig::mirror_node`.
    #[default]
    Same,
    /// Under this node (index in the scene before the copy).
    Node(usize),
    /// Top level.
    TopLevel,
}

/// An object-level mirror (ZModeler's `Mirror` tool at object level).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MirrorSpec {
    /// Mirror axis = the plane's normal (X = left / right).
    pub axis: MirrorAxis,
    /// Where the plane sits: `World` (the car's centre line for X; default), `WorldAt(p)`
    /// (ZModeler's `Base to pivot`), `NodeOrigin` (through the node's own origin, its axes),
    /// `ParentOrigin`.
    pub base: PlaneBase,
    /// `Mirror Geometry`: the shape is reflected (vertex data, winding reversed so faces still
    /// face outwards, normals and tangents mirrored).
    pub geometry: bool,
    /// `Mirror Matrix`: the node's axes go to their mirror position / orientation. Bones must
    /// stay proper rotations, so the node's frame is mirrored and then one local axis (the one
    /// closest to the plane normal) is turned back; with `geometry` off the shape therefore
    /// arrives unreflected (right for symmetric parts: lamps, wheels, lightbar modules).
    pub matrix: bool,
    /// `Affect Children`: mirror the whole subtree (each child mirrored the same way). Off:
    /// children keep their world placement.
    pub affect_children: bool,
}

impl Default for MirrorSpec {
    fn default() -> Self {
        MirrorSpec { axis: MirrorAxis::X, base: PlaneBase::World, geometry: true, matrix: true, affect_children: true }
    }
}

/// Options of [`copy_node`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CopyOptions {
    /// Copy the whole subtree (ZModeler `With children`). Slots of a compound part are always
    /// copied.
    pub with_children: bool,
    pub parent: CopyParent,
    /// World-space offset added after placement (and after a mirror).
    pub offset: Vec3,
    /// Name of the top copy (rename on copy); `None` = [`CopyOptions::naming`].
    pub name: Option<String>,
    pub naming: CopyNaming,
    pub mesh: CopyMesh,
    /// Mirror the copy (one undo step "mirrored copy").
    pub mirror: Option<MirrorSpec>,
}

/// Result of [`copy_node`]: the edit plus what the UI needs to select and refresh.
#[derive(Debug, Clone)]
pub struct CopyOutcome {
    pub edit: SceneEdit,
    /// Index of the top copy AFTER the edit is applied.
    pub top: usize,
    /// (original node, copy) for every copied node, copy indices after the edit, pre-order.
    pub nodes: Vec<(usize, usize)>,
    /// Meshes the copy created (indices after the edit); empty for instances.
    pub meshes_added: Vec<usize>,
    /// (original name, copy name) for every copied node.
    pub names: Vec<(String, String)>,
    /// Plain-language consequences (game bone names reached, siren rows, add-on data, joints
    /// rewritten, tags dropped, instance sharing).
    pub notes: Vec<String>,
}

/// Copy `node` (one undo step). A LOD / collision slot child is redirected to its part.
pub fn copy_node(scene: &Scene, node: usize, opts: &CopyOptions) -> Result<CopyOutcome, MeshError> {
    crate::copy_impl::copy_node(scene, node, opts)
}

/// [`copy_node`] with a mirror (default [`MirrorSpec`] when `opts.mirror` is `None`): the
/// right-hand part from a left-hand one, children and names included, in one undo step.
pub fn mirrored_copy(scene: &Scene, node: usize, opts: &CopyOptions) -> Result<CopyOutcome, MeshError> {
    let mut o = opts.clone();
    o.mirror.get_or_insert_with(MirrorSpec::default);
    crate::copy_impl::copy_node(scene, node, &o)
}

/// Mirror `node` in place (no copy): geometry and / or axes, optionally its children. One undo
/// step; `Ok(None)` when both `geometry` and `matrix` are off.
pub fn mirror_object(scene: &Scene, node: usize, spec: &MirrorSpec) -> Result<Option<SceneEdit>, MeshError> {
    crate::copy_impl::mirror_object(scene, node, spec)
}

/// The name a copy of `name` would get in `scene` (preview for the UI; the [`copy_node`] rule).
pub fn copy_name(scene: &Scene, name: &str, mirrored: bool, naming: &CopyNaming) -> String {
    crate::copy_impl::copy_name(scene, name, mirrored, naming)
}
