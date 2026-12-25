//! Mesh operations on a node's sub-selection. Every function returns ONE undoable
//! [`SceneEdit`] (apply it with `History::apply` in the app or `Project::execute_scene_edit` in
//! a project), or `Ok(None)` when there is nothing to do. The scene is never modified here.
//!
//! Common guarantees (see `build` for how):
//! * every attribute of every vertex the operation does not create or move is preserved
//!   bit-for-bit (UV sets, colour sets, tangents, normals), as are material assignments of the
//!   faces it keeps and the per-vertex light ids / per-face collision surfaces in node props;
//! * logical vertices (render vertices split along UV / normal / colour seams) move and weld
//!   together;
//! * winding is consistent: new faces face the same way as the faces they were built from.

use std::collections::{BTreeMap, BTreeSet};

use glam::{Mat4, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use crate::select::SubSelection;
use crate::MeshError;

/// Options of [`delete`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteOptions {
    /// Also remove vertices that the deleted faces leave unused (default true). Vertices that
    /// were already unused before the operation are never touched.
    pub cleanup_unused: bool,
}

impl Default for DeleteOptions {
    fn default() -> Self {
        DeleteOptions { cleanup_unused: true }
    }
}

/// Options of [`detach`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DetachOptions {
    /// Name of the new node (default `<source>_detached`, made unique).
    pub name: Option<String>,
    /// Keep the faces in the source too (= "detach as copy").
    pub keep_original: bool,
}

/// Direction of [`extrude`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExtrudeDirection {
    /// Each island along its average face normal (region extrude; default).
    RegionNormal,
    /// Each vertex along the average normal of its selected faces (inflate-like, keeps
    /// thickness roughly even on curved panels).
    VertexNormals,
    /// A fixed vector in mesh-local space (distance ignored, the vector is the offset).
    Vector(Vec3),
}

/// Options of [`extrude`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtrudeOptions {
    pub distance: f32,
    pub direction: ExtrudeDirection,
}

impl ExtrudeOptions {
    pub fn new(distance: f32, direction: ExtrudeDirection) -> Self {
        ExtrudeOptions { distance, direction }
    }
}

/// Options of [`weld`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeldOptions {
    /// Selected logical vertices closer than this (mesh-local units) are merged.
    pub tolerance: f32,
}

/// A mirror plane (`point` + `normal`), in mesh-local space unless `world` is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub point: Vec3,
    pub normal: Vec3,
    pub world: bool,
}

impl Plane {
    /// The node's local X = 0 plane (left / right mirror of a vehicle part).
    pub const LOCAL_YZ: Plane = Plane { point: Vec3::ZERO, normal: Vec3::X, world: false };

    /// A world-space plane through `point` with normal `normal`.
    pub fn world(point: Vec3, normal: Vec3) -> Plane {
        Plane { point, normal, world: true }
    }

    /// The plane across which `axis` is mirrored, placed by `base` for `node`:
    /// the normal is that axis of the base's frame (local axes for `NodeOrigin` /
    /// `ParentOrigin`, world axes otherwise).
    pub fn across(scene: &Scene, node: usize, axis: MirrorAxis, base: PlaneBase) -> Plane {
        let e = axis.unit();
        match base {
            PlaneBase::NodeOrigin => Plane { point: Vec3::ZERO, normal: e, world: false },
            PlaneBase::World => Plane::world(Vec3::ZERO, e),
            PlaneBase::WorldAt(p) => Plane::world(p, e),
            PlaneBase::ParentOrigin => {
                let pw = scene.nodes.get(node).and_then(|n| n.parent).map(|p| scene.world_transform(p)).unwrap_or(Mat4::IDENTITY);
                Plane::world(pw.transform_point3(Vec3::ZERO), pw.transform_vector3(e).normalize_or(e))
            }
        }
    }
}

/// Mirror axis: the plane's normal (X = mirror left / right in GTA and ZModeler).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MirrorAxis {
    #[default]
    X,
    Y,
    Z,
}

