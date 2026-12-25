//! Conversion of a decoded .z3d into the engine-agnostic [`upfit_scene::Scene`]
//! (placement rules of tools/z3d/export_gltf.py).
//!
//! * Layers become [`NodeKind::Layer`] roots; their tree root CNode is a Group.
//! * Scene-tree children use their own matrix relative to the tree parent.
//! * CCompoundNode slot children (LODs / dummies / collision) are placed at
//!   the compound (identity local); their stored matrix is kept in
//!   `Node::stored_matrix`, the slot mask in `Node::lod`.
//! * Matrices: z3d stores row-major/row-vector 4x4 floats; those 16 floats
//!   read column-major give the column-vector glam matrix directly.
//! * Geometry stays in ZModeler space ([`Space::ZModeler`]); polygons are
//!   fan-triangulated, one sub-mesh per material (sorted by material id).
//! * Attribute clean-up as the Python exporter: normals normalised (bad ->
//!   +Y), tangents only when all are unit with w = +-1, UV non-finite /
//!   denormal sentinels -> 0, colour bytes are R,G,B,A.
//! * CUVMeshNode (UV-editor helpers) are not part of the scene.

use crate::container::Z3dFile;
use crate::nodes::NodeRec;
use crate::polymesh::{FieldKind, PolyMesh};
use crate::project::Project;
use crate::textures::dds_bytes;
use glam::Mat4;
use std::collections::{BTreeMap, HashMap, HashSet};
use upfit_scene::{
    LodSlot, Material, Mesh, Node, NodeKind, RenderBucket, Scene, Space, SubMesh, Texture, TextureRef, TextureSlot,
};

pub fn slot_from_bits(bits: Option<u32>) -> TextureSlot {
    match bits {
        Some(0x20) => TextureSlot::Diffuse,
        Some(0x40) => TextureSlot::Diffuse2,
        Some(0x100) => TextureSlot::Normal,
        Some(0x400) => TextureSlot::Dirt,
        Some(0x1000) => TextureSlot::Specular,
        Some(0x2000) => TextureSlot::Environment,
        Some(b) => TextureSlot::Other(b),
        None => TextureSlot::Other(0),
    }
}

/// Build a scene mesh from a CPolyMesh. `material` maps a z3d material id to
/// a scene material index.
pub fn polymesh_to_mesh(pm: &PolyMesh, name: &str, mut material: impl FnMut(u32) -> usize) -> Mesh {
    let positions = pm.positions().unwrap_or_default();
    let normals = pm.attr_f32::<3>("normal").map(|mut n| {
        for v in n.iter_mut() {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if !l.is_finite() || l < 1e-6 {
                *v = [0.0, 1.0, 0.0];
            } else {
                *v = [v[0] / l, v[1] / l, v[2] / l];
            }
        }
        n
    });
    let tangents = pm.attr_f32::<4>("tangent").and_then(|mut t| {
        let ok = t.iter().all(|v| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.iter().all(|x| x.is_finite()) && (l - 1.0).abs() < 0.01 && (v[3].abs() - 1.0).abs() < 1e-3
        });
        if !ok {
            return None;
        }
        for v in t.iter_mut() {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            *v = [v[0] / l, v[1] / l, v[2] / l, v[3]];
        }
        Some(t)
    });
    let mut uv_fields: Vec<(usize, String)> = pm
        .layout
        .fields
        .iter()
        .filter(|f| f.kind == FieldKind::F32(2))
        .filter_map(|f| f.name.strip_prefix("uv").and_then(|k| k.parse().ok()).map(|k: usize| (k, f.name.clone())))
        .collect();
    uv_fields.sort();
    let uvs = uv_fields
        .iter()
        .filter_map(|(_, n)| pm.attr_f32::<2>(n))
        .map(|mut uv| {
            for v in uv.iter_mut() {
                for x in v.iter_mut() {
                    if !x.is_finite() || x.abs() < 1e-30 {
                        *x = 0.0;
                    }
                }
            }
            uv
        })
        .collect();
    // Vertex colours are stored as R,G,B,A bytes (u32 0xAABBGGRR), NOT D3DCOLOR B,G,R,A:
    // the author's ZModeler export of reference.z3d (reference_hi.yft, D3DCOLOR in the vertex buffer)
    // has R and B swapped relative to a BGRA reading on 135,205 of 135,429 matched vertices
    // and equal under this reading. The old BGRA reading put the AO channel into
    // the burn channel in game (faceted/dark paint).
    let colors = ["color0", "color1"]
        .iter()
        .filter_map(|n| pm.attr_u32(n))
        .map(|c| c.into_iter().map(|x| x.to_le_bytes()).collect())
        .collect();
    let (tris, mats) = pm.triangulate();
    let mut by_mat: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (t, m) in tris.iter().zip(mats.iter()) {
        by_mat.entry(*m).or_default().extend_from_slice(t);
    }
    let mut indices = Vec::with_capacity(tris.len() * 3);
    let mut submeshes = Vec::new();
    for (mid, idx) in by_mat {
        submeshes.push(SubMesh { material: material(mid), start: indices.len() as u32, count: idx.len() as u32 });
        indices.extend_from_slice(&idx);
    }
    Mesh { name: name.to_string(), positions, normals, tangents, uvs, colors, indices, submeshes, source_id: None }
}

