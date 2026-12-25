//! Undoable operations.
//!
//! Every op carries both the old and the new value, so [`Op::invert`] is a
//! pure function and the journal alone is enough to rebuild the undo/redo
//! stacks after a crash. Ops address nodes by stable [`NodeId`], never by
//! index. Applying an op checks its preconditions (e.g. a `Rename` expects
//! the current name to equal `from`), so a journal that diverged from the
//! scene is detected instead of silently corrupting it.
//!
//! Extending: add a variant (serde tag `"op"`, snake_case), give it an
//! inverse in [`Op::invert`] and an arm in `Project::apply_op`. Old journals
//! stay readable; a journal containing an unknown op stops replay at that
//! entry (reported, the scene stays at the last good state).

use crate::doc::{Mat16, MaterialDoc, MeshDoc, NodeDoc, NodeId, TextureDoc};
use serde::{Deserialize, Serialize};

/// A detached subtree (for delete/restore): pre-order nodes, first = root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subtree {
    /// Parent of the subtree root (None = scene root).
    pub parent: Option<NodeId>,
    /// Position of the root in the parent's children (or the roots).
    pub index: usize,
    pub nodes: Vec<NodeDoc>,
}

impl Subtree {
    pub fn root(&self) -> NodeId {
        self.nodes[0].id
    }
}

