//! Undoable scene edits + an undo/redo command stack.
//!
//! Every [`SceneEdit`] carries the old and the new value, so [`SceneEdit::invert`] is pure and
//! the stack needs no snapshots. The app routes every editing tool through [`History::apply`]
//! (Materials editor today; transforms, vertex paint, per-poly assign next). The project format
//! (`upfit-project`) mirrors these as journaled `Op`s for crash recovery.
//!
//! Continuous controls (slider drags) pass a *merge key*: consecutive edits with the same key
//! collapse into one undo step that keeps the value from before the drag. Vertex-paint strokes
//! use the same mechanism: every brush dab is a sparse [`VcolDelta`], dabs of one
//! stroke merge into one step.

use crate::vcol::{Rgba, VcolDelta};
use crate::{Material, Scene};

#[derive(Debug, Clone)]
pub enum SceneEdit {
    /// Move faces of a mesh to another material's sub-mesh (per-polygon assign;
    /// see [`crate::edit_faces`]).
    SetFaceMaterial(Box<crate::edit_faces::FaceMaterialEdit>),
    /// Replace material `index` (`from` = value before, `to` = value after).
    SetMaterial { index: usize, from: Box<Material>, to: Box<Material> },
    /// Append a material at `index` (must equal the current material count).
    AddMaterial { index: usize, material: Box<Material> },
    /// Remove the last material (`index` = count - 1); it must be unreferenced.
    RemoveMaterial { index: usize, material: Box<Material> },
    /// Point sub-mesh `submesh` of mesh `mesh` at another material.
    SetSubmeshMaterial { mesh: usize, submesh: usize, from: usize, to: usize },
    /// Sparse change of vertex-colour set `set` of mesh `mesh` (vertex paint).
    SetVertexColors { mesh: usize, set: usize, delta: VcolDelta },
    /// Append colour set `set` (= current set count) filled with `fill` (ZModeler's "Primary
    /// colour" format toggle; the exporter's default when a mesh has none is white).
    AddColorSet { mesh: usize, set: usize, fill: Rgba },
    /// Remove the last colour set; it must be uniformly `fill` (inverse of AddColorSet).
    RemoveColorSet { mesh: usize, set: usize, fill: Rgba },
    /// Set (`to: Some`), add (`from: None`, appended) or remove (`to: None`) a node property
    /// (e.g. `upfit.vertex_ids`, the per-vertex light ID the exporter writes into Colour0 alpha).
    SetNodeProp { node: usize, key: String, from: Option<String>, to: Option<String> },
    /// Node hierarchy / transform / name / bone-property edit ([`crate::edit_rig`]).
    Rig(Box<crate::edit_rig::RigEdit>),
    /// Add / remove a collision mesh node ([`crate::edit_collision`]).
    Collision(Box<crate::edit_collision::CollisionEdit>),
    /// Add / remove / replace LOD mesh nodes as one step (auto-LOD,
    /// [`crate::edit_lod`]); index-exact, so undo is byte-identical.
    LodNodes(Box<crate::edit_lod::LodNodesEdit>),
    /// Geometry edit of one mesh (mesh editing, [`crate::edit_mesh`]): compact
    /// vertex / triangle deltas, byte-identical undo.
    Mesh(Box<crate::edit_mesh::MeshEdit>),
    /// Add / remove a mesh or point a node at another mesh (instances,
    /// [`crate::edit_instance`]); exact inverse.
    Instance(Box<crate::edit_instance::InstanceEdit>),
    /// Set / add (`from: None`, appended) / remove (`to: None`) a document property
    /// ([`Scene::props`]; the lighting editor's carcols data).
    SetSceneProp { key: String, from: Option<String>, to: Option<String> },
    /// Several edits as one undo step.
    Batch { label: String, edits: Vec<SceneEdit> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError(pub String);

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for EditError {}

fn err<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

impl SceneEdit {
    pub fn invert(&self) -> SceneEdit {
        match self {
            SceneEdit::SetFaceMaterial(f) => SceneEdit::SetFaceMaterial(Box::new(f.invert())),
            SceneEdit::SetMaterial { index, from, to } => SceneEdit::SetMaterial { index: *index, from: to.clone(), to: from.clone() },
            SceneEdit::AddMaterial { index, material } => SceneEdit::RemoveMaterial { index: *index, material: material.clone() },
            SceneEdit::RemoveMaterial { index, material } => SceneEdit::AddMaterial { index: *index, material: material.clone() },
            SceneEdit::SetSubmeshMaterial { mesh, submesh, from, to } => SceneEdit::SetSubmeshMaterial { mesh: *mesh, submesh: *submesh, from: *to, to: *from },
            SceneEdit::SetVertexColors { mesh, set, delta } => SceneEdit::SetVertexColors { mesh: *mesh, set: *set, delta: delta.invert() },
            SceneEdit::AddColorSet { mesh, set, fill } => SceneEdit::RemoveColorSet { mesh: *mesh, set: *set, fill: *fill },
            SceneEdit::RemoveColorSet { mesh, set, fill } => SceneEdit::AddColorSet { mesh: *mesh, set: *set, fill: *fill },
            SceneEdit::SetNodeProp { node, key, from, to } => SceneEdit::SetNodeProp { node: *node, key: key.clone(), from: to.clone(), to: from.clone() },
            SceneEdit::Rig(r) => SceneEdit::Rig(Box::new(r.invert())),
            SceneEdit::Collision(c) => SceneEdit::Collision(Box::new(c.invert())),
            SceneEdit::LodNodes(l) => SceneEdit::LodNodes(Box::new(l.invert())),
            SceneEdit::Mesh(m) => SceneEdit::Mesh(Box::new(m.invert())),
            SceneEdit::Instance(x) => SceneEdit::Instance(Box::new(x.invert())),
            SceneEdit::SetSceneProp { key, from, to } => SceneEdit::SetSceneProp { key: key.clone(), from: to.clone(), to: from.clone() },
            SceneEdit::Batch { label, edits } => SceneEdit::Batch { label: label.clone(), edits: edits.iter().rev().map(SceneEdit::invert).collect() },
        }
    }

    /// Meshes whose vertex colours this edit changes (viewport colour-buffer refresh).
    pub fn touched_meshes(&self, out: &mut Vec<usize>) {
        match self {
            SceneEdit::SetVertexColors { mesh, .. } | SceneEdit::AddColorSet { mesh, .. } | SceneEdit::RemoveColorSet { mesh, .. } => out.push(*mesh),
            SceneEdit::Batch { edits, .. } => edits.iter().for_each(|e| e.touched_meshes(out)),
            _ => {}
        }
    }

    /// Nodes whose properties this edit changes.
    pub fn touched_nodes(&self, out: &mut Vec<usize>) {
        match self {
            SceneEdit::SetNodeProp { node, .. } => out.push(*node),
            SceneEdit::Batch { edits, .. } => edits.iter().for_each(|e| e.touched_nodes(out)),
            _ => {}
        }
    }

    pub fn label(&self) -> String {
        match self {
            SceneEdit::SetFaceMaterial(f) => f.label(),
            SceneEdit::SetMaterial { to, .. } => format!("Edit material {}", to.name),
            SceneEdit::AddMaterial { material, .. } => format!("Add material {}", material.name),
            SceneEdit::RemoveMaterial { material, .. } => format!("Remove material {}", material.name),
            SceneEdit::SetSubmeshMaterial { .. } => "Assign material".into(),
            SceneEdit::SetVertexColors { delta, .. } => format!("Vertex paint ({} vertices)", delta.len()),
            SceneEdit::AddColorSet { set, .. } => format!("Add colour set {set}"),
            SceneEdit::RemoveColorSet { set, .. } => format!("Remove colour set {set}"),
            SceneEdit::SetNodeProp { key, .. } => format!("Set {key}"),
            SceneEdit::Rig(r) => r.label(),
            SceneEdit::Collision(c) => c.label(),
            SceneEdit::LodNodes(l) => l.label(),
            SceneEdit::Mesh(m) => m.label(),
            SceneEdit::Instance(x) => x.label(),
            SceneEdit::SetSceneProp { key, .. } => scene_prop_label(key),
            SceneEdit::Batch { label, .. } => label.clone(),
        }
    }

    /// Meshes whose geometry (vertex / triangle data, sub-mesh table) this edit changes through
    /// [`SceneEdit::Mesh`] (viewport re-upload, bounds, LOD staleness).
    pub fn geometry_meshes(&self, out: &mut Vec<usize>) {
        match self {
            SceneEdit::Mesh(m) => out.push(m.mesh),
            SceneEdit::Batch { edits, .. } => edits.iter().for_each(|e| e.geometry_meshes(out)),
            _ => {}
        }
    }

    /// Materials whose value or usage this edit changes (for viewport/validation refresh).
    pub fn touched_materials(&self, out: &mut Vec<usize>) {
        match self {
            SceneEdit::SetFaceMaterial(f) => f.touched_materials(out),
            SceneEdit::SetMaterial { index, .. } | SceneEdit::AddMaterial { index, .. } | SceneEdit::RemoveMaterial { index, .. } => out.push(*index),
            SceneEdit::SetSubmeshMaterial { from, to, .. } => out.extend([*from, *to]),
            SceneEdit::Batch { edits, .. } => edits.iter().for_each(|e| e.touched_materials(out)),
            _ => {}
        }
    }

    /// True when the edit changes which material a sub-mesh uses or the material count.
    pub fn changes_assignment(&self) -> bool {
        match self {
            SceneEdit::SetMaterial { .. } => false,
            SceneEdit::SetVertexColors { .. } | SceneEdit::AddColorSet { .. } | SceneEdit::RemoveColorSet { .. } | SceneEdit::SetNodeProp { .. } => false,
            SceneEdit::Rig(_) | SceneEdit::SetSceneProp { .. } => false,
            SceneEdit::Collision(_) => false,
            SceneEdit::Batch { edits, .. } => edits.iter().any(SceneEdit::changes_assignment),
            _ => true,
        }
    }

    /// Apply to `scene`; preconditions are checked and on error the scene is unchanged.
    pub fn apply(&self, scene: &mut Scene) -> Result<(), EditError> {
        match self {
            SceneEdit::SetFaceMaterial(f) => f.apply(scene)?,
            SceneEdit::SetMaterial { index, to, .. } => {
                let Some(m) = scene.materials.get_mut(*index) else { return err(format!("material {index} does not exist")) };
                *m = (**to).clone();
            }
            SceneEdit::AddMaterial { index, material } => {
                if *index != scene.materials.len() {
                    return err(format!("add material at {index}: scene has {} materials", scene.materials.len()));
                }
                scene.materials.push((**material).clone());
            }
            SceneEdit::RemoveMaterial { index, .. } => {
                if *index + 1 != scene.materials.len() {
                    return err(format!("remove material {index}: only the last material ({}) can be removed", scene.materials.len().saturating_sub(1)));
                }
                if scene.meshes.iter().any(|m| m.submeshes.iter().any(|s| s.material == *index)) {
                    return err(format!("remove material {index}: still assigned to geometry"));
                }
                scene.materials.pop();
            }
            SceneEdit::SetSubmeshMaterial { mesh, submesh, from, to } => {
                if *to >= scene.materials.len() {
                    return err(format!("assign: material {to} does not exist"));
                }
                let Some(s) = scene.meshes.get_mut(*mesh).and_then(|m| m.submeshes.get_mut(*submesh)) else {
                    return err(format!("assign: mesh {mesh} sub-mesh {submesh} does not exist"));
                };
                if s.material != *from {
                    return err(format!("assign: mesh {mesh} sub-mesh {submesh} uses material {}, expected {from}", s.material));
                }
                s.material = *to;
            }
            SceneEdit::SetVertexColors { mesh, set, delta } => {
                let Some(m) = scene.meshes.get_mut(*mesh) else { return err(format!("vertex colours: mesh {mesh} does not exist")) };
                let Some(c) = m.colors.get_mut(*set) else { return err(format!("vertex colours: mesh {mesh} has no colour set {set}")) };
                if let Err(e) = delta.check(c) {
                    return err(format!("vertex colours of mesh {mesh} set {set}: {e}"));
                }
                delta.write(c);
            }
            SceneEdit::AddColorSet { mesh, set, fill } => {
                let Some(m) = scene.meshes.get_mut(*mesh) else { return err(format!("add colour set: mesh {mesh} does not exist")) };
                if *set != m.colors.len() {
                    return err(format!("add colour set {set}: mesh {mesh} has {} sets", m.colors.len()));
                }
                let n = m.positions.len();
                m.colors.push(vec![*fill; n]);
            }
            SceneEdit::RemoveColorSet { mesh, set, fill } => {
                let Some(m) = scene.meshes.get_mut(*mesh) else { return err(format!("remove colour set: mesh {mesh} does not exist")) };
                if *set + 1 != m.colors.len() {
                    return err(format!("remove colour set {set}: only the last set of mesh {mesh} can be removed"));
                }
                if m.colors[*set].iter().any(|c| c != fill) {
                    return err(format!("remove colour set {set} of mesh {mesh}: it holds painted colours"));
                }
                m.colors.pop();
            }
            SceneEdit::SetNodeProp { node, key, from, to } => {
                let Some(n) = scene.nodes.get_mut(*node) else { return err(format!("set property: node {node} does not exist")) };
                let pos = n.props.iter().position(|(k, _)| k == key);
                let cur = pos.map(|p| &n.props[p].1);
                if cur != from.as_ref() {
                    return err(format!("set property {key} on node {node}: current value differs from the recorded one"));
                }
                match (pos, to) {
                    (Some(p), Some(v)) => n.props[p].1 = v.clone(),
                    (Some(p), None) => {
                        n.props.remove(p);
                    }
                    (None, Some(v)) => n.props.push((key.clone(), v.clone())),
                    (None, None) => {}
                }
            }
            SceneEdit::Rig(r) => r.apply(scene)?,
            SceneEdit::Collision(c) => c.apply(scene)?,
            SceneEdit::LodNodes(l) => l.apply(scene)?,
            SceneEdit::Mesh(m) => m.apply(scene)?,
            SceneEdit::Instance(x) => x.apply(scene)?,
            SceneEdit::SetSceneProp { key, from, to } => {
                let pos = scene.props.iter().position(|(k, _)| k == key);
                let cur = pos.map(|p| &scene.props[p].1);
                if cur != from.as_ref() {
                    return err(format!("set document property {key}: current value differs from the recorded one"));
                }
                match (pos, to) {
                    (Some(p), Some(v)) => scene.props[p].1 = v.clone(),
                    (Some(p), None) => {
                        scene.props.remove(p);
                    }
                    (None, Some(v)) => scene.props.push((key.clone(), v.clone())),
                    (None, None) => {}
                }
            }
            SceneEdit::Batch { edits, .. } => {
                for (k, e) in edits.iter().enumerate() {
                    if let Err(x) = e.apply(scene) {
                        for done in edits[..k].iter().rev() {
                            done.invert().apply(scene).expect("rollback of a just-applied edit");
                        }
                        return Err(x);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Undo/redo command stack over [`SceneEdit`]s.
#[derive(Debug, Clone)]
pub struct History {
    undo: Vec<(SceneEdit, Option<String>)>,
    redo: Vec<SceneEdit>,
    /// Oldest entries are dropped beyond this many undo steps.
    pub limit: usize,
    /// Bumped on every change (apply/undo/redo): cheap "document changed" signal.
    pub revision: u64,
    /// Revision at the last save (dirty = revision != saved_revision).
    pub saved_revision: u64,
}

impl Default for History {
    fn default() -> Self {
        History { undo: Vec::new(), redo: Vec::new(), limit: 500, revision: 0, saved_revision: 0 }
    }
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply and record an edit (clears redo).
    pub fn apply(&mut self, scene: &mut Scene, edit: SceneEdit) -> Result<(), EditError> {
        self.apply_merge(scene, edit, None)
    }

    /// Apply and record; when `merge` equals the key of the previous step, the two collapse into
    /// one step (only for material replacements of the same set of materials).
    pub fn apply_merge(&mut self, scene: &mut Scene, edit: SceneEdit, merge: Option<&str>) -> Result<(), EditError> {
        edit.apply(scene)?;
        self.revision += 1;
        self.redo.clear();
        if let (Some(k), Some((prev, Some(pk)))) = (merge, self.undo.last_mut()) {
            if pk == k {
                if let Some(m) = merge_into(prev, &edit) {
                    *prev = m;
                    return Ok(());
                }
            }
        }
        self.undo.push((edit, merge.map(str::to_string)));
        if self.undo.len() > self.limit {
            let n = self.undo.len() - self.limit;
            self.undo.drain(..n);
        }
        Ok(())
    }

    /// Undo the last step; returns its label.
    pub fn undo(&mut self, scene: &mut Scene) -> Result<Option<String>, EditError> {
        let Some((e, _)) = self.undo.pop() else { return Ok(None) };
        if let Err(x) = e.invert().apply(scene) {
            self.undo.push((e, None));
            return Err(x);
        }
        self.revision += 1;
        let l = e.label();
        self.redo.push(e);
        Ok(Some(l))
    }

    /// Redo the last undone step; returns its label.
    pub fn redo(&mut self, scene: &mut Scene) -> Result<Option<String>, EditError> {
        let Some(e) = self.redo.pop() else { return Ok(None) };
        if let Err(x) = e.apply(scene) {
            self.redo.push(e);
            return Err(x);
        }
        self.revision += 1;
        let l = e.label();
        self.undo.push((e, None));
        Ok(Some(l))
    }

    /// Labels of the steps that can be undone, oldest first.
    pub fn undo_labels(&self) -> Vec<String> {
        self.undo.iter().map(|e| e.0.label()).collect()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_label(&self) -> Option<String> {
        self.undo.last().map(|(e, _)| e.label())
    }
    pub fn redo_label(&self) -> Option<String> {
        self.redo.last().map(SceneEdit::label)
    }
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }
    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }
    /// The most recent step (for tools that mirror edits elsewhere, e.g. a project journal).
    pub fn last(&self) -> Option<&SceneEdit> {
        self.undo.last().map(|(e, _)| e)
    }
    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }
    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
    }
    /// Forget all steps (new document).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.revision += 1;
        self.saved_revision = self.revision;
    }
}

/// `prev` followed by `next` as one edit, when both replace the same materials, or when both
/// are vertex-paint edits (colour deltas, colour-set creation, node properties).
fn merge_into(prev: &SceneEdit, next: &SceneEdit) -> Option<SceneEdit> {
    if is_paint(prev) && is_paint(next) {
        return Some(merge_paint(prev, next));
    }
    match (prev, next) {
        (SceneEdit::SetMaterial { index: a, from, .. }, SceneEdit::SetMaterial { index: b, to, .. }) if a == b => {
            Some(SceneEdit::SetMaterial { index: *a, from: from.clone(), to: to.clone() })
        }
        // gizmo / numeric-field drags: one undo step per drag of the same node
        (SceneEdit::Rig(a), SceneEdit::Rig(b)) => match (&**a, &**b) {
            (crate::edit_rig::RigEdit::SetTransform { node: na, from, .. }, crate::edit_rig::RigEdit::SetTransform { node: nb, to, .. }) if na == nb => {
                Some(SceneEdit::Rig(Box::new(crate::edit_rig::RigEdit::SetTransform { node: *na, from: *from, to: *to })))
            }
            (crate::edit_rig::RigEdit::SetProps { node: na, from, .. }, crate::edit_rig::RigEdit::SetProps { node: nb, to, .. }) if na == nb => {
                Some(SceneEdit::Rig(Box::new(crate::edit_rig::RigEdit::SetProps { node: *na, from: from.clone(), to: to.clone() })))
            }
            _ => None,
        },
        // lighting editor drags (BPM, intensity, ...): one step per drag of the same property
        (SceneEdit::SetSceneProp { key: ka, from, .. }, SceneEdit::SetSceneProp { key: kb, to, .. }) if ka == kb => {
            Some(SceneEdit::SetSceneProp { key: ka.clone(), from: from.clone(), to: to.clone() })
        }
        // mesh-editing gizmo drags: in-place attribute changes of one mesh merge
        (SceneEdit::Mesh(a), SceneEdit::Mesh(b)) => a.merge_then(b).map(|m| SceneEdit::Mesh(Box::new(m))),
        (SceneEdit::Batch { label, edits: pe }, SceneEdit::Batch { edits: ne, .. }) if pe.len() == ne.len() => {
            let edits: Option<Vec<SceneEdit>> = pe.iter().zip(ne).map(|(p, n)| merge_into(p, n)).collect();
            edits.map(|edits| SceneEdit::Batch { label: label.clone(), edits })
        }
        _ => None,
    }
}

/// Undo label of a document-property edit.
fn scene_prop_label(key: &str) -> String {
    match key {
        "upfit.carcols.sirens" => "Edit siren setting".into(),
        "upfit.carcols.lights" => "Edit light setting".into(),
        "upfit.siren_limit" => "Siren limit".into(),
        k => format!("Set {k}"),
    }
}

fn is_paint(e: &SceneEdit) -> bool {
    match e {
        SceneEdit::SetVertexColors { .. } | SceneEdit::AddColorSet { .. } | SceneEdit::SetNodeProp { .. } => true,
        SceneEdit::Batch { edits, .. } => edits.iter().all(is_paint),
        _ => false,
    }
}

fn flatten<'a>(e: &'a SceneEdit, out: &mut Vec<&'a SceneEdit>) {
    match e {
        SceneEdit::Batch { edits, .. } => edits.iter().for_each(|x| flatten(x, out)),
        x => out.push(x),
    }
}

/// Coalesce two paint edits: colour-set creations first (in order), then one delta per
/// (mesh, set) and one property change per (node, key). Independent keys commute, so applying
/// the result to the state before `prev` gives the state after `next`.
fn merge_paint(prev: &SceneEdit, next: &SceneEdit) -> SceneEdit {
    let mut all = Vec::new();
    flatten(prev, &mut all);
    flatten(next, &mut all);
    let mut sets = Vec::new();
    let mut deltas: Vec<((usize, usize), VcolDelta)> = Vec::new();
    let mut props: Vec<((usize, String), Option<String>, Option<String>)> = Vec::new();
    for e in all {
        match e {
            SceneEdit::AddColorSet { .. } => sets.push(e.clone()),
            SceneEdit::SetVertexColors { mesh, set, delta } => match deltas.iter_mut().find(|(k, _)| *k == (*mesh, *set)) {
                Some((_, d)) => *d = d.then(delta),
                None => deltas.push(((*mesh, *set), delta.clone())),
            },
            SceneEdit::SetNodeProp { node, key, from, to } => match props.iter_mut().find(|(k, _, _)| k.0 == *node && &k.1 == key) {
                Some((_, _, t)) => *t = to.clone(),
                None => props.push(((*node, key.clone()), from.clone(), to.clone())),
            },
            _ => unreachable!("merge_paint on a non-paint edit"),
        }
    }
    let label = match prev {
        SceneEdit::Batch { label, .. } => label.clone(),
        _ => "Vertex paint".into(),
    };
    let mut edits = sets;
    edits.extend(deltas.into_iter().filter(|(_, d)| !d.is_empty()).map(|((mesh, set), delta)| SceneEdit::SetVertexColors { mesh, set, delta }));
    edits.extend(props.into_iter().filter(|(_, f, t)| f != t).map(|((node, key), from, to)| SceneEdit::SetNodeProp { node, key, from, to }));
    SceneEdit::Batch { label, edits }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mesh, ParamValue, ShaderParam, SubMesh};

    fn scene() -> Scene {
        let mut s = Scene::default();
        let mut m = Material::named("paint");
        m.shader_params = Some(vec![ShaderParam { name: "specularIntensityMult".into(), value: ParamValue::Vectors(vec![[0.15, 0.0, 0.0, 0.0]]) }]);
        s.materials.push(m);
        s.materials.push(Material::named("glass"));
        s.meshes.push(Mesh { submeshes: vec![SubMesh { material: 0, start: 0, count: 3 }, SubMesh { material: 1, start: 3, count: 3 }], ..Default::default() });
        s
    }

    fn spec(s: &Scene, i: usize) -> f32 {
        s.materials[i].param_vec("specularintensitymult").unwrap()[0]
    }

    fn set_spec(s: &Scene, i: usize, v: f32) -> SceneEdit {
        let from = Box::new(s.materials[i].clone());
        let mut to = from.clone();
        to.set_param_value("specularIntensityMult", ParamValue::Vectors(vec![[v, 0.0, 0.0, 0.0]]));
        SceneEdit::SetMaterial { index: i, from, to }
    }

    #[test]
    fn undo_redo_and_merge() {
        let mut s = scene();
        let mut h = History::new();
        // a drag: three edits with one key = one undo step back to 0.15
        for v in [0.3, 0.5, 0.9] {
            let e = set_spec(&s, 0, v);
            h.apply_merge(&mut s, e, Some("drag1")).unwrap();
        }
        assert_eq!(h.undo_depth(), 1);
        assert_eq!(spec(&s, 0), 0.9);
        let e = set_spec(&s, 0, 2.0);
        h.apply(&mut s, e).unwrap();
        assert_eq!(h.undo_depth(), 2);
        assert!(h.is_dirty());
        h.undo(&mut s).unwrap();
        assert_eq!(spec(&s, 0), 0.9);
        h.undo(&mut s).unwrap();
        assert_eq!(spec(&s, 0), 0.15);
        assert_eq!(h.undo(&mut s).unwrap(), None);
        h.redo(&mut s).unwrap();
        assert_eq!(spec(&s, 0), 0.9);
        assert!(h.can_redo());
        // a new edit clears redo
        let e = set_spec(&s, 0, 1.0);
        h.apply(&mut s, e).unwrap();
        assert!(!h.can_redo());
    }

    #[test]
    fn vertex_paint_stroke_merges_into_one_step() {
        use crate::vcol::VcolDelta;
        let mut s = scene();
        s.meshes[0].positions = vec![[0.0; 3]; 4];
        s.nodes.push(crate::Node::new("lens", crate::NodeKind::Mesh));
        let mut h = History::new();
        // first dab creates the colour set, later dabs paint more vertices
        let e = SceneEdit::Batch {
            label: "Paint stroke".into(),
            edits: vec![
                SceneEdit::AddColorSet { mesh: 0, set: 0, fill: [255; 4] },
                SceneEdit::SetVertexColors { mesh: 0, set: 0, delta: VcolDelta::between(&[[255; 4]; 4], [(0, [255, 255, 255, 3])]) },
                SceneEdit::SetNodeProp { node: 0, key: "upfit.vertex_ids".into(), from: None, to: Some("4:0".into()) },
            ],
        };
        h.apply_merge(&mut s, e, Some("stroke1")).unwrap();
        for v in 1..4u32 {
            let d = VcolDelta::between(&s.meshes[0].colors[0], [(v, [255, 255, 255, 3])]);
            let to = if v == 3 { "4:3".to_string() } else { format!("{}:3,{}:0", v + 1, 3 - v) };
            let from = s.nodes[0].props[0].1.clone();
            let e = SceneEdit::Batch { label: "dab".into(), edits: vec![SceneEdit::SetVertexColors { mesh: 0, set: 0, delta: d }, SceneEdit::SetNodeProp { node: 0, key: "upfit.vertex_ids".into(), from: Some(from), to: Some(to) }] };
            h.apply_merge(&mut s, e, Some("stroke1")).unwrap();
        }
        assert_eq!(h.undo_depth(), 1);
        assert_eq!(h.undo_label().as_deref(), Some("Paint stroke"));
        assert!(s.meshes[0].colors[0].iter().all(|c| c[3] == 3));
        h.undo(&mut s).unwrap();
        assert!(s.meshes[0].colors.is_empty(), "undo removes the set the stroke created");
        assert!(s.nodes[0].props.is_empty());
        h.redo(&mut s).unwrap();
        assert_eq!(s.nodes[0].props[0].1, "4:3");
        // a stale delta is refused and changes nothing
        let bad = SceneEdit::SetVertexColors { mesh: 0, set: 0, delta: VcolDelta::between(&[[0; 4]; 4], [(1, [9; 4])]) };
        assert!(h.apply(&mut s, bad).is_err());
        // removing a painted set is refused
        assert!(SceneEdit::RemoveColorSet { mesh: 0, set: 0, fill: [255; 4] }.apply(&mut s).is_err());
    }

    #[test]
    fn duplicate_assign_and_rollback() {
        let mut s = scene();
        let mut h = History::new();
        let mut dup = s.materials[0].clone();
        dup.name.push_str(" copy");
        let e = SceneEdit::Batch {
            label: "Duplicate + assign".into(),
            edits: vec![
                SceneEdit::AddMaterial { index: 2, material: Box::new(dup) },
                SceneEdit::SetSubmeshMaterial { mesh: 0, submesh: 1, from: 1, to: 2 },
            ],
        };
        h.apply(&mut s, e).unwrap();
        assert_eq!(s.materials.len(), 3);
        assert_eq!(s.meshes[0].submeshes[1].material, 2);
        // removing a referenced material is refused
        let bad = SceneEdit::RemoveMaterial { index: 2, material: Box::new(s.materials[2].clone()) };
        assert!(bad.apply(&mut s).is_err());
        // a failing batch rolls back
        let bad = SceneEdit::Batch {
            label: "bad".into(),
            edits: vec![SceneEdit::SetSubmeshMaterial { mesh: 0, submesh: 0, from: 0, to: 1 }, SceneEdit::SetSubmeshMaterial { mesh: 0, submesh: 1, from: 9, to: 0 }],
        };
        assert!(h.apply(&mut s, bad).is_err());
        assert_eq!(s.meshes[0].submeshes[0].material, 0);
        h.undo(&mut s).unwrap();
        assert_eq!(s.materials.len(), 2);
        assert_eq!(s.meshes[0].submeshes[1].material, 1);
    }
}