/// Node property carrying the per-triangle ZModeler surface word of a `[COL]` mesh: run-length
/// list `count:hex,count:hex,...` in scene-mesh triangle order. The word is the face record's
/// `aux` field: bits 16..23 = GTA collision material id (116 car metal, 120..123 car glass,
/// 142 car void, ...), bits 8..15 = low byte of the material flags (0x84 = see-through +
/// shoot-through-fx on glass, 0x0C on 142). Measured on reference.z3d against the author's export.
pub const COL_SURFACE_PROP: &str = "upfit.col_surfaces";

/// Per-triangle face `aux` words in the triangle order of [`polymesh_to_mesh`] (fan
/// triangulation, then grouped by material id, stable).
pub fn triangle_surfaces(pm: &PolyMesh) -> Vec<u32> {
    let mut per: Vec<(u32, u32)> = Vec::new();
    for (f, &c) in pm.face_counts.iter().enumerate() {
        for _ in 0..(c as usize).saturating_sub(2) {
            per.push((pm.face_material[f], pm.face_aux.get(f).copied().unwrap_or(0)));
        }
    }
    let mut by_mat: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (m, a) in per {
        by_mat.entry(m).or_default().push(a);
    }
    by_mat.into_values().flatten().collect()
}

/// Node property carrying ZModeler's per-vertex GTA "ID" (the light ID of `vehicle_lightsemissive`
/// / dial group of `vehicle_dash_emissive`, set in *Properties > GTA 5 Options*): run-length list
/// `count:hex` in scene-mesh vertex order. It lives in bits 16..23 of the vertex record's third
/// bookkeeping word (`vunk2`): on reference.z3d headlight_l = 0x10000 -> 1, headlight_r 2,
/// indicator_lr 7, brakelight_m 11, extralight_1/2 14/15, exactly the Colour0 alpha the author's
/// ZModeler export writes on those vertices. Only present when some vertex is non-zero.
pub const VERTEX_ID_PROP: &str = "upfit.vertex_ids";

/// Per-vertex GTA IDs (`vunk2 >> 16 & 0xFF`), None when every vertex is 0.
pub fn vertex_ids(pm: &PolyMesh) -> Option<Vec<u32>> {
    let v: Vec<u32> = pm.attr_u32("vunk2")?.into_iter().map(|w| (w >> 16) & 0xFF).collect();
    v.iter().any(|&x| x != 0).then_some(v)
}