/// Assets + nodes added by one import. Meshes/materials/textures are
/// appended at `*_base` (the scene's lengths before the import); node docs
/// reference them by absolute index. Mesh/texture data lives in blobs that
/// are written when the import happens, so the journal line stays small and
/// replay/redo can reload them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportFragment {
    pub source_name: String,
    pub mesh_base: usize,
    pub meshes: Vec<MeshDoc>,
    pub material_base: usize,
    pub materials: Vec<MaterialDoc>,
    pub texture_base: usize,
    pub textures: Vec<TextureDoc>,
    pub subtrees: Vec<Subtree>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Move faces of a mesh to another material's sub-mesh (per-polygon material assign).
    /// Compact: face ranges + both sub-mesh layouts; the index buffer is re-ordered
    /// deterministically (see `upfit_scene::edit_faces`), so the line stays small.
    SetFaceMaterial { edit: Box<upfit_scene::edit_faces::FaceMaterialEdit> },
    Rename {
        node: NodeId,
        from: String,
        to: String,
    },
    SetTransform {
        node: NodeId,
        from: Mat16,
        to: Mat16,
    },
    /// Set (`to: Some`), add (`from: None`) or remove (`to: None`) a shader
    /// parameter; `position` is its index in `Material::params`.
    SetMaterialParam {
        material: usize,
        name: String,
        position: usize,
        from: Option<String>,
        to: Option<String>,
    },
    /// Move a node (local transform unchanged; combine with SetTransform in
    /// a Batch to keep the world transform).
    Reparent {
        node: NodeId,
        from_parent: Option<NodeId>,
        from_index: usize,
        to_parent: Option<NodeId>,
        to_index: usize,
    },
    /// Remove a subtree (meshes stay in the scene so Restore is exact).
    DeleteNode { subtree: Subtree },
    /// Re-insert a subtree removed by DeleteNode.
    RestoreNode { subtree: Subtree },
    /// Append meshes/materials/textures (data in content-addressed blobs) and
    /// insert node subtrees. Produced by `Project::import_scene`.
    Import { fragment: Box<ImportFragment> },
    /// Inverse of Import (removes the subtrees, truncates appended assets).
    Unimport { fragment: Box<ImportFragment> },
    /// Several ops as one undo step.
    Batch { label: String, ops: Vec<Op> },
    /// Replace a whole material (Materials editor: name, shader, parameter block, preset).
    SetMaterial { material: usize, from: Box<MaterialDoc>, to: Box<MaterialDoc> },
    /// Append a material at `index` (= current count), e.g. Duplicate.
    AddMaterial { index: usize, material: Box<MaterialDoc> },
    /// Remove the last material (must be unreferenced); inverse of AddMaterial.
    RemoveMaterial { index: usize, material: Box<MaterialDoc> },
    /// Point a sub-mesh at another material (assign / merge).
    SetSubmeshMaterial { mesh: usize, submesh: usize, from: usize, to: usize },
    /// Sparse vertex-colour change of colour set `set` of mesh `mesh` (vertex paint).
    SetVertexColors { mesh: usize, set: usize, delta: VcolDeltaDoc },
    /// Append colour set `set` (= current count) filled with `fill` (RGBA).
    AddColorSet { mesh: usize, set: usize, fill: [u8; 4] },
    /// Remove the last colour set, which must be uniformly `fill` (inverse of AddColorSet).
    RemoveColorSet { mesh: usize, set: usize, fill: [u8; 4] },
    /// Set / add (`from: None`, appended) / remove (`to: None`) a node property
    /// (`upfit.vertex_ids`: per-vertex light IDs written by the vertex-paint alpha tools).
    SetNodeProp { node: NodeId, key: String, from: Option<String>, to: Option<String> },
    /// Replace a node's whole property list (Rig panel bone properties).
    SetNodeProps { node: NodeId, from: Vec<(String, String)>, to: Vec<(String, String)> },
    /// Insert leaf `node` (its `parent` = parent id) at node index `index`, child position `pos`
    /// (Rig panel "Add dummy" / "Add missing" / Mirror). Index-exact so the project
    /// stays aligned with the app document.
    InsertNode { index: usize, pos: usize, node: Box<NodeDoc> },
    /// Remove leaf `node` (no children, no mesh) at `index`; inverse of InsertNode.
    RemoveNode { index: usize, pos: usize, node: Box<NodeDoc> },
    /// Change a node's kind / LOD slot / source class in place (Convert to Compound).
    SetNodeKind { node: NodeId, from: upfit_scene::edit_rig::NodeShape, to: upfit_scene::edit_rig::NodeShape },
    /// Append a collision mesh node (node index `index` = node count, its mesh at the end of the
    /// mesh list, geometry in the mesh blob) under `node.parent` at child position `pos`
    /// (Collision panel "Generate").
    AddMeshNode { index: usize, pos: usize, node: Box<NodeDoc>, mesh: Box<MeshDoc> },
    /// Remove the last node + mesh added by AddMeshNode (its inverse).
    RemoveMeshNode { index: usize, pos: usize, node: Box<NodeDoc>, mesh: Box<MeshDoc> },
    /// Set / add (`from: None`) / remove (`to: None`) a document property.
    SetSceneProp { key: String, from: Option<String>, to: Option<String> },
    /// Leaf-level change of a JSON document property (the lighting editor's siren / light
    /// setting): only the changed JSON leaves are journaled, not the ~10 KB setting.
    PatchSceneProp { key: String, changes: Vec<crate::props::JsonChange> },
    /// Remove + insert leaf LOD mesh nodes index-exactly as one step (auto-LOD;
    /// `upfit_scene::edit_lod`). Geometry of both lists lives in mesh blobs.
    LodNodes { label: String, remove: Vec<crate::lod::LodNodeDoc>, insert: Vec<crate::lod::LodNodeDoc> },
    /// Geometry edit of one mesh (mesh editing; `upfit_scene::edit_mesh`): only the
    /// changed vertex / triangle runs, base64 in the line.
    MeshEdit { edit: Box<upfit_scene::edit_mesh::MeshEdit> },
    /// Append a mesh at `index` (= mesh count; geometry in the mesh blob). Instances
    /// ("make unique" copies a shared mesh).
    AddMesh { index: usize, mesh: Box<MeshDoc> },
    /// Remove the last mesh (unused by every node); inverse of AddMesh.
    RemoveMesh { index: usize, mesh: Box<MeshDoc> },
    /// Point `node` at mesh `to` (it used `from`): make unique / replace with an instance.
    SetNodeMesh { node: NodeId, from: usize, to: usize },
    /// Append a texture at `index` (= texture count; pixel data in the texture blob). A library
    /// part inserted by an add-on.
    AddTexture { index: usize, texture: Box<TextureDoc> },
    /// Remove the last texture (unused by every material); inverse of AddTexture.
    RemoveTexture { index: usize, texture: Box<TextureDoc> },
}

