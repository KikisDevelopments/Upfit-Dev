//! Instance (linked copy) edits: append / remove a mesh and point a node at another
//! mesh. "Make unique" = `AddMesh` (a copy of the shared mesh) + `SetNodeMesh`; "replace with an
//! instance of that part" = `SetNodeMesh` alone. Every step has an exact inverse, so undo is
//! byte-identical (the mesh list, every node's mesh index and the mesh data come back as they
//! were).

use crate::edit::EditError;
use crate::{Mesh, Scene, Texture};

/// One instance edit step.
#[derive(Debug, Clone)]
pub enum InstanceEdit {
    /// Append `mesh` at `index` (must equal the current mesh count).
    AddMesh { index: usize, mesh: Box<Mesh> },
    /// Remove the last mesh (`index` = count - 1); no node may use it. Inverse of `AddMesh`.
    RemoveMesh { index: usize, mesh: Box<Mesh> },
    /// Point node `node` at mesh `to` (it used `from`).
    SetNodeMesh { node: usize, from: usize, to: usize },
    /// Append `texture` (with its pixel data) at `index` (= current texture count): a part
    /// inserted by an add-on brings its textures.
    AddTexture { index: usize, texture: Box<Texture> },
    /// Remove the last texture; no material may use it. Inverse of `AddTexture`.
    RemoveTexture { index: usize, texture: Box<Texture> },
}

fn err<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

impl InstanceEdit {
    pub fn invert(&self) -> InstanceEdit {
        match self {
            InstanceEdit::AddMesh { index, mesh } => InstanceEdit::RemoveMesh { index: *index, mesh: mesh.clone() },
            InstanceEdit::RemoveMesh { index, mesh } => InstanceEdit::AddMesh { index: *index, mesh: mesh.clone() },
            InstanceEdit::SetNodeMesh { node, from, to } => InstanceEdit::SetNodeMesh { node: *node, from: *to, to: *from },
            InstanceEdit::AddTexture { index, texture } => InstanceEdit::RemoveTexture { index: *index, texture: texture.clone() },
            InstanceEdit::RemoveTexture { index, texture } => InstanceEdit::AddTexture { index: *index, texture: texture.clone() },
        }
    }

    pub fn label(&self) -> String {
        match self {
            InstanceEdit::AddMesh { mesh, .. } => format!("Add mesh {}", mesh.name),
            InstanceEdit::RemoveMesh { mesh, .. } => format!("Remove mesh {}", mesh.name),
            InstanceEdit::SetNodeMesh { .. } => "Change mesh".into(),
            InstanceEdit::AddTexture { texture, .. } => format!("Add texture {}", texture.name),
            InstanceEdit::RemoveTexture { texture, .. } => format!("Remove texture {}", texture.name),
        }
    }

    /// Apply; on error the scene is unchanged.
    pub fn apply(&self, scene: &mut Scene) -> Result<(), EditError> {
        match self {
            InstanceEdit::AddMesh { index, mesh } => {
                if *index != scene.meshes.len() {
                    return err(format!("add mesh at {index}: scene has {} meshes", scene.meshes.len()));
                }
                scene.meshes.push((**mesh).clone());
            }
            InstanceEdit::RemoveMesh { index, mesh } => {
                if *index + 1 != scene.meshes.len() {
                    return err(format!("remove mesh {index}: only the last mesh can be removed"));
                }
                let cur = &scene.meshes[*index];
                if cur.positions.len() != mesh.positions.len() || cur.indices.len() != mesh.indices.len() {
                    return err(format!("remove mesh {index}: mesh differs from the recorded one"));
                }
                if let Some(n) = scene.nodes.iter().find(|n| n.mesh == Some(*index)) {
                    return err(format!("remove mesh {index}: still used by '{}'", n.name));
                }
                scene.meshes.pop();
            }
            InstanceEdit::SetNodeMesh { node, from, to } => {
                if *to >= scene.meshes.len() {
                    return err(format!("change mesh: mesh {to} does not exist"));
                }
                let Some(n) = scene.nodes.get_mut(*node) else { return err(format!("change mesh: node {node} does not exist")) };
                if n.mesh != Some(*from) {
                    return err(format!("change mesh of '{}': it uses {:?}, expected {from}", n.name, n.mesh));
                }
                n.mesh = Some(*to);
            }
            InstanceEdit::AddTexture { index, texture } => {
                if *index != scene.textures.len() {
                    return err(format!("add texture at {index}: scene has {} textures", scene.textures.len()));
                }
                scene.textures.push((**texture).clone());
            }
            InstanceEdit::RemoveTexture { index, texture } => {
                if *index + 1 != scene.textures.len() {
                    return err(format!("remove texture {index}: only the last texture can be removed"));
                }
                if scene.textures[*index].name != texture.name {
                    return err(format!("remove texture {index}: it is not {}", texture.name));
                }
                if let Some(m) = scene.materials.iter().find(|m| m.textures.iter().any(|t| t.texture == Some(*index))) {
                    return err(format!("remove texture {index}: still used by material '{}'", m.name));
                }
                scene.textures.pop();
            }
        }
        Ok(())
    }
}