/// Run-length encode `count:hex` pairs.
pub fn encode_runs(v: &[u32]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j < v.len() && v[j] == v[i] {
            j += 1;
        }
        out.push(format!("{}:{:x}", j - i, v[i]));
        i = j;
    }
    out.join(",")
}

/// Inverse of [`encode_runs`] (None on malformed input).
pub fn decode_runs(s: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for part in s.split(',').filter(|p| !p.is_empty()) {
        let (n, h) = part.split_once(':')?;
        let n: usize = n.trim().parse().ok()?;
        let h = u32::from_str_radix(h.trim(), 16).ok()?;
        if n > upfit_limits::MAX_RUN_VALUES - out.len() {
            return None; // a number from a file, not a mesh
        }
        out.extend(std::iter::repeat_n(h, n));
    }
    Some(out)
}

fn node_name(n: &NodeRec) -> String {
    if !n.base.name.is_empty() {
        n.base.name.clone()
    } else if !n.base.alt_name.is_empty() {
        n.base.alt_name.clone()
    } else {
        format!("{:#x}", n.id)
    }
}

struct Builder<'a> {
    z: &'a Z3dFile,
    p: &'a Project,
    scene: Scene,
    mat_by_id: HashMap<u32, usize>,
    mesh_by_id: HashMap<u32, usize>,
    children: HashMap<u32, Vec<u32>>,
    visited: HashSet<u32>,
}

impl<'a> Builder<'a> {
    fn material(&mut self, mid: u32) -> usize {
        if let Some(&i) = self.mat_by_id.get(&mid) {
            return i;
        }
        let mut m = Material::named(format!("missing_{mid:#x}"));
        m.source_id = Some(mid);
        self.scene.materials.push(m);
        let i = self.scene.materials.len() - 1;
        self.mat_by_id.insert(mid, i);
        i
    }

    fn mesh(&mut self, pm_id: u32, name: &str) -> Option<usize> {
        if let Some(&i) = self.mesh_by_id.get(&pm_id) {
            return Some(i);
        }
        let p = self.p;
        let pm = p.mesh(pm_id)?;
        let mut mesh = polymesh_to_mesh(pm, name, |mid| self.material(mid));
        mesh.source_id = Some(pm_id);
        self.scene.meshes.push(mesh);
        let i = self.scene.meshes.len() - 1;
        self.mesh_by_id.insert(pm_id, i);
        Some(i)
    }

    fn add(&mut self, nid: u32, parent: usize, slot_mask: Option<u32>) {
        let p = self.p;
        let Some(n) = p.node(nid) else { return };
        if n.is_uv_mesh() || !self.visited.insert(nid) {
            return;
        }
        let kind = match n.cls.as_str() {
            "scene::CMeshNode" => NodeKind::Mesh,
            "scene::CDummyNode" => NodeKind::Dummy,
            "scene::CCompoundNode" => NodeKind::Compound,
            _ => NodeKind::Group,
        };
        let raw = Mat4::from_cols_array(&n.base.matrix);
        let mut node = Node::new(node_name(n), kind);
        if slot_mask.is_some() {
            node.local = Mat4::IDENTITY;
            node.stored_matrix = Some(raw);
        } else {
            node.local = raw;
        }
        node.lod = n.lod_mask.or(slot_mask).map(LodSlot::from_mask);
        node.props = n.user_props().iter().map(|u| (u.key.clone(), u.value.clone())).collect();
        // ZModeler per-object joint options (RotX/RotY/RotZ "min, max") -> upfit.joint in GTA
        // bone axes (mapping verified against the author's reference export)
        if let Some(j) = upfit_scene::joint::from_zmodeler(&node.props) {
            node.props.push((upfit_scene::joint::PROP_JOINT.to_string(), j.format()));
        }
        node.source_id = Some(nid);
        node.source_class = Some(n.cls.clone());
        node.flags = n.base.flags;
        if let Some(pm) = n.polymesh() {
            let name = node.name.clone();
            node.mesh = self.mesh(pm, &name);
            if let Some(ids) = p.mesh(pm).and_then(vertex_ids) {
                node.props.push((VERTEX_ID_PROP.to_string(), encode_runs(&ids)));
            }
            // collision meshes: ZModeler's per-polygon surface word (GTA material id + flags),
            // one entry per scene-mesh triangle
            if name.to_ascii_lowercase().contains("[col]") {
                if let Some(pmesh) = p.mesh(pm) {
                    node.props.push((COL_SURFACE_PROP.to_string(), encode_runs(&triangle_surfaces(pmesh))));
                }
            }
        }
        let idx = self.scene.add_node(node, Some(parent));
        for c in self.children.get(&nid).cloned().unwrap_or_default() {
            self.add(c, idx, None);
        }
        for s in n.slots().to_vec() {
            self.add(s.node, idx, Some(s.lod_mask));
        }
    }
}

