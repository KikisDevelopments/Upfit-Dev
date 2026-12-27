//! Import/merge another [`Scene`] (e.g. a lightbar from a second .z3d)
//! into a project, with blob dedupe and name-collision handling.

use crate::atomic::atomic_write;
use crate::blob;
use crate::doc::{mat_to, MaterialDoc, MeshDoc, NodeDoc, NodeId, TextureDoc};
use crate::edit::ImportData;
use crate::error::{Error, Result};
use crate::hash::BlobHash;
use crate::ops::{ImportFragment, Op, Subtree};
use crate::project::Project;
use crate::store;
use glam::Mat4;
use std::collections::{HashMap, HashSet};
use upfit_scene::{NodeKind, Scene};

#[derive(Debug, Clone, Copy)]
pub struct ImportOptions {
    /// Skip the source's `Layer` root nodes and import their children
    /// (ZModeler files always have 4 layers).
    pub flatten_layers: bool,
    /// Reuse an existing material when an identical one (name, shader,
    /// params, textures) is already in the project.
    pub dedupe_materials: bool,
    /// The scene comes from a ZModeler file or a project and its node names were already made to
    /// fit: they are kept as they are (a slot may repeat the name of its compound). Materials
    /// count as identical when only the number the source file gave them differs, and textures of
    /// a material are compared by their content.
    pub same_kind: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions { flatten_layers: true, dedupe_materials: true, same_kind: false }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    /// "node", "material" or "texture"
    pub kind: &'static str,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default)]
pub struct ImportReport {
    /// Ids of the imported top-level nodes.
    pub roots: Vec<NodeId>,
    pub nodes_added: usize,
    pub meshes_added: usize,
    /// Mesh blobs already on disk (identical geometry imported before).
    pub mesh_blobs_deduped: usize,
    pub materials_added: usize,
    pub materials_reused: usize,
    pub textures_added: usize,
    /// Textures whose DDS content already exists in the project.
    pub textures_reused: usize,
    pub renamed: Vec<Renamed>,
    pub blob_bytes_written: u64,
}

/// `name`, `name_2`, `name_3`, ... (case-insensitive uniqueness, as GTA
/// bone/texture names are).
fn unique_name(name: &str, taken: &mut HashSet<String>) -> String {
    let mut cand = name.to_string();
    let mut k = 2;
    while taken.contains(&cand.to_lowercase()) {
        cand = format!("{name}_{k}");
        k += 1;
    }
    taken.insert(cand.to_lowercase());
    cand
}

impl Project {
    pub fn import_scene(&mut self, other: &Scene, under_parent: Option<NodeId>) -> Result<ImportReport> {
        self.import_scene_with(other, under_parent, ImportOptions::default())
    }

    pub fn import_scene_with(&mut self, other: &Scene, under_parent: Option<NodeId>, opts: ImportOptions) -> Result<ImportReport> {
        let (op, data, rep) = self.prepare_import_data(other, under_parent, opts)?;
        self.execute_with(op, Some(data))?;
        Ok(rep)
    }

    /// Like [`Project::import_scene_with`] but does NOT execute: writes the blobs, reserves node
    /// ids and returns the `Op::Import` so a caller can journal it together with other ops as
    /// ONE undo step (`Op::Batch`; the Asset Library's insert). Executing nothing is
    /// harmless (unreferenced blobs are collected by `gc`). The op must be executed before any
    /// other edit changes the mesh/material/texture counts.
    pub fn prepare_import(&mut self, other: &Scene, under_parent: Option<NodeId>, opts: ImportOptions) -> Result<(Op, ImportReport)> {
        self.prepare_import_data(other, under_parent, opts).map(|(op, _, rep)| (op, rep))
    }

