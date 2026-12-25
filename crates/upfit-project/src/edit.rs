//! Journaled editing: apply/execute/undo/redo, the convenience edit API,
//! and journal replay on open.

use crate::atomic::FaultInjector;
use crate::doc::{mat_from, mat_to, MaterialDoc, NodeDoc, NodeId, StateDoc};
use crate::error::{Error, Result};
use crate::hash::BlobHash;
use crate::journal::{self, Entry, Journal};
use crate::ops::{ImportFragment, Op, Subtree};
use crate::project::{OpenReport, Project};
use crate::store;
use glam::Mat4;
use std::collections::{HashMap, HashSet};
use upfit_scene::{Mesh, Texture};

fn op_err(msg: impl Into<String>) -> Error {
    Error::Op(msg.into())
}

/// Preloaded data for an Import (skips reading the blobs back).
pub(crate) struct ImportData {
    pub meshes: Vec<Mesh>,
    pub textures: Vec<Texture>,
}

/// Blob hashes referenced by an op (for gc).
pub(crate) fn op_refs(op: &Op, m: &mut HashSet<BlobHash>, t: &mut HashSet<BlobHash>) {
    match op {
        Op::Import { fragment } | Op::Unimport { fragment } => {
            m.extend(fragment.meshes.iter().map(|x| x.blob));
            t.extend(fragment.textures.iter().filter_map(|x| x.blob));
        }
        Op::AddMeshNode { mesh, .. } | Op::RemoveMeshNode { mesh, .. } => {
            m.insert(mesh.blob);
        }
        Op::LodNodes { remove, insert, .. } => m.extend(remove.iter().chain(insert).map(|d| d.mesh.blob)),
        Op::AddMesh { mesh, .. } | Op::RemoveMesh { mesh, .. } => {
            m.insert(mesh.blob);
        }
        Op::AddTexture { texture, .. } | Op::RemoveTexture { texture, .. } => t.extend(texture.blob),
        Op::Batch { ops, .. } => ops.iter().for_each(|o| op_refs(o, m, t)),
        _ => {}
    }
}

impl Project {
    fn idx(&self, id: NodeId) -> Result<usize> {
        self.node_index(id).ok_or_else(|| op_err(format!("node {id} does not exist")))
    }

    fn siblings(&self, parent: Option<usize>) -> &Vec<usize> {
        match parent {
            Some(p) => &self.scene.nodes[p].children,
            None => &self.scene.roots,
        }
    }
    fn siblings_mut(&mut self, parent: Option<usize>) -> &mut Vec<usize> {
        match parent {
            Some(p) => &mut self.scene.nodes[p].children,
            None => &mut self.scene.roots,
        }
    }

    fn opt_idx(&self, id: Option<NodeId>) -> Result<Option<usize>> {
        id.map(|i| self.idx(i)).transpose()
    }