impl MirrorAxis {
    pub fn unit(self) -> Vec3 {
        match self {
            MirrorAxis::X => Vec3::X,
            MirrorAxis::Y => Vec3::Y,
            MirrorAxis::Z => Vec3::Z,
        }
    }
}

/// Where a mirror plane sits ([`Plane::across`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum PlaneBase {
    /// Through the node's own origin, in its local axes (the behaviour in older versions).
    #[default]
    NodeOrigin,
    /// Through the world origin, world axes (the car's centre line for X).
    World,
    /// Through a world point (the pivot helper, the selection centre), world axes
    /// (ZModeler's "Base to pivot").
    WorldAt(Vec3),
    /// Through the parent's origin, in the parent's axes.
    ParentOrigin,
}

/// Result of [`extrude_preview`]: the node's mesh as it would be after the extrude.
#[derive(Debug, Clone)]
pub struct ExtrudePreview {
    /// Whole mesh after the extrude (same node-local space as the scene mesh).
    pub mesh: upfit_scene::Mesh,
    /// The lifted (cap) faces in `mesh`.
    pub faces_after: BTreeSet<u32>,
}

/// Compute an extrude WITHOUT making an edit (drag-handle preview): what
/// [`extrude`] with the same options would produce. Cheap enough to call every frame on a
/// part-sized mesh; commit with [`extrude`] on release.
pub fn extrude_preview(scene: &Scene, node: usize, sel: &SubSelection, opts: ExtrudeOptions) -> Result<Option<ExtrudePreview>, MeshError> {
    crate::ops_impl::extrude_preview(scene, node, sel, opts)
}

/// Options for the UVs of extrude side walls ([`ExtrudeOptions`] keeps the default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SideUvs {
    /// Unroll the wall from the border: the top row keeps the cap's border UVs, the bottom row
    /// is offset perpendicular to the border edge in UV space by the wall height at the border
    /// edge's texel density (texture continues off the cap without smearing; default).
    #[default]
    Unroll,
    /// Both rows repeat the border UVs (the texture smears along the wall).
    Stretch,
}

/// Options of [`mirror`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MirrorOptions {
    pub plane: Plane,
    /// Mirror a copy of the selected faces (true, default) or the selection itself in place.
    pub copy: bool,
    /// After mirroring a copy, weld copy vertices lying on the plane to the originals within this
    /// distance (None = leave the seam open).
    pub weld_seam: Option<f32>,
}

/// Options of [`recalc_normals`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecalcOptions {
    /// Faces meeting at an edge sharper than this (degrees between face normals) get a hard
    /// edge; below it they are smoothed. 180 = all smooth, 0 = all flat.
    pub angle_deg: f32,
    pub weighting: crate::normals::Weighting,
}

impl Default for RecalcOptions {
    fn default() -> Self {
        RecalcOptions { angle_deg: 45.0, weighting: crate::normals::Weighting::Angle }
    }
}

/// Delete the selected faces (face selection), or every face using a selected vertex (vertex
/// selection) / edge (edge selection).
pub fn delete(scene: &Scene, node: usize, sel: &SubSelection, opts: DeleteOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::delete(scene, node, sel, opts)
}

/// Move the selected faces into a NEW mesh node (sibling of `node`, same parent, transform, LOD
/// slot and materials; node props `upfit.vertex_ids` / `upfit.col_surfaces` split along).
pub fn detach(scene: &Scene, node: usize, sel: &SubSelection, opts: &DetachOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::detach(scene, node, sel, opts)
}

/// Merge mesh node `other` into `node`: its geometry is transformed into `node`'s space, faces
/// keep their materials (sub-meshes using the same material are merged), and `other` (a leaf
/// with its own mesh) is removed. Missing UV / colour sets are filled (UV 0,0 / white), extra
/// ones dropped, so `node`'s vertex layout never changes.
pub fn attach(scene: &Scene, node: usize, other: usize) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::attach(scene, node, other)
}