    fn prepare_import_data(&mut self, other: &Scene, under_parent: Option<NodeId>, opts: ImportOptions) -> Result<(Op, ImportData, ImportReport)> {
        self.sync_ids();
        let mut rep = ImportReport::default();
        let parent_idx = match under_parent {
            Some(id) => Some(self.node_index(id).ok_or_else(|| Error::Op(format!("import: parent {id} does not exist")))?),
            None => None,
        };
        let mesh_base = self.scene.meshes.len();
        let material_base = self.scene.materials.len();
        let texture_base = self.scene.textures.len();

        // ---- textures: dedupe by DDS content hash
        let mut by_hash: HashMap<BlobHash, usize> = HashMap::new();
        for (i, t) in self.scene.textures.iter().enumerate() {
            let h = self.tex_blob[i].or_else(|| t.dds.as_ref().map(|d| BlobHash::of(d)));
            if let Some(h) = h {
                by_hash.entry(h).or_insert(i);
            }
        }
        let mut tex_names: HashSet<String> = self.scene.textures.iter().map(|t| t.name.to_lowercase()).collect();
        let mut final_tex_name: HashMap<usize, String> = self.scene.textures.iter().enumerate().map(|(i, t)| (i, t.name.clone())).collect();
        let mut new_textures = Vec::new();
        let mut tex_docs = Vec::new();
        let mut tex_map = Vec::with_capacity(other.textures.len());
        for t in &other.textures {
            let h = t.dds.as_ref().map(|d| BlobHash::of(d));
            let reuse = match h {
                Some(h) => by_hash.get(&h).copied(),
                None => {
                    // no pixel data: match by name + metadata
                    let same = |x: &upfit_scene::Texture| {
                        x.dds.is_none() && x.name.eq_ignore_ascii_case(&t.name) && (x.width, x.height, &x.format) == (t.width, t.height, &t.format)
                    };
                    self.scene.textures.iter().position(same).or_else(|| new_textures.iter().position(same).map(|k| texture_base + k))
                }
            };
            if let Some(k) = reuse {
                tex_map.push(k);
                rep.textures_reused += 1;
                continue;
            }
            let name = unique_name(&t.name, &mut tex_names);
            if name != t.name {
                rep.renamed.push(Renamed { kind: "texture", from: t.name.clone(), to: name.clone() });
            }
            let idx = texture_base + new_textures.len();
            if let Some(h) = h {
                by_hash.insert(h, idx);
            }
            let mut nt = t.clone();
            nt.name = name.clone();
            final_tex_name.insert(idx, name);
            tex_docs.push(TextureDoc::from_texture(&nt, h));
            new_textures.push(nt);
            tex_map.push(idx);
        }

        // ---- materials: remap texture refs, dedupe identical
        let mut mat_docs_all: Vec<MaterialDoc> = self.scene.materials.iter().map(MaterialDoc::from_material).collect();
        // for `same_kind`: one form for materials that differ only in file ids and in which copy
        // of the same picture they point at
        let plain = |m: &MaterialDoc| {
            let mut m = m.clone();
            m.source_id = None;
            for tr in &mut m.textures {
                if let Some(t) = tr.texture {
                    let h = if t < texture_base { self.tex_blob[t].or_else(|| self.scene.textures[t].dds.as_ref().map(|d| BlobHash::of(d))) } else { None };
                    let t = h.and_then(|h| by_hash.get(&h).copied()).unwrap_or(t);
                    tr.texture = Some(t);
                    tr.name = String::new();
                }
            }
            m
        };
        let plain_all: Vec<MaterialDoc> = if opts.same_kind { mat_docs_all.iter().map(plain).collect() } else { vec![] };
        let mut mat_names: HashSet<String> = self.scene.materials.iter().map(|m| m.name.to_lowercase()).collect();
        let mut mat_map = Vec::with_capacity(other.materials.len());
        let mut new_mat_docs = Vec::new();
        for m in &other.materials {
            let mut md = MaterialDoc::from_material(m);
            for tr in &mut md.textures {
                if let Some(ti) = tr.texture {
                    let k = *tex_map.get(ti).ok_or_else(|| Error::Op(format!("import: material {:?} references texture {ti} out of range", m.name)))?;
                    tr.texture = Some(k);
                    tr.name = final_tex_name[&k].clone();
                }
            }
            if opts.dedupe_materials {
                let same = mat_docs_all.iter().position(|x| *x == md).or_else(|| {
                    let p = opts.same_kind.then(|| plain(&md))?;
                    plain_all.iter().position(|x| *x == p)
                });
                if let Some(k) = same {
                    mat_map.push(k);
                    rep.materials_reused += 1;
                    continue;
                }
            }
            let name = unique_name(&md.name, &mut mat_names);
            if name != md.name {
                rep.renamed.push(Renamed { kind: "material", from: md.name.clone(), to: name.clone() });
                md.name = name;
            }
            mat_map.push(material_base + new_mat_docs.len());
            mat_docs_all.push(md.clone());
            new_mat_docs.push(md);
        }

        // ---- meshes: always new entries (blob-level dedupe)
        let codec = self.manifest.settings.mesh_codec;
        let mut new_meshes = Vec::with_capacity(other.meshes.len());
        let mut mesh_docs = Vec::with_capacity(other.meshes.len());
        for m in &other.meshes {
            let mut nm = m.clone();
            for s in &mut nm.submeshes {
                s.material = *mat_map.get(s.material).ok_or_else(|| Error::Op(format!("import: mesh {:?} submesh material {} out of range", m.name, s.material)))?;
            }
            let payload = blob::encode_payload(&nm);
            let h = BlobHash::of(&payload);
            let path = store::mesh_path(&self.root, h);
            if path.is_file() && !self.bad_blobs.contains(&h) {
                rep.mesh_blobs_deduped += 1;
            } else {
                crate::atomic::ensure_dir(&self.root.join(store::MESH_DIR), &self.fault)?;
                let file = blob::pack(&payload, codec);
                atomic_write(&path, &file, &self.fault)?;
                rep.blob_bytes_written += file.len() as u64;
                self.bad_blobs.remove(&h);
            }
            mesh_docs.push(MeshDoc::from_mesh(&nm, h));
            new_meshes.push(nm);
        }
        for (t, d) in new_textures.iter().zip(&tex_docs) {
            if let (Some(dds), Some(h)) = (&t.dds, d.blob) {
                let path = store::tex_path(&self.root, h);
                if !(path.is_file() && !self.bad_blobs.contains(&h)) {
                    crate::atomic::ensure_dir(&self.root.join(store::TEX_DIR), &self.fault)?;
                    atomic_write(&path, dds, &self.fault)?;
                    rep.blob_bytes_written += dds.len() as u64;
                    self.bad_blobs.remove(&h);
                }
            }
        }

        // ---- nodes
        let mut node_names: HashSet<String> = self.scene.nodes.iter().map(|n| n.name.to_lowercase()).collect();
        let mut tops: Vec<(usize, Mat4)> = Vec::new();
        for &r in &other.roots {
            let n = &other.nodes[r];
            if opts.flatten_layers && n.kind == NodeKind::Layer {
                tops.extend(n.children.iter().map(|&c| (c, n.local)));
            } else {
                tops.push((r, Mat4::IDENTITY));
            }
        }
        // ids for every imported node (other-scene index -> new id)
        let mut other_ids = vec![NodeId(0); other.nodes.len()];
        let mut subtrees = Vec::with_capacity(tops.len());
        let first_index = match parent_idx {
            Some(p) => self.scene.nodes[p].children.len(),
            None => self.scene.roots.len(),
        };
        for (k, &(top, pre)) in tops.iter().enumerate() {
            // pre-order
            let mut order = Vec::new();
            let mut stack = vec![top];
            while let Some(i) = stack.pop() {
                order.push(i);
                stack.extend(other.nodes[i].children.iter().rev());
            }
            for &i in &order {
                other_ids[i] = NodeId(self.next_id);
                self.next_id += 1;
            }
            let mut nodes = Vec::with_capacity(order.len());
            for &i in &order {
                let src = &other.nodes[i];
                let mut nd = NodeDoc::from_node(src, other_ids[i], &other_ids);
                if i == top {
                    nd.parent = under_parent;
                    if pre != Mat4::IDENTITY {
                        nd.local = mat_to(&(pre * src.local));
                    }
                }
                nd.mesh = match src.mesh {
                    Some(m) if m >= other.meshes.len() => return Err(Error::Op(format!("import: node {:?} mesh {m} out of range", src.name))),
                    Some(m) => Some(mesh_base + m),
                    None => None,
                };
                let name = if opts.same_kind { src.name.clone() } else { unique_name(&src.name, &mut node_names) };
                if name != src.name {
                    rep.renamed.push(Renamed { kind: "node", from: src.name.clone(), to: name.clone() });
                    nd.name = name;
                }
                nodes.push(nd);
            }
            rep.nodes_added += nodes.len();
            rep.roots.push(other_ids[top]);
            subtrees.push(Subtree { parent: under_parent, index: first_index + k, nodes });
        }

        rep.meshes_added = new_meshes.len();
        rep.materials_added = new_mat_docs.len();
        rep.textures_added = new_textures.len();
        let fragment = ImportFragment {
            source_name: if other.name.is_empty() { "scene".into() } else { other.name.clone() },
            mesh_base,
            meshes: mesh_docs,
            material_base,
            materials: new_mat_docs,
            texture_base,
            textures: tex_docs,
            subtrees,
        };
        Ok((Op::Import { fragment: Box::new(fragment) }, ImportData { meshes: new_meshes, textures: new_textures }, rep))
    }
}