    /// Pre-order indices of the subtree at `root`.
    fn subtree_indices(&self, root: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            out.push(i);
            stack.extend(self.scene.nodes[i].children.iter().rev());
        }
        out
    }

    /// Capture a subtree as a [`Subtree`] (without removing it).
    pub(crate) fn capture_subtree(&self, root: usize) -> Subtree {
        let parent = self.scene.nodes[root].parent;
        let index = self.siblings(parent).iter().position(|&c| c == root).expect("linked");
        Subtree {
            parent: parent.map(|p| self.ids[p]),
            index,
            nodes: self.subtree_indices(root).into_iter().map(|i| NodeDoc::from_node(&self.scene.nodes[i], self.ids[i], &self.ids)).collect(),
        }
    }

    fn remove_subtree(&mut self, st: &Subtree) -> Result<()> {
        let root = self.idx(st.root())?;
        let current = self.capture_subtree(root);
        if current.parent != st.parent || current.index != st.index {
            return Err(op_err(format!("delete {}: node moved since the op was recorded", st.root())));
        }
        let cur_ids: Vec<NodeId> = current.nodes.iter().map(|n| n.id).collect();
        let want_ids: Vec<NodeId> = st.nodes.iter().map(|n| n.id).collect();
        if cur_ids != want_ids {
            return Err(op_err(format!("delete {}: subtree differs from the recorded one", st.root())));
        }
        let parent = self.scene.nodes[root].parent;
        self.siblings_mut(parent).remove(st.index);
        let gone: HashSet<usize> = self.subtree_indices(root).into_iter().collect();
        // compact nodes + ids, remap indices
        let mut remap = vec![usize::MAX; self.scene.nodes.len()];
        let mut k = 0;
        for (i, r) in remap.iter_mut().enumerate() {
            if !gone.contains(&i) {
                *r = k;
                k += 1;
            }
        }
        let old_nodes = std::mem::take(&mut self.scene.nodes);
        let old_ids = std::mem::take(&mut self.ids);
        for (i, (mut n, id)) in old_nodes.into_iter().zip(old_ids).enumerate() {
            if gone.contains(&i) {
                continue;
            }
            n.parent = n.parent.map(|p| remap[p]);
            n.children = n.children.iter().map(|&c| remap[c]).collect();
            self.scene.nodes.push(n);
            self.ids.push(id);
        }
        self.scene.roots = self.scene.roots.iter().map(|&r| remap[r]).collect();
        Ok(())
    }

    fn insert_subtree(&mut self, st: &Subtree) -> Result<()> {
        if st.nodes.is_empty() {
            return Err(op_err("restore: empty subtree"));
        }
        for n in &st.nodes {
            if self.node_index(n.id).is_some() {
                return Err(op_err(format!("restore: node {} already exists", n.id)));
            }
            if let Some(m) = n.mesh {
                if m >= self.scene.meshes.len() {
                    return Err(op_err(format!("restore: node {} references mesh {m} which does not exist", n.id)));
                }
            }
        }
        let parent = self.opt_idx(st.parent)?;
        if st.index > self.siblings(parent).len() {
            return Err(op_err(format!("restore: position {} out of range", st.index)));
        }
        let base = self.scene.nodes.len();
        let local: HashMap<NodeId, usize> = st.nodes.iter().enumerate().map(|(i, n)| (n.id, base + i)).collect();
        let resolve = |id: &NodeId| local.get(id).copied().ok_or_else(|| op_err(format!("restore: {id} not in subtree")));
        let mut new_nodes = Vec::with_capacity(st.nodes.len());
        for (i, nd) in st.nodes.iter().enumerate() {
            let mut n = nd.to_node_unlinked();
            n.parent = if i == 0 { parent } else { Some(resolve(nd.parent.as_ref().ok_or_else(|| op_err("restore: inner node without parent"))?)?) };
            n.children = nd.children.iter().map(resolve).collect::<Result<_>>()?;
            new_nodes.push(n);
        }
        for (n, nd) in new_nodes.into_iter().zip(&st.nodes) {
            self.scene.nodes.push(n);
            self.ids.push(nd.id);
            self.next_id = self.next_id.max(nd.id.0 + 1);
        }
        self.siblings_mut(parent).insert(st.index, base);
        Ok(())
    }

    fn is_descendant_or_self(&self, maybe_child: usize, ancestor: usize) -> bool {
        let mut cur = Some(maybe_child);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.scene.nodes[c].parent;
        }
        false
    }

    /// Apply an op to the in-memory scene (no journaling). Preconditions are
    /// checked; on error the scene is unchanged.
    pub(crate) fn apply_op(&mut self, op: &Op, data: Option<ImportData>) -> Result<()> {
        self.sync_ids();
        match op {
            Op::SetFaceMaterial { edit } => {
                edit.apply(&mut self.scene).map_err(|e| op_err(format!("set_face_material: {e}")))?;
                self.invalidate_mesh(edit.mesh);
            }
            Op::SetNodeProps { .. } | Op::InsertNode { .. } | Op::RemoveNode { .. } | Op::SetNodeKind { .. } => self.apply_rig_op(op)?,
            Op::AddMeshNode { .. } | Op::RemoveMeshNode { .. } => self.apply_mesh_node_op(op)?,
            Op::LodNodes { remove, insert, .. } => self.apply_lod_op(remove, insert)?,
            Op::AddMesh { .. } | Op::RemoveMesh { .. } | Op::SetNodeMesh { .. } | Op::AddTexture { .. } | Op::RemoveTexture { .. } => self.apply_instance_op(op)?,
            Op::MeshEdit { edit } => {
                edit.apply(&mut self.scene).map_err(|e| op_err(format!("mesh_edit: {e}")))?;
                self.invalidate_mesh(edit.mesh);
            }
            Op::SetSceneProp { .. } | Op::PatchSceneProp { .. } => crate::props::apply(&mut self.scene, op)?,
            Op::Rename { node, from, to } => {
                let i = self.idx(*node)?;
                if &self.scene.nodes[i].name != from {
                    return Err(op_err(format!("rename {node}: name is {:?}, expected {from:?}", self.scene.nodes[i].name)));
                }
                self.scene.nodes[i].name = to.clone();
            }
            Op::SetTransform { node, from, to } => {
                let i = self.idx(*node)?;
                if mat_to(&self.scene.nodes[i].local) != *from {
                    return Err(op_err(format!("set_transform {node}: current transform differs from the recorded one")));
                }
                self.scene.nodes[i].local = mat_from(to);
            }
            Op::SetMaterialParam { material, name, position, from, to } => {
                let m = self.scene.materials.get_mut(*material).ok_or_else(|| op_err(format!("material {material} does not exist")))?;
                match from {
                    Some(v) => {
                        if m.params.get(*position) != Some(&(name.clone(), v.clone())) {
                            return Err(op_err(format!("material {material} param {name}: expected {v:?} at {position}")));
                        }
                        match to {
                            Some(t) => m.params[*position].1 = t.clone(),
                            None => {
                                m.params.remove(*position);
                            }
                        }
                    }
                    None => {
                        let t = to.as_ref().ok_or_else(|| op_err("set_material_param: from and to both None"))?;
                        if *position > m.params.len() {
                            return Err(op_err(format!("material {material}: param position {position} out of range")));
                        }
                        m.params.insert(*position, (name.clone(), t.clone()));
                    }
                }
            }
            Op::Reparent { node, from_parent, from_index, to_parent, to_index } => {
                let i = self.idx(*node)?;
                let cur_parent = self.scene.nodes[i].parent;
                if cur_parent.map(|p| self.ids[p]) != *from_parent || self.siblings(cur_parent).get(*from_index) != Some(&i) {
                    return Err(op_err(format!("reparent {node}: node is not at the recorded position")));
                }
                let new_parent = self.opt_idx(*to_parent)?;
                if let Some(np) = new_parent {
                    if self.is_descendant_or_self(np, i) {
                        return Err(op_err(format!("reparent {node}: would create a cycle")));
                    }
                }
                // validate target position against the list *after* removal
                let len_after = self.siblings(new_parent).len() - usize::from(new_parent == cur_parent);
                if *to_index > len_after {
                    return Err(op_err(format!("reparent {node}: position {to_index} out of range")));
                }
                self.siblings_mut(cur_parent).remove(*from_index);
                self.siblings_mut(new_parent).insert(*to_index, i);
                self.scene.nodes[i].parent = new_parent;
            }
            Op::DeleteNode { subtree } => self.remove_subtree(subtree)?,
            Op::RestoreNode { subtree } => self.insert_subtree(subtree)?,
            Op::Import { fragment } => self.apply_import(fragment, data)?,
            Op::Unimport { fragment } => self.apply_unimport(fragment)?,
            Op::SetMaterial { material, from, to } => {
                let m = self.scene.materials.get_mut(*material).ok_or_else(|| op_err(format!("material {material} does not exist")))?;
                if MaterialDoc::from_material(m) != **from {
                    return Err(op_err(format!("set_material {material}: current material differs from the recorded one")));
                }
                *m = to.to_material();
            }
            Op::AddMaterial { index, material } => {
                if *index != self.scene.materials.len() {
                    return Err(op_err(format!("add_material at {index}: scene has {} materials", self.scene.materials.len())));
                }
                self.scene.materials.push(material.to_material());
            }
            Op::RemoveMaterial { index, material } => {
                if *index + 1 != self.scene.materials.len() {
                    return Err(op_err(format!("remove_material {index}: only the last material can be removed")));
                }
                if MaterialDoc::from_material(&self.scene.materials[*index]) != **material {
                    return Err(op_err(format!("remove_material {index}: material differs from the recorded one")));
                }
                if self.scene.meshes.iter().any(|m| m.submeshes.iter().any(|s| s.material == *index)) {
                    return Err(op_err(format!("remove_material {index}: still assigned to geometry")));
                }
                self.scene.materials.pop();
            }
            Op::SetSubmeshMaterial { mesh, submesh, from, to } => {
                if *to >= self.scene.materials.len() {
                    return Err(op_err(format!("set_submesh_material: material {to} does not exist")));
                }
                let s = self
                    .scene
                    .meshes
                    .get_mut(*mesh)
                    .and_then(|m| m.submeshes.get_mut(*submesh))
                    .ok_or_else(|| op_err(format!("set_submesh_material: mesh {mesh} sub-mesh {submesh} does not exist")))?;
                if s.material != *from {
                    return Err(op_err(format!("set_submesh_material: mesh {mesh} sub-mesh {submesh} uses material {}, expected {from}", s.material)));
                }
                s.material = *to;
            }
            Op::SetVertexColors { mesh, set, delta } => {
                let d = delta.to_delta().map_err(|e| op_err(format!("set_vertex_colors mesh {mesh}: {e}")))?;
                let c = self
                    .scene
                    .meshes
                    .get(*mesh)
                    .and_then(|m| m.colors.get(*set))
                    .ok_or_else(|| op_err(format!("set_vertex_colors: mesh {mesh} colour set {set} does not exist")))?;
                d.check(c).map_err(|e| op_err(format!("set_vertex_colors mesh {mesh} set {set}: {e}")))?;
                self.invalidate_mesh(*mesh);
                d.write(&mut self.scene.meshes[*mesh].colors[*set]);
            }
            Op::AddColorSet { mesh, set, fill } => {
                let m = self.scene.meshes.get(*mesh).ok_or_else(|| op_err(format!("add_color_set: mesh {mesh} does not exist")))?;
                if *set != m.colors.len() {
                    return Err(op_err(format!("add_color_set {set}: mesh {mesh} has {} sets", m.colors.len())));
                }
                let n = m.positions.len();
                self.invalidate_mesh(*mesh);
                self.scene.meshes[*mesh].colors.push(vec![*fill; n]);
            }
            Op::RemoveColorSet { mesh, set, fill } => {
                let m = self.scene.meshes.get(*mesh).ok_or_else(|| op_err(format!("remove_color_set: mesh {mesh} does not exist")))?;
                if *set + 1 != m.colors.len() {
                    return Err(op_err(format!("remove_color_set {set}: only the last set of mesh {mesh} can be removed")));
                }
                if m.colors[*set].iter().any(|c| c != fill) {
                    return Err(op_err(format!("remove_color_set {set} of mesh {mesh}: it holds painted colours")));
                }
                self.invalidate_mesh(*mesh);
                self.scene.meshes[*mesh].colors.pop();
            }
            Op::SetNodeProp { node, key, from, to } => {
                let i = self.idx(*node)?;
                let props = &mut self.scene.nodes[i].props;
                let pos = props.iter().position(|(k, _)| k == key);
                if pos.map(|p| &props[p].1) != from.as_ref() {
                    return Err(op_err(format!("set_node_prop {node} {key}: current value differs from the recorded one")));
                }
                match (pos, to) {
                    (Some(p), Some(v)) => props[p].1 = v.clone(),
                    (Some(p), None) => {
                        props.remove(p);
                    }
                    (None, Some(v)) => props.push((key.clone(), v.clone())),
                    (None, None) => {}
                }
            }
            Op::Batch { ops, .. } => {
                for (k, o) in ops.iter().enumerate() {
                    if let Err(e) = self.apply_op(o, None) {
                        for done in ops[..k].iter().rev() {
                            self.apply_op(&done.invert(), None).expect("rollback of a just-applied op");
                        }
                        return Err(e);
                    }
                }
            }
        }
        Ok(())
    }

    fn apply_import(&mut self, f: &ImportFragment, data: Option<ImportData>) -> Result<()> {
        if self.scene.meshes.len() != f.mesh_base || self.scene.materials.len() != f.material_base || self.scene.textures.len() != f.texture_base {
            return Err(op_err(format!(
                "import {}: scene has {}/{}/{} meshes/materials/textures, fragment expects {}/{}/{}",
                f.source_name,
                self.scene.meshes.len(),
                self.scene.materials.len(),
                self.scene.textures.len(),
                f.mesh_base,
                f.material_base,
                f.texture_base
            )));
        }
        let (meshes, textures) = match data {
            Some(d) => (d.meshes, d.textures),
            None => {
                // reload from the content-addressed blobs written at import time
                let mut meshes = Vec::new();
                for md in &f.meshes {
                    let path = store::mesh_path(&self.root, md.blob);
                    let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
                    let geo = crate::blob::decode_mesh_blob(&bytes, md.blob).map_err(|k| op_err(format!("import blob {}: {k:?}", path.display())))?;
                    let mut m = md.to_mesh_shell();
                    geo.apply_to(&mut m);
                    meshes.push(m);
                }
                let mut textures = Vec::new();
                for td in &f.textures {
                    let mut t = td.to_texture_shell();
                    if let Some(h) = td.blob {
                        let path = store::tex_path(&self.root, h);
                        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
                        if BlobHash::of(&bytes) != h {
                            return Err(op_err(format!("import blob {} is corrupt", path.display())));
                        }
                        t.dds = Some(bytes);
                    }
                    textures.push(t);
                }
                (meshes, textures)
            }
        };
        let mesh_hashes: Vec<BlobHash> = f.meshes.iter().map(|m| m.blob).collect();
        let tex_hashes: Vec<Option<BlobHash>> = f.textures.iter().map(|t| t.blob).collect();
        self.scene.meshes.extend(meshes);
        self.scene.materials.extend(f.materials.iter().map(|m| m.to_material()));
        self.scene.textures.extend(textures);
        self.sync_asset_vecs_pub();
        for (k, h) in mesh_hashes.into_iter().enumerate() {
            self.mesh_blob[f.mesh_base + k] = Some(h);
        }
        for (k, h) in tex_hashes.into_iter().enumerate() {
            self.tex_blob[f.texture_base + k] = h;
        }
        for (k, st) in f.subtrees.iter().enumerate() {
            if let Err(e) = self.insert_subtree(st) {
                // roll back the subtrees inserted so far and the assets
                for done in f.subtrees[..k].iter().rev() {
                    let _ = self.remove_subtree(done);
                }
                self.truncate_assets(f);
                return Err(e);
            }
        }
        Ok(())
    }

    fn truncate_assets(&mut self, f: &ImportFragment) {
        self.scene.meshes.truncate(f.mesh_base);
        self.scene.materials.truncate(f.material_base);
        self.scene.textures.truncate(f.texture_base);
        self.mesh_blob.truncate(f.mesh_base);
        self.mesh_gen.truncate(f.mesh_base);
        self.tex_blob.truncate(f.texture_base);
        self.tex_gen.truncate(f.texture_base);
        self.broken_meshes.retain(|&i, _| i < f.mesh_base);
    }

    fn apply_unimport(&mut self, f: &ImportFragment) -> Result<()> {
        if self.scene.meshes.len() != f.mesh_base + f.meshes.len()
            || self.scene.materials.len() != f.material_base + f.materials.len()
            || self.scene.textures.len() != f.texture_base + f.textures.len()
        {
            return Err(op_err(format!("undo import {}: assets were added after it", f.source_name)));
        }
        // remove in reverse insertion order so the recorded positions hold
        // (remove_subtree verifies parent, position and node ids)
        let mut removed: Vec<&Subtree> = Vec::new();
        for st in f.subtrees.iter().rev() {
            if let Err(e) = self.remove_subtree(st) {
                for st in removed.iter().rev() {
                    let _ = self.insert_subtree(st);
                }
                return Err(e);
            }
            removed.push(st);
        }
        self.truncate_assets(f);
        Ok(())
    }

    pub(crate) fn sync_asset_vecs_pub(&mut self) {
        self.mesh_blob.resize(self.scene.meshes.len(), None);
        self.mesh_gen.resize(self.scene.meshes.len(), 0);
        self.tex_blob.resize(self.scene.textures.len(), None);
        self.tex_gen.resize(self.scene.textures.len(), 0);
    }

    // ------------------------------------------------------------ public --

    /// Apply an op and append it to the journal (undoable, crash-safe).
    pub fn execute(&mut self, op: Op) -> Result<()> {
        self.execute_with(op, None)
    }

    pub(crate) fn execute_with(&mut self, op: Op, data: Option<ImportData>) -> Result<()> {
        self.apply_op(&op, data)?;
        if let Err(e) = self.journal.record_do(op.clone()) {
            // keep memory and journal consistent: roll the edit back
            let _ = self.apply_op(&op.invert(), None);
            return Err(e);
        }
        self.dirty = true;
        self.autosave_dirty = true;
        Ok(())
    }

    /// Undo the last op. Returns false when there is nothing to undo.
    pub fn undo(&mut self) -> Result<bool> {
        let Some(op) = self.journal.undo.last().cloned() else { return Ok(false) };
        let inv = op.invert();
        self.apply_op(&inv, None)?;
        if let Err(e) = self.journal.record_undo() {
            let _ = self.apply_op(&op, None);
            return Err(e);
        }
        self.dirty = true;
        self.autosave_dirty = true;
        Ok(true)
    }

    /// Redo the last undone op. Returns false when there is nothing to redo.
    pub fn redo(&mut self) -> Result<bool> {
        let Some(op) = self.journal.redo.last().cloned() else { return Ok(false) };
        self.apply_op(&op, None)?;
        if let Err(e) = self.journal.record_redo() {
            let _ = self.apply_op(&op.invert(), None);
            return Err(e);
        }
        self.dirty = true;
        self.autosave_dirty = true;
        Ok(true)
    }

    pub fn rename(&mut self, node: NodeId, name: impl Into<String>) -> Result<()> {
        let i = self.idx(node)?;
        let from = self.scene.nodes[i].name.clone();
        self.execute(Op::Rename { node, from, to: name.into() })
    }

    pub fn set_transform(&mut self, node: NodeId, local: Mat4) -> Result<()> {
        let i = self.idx(node)?;
        let from = mat_to(&self.scene.nodes[i].local);
        self.execute(Op::SetTransform { node, from, to: mat_to(&local) })
    }

    /// Set (Some) or remove (None) a shader parameter.
    pub fn set_material_param(&mut self, material: usize, name: &str, value: Option<String>) -> Result<()> {
        let m = self.scene.materials.get(material).ok_or_else(|| op_err(format!("material {material} does not exist")))?;
        let pos = m.params.iter().position(|(k, _)| k == name);
        let (position, from) = match pos {
            Some(p) => (p, Some(m.params[p].1.clone())),
            None => (m.params.len(), None),
        };
        if from.is_none() && value.is_none() {
            return Ok(());
        }
        self.execute(Op::SetMaterialParam { material, name: name.into(), position, from, to: value })
    }

    /// Move `node` under `new_parent` (None = top level) at `index` (None =
    /// last). The local transform is kept.
    pub fn reparent(&mut self, node: NodeId, new_parent: Option<NodeId>, index: Option<usize>) -> Result<()> {
        let i = self.idx(node)?;
        let cur = self.scene.nodes[i].parent;
        let from_index = self.siblings(cur).iter().position(|&c| c == i).expect("linked");
        let np = self.opt_idx(new_parent)?;
        let len_after = self.siblings(np).len() - usize::from(np == cur);
        let to_index = index.unwrap_or(len_after).min(len_after);
        self.execute(Op::Reparent { node, from_parent: cur.map(|p| self.ids[p]), from_index, to_parent: new_parent, to_index })
    }

    /// The journal op for an app-level scene edit, with this project's node ids.
    pub fn op_from_scene_edit(&mut self, e: &upfit_scene::edit::SceneEdit) -> Op {
        self.sync_ids();
        let ids = self.ids.clone();
        Op::from_scene_edit_with(e, &|i| ids[i])
    }

    /// Delete a node and its subtree (undoable).
    pub fn delete_node(&mut self, node: NodeId) -> Result<()> {
        self.sync_ids();
        let i = self.idx(node)?;
        let subtree = self.capture_subtree(i);
        self.execute(Op::DeleteNode { subtree })
    }

    // ------------------------------------------------------------ replay --

    /// Rebuild undo/redo from `history/journal.log` and re-apply entries
    /// made after the state in scene.json.
    pub(crate) fn replay_journal(&mut self, state: &StateDoc, apply: bool, report: &mut OpenReport) -> Result<()> {
        let path = store::journal_path(&self.root);
        let fsync = self.manifest.settings.journal_fsync;
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                report.journal_notes.push("no journal; starting a new one".into());
                self.journal = Journal::new(path, state.journal_id.clone(), state.journal_seq + 1, fsync);
                return self.journal.rewrite(usize::MAX, &FaultInjector::none());
            }
            Err(e) => return Err(Error::io(&path, e)),
        };
        let parsed = journal::parse(&bytes);
        if parsed.journal_id.as_deref() != Some(state.journal_id.as_str()) {
            report.journal_notes.push(format!(
                "journal belongs to another timeline ({:?} vs scene {:?}); undo history not restored",
                parsed.journal_id, state.journal_id
            ));
            if let Some(b) = journal::backup(&path) {
                report.journal_notes.push(format!("old journal kept as {}", b.display()));
            }
            self.journal = Journal::new(path, state.journal_id.clone(), state.journal_seq + 1, fsync);
            return self.journal.rewrite(usize::MAX, &FaultInjector::none());
        }
        if let Some(p) = &parsed.problem {
            report.journal_notes.push(p.clone());
        }
        let base = state.journal_seq;
        let mut undo: Vec<Op> = Vec::new();
        let mut redo: Vec<Op> = Vec::new();
        let mut max_seq = 0;
        let mut cut: Option<(u64, String)> = None; // (byte offset, reason)
        for (e, off) in &parsed.entries {
            let live = e.seq() > base;
            if live && !apply {
                cut = Some((*off, "replay disabled; unsaved journal entries dropped".into()));
                break;
            }
            let res: Result<()> = match e {
                Entry::Header { .. } => Err(op_err("second header")),
                Entry::Do { op, .. } => {
                    let r = if live { self.apply_op(op, None) } else { Ok(()) };
                    if r.is_ok() {
                        undo.push(op.clone());
                        redo.clear();
                    }
                    r
                }
                Entry::Undo { .. } => match undo.last().cloned() {
                    None => Err(op_err("undo entry with empty undo stack")),
                    Some(op) => {
                        let r = if live { self.apply_op(&op.invert(), None) } else { Ok(()) };
                        if r.is_ok() {
                            redo.push(undo.pop().unwrap());
                        }
                        r
                    }
                },
                Entry::Redo { .. } => match redo.last().cloned() {
                    None => Err(op_err("redo entry with empty redo stack")),
                    Some(op) => {
                        let r = if live { self.apply_op(&op, None) } else { Ok(()) };
                        if r.is_ok() {
                            undo.push(redo.pop().unwrap());
                        }
                        r
                    }
                },
            };
            match res {
                Ok(()) => {
                    if live {
                        report.replayed += 1;
                    }
                    max_seq = max_seq.max(e.seq());
                }
                Err(err) => {
                    cut = Some((*off, format!("journal entry seq {} could not be applied ({err}); replay stopped there", e.seq())));
                    break;
                }
            }
        }
        if report.replayed > 0 {
            self.dirty = true;
            self.autosave_dirty = true;
        }
        let next = parsed.header_next_seq.max(max_seq + 1).max(base + 1);
        self.journal = Journal::new(path.clone(), state.journal_id.clone(), next, fsync);
        self.journal.undo = undo;
        self.journal.redo = redo;
        let good_len = match &cut {
            Some((off, why)) => {
                report.journal_notes.push(why.clone());
                *off
            }
            None => parsed.good_len,
        };
        if good_len < parsed.file_len {
            if let Some(b) = journal::backup(&path) {
                report.journal_notes.push(format!("journal before truncation kept as {}", b.display()));
            }
            let f = std::fs::OpenOptions::new().write(true).open(&path).map_err(|e| Error::io(&path, e))?;
            f.set_len(good_len).map_err(|e| Error::io(&path, e))?;
            f.sync_all().map_err(|e| Error::io(&path, e))?;
        }
        Ok(())
    }
}
