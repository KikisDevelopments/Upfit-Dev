//! Compound parts: ZModeler's `Convert to Compound` (Structure panel) - the second
//! half of the siren recipe - and the rules for `Convert to Dummy` on a compound.
//!
//! The scene models a part the way the z3d does and the exporter reads it: a
//! [`NodeKind::Compound`](upfit_scene::NodeKind::Compound) node is the bone (name, axes, bone
//! properties); its children with a LOD slot (`Node::lod`) are the geometry: masks 1/2/4/8/16 =
//! L0..L4 drawables, 32 = collision, 0 = property slot. Slot children sit at the part
//! (identity local transform), so all LODs and the collision share the part's axes.
//!
//! [`convert_to_compound`] packages:
//! * a plain **mesh node** `N`: a compound `N` takes its name, axes, parent position, children
//!   and bone properties; the mesh becomes slot L0 `N_L0` (identity transform, mesh-data
//!   properties only);
//! * a **dummy** `D` (the recipe: the dummy made by `Convert to Dummy` with its `D_mesh`
//!   child): `D` becomes the compound in place and its mesh children become slots.
//!
//! Slots: by default the mesh child / the node's own mesh is L0, and mesh children (or
//! siblings) named `<name>_L1`..`_L4` / `<name> [COL]` fill the other slots; or give them
//! explicitly ([`CompoundOptions::slots`], any mesh node, e.g. the lower LODs of the part the
//! siren was copied from). A slot mesh that does not sit at the part's axes is re-expressed in
//! them (geometry stays where it is in the world; refused for a mesh shared with another node).

use upfit_scene::edit::SceneEdit;
use upfit_scene::{LodLevel, Scene};

use crate::MeshError;

/// Options of [`convert_to_compound`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompoundOptions {
    /// Explicit slot assignment (node, level: `L(0..=4)` or `Collision`). Empty = automatic
    /// (module docs).
    pub slots: Vec<(usize, LodLevel)>,
}

/// What [`convert_to_compound`] will do.
#[derive(Debug, Clone, PartialEq)]
pub struct CompoundPlan {
    /// The compound part's index after the edit.
    pub part: usize,
    /// Part name.
    pub name: String,
    /// (node index after the edit, level, new slot name).
    pub slots: Vec<(usize, LodLevel, String)>,
    /// Slot meshes re-expressed in the part's axes.
    pub reexpressed: Vec<usize>,
    pub notes: Vec<String>,
}

/// What [`convert_to_compound`] would do; refusals are errors with the reason.
pub fn plan_compound(scene: &Scene, node: usize, opts: &CompoundOptions) -> Result<CompoundPlan, MeshError> {
    crate::compound_impl::plan(scene, node, opts).map(|(p, _)| p)
}

/// Convert to Compound (one undo step).
pub fn convert_to_compound(scene: &Scene, node: usize, opts: &CompoundOptions) -> Result<SceneEdit, MeshError> {
    crate::compound_impl::plan(scene, node, opts).map(|(_, e)| e)
}