/// A [`upfit_scene::vcol::VcolDelta`] in journal form: compact text, never the whole buffer.
/// `verts` = ranges (`"0-41,57"`), `from` / `to` = runs of `count*rrggbbaa`; `n` = vertex count
/// (integrity check).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VcolDeltaDoc {
    pub n: usize,
    pub verts: String,
    pub from: String,
    pub to: String,
}

impl VcolDeltaDoc {
    pub fn from_delta(d: &upfit_scene::vcol::VcolDelta) -> Self {
        use upfit_scene::vcol::{encode_colors, encode_verts};
        VcolDeltaDoc { n: d.len(), verts: encode_verts(&d.verts), from: encode_colors(&d.from), to: encode_colors(&d.to) }
    }
    pub fn to_delta(&self) -> Result<upfit_scene::vcol::VcolDelta, String> {
        use upfit_scene::vcol::{decode_colors, decode_verts, VcolDelta};
        let verts = decode_verts(&self.verts).ok_or("bad vertex list")?;
        let from = decode_colors(&self.from).ok_or("bad 'from' colours")?;
        let to = decode_colors(&self.to).ok_or("bad 'to' colours")?;
        if verts.len() != self.n || from.len() != self.n || to.len() != self.n {
            return Err(format!("vertex colour delta: {} vertices, {} from, {} to, header says {}", verts.len(), from.len(), to.len(), self.n));
        }
        Ok(VcolDelta { verts, from, to })
    }
    fn inverted(&self) -> Self {
        VcolDeltaDoc { n: self.n, verts: self.verts.clone(), from: self.to.clone(), to: self.from.clone() }
    }
}

impl Op {
    /// The journal op for an app-level scene edit (`upfit_scene::edit::SceneEdit`). Node-addressed
    /// edits (`SetNodeProp`) map scene index `i` to `NodeId(i + 1)`, the ids `Project::create`
    /// assigns; use [`Op::from_scene_edit_with`] / `Project::op_from_scene_edit` for projects whose
    /// ids differ.
    pub fn from_scene_edit(e: &upfit_scene::edit::SceneEdit) -> Op {
        Op::from_scene_edit_with(e, &|i| NodeId(i as u64 + 1))
    }

    /// As [`Op::from_scene_edit`] with an explicit scene-index -> [`NodeId`] map.
    pub fn from_scene_edit_with(e: &upfit_scene::edit::SceneEdit, node_id: &dyn Fn(usize) -> NodeId) -> Op {
        use upfit_scene::edit::SceneEdit as E;
        match e {
            E::SetFaceMaterial(f) => Op::SetFaceMaterial { edit: f.clone() },
            E::SetVertexColors { mesh, set, delta } => Op::SetVertexColors { mesh: *mesh, set: *set, delta: VcolDeltaDoc::from_delta(delta) },
            E::AddColorSet { mesh, set, fill } => Op::AddColorSet { mesh: *mesh, set: *set, fill: *fill },
            E::RemoveColorSet { mesh, set, fill } => Op::RemoveColorSet { mesh: *mesh, set: *set, fill: *fill },
            E::SetNodeProp { node, key, from, to } => Op::SetNodeProp { node: node_id(*node), key: key.clone(), from: from.clone(), to: to.clone() },
            // rig edits that insert nodes shift indices: use `Project::execute_scene_edit`, which
            // translates against the live id table; here inserted nodes get a placeholder id
            E::Rig(r) => crate::rig::rig_op_with(r, node_id, NodeId(u64::MAX >> 1)),
            E::Collision(c) => crate::collision::mesh_node_op(c, node_id, NodeId(u64::MAX >> 1)),
            // inserted nodes get placeholder ids; use `Project::execute_scene_edit` (live ids + blobs)
            E::LodNodes(l) => crate::lod::lod_op_with(l, node_id, NodeId(u64::MAX >> 1)),
            E::Mesh(m) => Op::MeshEdit { edit: m.clone() },
            E::Instance(x) => crate::instance::instance_op(x, node_id),
            E::SetSceneProp { key, from, to } => crate::props::scene_prop_op(key, from.as_deref(), to.as_deref()),
            E::Batch { label, edits } => Op::Batch { label: label.clone(), ops: edits.iter().map(|x| Op::from_scene_edit_with(x, node_id)).collect() },
            E::SetMaterial { index, from, to } => Op::SetMaterial { material: *index, from: Box::new(MaterialDoc::from_material(from)), to: Box::new(MaterialDoc::from_material(to)) },
            E::AddMaterial { index, material } => Op::AddMaterial { index: *index, material: Box::new(MaterialDoc::from_material(material)) },
            E::RemoveMaterial { index, material } => Op::RemoveMaterial { index: *index, material: Box::new(MaterialDoc::from_material(material)) },
            E::SetSubmeshMaterial { mesh, submesh, from, to } => Op::SetSubmeshMaterial { mesh: *mesh, submesh: *submesh, from: *from, to: *to },
        }
    }
}