/// Convert a decoded project into a [`Scene`].
pub fn project_to_scene(z: &Z3dFile, p: &Project) -> Scene {
    let name = std::path::Path::new(&p.file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut scene = Scene { name, space: Space::ZModeler, ..Default::default() };

    let tex_body = p.textures.service.map(|s| z.body(s)).unwrap_or(&[]);
    let mut tex_by_id = HashMap::new();
    for t in &p.textures.textures {
        tex_by_id.insert(t.id, scene.textures.len());
        let l0 = t.levels.first();
        scene.textures.push(Texture {
            name: t.name.clone(),
            dds: dds_bytes(t, tex_body),
            width: l0.map(|l| l.width).unwrap_or(0),
            height: l0.map(|l| l.height).unwrap_or(0),
            mip_levels: t.levels.len() as u32,
            format: l0.map(|l| l.format.clone()).unwrap_or_default(),
            dictionary: t.dictionary.clone(),
            source_id: Some(t.id),
        });
    }
    let mut mat_by_id = HashMap::new();
    for m in &p.materials {
        mat_by_id.insert(m.id, scene.materials.len());
        scene.materials.push(Material {
            name: m.name.clone(),
            shader: m.shader.clone(),
            params: m.shader_params.clone(),
            textures: m
                .textures
                .iter()
                .map(|t| TextureRef {
                    slot: slot_from_bits(t.slot_bits),
                    texture: tex_by_id.get(&t.texture_id).copied(),
                    name: t.texture.clone(),
                })
                .collect(),
            base_color: m.diffuse.or_else(|| m.diffuse_guess.map(|c| [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32])),
            bucket: RenderBucket::Unassigned,
            source_id: Some(m.id),
            shader_params: None,
            preset: None,
            blend: m.blend,
        });
    }
    let mut children = HashMap::new();
    fn walk(t: &crate::nodes::TreeNode, ch: &mut HashMap<u32, Vec<u32>>) {
        ch.insert(t.id, t.children.iter().map(|c| c.id).collect());
        for c in &t.children {
            walk(c, ch);
        }
    }
    for l in &p.scene_tree {
        walk(&l.root, &mut children);
    }
    let mut b = Builder {
        z,
        p,
        scene,
        mat_by_id,
        mesh_by_id: HashMap::new(),
        children,
        visited: HashSet::new(),
    };
    let _ = b.z;
    for l in &p.scene_tree {
        let mut ln = Node::new(format!("Layer {}", l.index), NodeKind::Layer);
        ln.source_id = Some(l.layer);
        ln.source_class = Some("scene::CSceneLayer".into());
        let li = b.scene.add_node(ln, None);
        b.add(l.root.id, li, None);
    }
    b.scene
}

impl From<&Z3dFile> for Scene {
    fn from(z: &Z3dFile) -> Self {
        project_to_scene(z, &Project::load(z))
    }
}

impl From<Z3dFile> for Scene {
    fn from(z: Z3dFile) -> Self {
        Scene::from(&z)
    }
}
