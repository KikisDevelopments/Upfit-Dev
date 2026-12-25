//! Insert a library part as one `SceneEdit`, for callers that collect edits on a
//! scene instead of working on a `Project`: add-on actions. Attach point, siren and credit rules
//! are `insert::prepare`, shared with the project insert; the merge follows
//! `Project::prepare_import` (textures by content, identical materials, free names).

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec3};
use upfit_project::{doc::MaterialDoc, BlobHash};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_instance::InstanceEdit;
use upfit_scene::edit_lod::{LodNodeEntry, LodNodesEdit};
use upfit_scene::edit_rig::RigEdit;
use upfit_scene::{NodeKind, Scene, Texture};

use crate::asset::AssetId;
use crate::credits::PROP_PARTS;
use crate::error::{Error, Result};
use crate::library::{InsertOptions, Library};
use crate::sirens;

/// Where to put the part instead of its stored attach point.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InsertAt {
    /// Under this node (index) instead of the attach bone.
    pub parent: Option<usize>,
    /// World point for the part's origin; replaces the offset.
    pub position: Option<[f32; 3]>,
}

/// An insert, not applied yet.
#[derive(Debug, Clone)]
pub struct InsertEdit {
    pub edit: SceneEdit,
    /// Indices after the edit: top nodes of the part, and every new node.
    pub roots: Vec<usize>,
    pub nodes: Vec<usize>,
    pub attached_to: Option<String>,
    pub siren_map: Vec<(String, String)>,
    pub warnings: Vec<String>,
    /// Vertices added.
    pub vertices: usize,
}

fn unique(name: &str, taken: &mut HashSet<String>) -> String {
    let mut c = name.to_string();
    let mut k = 2;
    while !taken.insert(c.to_lowercase()) {
        c = format!("{name}_{k}");
        k += 1;
    }
    c
}