impl Op {
    pub fn invert(&self) -> Op {
        match self {
            Op::SetFaceMaterial { edit } => Op::SetFaceMaterial { edit: Box::new(edit.invert()) },
            Op::Rename { node, from, to } => Op::Rename { node: *node, from: to.clone(), to: from.clone() },
            Op::SetTransform { node, from, to } => Op::SetTransform { node: *node, from: *to, to: *from },
            Op::SetMaterialParam { material, name, position, from, to } => Op::SetMaterialParam {
                material: *material,
                name: name.clone(),
                position: *position,
                from: to.clone(),
                to: from.clone(),
            },
            Op::Reparent { node, from_parent, from_index, to_parent, to_index } => Op::Reparent {
                node: *node,
                from_parent: *to_parent,
                from_index: *to_index,
                to_parent: *from_parent,
                to_index: *from_index,
            },
            Op::DeleteNode { subtree } => Op::RestoreNode { subtree: subtree.clone() },
            Op::RestoreNode { subtree } => Op::DeleteNode { subtree: subtree.clone() },
            Op::Import { fragment } => Op::Unimport { fragment: fragment.clone() },
            Op::Unimport { fragment } => Op::Import { fragment: fragment.clone() },
            Op::Batch { label, ops } => Op::Batch { label: label.clone(), ops: ops.iter().rev().map(Op::invert).collect() },
            Op::SetMaterial { material, from, to } => Op::SetMaterial { material: *material, from: to.clone(), to: from.clone() },
            Op::AddMaterial { index, material } => Op::RemoveMaterial { index: *index, material: material.clone() },
            Op::RemoveMaterial { index, material } => Op::AddMaterial { index: *index, material: material.clone() },
            Op::SetSubmeshMaterial { mesh, submesh, from, to } => Op::SetSubmeshMaterial { mesh: *mesh, submesh: *submesh, from: *to, to: *from },
            Op::SetVertexColors { mesh, set, delta } => Op::SetVertexColors { mesh: *mesh, set: *set, delta: delta.inverted() },
            Op::AddColorSet { mesh, set, fill } => Op::RemoveColorSet { mesh: *mesh, set: *set, fill: *fill },
            Op::RemoveColorSet { mesh, set, fill } => Op::AddColorSet { mesh: *mesh, set: *set, fill: *fill },
            Op::SetNodeProp { node, key, from, to } => Op::SetNodeProp { node: *node, key: key.clone(), from: to.clone(), to: from.clone() },
            Op::SetNodeProps { node, from, to } => Op::SetNodeProps { node: *node, from: to.clone(), to: from.clone() },
            Op::InsertNode { index, pos, node } => Op::RemoveNode { index: *index, pos: *pos, node: node.clone() },
            Op::RemoveNode { index, pos, node } => Op::InsertNode { index: *index, pos: *pos, node: node.clone() },
            Op::SetNodeKind { node, from, to } => Op::SetNodeKind { node: *node, from: to.clone(), to: from.clone() },
            Op::AddMeshNode { index, pos, node, mesh } => Op::RemoveMeshNode { index: *index, pos: *pos, node: node.clone(), mesh: mesh.clone() },
            Op::RemoveMeshNode { index, pos, node, mesh } => Op::AddMeshNode { index: *index, pos: *pos, node: node.clone(), mesh: mesh.clone() },
            Op::SetSceneProp { key, from, to } => Op::SetSceneProp { key: key.clone(), from: to.clone(), to: from.clone() },
            Op::PatchSceneProp { key, changes } => Op::PatchSceneProp { key: key.clone(), changes: changes.iter().rev().map(crate::props::JsonChange::inverted).collect() },
            Op::LodNodes { label, remove, insert } => Op::LodNodes { label: label.clone(), remove: insert.clone(), insert: remove.clone() },
            Op::MeshEdit { edit } => Op::MeshEdit { edit: Box::new(edit.invert()) },
            Op::AddMesh { index, mesh } => Op::RemoveMesh { index: *index, mesh: mesh.clone() },
            Op::RemoveMesh { index, mesh } => Op::AddMesh { index: *index, mesh: mesh.clone() },
            Op::SetNodeMesh { node, from, to } => Op::SetNodeMesh { node: *node, from: *to, to: *from },
            Op::AddTexture { index, texture } => Op::RemoveTexture { index: *index, texture: texture.clone() },
            Op::RemoveTexture { index, texture } => Op::AddTexture { index: *index, texture: texture.clone() },
        }
    }

