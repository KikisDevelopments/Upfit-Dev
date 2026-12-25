//! Journaled instance edits: the project side of
//! `upfit_scene::edit_instance::InstanceEdit`. An added mesh's geometry goes into a
//! content-addressed mesh blob written before the op is applied (like collision meshes), so the
//! journal line stays small and replay / redo reload it.

use crate::doc::{MeshDoc, NodeId, TextureDoc};
use crate::hash::BlobHash;
use crate::error::{Error, Result};
use crate::ops::Op;
use crate::project::Project;
use crate::{blob, store};
use upfit_scene::edit_instance::InstanceEdit;
use upfit_scene::Mesh;

fn op_err(msg: impl Into<String>) -> Error {
    Error::Op(msg.into())
}

fn texture_doc(t: &upfit_scene::Texture) -> TextureDoc {
    TextureDoc::from_texture(t, t.dds.as_ref().map(|d| BlobHash::of(d)))
}

/// Journal op for an instance edit.
pub(crate) fn instance_op(x: &InstanceEdit, node_id: &dyn Fn(usize) -> NodeId) -> Op {
    match x {
        InstanceEdit::AddMesh { index, mesh } => Op::AddMesh { index: *index, mesh: Box::new(MeshDoc::from_mesh(mesh, crate::collision::mesh_hash(mesh))) },
        InstanceEdit::RemoveMesh { index, mesh } => Op::RemoveMesh { index: *index, mesh: Box::new(MeshDoc::from_mesh(mesh, crate::collision::mesh_hash(mesh))) },
        InstanceEdit::SetNodeMesh { node, from, to } => Op::SetNodeMesh { node: node_id(*node), from: *from, to: *to },
        InstanceEdit::AddTexture { index, texture } => Op::AddTexture { index: *index, texture: Box::new(texture_doc(texture)) },
        InstanceEdit::RemoveTexture { index, texture } => Op::RemoveTexture { index: *index, texture: Box::new(texture_doc(texture)) },
    }
}

impl Project {
    /// Before journaling: make sure an added / removed mesh's blob exists.
    pub(crate) fn prepare_instance_edit(&mut self, x: &InstanceEdit) {
        if let InstanceEdit::AddMesh { mesh, .. } | InstanceEdit::RemoveMesh { mesh, .. } = x {
            let _ = self.write_mesh_blob(mesh);
        }
        // a failed write shows up when the op is applied (the blob is read back)
        if let InstanceEdit::AddTexture { texture, .. } | InstanceEdit::RemoveTexture { texture, .. } = x {
            if let Some(d) = &texture.dds {
                let _ = self.write_texture_blob(d);
            }
        }
    }

    /// Write a texture's blob unless a good one exists.
    fn write_texture_blob(&mut self, dds: &[u8]) -> Result<()> {
        let h = BlobHash::of(dds);
        let path = store::tex_path(&self.root, h);
        if !path.is_file() || self.bad_blobs.contains(&h) {
            crate::atomic::ensure_dir(&self.root.join(store::TEX_DIR), &self.fault)?;
            crate::atomic::atomic_write(&path, dds, &self.fault)?;
            self.bad_blobs.remove(&h);
        }
        Ok(())
    }

    fn load_mesh_doc(&self, md: &MeshDoc) -> Result<Mesh> {
        let path = store::mesh_path(&self.root, md.blob);
        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
        let geo = blob::decode_mesh_blob(&bytes, md.blob).map_err(|k| op_err(format!("mesh blob {}: {k:?}", path.display())))?;
        let mut m = md.to_mesh_shell();
        geo.apply_to(&mut m);
        Ok(m)
    }

    /// Apply AddMesh / RemoveMesh / SetNodeMesh (called from `apply_op`).
    pub(crate) fn apply_instance_op(&mut self, op: &Op) -> Result<()> {
        match op {
            Op::AddMesh { index, mesh } => {
                if *index != self.scene.meshes.len() {
                    return Err(op_err(format!("add_mesh at {index}: scene has {} meshes", self.scene.meshes.len())));
                }
                let m = self.load_mesh_doc(mesh)?;
                self.scene.meshes.push(m);
                self.sync_asset_vecs_pub();
                self.mesh_blob[*index] = Some(mesh.blob);
            }
            Op::RemoveMesh { index, mesh } => {
                if *index + 1 != self.scene.meshes.len() {
                    return Err(op_err(format!("remove_mesh {index}: only the last mesh can be removed")));
                }
                let cur = &self.scene.meshes[*index];
                if cur.positions.len() != mesh.vertices || cur.indices.len() != mesh.indices {
                    return Err(op_err(format!("remove_mesh {index}: mesh differs from the recorded one")));
                }
                if let Some(n) = self.scene.nodes.iter().find(|n| n.mesh == Some(*index)) {
                    return Err(op_err(format!("remove_mesh {index}: still used by '{}'", n.name)));
                }
                self.scene.meshes.pop();
                self.mesh_blob.truncate(*index);
                self.mesh_gen.truncate(*index);
                self.broken_meshes.retain(|&i, _| i < *index);
            }
            Op::SetNodeMesh { node, from, to } => {
                let i = self.node_index(*node).ok_or_else(|| op_err(format!("set_node_mesh: node {node} does not exist")))?;
                InstanceEdit::SetNodeMesh { node: i, from: *from, to: *to }.apply(&mut self.scene).map_err(|x| op_err(format!("set_node_mesh: {x}")))?;
            }
            Op::AddTexture { index, texture } => {
                if *index != self.scene.textures.len() {
                    return Err(op_err(format!("add_texture at {index}: scene has {} textures", self.scene.textures.len())));
                }
                let mut t = texture.to_texture_shell();
                if let Some(h) = texture.blob {
                    let path = store::tex_path(&self.root, h);
                    let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
                    if BlobHash::of(&bytes) != h {
                        return Err(op_err(format!("texture blob {} is corrupt", path.display())));
                    }
                    t.dds = Some(bytes);
                }
                self.scene.textures.push(t);
                self.sync_asset_vecs_pub();
                self.tex_blob[*index] = texture.blob;
            }
            Op::RemoveTexture { index, texture } => {
                InstanceEdit::RemoveTexture { index: *index, texture: Box::new(texture.to_texture_shell()) }.apply(&mut self.scene).map_err(|x| op_err(format!("remove_texture: {x}")))?;
                self.tex_blob.truncate(*index);
                self.tex_gen.truncate(*index);
            }
            _ => return Err(op_err("apply_instance_op: not an instance op")),
        }
        Ok(())
    }
}