pub(crate) fn insert_edit(lib: &Library, scene: &Scene, id: &AssetId, opts: &InsertOptions, at: InsertAt, known: &dyn Fn(usize) -> Option<BlobHash>) -> Result<InsertEdit> {
    let mut opts = opts.clone();
    let mut at = at;
    if let Some(p) = at.position {
        // the parent decides what offset the world point is: settle it first
        if at.parent.is_none() {
            opts.offset = Some([0.0; 3]);
            at.parent = crate::insert::prepare(lib, scene, id, &opts, None)?.parent;
        }
        let w = at.parent.map(|i| scene.world_transform(i)).unwrap_or(Mat4::IDENTITY);
        opts.offset = Some(w.inverse().transform_point3(Vec3::from(p)).to_array());
    }
    let mut pre = crate::insert::prepare(lib, scene, id, &opts, at.parent)?;
    let part = std::mem::take(&mut pre.part);
    let mut warnings = std::mem::take(&mut pre.res.warnings);
    let mut edits: Vec<SceneEdit> = vec![];

    // ---- textures
    let mut by_hash: HashMap<BlobHash, usize> = HashMap::new();
    let have: Vec<Option<BlobHash>> = scene.textures.iter().enumerate().map(|(i, t)| t.dds.as_ref().map(|d| BlobHash::of(d)).or_else(|| known(i))).collect();
    for (i, h) in have.iter().enumerate() {
        if let Some(h) = h {
            by_hash.entry(*h).or_insert(i);
        }
    }
    let mut names: HashSet<String> = scene.textures.iter().map(|t| t.name.to_lowercase()).collect();
    let mut tex_name: Vec<String> = scene.textures.iter().map(|t| t.name.clone()).collect();
    let mut tex_map = vec![];
    let mut unsure = vec![];
    for t in &part.textures {
        let hash = t.dds.as_ref().map(|d| BlobHash::of(d));
        let same = |x: &Texture| x.name.eq_ignore_ascii_case(&t.name) && (x.width, x.height, &x.format) == (t.width, t.height, &t.format);
        let twin = scene.textures.iter().zip(&have).position(|(x, h)| h.is_none() && same(x));
        let reuse = match hash {
            Some(h) => by_hash.get(&h).copied(),
            None => twin,
        };
        if let Some(k) = reuse {
            tex_map.push(k);
            continue;
        }
        if hash.is_some() && twin.is_some() {
            unsure.push(t.name.clone());
        }
        let index = tex_name.len();
        let mut n = t.clone();
        n.name = unique(&t.name, &mut names);
        tex_name.push(n.name.clone());
        if let Some(h) = hash {
            by_hash.insert(h, index);
        }
        tex_map.push(index);
        edits.push(SceneEdit::Instance(Box::new(InstanceEdit::AddTexture { index, texture: Box::new(n) })));
    }
    if !unsure.is_empty() {
        warnings.push(format!("added again under a new name, because the model's own texture of that name could not be compared: {}", unsure.join(", ")));
    }

    // ---- materials
    let mut docs: Vec<MaterialDoc> = scene.materials.iter().map(MaterialDoc::from_material).collect();
    let mut names: HashSet<String> = scene.materials.iter().map(|m| m.name.to_lowercase()).collect();
    let mut mat_map = vec![];
    for m in &part.materials {
        let mut m = m.clone();
        for r in &mut m.textures {
            if let Some(t) = r.texture {
                let k = *tex_map.get(t).ok_or_else(|| Error::Other(format!("material {} uses a texture the part does not have", m.name)))?;
                r.texture = Some(k);
                r.name = tex_name[k].clone();
            }
        }
        let doc = MaterialDoc::from_material(&m);
        if let Some(k) = docs.iter().position(|d| opts.merge_materials && *d == doc) {
            mat_map.push(k);
            continue;
        }
        m.name = unique(&m.name, &mut names);
        let index = docs.len();
        docs.push(MaterialDoc::from_material(&m));
        mat_map.push(index);
        edits.push(SceneEdit::AddMaterial { index, material: Box::new(m) });
    }

    // ---- nodes, parents first: every one is a leaf when it is added
    let mut todo: Vec<(usize, Option<usize>, Mat4)> = vec![];
    for &r in part.roots.iter().rev() {
        let n = &part.nodes[r];
        if n.kind == NodeKind::Layer {
            todo.extend(n.children.iter().rev().map(|&c| (c, pre.parent, n.local)));
        } else {
            todo.push((r, pre.parent, Mat4::IDENTITY));
        }
    }
    let mut names: HashSet<String> = scene.nodes.iter().map(|n| n.name.to_lowercase()).collect();
    let mut kids: HashMap<Option<usize>, usize> = HashMap::new();
    let mut mesh_map: HashMap<usize, usize> = HashMap::new();
    let (mut next, mut roots, mut nodes, mut vertices) = (scene.nodes.len(), vec![], vec![], 0);
    let mut root_names = vec![];
    while let Some((i, parent, before)) = todo.pop() {
        let src = &part.nodes[i];
        let mut n = src.clone();
        n.parent = None;
        n.children.clear();
        n.name = unique(&src.name, &mut names);
        if before != Mat4::IDENTITY {
            n.local = before * src.local;
        }
        let index = next;
        next += 1;
        let count = kids.entry(parent).or_insert_with(|| match parent {
            Some(p) => scene.nodes.get(p).map_or(0, |n| n.children.len()),
            None => scene.roots.len(),
        });
        let pos = *count;
        *count += 1;
        if parent == pre.parent {
            roots.push(index);
            root_names.push(n.name.clone());
        }
        nodes.push(index);
        todo.extend(src.children.iter().rev().map(|&c| (c, Some(index), Mat4::IDENTITY)));
        match src.mesh {
            Some(m) if !mesh_map.contains_key(&m) => {
                let mut mesh = part.meshes.get(m).cloned().ok_or_else(|| Error::Other(format!("{} has no geometry in the library", src.name)))?;
                for s in &mut mesh.submeshes {
                    s.material = *mat_map.get(s.material).ok_or_else(|| Error::Other(format!("{} uses a material the part does not have", src.name)))?;
                }
                let Some(parent) = parent else { return Err(Error::Refused(format!("{}: the model has no chassis to attach it to", pre.meta.name))) };
                let mesh_index = scene.meshes.len() + mesh_map.len();
                mesh_map.insert(m, mesh_index);
                vertices += mesh.vertex_count();
                n.mesh = Some(mesh_index);
                let label = format!("Add {}", n.name);
                edits.push(SceneEdit::LodNodes(Box::new(LodNodesEdit { label, remove: vec![], insert: vec![LodNodeEntry { index, parent, pos, node: n, mesh_index, mesh }] })));
            }
            m => {
                n.mesh = m.map(|m| mesh_map[&m]);
                edits.push(SceneEdit::Rig(Box::new(RigEdit::InsertNode { index, parent, pos, node: Box::new(n) })));
            }
        }
    }

    // ---- siren rows and credits
    let mut prop = |key: &str, to: String| edits.push(SceneEdit::SetSceneProp { key: key.into(), from: scene.prop(key).map(str::to_string), to: Some(to) });
    if let Some(to) = pre.siren_prop(scene)? {
        prop(sirens::PROP_SIRENS, to);
    }
    prop(PROP_PARTS, pre.parts_prop(scene, root_names)?);
    Ok(InsertEdit { edit: SceneEdit::Batch { label: pre.res.label.clone(), edits }, roots, nodes, attached_to: pre.res.attached_to.take(), siren_map: std::mem::take(&mut pre.res.siren_map), warnings, vertices })
}