    /// Short label for an Edit menu ("Undo Rename").
    pub fn label(&self) -> String {
        match self {
            Op::SetFaceMaterial { edit } => edit.label(),
            Op::Rename { to, .. } => format!("Rename to {to:?}"),
            Op::SetTransform { .. } => "Transform".into(),
            Op::SetMaterialParam { name, .. } => format!("Material param {name}"),
            Op::Reparent { .. } => "Reparent".into(),
            Op::DeleteNode { subtree } => format!("Delete {}", subtree.nodes.first().map(|n| n.name.as_str()).unwrap_or("?")),
            Op::RestoreNode { subtree } => format!("Restore {}", subtree.nodes.first().map(|n| n.name.as_str()).unwrap_or("?")),
            Op::Import { fragment } => format!("Import {}", fragment.source_name),
            Op::Unimport { fragment } => format!("Remove import {}", fragment.source_name),
            Op::Batch { label, .. } => label.clone(),
            Op::SetMaterial { to, .. } => format!("Edit material {}", to.name),
            Op::AddMaterial { material, .. } => format!("Add material {}", material.name),
            Op::RemoveMaterial { material, .. } => format!("Remove material {}", material.name),
            Op::SetSubmeshMaterial { .. } => "Assign material".into(),
            Op::SetVertexColors { delta, .. } => format!("Vertex paint ({} vertices)", delta.n),
            Op::AddColorSet { set, .. } => format!("Add colour set {set}"),
            Op::RemoveColorSet { set, .. } => format!("Remove colour set {set}"),
            Op::SetNodeProp { key, .. } => format!("Set {key}"),
            Op::SetNodeProps { .. } => "Bone properties".into(),
            Op::InsertNode { node, .. } => format!("Add {}", node.name),
            Op::RemoveNode { node, .. } => format!("Delete {}", node.name),
            Op::SetNodeKind { to, .. } => format!("Convert to {:?}", to.kind),
            Op::AddMeshNode { node, .. } => format!("Add {}", node.name),
            Op::RemoveMeshNode { node, .. } => format!("Remove {}", node.name),
            Op::SetSceneProp { key, .. } | Op::PatchSceneProp { key, .. } => crate::props::label(key),
            Op::LodNodes { label, .. } => label.clone(),
            Op::MeshEdit { edit } => edit.label(),
            Op::AddMesh { mesh, .. } => format!("Add mesh {}", mesh.name),
            Op::RemoveMesh { mesh, .. } => format!("Remove mesh {}", mesh.name),
            Op::SetNodeMesh { .. } => "Change mesh".into(),
            Op::AddTexture { texture, .. } => format!("Add texture {}", texture.name),
            Op::RemoveTexture { texture, .. } => format!("Remove texture {}", texture.name),
        }
    }
}