/// Copy the selected faces in place (new vertices, same positions and attributes) — move them
/// afterwards with a transform. The new faces are the selection afterwards: see
/// [`OpOutcome`] / [`duplicate_with_outcome`].
pub fn duplicate(scene: &Scene, node: usize, sel: &SubSelection) -> Result<Option<SceneEdit>, MeshError> {
    Ok(duplicate_with_outcome(scene, node, sel)?.map(|o| o.edit))
}

/// Extrude the selected faces: the region is lifted along `direction` and joined to the rest by
/// side quads (two triangles each) along the region border. Side faces take the material of the
/// face they rise from; their UVs stretch the border UVs along the side (the border edge's UVs
/// at both rows, so textures smear rather than tear), normals are flat per side.
pub fn extrude(scene: &Scene, node: usize, sel: &SubSelection, opts: ExtrudeOptions) -> Result<Option<SceneEdit>, MeshError> {
    Ok(extrude_with_outcome(scene, node, sel, opts)?.map(|o| o.edit))
}

/// Weld selected logical vertices closer than `tolerance` (each cluster goes to its centre).
/// Render vertices are only merged where every attribute matches, so UV seams survive;
/// triangles that collapse are removed.
pub fn weld(scene: &Scene, node: usize, sel: &SubSelection, opts: WeldOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::weld(scene, node, sel, opts)
}

/// Target weld: move logical vertex `from` onto logical vertex `onto` and merge them.
pub fn weld_target(scene: &Scene, node: usize, from: u32, onto: u32) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::weld_target(scene, node, from, onto)
}

/// Split / unweld: every selected logical vertex gets its own render vertex per face using it,
/// so its faces can be pulled apart (faces of a face selection are split off as a group).
pub fn split(scene: &Scene, node: usize, sel: &SubSelection) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::split(scene, node, sel)
}

/// Flip the selected faces: winding reversed and their vertices' normals (and tangent
/// handedness) negated. Vertices shared with unselected faces are split first so those keep
/// their shading.
pub fn flip(scene: &Scene, node: usize, sel: &SubSelection) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::flip(scene, node, sel)
}

/// Recalculate normals of the selected faces (empty selection = whole mesh) from geometry:
/// smooth across edges flatter than `angle_deg`, hard (split vertices) across sharper ones.
pub fn recalc_normals(scene: &Scene, node: usize, sel: &SubSelection, opts: RecalcOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::recalc_normals(scene, node, sel, opts)
}

/// Make the selected edges hard (split shading) or soft (shared normal).
pub fn set_edge_hardness(scene: &Scene, node: usize, sel: &SubSelection, hard: bool) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::set_edge_hardness(scene, node, sel, hard)
}

/// Mirror the selected faces across a plane (copy or in place). Winding is reversed so the
/// mirrored faces face outwards; normals and tangents are mirrored.
pub fn mirror(scene: &Scene, node: usize, sel: &SubSelection, opts: MirrorOptions) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::mirror(scene, node, sel, opts)
}

/// Collapse: merge each connected group of selected logical vertices into one at its centre
/// (ZModeler "Collapse" / Blender "Merge at centre"); collapsed triangles are removed.
pub fn collapse(scene: &Scene, node: usize, sel: &SubSelection) -> Result<Option<SceneEdit>, MeshError> {
    crate::ops_impl::collapse(scene, node, sel)
}

/// Bevel / chamfer: NOT IMPLEMENTED (stretch goal).
pub fn bevel(_scene: &Scene, _node: usize, _sel: &SubSelection, _width: f32) -> Result<Option<SceneEdit>, MeshError> {
    Err(MeshError::NotImplemented("bevel"))
}

/// Knife / cut: NOT IMPLEMENTED (stretch goal).
pub fn knife(_scene: &Scene, _node: usize, _a: Vec3, _b: Vec3, _view: Mat4) -> Result<Option<SceneEdit>, MeshError> {
    Err(MeshError::NotImplemented("knife"))
}

