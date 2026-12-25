//! Whole-file typed view (port of z3d.py `load_scene` + `summarize`).
//! Errors in individual objects are collected, not raised.

use crate::container::Z3dFile;
use crate::material::{decode_material, MaterialRec};
use crate::nodes::{decode_node, decode_scene, Layer, NodeRec, TreeNode, NODE_CLASSES};
use crate::polymesh::PolyMesh;
use crate::prim::{hex, rstr, u32_at};
use crate::textures::{decode_textures, TexturesRec};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub struct ChunkSummary {
    pub tag: String,
    pub size: usize,
    /// (inner chunk count, uncompressed size) for SBST
    pub sbst: Option<(usize, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InfoRec {
    Parsed { key: String, raw_tail: Vec<u8> },
    Raw(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Counts {
    pub nodes: usize,
    pub scene_nodes: usize,
    pub mesh_nodes: usize,
    pub dummy_nodes: usize,
    pub compound_nodes: usize,
    pub uv_mesh_nodes: usize,
    pub polymeshes: usize,
    pub geometry_vertices: usize,
    pub geometry_faces: usize,
    pub geometry_triangles: usize,
    pub materials: usize,
    pub textures: usize,
    pub embedded_texture_bytes: u64,
    /// (format as "0x..", count) in first-seen order
    pub vertex_formats: Vec<(String, usize)>,
    pub bbox_oracle_failures: usize,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub file: String,
    pub version: String,
    pub declared_object_count: u32,
    pub objects: usize,
    pub chunks: Vec<ChunkSummary>,
    pub info: Option<InfoRec>,
    /// class -> count, first-seen order
    pub classes: Vec<(String, usize)>,
    pub textures: TexturesRec,
    pub materials: Vec<MaterialRec>,
    pub material_list: Option<Vec<u32>>,
    pub scene_tree: Vec<Layer>,
    /// Node records in DECL order.
    pub nodes: Vec<NodeRec>,
    pub node_index: HashMap<u32, usize>,
    /// Decoded CPolyMesh objects in DECL order.
    pub meshes: Vec<(u32, PolyMesh)>,
    pub mesh_index: HashMap<u32, usize>,
    pub counts: Counts,
    pub errors: Vec<String>,
}

impl Project {
    pub fn node(&self, id: u32) -> Option<&NodeRec> {
        self.node_index.get(&id).map(|&i| &self.nodes[i])
    }
    pub fn mesh(&self, id: u32) -> Option<&PolyMesh> {
        self.mesh_index.get(&id).map(|&i| &self.meshes[i].1)
    }
    pub fn material(&self, id: u32) -> Option<&MaterialRec> {
        self.materials.iter().find(|m| m.id == id)
    }

    pub fn load(z: &Z3dFile) -> Self {
        let mut errors = Vec::new();
        let chunks = z
            .chunks
            .iter()
            .map(|c| ChunkSummary {
                tag: crate::prim::latin1(&c.tag),
                size: c.body_len(),
                sbst: c.sbst.as_ref().map(|s| (s.chunks.len(), s.usize)),
            })
            .collect();
        let info = z.info().filter(|b| !b.is_empty()).map(|b| match rstr(b, 0) {
            Ok((key, o)) => InfoRec::Parsed { key, raw_tail: b[o..].to_vec() },
            Err(_) => InfoRec::Raw(b.to_vec()),
        });
        let mut classes: Vec<(String, usize)> = Vec::new();
        let mut cls_pos: HashMap<&str, usize> = HashMap::new();
        for i in &z.order {
            let c = z.objects[i].cls.as_str();
            match cls_pos.get(c) {
                Some(&p) => classes[p].1 += 1,
                None => {
                    cls_pos.insert(c, classes.len());
                    classes.push((c.to_string(), 1));
                }
            }
        }

        // textures
        let mut textures = TexturesRec::default();
        for o in z.by_class("services::CTexturesService") {
            match decode_textures(z.body(o.oid), z.data_version(o.oid)) {
                Ok(mut t) => {
                    t.service = Some(o.oid);
                    textures = t;
                }
                Err(e) => errors.push(format!("textures {:#x}: {e}", o.oid)),
            }
        }
        let tex_ids: HashMap<u32, String> = textures.textures.iter().map(|t| (t.id, t.name.clone())).collect();
        let preset_ids: HashMap<u32, String> =
            z.order.iter().map(|i| &z.objects[i]).filter(|o| o.kind == 64).map(|o| (o.oid, o.cls.clone())).collect();

        // materials
        let mut materials = Vec::new();
        for i in &z.order {
            let o = &z.objects[i];
            if (o.cls == "rend::CMaterial" || o.cls == "rend::CShaderMaterial") && o.data.is_some() {
                match decode_material(*i, &o.cls, z.data_version(*i), z.body(*i), &tex_ids, &preset_ids) {
                    Ok(m) => materials.push(m),
                    Err(e) => errors.push(format!("material {i:#x}: {e}")),
                }
            }
        }
        let mut material_list = None;
        if let Some(svc) = z.by_class("services::CMaterialsService").next() {
            if svc.data.is_some() {
                let b = z.body(svc.oid);
                let r: Result<Vec<u32>, _> = u32_at(b, 0)
                    .and_then(|n| (0..n as usize).map(|k| u32_at(b, 4 + 4 * k)).collect());
                match r {
                    Ok(v) => material_list = Some(v),
                    Err(e) => errors.push(format!("materials service: {e}")),
                }
            }
        }

        // nodes
        let mut nodes: Vec<NodeRec> = Vec::new();
        let mut node_index = HashMap::new();
        for i in &z.order {
            let o = &z.objects[i];
            if NODE_CLASSES.contains(&o.cls.as_str()) && o.data.is_some() && !node_index.contains_key(i) {
                match decode_node(*i, &o.cls, z.body(*i)) {
                    Ok(n) => {
                        node_index.insert(*i, nodes.len());
                        nodes.push(n);
                    }
                    Err(e) => errors.push(format!("node {i:#x} {}: {e}", o.cls)),
                }
            }
        }
        // meshes
        let mut meshes = Vec::new();
        let mut mesh_index = HashMap::new();
        for i in &z.order {
            let o = &z.objects[i];
            if o.cls == "scene::CPolyMesh" && o.data.is_some() && !mesh_index.contains_key(i) {
                match PolyMesh::decode(z.body(*i)) {
                    Ok(m) => {
                        mesh_index.insert(*i, meshes.len());
                        meshes.push((*i, m));
                    }
                    Err(e) => errors.push(format!("polymesh {i:#x}: {e}")),
                }
            }
        }
        // scene tree
        let mut scene_tree = Vec::new();
        if let Some(s) = z.by_class("ZModeler::Scene").next() {
            match decode_scene(z.body(s.oid)) {
                Ok(t) => scene_tree = t,
                Err(e) => errors.push(format!("scene: {e}")),
            }
        }
        // parent links: scene tree + compound slots
        let mut parent: HashMap<u32, u32> = HashMap::new();
        fn walk(n: &TreeNode, p: u32, parent: &mut HashMap<u32, u32>) {
            parent.insert(n.id, p);
            for c in &n.children {
                walk(c, n.id, parent);
            }
        }
        for l in &scene_tree {
            walk(&l.root, l.layer, &mut parent);
        }
        let mut lod_masks = Vec::new();
        for n in &nodes {
            for s in n.slots() {
                parent.insert(s.node, n.id);
                lod_masks.push((s.node, s.lod_mask));
            }
        }
        for (id, m) in lod_masks {
            if let Some(&k) = node_index.get(&id) {
                nodes[k].lod_mask = Some(m);
            }
        }
        for n in nodes.iter_mut() {
            n.parent = parent.get(&n.id).copied();
            if !n.is_uv_mesh() && n.parent.is_none() {
                errors.push(format!("node {:#x} '{}' not reachable from scene tree", n.id, n.base.name));
            }
        }
        // mesh/bbox oracle
        let mut bbox_fail = 0;
        for n in nodes.iter_mut() {
            let (Some(pm), Some(bbox)) = (n.polymesh(), n.bbox().copied()) else { continue };
            let Some(&k) = mesh_index.get(&pm) else {
                errors.push(format!("node {:#x} references missing polymesh {pm:#x}", n.id));
                continue;
            };
            let m: &PolyMesh = &meshes[k].1;
            let ok = m.check_bbox(&bbox);
            if !ok {
                bbox_fail += 1;
            }
            n.mesh_stats = Some(m.stats());
            n.bbox_matches_vertices = Some(ok);
        }

        let mut p = Project {
            file: z.file_name(),
            version: z.version.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("."),
            declared_object_count: z.object_count,
            objects: z.objects.len(),
            chunks,
            info,
            classes,
            textures,
            materials,
            material_list,
            scene_tree,
            nodes,
            node_index,
            meshes,
            mesh_index,
            counts: Counts::default(),
            errors,
        };
        p.counts = p.summarize();
        p.counts.bbox_oracle_failures = bbox_fail;
        p
    }

    fn summarize(&self) -> Counts {
        let geo_ids: HashSet<u32> =
            self.nodes.iter().filter(|n| n.cls == "scene::CMeshNode").filter_map(|n| n.polymesh()).collect();
        let (mut v, mut t, mut f) = (0, 0, 0);
        for id in &geo_ids {
            if let Some(m) = self.mesh(*id) {
                v += m.vertex_count();
                t += m.triangle_count();
                f += m.face_count();
            }
        }
        let mut fmts: Vec<(String, usize)> = Vec::new();
        for (_, m) in &self.meshes {
            let k = format!("{:#x}", m.fmt);
            match fmts.iter_mut().find(|(n, _)| *n == k) {
                Some(e) => e.1 += 1,
                None => fmts.push((k, 1)),
            }
        }
        let cnt = |c: &str| self.nodes.iter().filter(|n| n.cls == c).count();
        Counts {
            nodes: self.nodes.len(),
            scene_nodes: self.nodes.iter().filter(|n| !n.is_uv_mesh()).count(),
            mesh_nodes: cnt("scene::CMeshNode"),
            dummy_nodes: cnt("scene::CDummyNode"),
            compound_nodes: cnt("scene::CCompoundNode"),
            uv_mesh_nodes: cnt("scene::CUVMeshNode"),
            polymeshes: self.meshes.len(),
            geometry_vertices: v,
            geometry_faces: f,
            geometry_triangles: t,
            materials: self.materials.len(),
            textures: self.textures.textures.len(),
            embedded_texture_bytes: self
                .textures
                .textures
                .iter()
                .flat_map(|t| t.levels.iter())
                .map(|l| l.size as u64)
                .sum(),
            vertex_formats: fmts,
            bbox_oracle_failures: 0,
        }
    }

    /// One-line summary like the Python CLI prints.
    pub fn summary_line(&self) -> String {
        let c = &self.counts;
        format!(
            "{}: {} scene nodes, {} mesh nodes, {} polymeshes, {} verts, {} tris, {} materials, {} textures, {} errors",
            self.file,
            c.scene_nodes,
            c.mesh_nodes,
            c.polymeshes,
            c.geometry_vertices,
            c.geometry_triangles,
            c.materials,
            c.textures,
            self.errors.len()
        )
    }
}

/// Hex helper re-export for dump code.
pub(crate) fn hx(b: &[u8]) -> String {
    hex(b)
}
