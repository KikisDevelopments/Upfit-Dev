//! Journaled collision-mesh edits: the project side of
//! `upfit_scene::edit_collision::CollisionEdit`.
//!
//! A generated `[COL]` mesh is appended (node + mesh at the end of the lists, as the app does) by
//! [`Op::AddMeshNode`]; its geometry goes into a content-addressed mesh blob written *before* the
//! op is applied, so the journal line stays small and replay / redo reload the blob (like
//! `Op::Import`). [`Op::RemoveMeshNode`] is the exact inverse (only the last node/mesh). Surface
//! assignments are plain `Op::SetNodeProp` edits of `upfit.col_surfaces`.

use crate::doc::{MeshDoc, NodeDoc, NodeId};
use crate::error::{Error, Result};
use crate::hash::BlobHash;
use crate::ops::Op;
use crate::project::Project;
use crate::{blob, store};
use upfit_scene::edit_collision::CollisionEdit;
use upfit_scene::{Mesh, Node};

fn op_err(msg: impl Into<String>) -> Error {
    Error::Op(msg.into())
}

/// Content hash of a mesh blob (what [`Project::write_mesh_blob`] stores it under).
pub(crate) fn mesh_hash(m: &Mesh) -> BlobHash {
    BlobHash::of(&blob::encode_payload(m))
}

fn leaf_doc(n: &Node, id: NodeId, parent: NodeId, mesh: usize) -> NodeDoc {
    let mut c = n.clone();
    c.parent = None;
    c.children.clear();
    c.mesh = Some(mesh);
    let mut d = NodeDoc::from_node(&c, id, &[]);
    d.parent = Some(parent);
    d
}

/// Journal op for a collision edit with a static index -> id map (an added node gets `fresh`).
pub(crate) fn mesh_node_op(c: &CollisionEdit, node_id: &dyn Fn(usize) -> NodeId, fresh: NodeId) -> Op {
    match c {
        CollisionEdit::AddMeshNode { node_index, parent, pos, node, mesh_index, mesh } => Op::AddMeshNode {
            index: *node_index,
            pos: *pos,
            node: Box::new(leaf_doc(node, fresh, node_id(*parent), *mesh_index)),
            mesh: Box::new(MeshDoc::from_mesh(mesh, mesh_hash(mesh))),
        },
        CollisionEdit::RemoveMeshNode { node_index, parent, pos, node, mesh_index, mesh } => Op::RemoveMeshNode {
            index: *node_index,
            pos: *pos,
            node: Box::new(leaf_doc(node, node_id(*node_index), node_id(*parent), *mesh_index)),
            mesh: Box::new(MeshDoc::from_mesh(mesh, mesh_hash(mesh))),
        },
    }
}

impl Project {
    /// Write a mesh's content-addressed blob (no-op when it is already on disk).
    pub(crate) fn write_mesh_blob(&mut self, m: &Mesh) -> Result<BlobHash> {
        let payload = blob::encode_payload(m);
        let h = BlobHash::of(&payload);
        let path = store::mesh_path(&self.root, h);
        if !(path.is_file() && !self.bad_blobs.contains(&h)) {
            crate::atomic::ensure_dir(&self.root.join(store::MESH_DIR), &self.fault)?;
            let file = blob::pack(&payload, self.manifest.settings.mesh_codec);
            crate::atomic::atomic_write(&path, &file, &self.fault)?;
            self.bad_blobs.remove(&h);
        }
        Ok(h)
    }

    /// Before journaling a collision edit: make sure its mesh blob exists (replay/redo read it).
    pub(crate) fn prepare_collision_edit(&mut self, c: &CollisionEdit) {
        let (CollisionEdit::AddMeshNode { mesh, .. } | CollisionEdit::RemoveMeshNode { mesh, .. }) = c;
        // an I/O error surfaces when the op is applied (the blob read fails there)
        let _ = self.write_mesh_blob(mesh);
    }

    fn load_mesh_blob(&self, md: &MeshDoc) -> Result<Mesh> {
        let path = store::mesh_path(&self.root, md.blob);
        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
        let geo = blob::decode_mesh_blob(&bytes, md.blob).map_err(|k| op_err(format!("collision mesh blob {}: {k:?}", path.display())))?;
        let mut m = md.to_mesh_shell();
        geo.apply_to(&mut m);
        Ok(m)
    }

    /// Apply AddMeshNode / RemoveMeshNode (called from `apply_op`).
    pub(crate) fn apply_mesh_node_op(&mut self, op: &Op) -> Result<()> {
        match op {
            Op::AddMeshNode { index, pos, node, mesh } => {
                if self.node_index(node.id).is_some() {
                    return Err(op_err(format!("add_mesh_node: node {} already exists", node.id)));
                }
                let parent = node.parent.and_then(|p| self.node_index(p)).ok_or_else(|| op_err(format!("add_mesh_node {}: parent missing", node.name)))?;
                let m = self.load_mesh_blob(mesh)?;
                let mesh_index = self.scene.meshes.len();
                let e = CollisionEdit::AddMeshNode { node_index: *index, parent, pos: *pos, node: Box::new(node.to_node_unlinked()), mesh_index, mesh: Box::new(m) };
                e.apply(&mut self.scene).map_err(|x| op_err(format!("add_mesh_node: {x}")))?;
                self.ids.push(node.id);
                self.next_id = self.next_id.max(node.id.0 + 1);
                self.sync_asset_vecs_pub();
                self.mesh_blob[mesh_index] = Some(mesh.blob);
            }
            Op::RemoveMeshNode { index, pos, node, mesh } => {
                if self.ids.get(*index) != Some(&node.id) || *index + 1 != self.ids.len() {
                    return Err(op_err(format!("remove_mesh_node: node {} is not the last node", node.id)));
                }
                let parent = node.parent.and_then(|p| self.node_index(p)).ok_or_else(|| op_err(format!("remove_mesh_node {}: parent missing", node.name)))?;
                let mesh_index = self.scene.meshes.len().checked_sub(1).ok_or_else(|| op_err("remove_mesh_node: no meshes"))?;
                let shell = mesh.to_mesh_shell();
                let e = CollisionEdit::RemoveMeshNode { node_index: *index, parent, pos: *pos, node: Box::new(node.to_node_unlinked()), mesh_index, mesh: Box::new(shell) };
                e.apply(&mut self.scene).map_err(|x| op_err(format!("remove_mesh_node: {x}")))?;
                self.ids.pop();
                self.mesh_blob.truncate(mesh_index);
                self.mesh_gen.truncate(mesh_index);
                self.broken_meshes.retain(|&i, _| i < mesh_index);
            }
            _ => return Err(op_err("apply_mesh_node_op: not a mesh-node op")),
        }
        Ok(())
    }
}