/// An edit plus what the UI should select afterwards (in the numbering of the mesh AFTER the
/// edit is applied).
#[derive(Debug, Clone)]
pub struct OpOutcome {
    pub edit: SceneEdit,
    /// Faces (triangle ids) to select afterwards, e.g. the duplicated / extruded faces.
    pub faces_after: BTreeSet<u32>,
    /// For node-creating operations (detach): the new node's index after the edit.
    pub new_node: Option<usize>,
    /// Old -> new triangle ids of the edited node's mesh: keeps a face selection
    /// across an operation that renumbers faces. `None` when no face moved.
    pub face_map: Option<upfit_scene::changes::FaceMap>,
}

impl OpOutcome {
    /// Fill [`OpOutcome::face_map`] for `node`'s mesh from the edit (scene = before the edit).
    pub(crate) fn with_face_map(mut self, scene: &Scene, node: usize) -> Self {
        let Some(mi) = scene.nodes.get(node).and_then(|n| n.mesh) else { return self };
        let ch = self.edit.changes(scene);
        let after = ch.mesh_map.as_ref().map_or(Some(mi), |m| m.get(mi).copied().flatten());
        self.face_map = after.and_then(|a| ch.face_maps.into_iter().find(|f| f.mesh == a));
        self
    }
}

/// Old -> new face ids of `node`'s mesh for an edit made by any operation here (`scene` = the
/// scene BEFORE the edit). `None` when the faces keep their ids.
pub fn face_map(scene: &Scene, edit: &SceneEdit, node: usize) -> Option<upfit_scene::changes::FaceMap> {
    OpOutcome { edit: edit.clone(), faces_after: BTreeSet::new(), new_node: None, face_map: None }.with_face_map(scene, node).face_map
}

/// [`duplicate`] returning the new faces.
pub fn duplicate_with_outcome(scene: &Scene, node: usize, sel: &SubSelection) -> Result<Option<OpOutcome>, MeshError> {
    Ok(crate::ops_impl::duplicate(scene, node, sel)?.map(|o| o.with_face_map(scene, node)))
}

/// [`extrude`] returning the lifted (cap) faces.
pub fn extrude_with_outcome(scene: &Scene, node: usize, sel: &SubSelection, opts: ExtrudeOptions) -> Result<Option<OpOutcome>, MeshError> {
    Ok(crate::ops_impl::extrude(scene, node, sel, opts)?.map(|o| o.with_face_map(scene, node)))
}

/// [`extrude_with_outcome`] with an explicit side-wall UV rule ([`extrude`] uses
/// [`SideUvs::default`]).
pub fn extrude_with_uvs(scene: &Scene, node: usize, sel: &SubSelection, opts: ExtrudeOptions, side: SideUvs) -> Result<Option<OpOutcome>, MeshError> {
    Ok(crate::ops_impl::extrude_uv(scene, node, sel, opts, side)?.map(|o| o.with_face_map(scene, node)))
}

/// [`detach`] returning the new node index.
pub fn detach_with_outcome(scene: &Scene, node: usize, sel: &SubSelection, opts: &DetachOptions) -> Result<Option<OpOutcome>, MeshError> {
    Ok(crate::ops_impl::detach_outcome(scene, node, sel, opts)?.map(|o| o.with_face_map(scene, node)))
}

/// Statistics for `upfit-cli mesh info` and the UI status bar.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct MeshInfo {
    pub node: usize,
    pub name: String,
    pub mesh: usize,
    pub render_vertices: usize,
    pub logical_vertices: usize,
    pub edges: usize,
    pub faces: usize,
    pub border_edges: usize,
    pub non_manifold_edges: usize,
    pub hard_edges: usize,
    pub degenerate_faces: usize,
    pub submeshes: usize,
    pub uv_sets: usize,
    pub color_sets: usize,
    pub has_normals: bool,
    pub has_tangents: bool,
    /// Other nodes sharing this mesh (edits change them too).
    pub shared_with: Vec<usize>,
    /// Faces per material index.
    pub faces_per_material: BTreeMap<usize, usize>,
}

/// Mesh statistics of a node.
pub fn info(scene: &Scene, node: usize) -> Result<MeshInfo, MeshError> {
    crate::ops_impl::info(scene, node)
}
