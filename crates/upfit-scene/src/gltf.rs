//! glTF 2.0 binary (.glb) exporter for [`Scene`] and a structural checker.
//!
//! Mirrors the conventions of the proven Python exporter
//! (tools/z3d/export_gltf.py):
//! * one glTF node per scene node, [`NodeKind::Layer`] nodes are flattened
//!   (their children hang off a single root node named after the scene);
//! * `local` matrices are written only when not ~identity;
//! * ZModeler space is mirrored on X (positions, normals, tangents, `S*M*S`
//!   for matrices) with reversed triangle winding, unless `mirror == false`;
//! * one primitive per sub-mesh (material); u16 indices when the mesh has
//!   < 65536 vertices, else u32;
//! * materials are emitted on first use; textures are not embedded (DDS is
//!   not core glTF) - names/slots go into material extras.

use crate::{Mesh, NodeKind, Scene, Space, TextureSlot};
use glam::Mat4;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const FLOAT: u32 = 5126;
const UINT: u32 = 5125;
const USHORT: u32 = 5123;
const UBYTE: u32 = 5121;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

#[derive(Debug, thiserror::Error)]
pub enum GltfError {
    #[error("invalid glb: {0}")]
    Invalid(String),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LodFilter {
    /// Only compound slots with LOD mask 0/1 (L0 + non-LOD dummies).
    #[default]
    L0,
    /// Every LOD level and collision.
    All,
}

#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub lods: LodFilter,
    /// Mirror X when the scene is in [`Space::ZModeler`] (default true).
    pub mirror: bool,
    pub generator: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions { lods: LodFilter::L0, mirror: true, generator: "upfit-scene glb exporter".into() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportStats {
    pub nodes: usize,
    pub meshes: usize,
    pub materials: usize,
    pub triangles: usize,
    pub vertices: usize,
    pub skipped_lod: usize,
    pub bytes: usize,
}

struct Bin {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Bin {
    fn push_view(&mut self, bytes_len: usize, target: u32) -> usize {
        let off = self.data.len() - bytes_len;
        self.views.push(json!({"buffer": 0, "byteOffset": off, "byteLength": bytes_len, "target": target}));
        self.views.len() - 1
    }
    fn align(&mut self) {
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0);
        }
    }
    fn f32s<const N: usize>(&mut self, v: &[[f32; N]], minmax: bool) -> usize {
        self.align();
        let start = self.data.len();
        self.data.reserve(v.len() * N * 4);
        for e in v {
            for x in e {
                self.data.extend_from_slice(&x.to_le_bytes());
            }
        }
        let view = self.push_view(self.data.len() - start, ARRAY_BUFFER);
        let typ = match N {
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            _ => "SCALAR",
        };
        let mut a = json!({"bufferView": view, "componentType": FLOAT, "count": v.len(), "type": typ});
        if minmax && !v.is_empty() {
            let mut lo = v[0];
            let mut hi = v[0];
            for e in v {
                for k in 0..N {
                    lo[k] = lo[k].min(e[k]);
                    hi[k] = hi[k].max(e[k]);
                }
            }
            a["min"] = json!(lo.iter().map(|&x| x as f64).collect::<Vec<_>>());
            a["max"] = json!(hi.iter().map(|&x| x as f64).collect::<Vec<_>>());
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }
    fn u8x4(&mut self, v: &[[u8; 4]]) -> usize {
        self.align();
        let start = self.data.len();
        for e in v {
            self.data.extend_from_slice(e);
        }
        let view = self.push_view(self.data.len() - start, ARRAY_BUFFER);
        self.accessors.push(json!({"bufferView": view, "componentType": UBYTE, "count": v.len(),
                                   "type": "VEC4", "normalized": true}));
        self.accessors.len() - 1
    }
    fn indices(&mut self, idx: &[u32], wide: bool) -> usize {
        self.align();
        let start = self.data.len();
        if wide {
            for i in idx {
                self.data.extend_from_slice(&i.to_le_bytes());
            }
        } else {
            for i in idx {
                self.data.extend_from_slice(&(*i as u16).to_le_bytes());
            }
        }
        let view = self.push_view(self.data.len() - start, ELEMENT_ARRAY_BUFFER);
        self.accessors.push(json!({"bufferView": view, "componentType": if wide { UINT } else { USHORT },
                                   "count": idx.len(), "type": "SCALAR"}));
        self.accessors.len() - 1
    }
}

fn mat_to_json(m: &Mat4) -> Value {
    json!(m.to_cols_array().iter().map(|&x| x as f64).collect::<Vec<_>>())
}

/// numpy.allclose(m, I) with default rtol=1e-5, atol=1e-8.
fn is_identity(m: &Mat4) -> bool {
    m.to_cols_array()
        .iter()
        .zip(Mat4::IDENTITY.to_cols_array().iter())
        .all(|(a, b)| (a - b).abs() <= 1e-8 + 1e-5 * b.abs())
}

fn slot_name(s: TextureSlot) -> Value {
    match s {
        TextureSlot::Diffuse => json!("diffuse"),
        TextureSlot::Diffuse2 => json!("diffuse2?"),
        TextureSlot::Normal => json!("normal"),
        TextureSlot::Dirt => json!("dirt/diffuse2?"),
        TextureSlot::Specular => json!("specular"),
        TextureSlot::Environment => json!("environment"),
        TextureSlot::Other(_) => Value::Null,
    }
}

struct Exporter<'a> {
    scene: &'a Scene,
    opts: &'a ExportOptions,
    mirror: bool,
    bin: Bin,
    nodes: Vec<Value>,
    meshes: Vec<Value>,
    materials: Vec<Value>,
    mat_index: HashMap<usize, usize>,
    mesh_index: HashMap<usize, Option<usize>>,
    stats: ExportStats,
}

impl<'a> Exporter<'a> {
    fn material(&mut self, mi: usize) -> usize {
        if let Some(&i) = self.mat_index.get(&mi) {
            return i;
        }
        let m = &self.scene.materials[mi];
        let mut pbr = json!({"metallicFactor": 0.0, "roughnessFactor": 0.6});
        let mut gm = Map::new();
        gm.insert("name".into(), json!(m.name));
        if let Some(c) = m.base_color {
            // f32 -> shortest 6-decimal double (avoids 0.20000000298 noise)
            pbr["baseColorFactor"] =
                json!(c.iter().map(|&x| format!("{:.6}", x as f64).parse::<f64>().unwrap_or(x as f64)).collect::<Vec<_>>());
        }
        let shader = m.shader.as_deref().unwrap_or("");
        if shader.contains("glass") {
            gm.insert("alphaMode".into(), json!("BLEND"));
            pbr["baseColorFactor"] = json!([0.6, 0.7, 0.8, 0.35]);
        }
        if shader.contains("emissive") {
            gm.insert("emissiveFactor".into(), json!([1.0, 0.9, 0.7]));
        }
        gm.insert("pbrMetallicRoughness".into(), pbr);
        gm.insert(
            "extras".into(),
            json!({
                "source_id": m.source_id,
                "shader": m.shader,
                "params": m.params.iter().map(|(k, v)| json!({"name": k, "value": v})).collect::<Vec<_>>(),
                "textures": m.textures.iter().map(|t| json!({"slot": slot_name(t.slot),
                    "slot_bits": match t.slot { TextureSlot::Other(b) => json!(b), _ => Value::Null },
                    "name": t.name})).collect::<Vec<_>>(),
            }),
        );
        self.materials.push(Value::Object(gm));
        let i = self.materials.len() - 1;
        self.mat_index.insert(mi, i);
        i
    }

    fn mesh(&mut self, mi: usize, name: &str) -> Option<usize> {
        if let Some(&r) = self.mesh_index.get(&mi) {
            return r;
        }
        let m: &Mesh = &self.scene.meshes[mi];
        let r = if m.indices.len() < 3 { None } else { Some(self.write_mesh(m, name)) };
        self.mesh_index.insert(mi, r);
        r
    }

    fn write_mesh(&mut self, m: &Mesh, name: &str) -> usize {
        let mirror = self.mirror;
        let mut attrs = Map::new();
        let pos: Vec<[f32; 3]> = if mirror {
            m.positions.iter().map(|p| [-p[0], p[1], p[2]]).collect()
        } else {
            m.positions.clone()
        };
        attrs.insert("POSITION".into(), json!(self.bin.f32s(&pos, true)));
        if let Some(n) = &m.normals {
            let n: Vec<[f32; 3]> = if mirror { n.iter().map(|p| [-p[0], p[1], p[2]]).collect() } else { n.clone() };
            attrs.insert("NORMAL".into(), json!(self.bin.f32s(&n, false)));
        }
        if let Some(t) = &m.tangents {
            let t: Vec<[f32; 4]> =
                if mirror { t.iter().map(|p| [-p[0], p[1], p[2], -p[3]]).collect() } else { t.clone() };
            attrs.insert("TANGENT".into(), json!(self.bin.f32s(&t, false)));
        }
        for (k, uv) in m.uvs.iter().enumerate() {
            attrs.insert(format!("TEXCOORD_{k}"), json!(self.bin.f32s(uv, false)));
        }
        if let Some(c) = m.colors.first() {
            attrs.insert("COLOR_0".into(), json!(self.bin.u8x4(c)));
        }
        let wide = m.positions.len() >= 65536;
        let mut prims = Vec::new();
        for sm in &m.submeshes {
            let s = sm.start as usize;
            let mut idx: Vec<u32> = m.indices[s..s + sm.count as usize].to_vec();
            if mirror {
                for t in idx.as_chunks_mut::<3>().0 {
                    t.swap(0, 2);
                }
            }
            if idx.is_empty() {
                continue;
            }
            let acc = self.bin.indices(&idx, wide);
            let mat = self.material(sm.material);
            prims.push(json!({"attributes": Value::Object(attrs.clone()), "indices": acc, "material": mat, "mode": 4}));
        }
        self.meshes.push(json!({"name": name, "primitives": prims}));
        self.stats.meshes += 1;
        self.stats.triangles += m.indices.len() / 3;
        self.stats.vertices += m.positions.len();
        self.meshes.len() - 1
    }

    fn convert_matrix(&self, m: &Mat4) -> Mat4 {
        if self.mirror {
            let s = Mat4::from_diagonal(glam::Vec4::new(-1.0, 1.0, 1.0, 1.0));
            s * *m * s
        } else {
            *m
        }
    }

    fn add_node(&mut self, i: usize) -> Option<usize> {
        let n = &self.scene.nodes[i];
        if let Some(l) = n.lod {
            if self.opts.lods == LodFilter::L0 && !l.is_l0_or_none() {
                self.stats.skipped_lod += 1;
                return None;
            }
        }
        if n.kind == NodeKind::Layer {
            return None; // flattened by caller
        }
        let mut gn = Map::new();
        gn.insert("name".into(), json!(n.name));
        let mut extras = Map::new();
        extras.insert("source_id".into(), json!(n.source_id));
        if let Some(c) = &n.source_class {
            extras.insert("class".into(), json!(c));
        }
        extras.insert("flags".into(), json!(n.flags));
        if let Some(l) = n.lod {
            extras.insert("lod_mask".into(), json!(l.mask));
        }
        if let Some(sm) = &n.stored_matrix {
            extras.insert("stored_matrix".into(), mat_to_json(sm));
        }
        if !is_identity(&n.local) {
            gn.insert("matrix".into(), mat_to_json(&self.convert_matrix(&n.local)));
        }
        if let Some(mi) = n.mesh {
            let name = n.name.clone();
            if let Some(gi) = self.mesh(mi, &name) {
                gn.insert("mesh".into(), json!(gi));
            }
        }
        if !n.props.is_empty() {
            let mut p = Map::new();
            for (k, v) in &n.props {
                p.insert(k.clone(), json!(v));
            }
            extras.insert("user_props".into(), Value::Object(p));
        }
        gn.insert("extras".into(), Value::Object(extras));
        self.nodes.push(Value::Object(gn));
        let idx = self.nodes.len() - 1;
        let children = self.scene.nodes[i].children.clone();
        let kids: Vec<usize> = children.into_iter().filter_map(|c| self.add_node(c)).collect();
        if !kids.is_empty() {
            self.nodes[idx]["children"] = json!(kids);
        }
        Some(idx)
    }
}

/// Export the scene as GLB bytes.
pub fn export_glb(scene: &Scene, opts: &ExportOptions) -> Result<(Vec<u8>, ExportStats), GltfError> {
    let mirror = opts.mirror && scene.space == Space::ZModeler;
    let mut ex = Exporter {
        scene,
        opts,
        mirror,
        bin: Bin { data: Vec::new(), views: Vec::new(), accessors: Vec::new() },
        nodes: Vec::new(),
        meshes: Vec::new(),
        materials: Vec::new(),
        mat_index: HashMap::new(),
        mesh_index: HashMap::new(),
        stats: ExportStats::default(),
    };
    let note = if mirror { "X mirrored from ZModeler space" } else { "raw source space" };
    ex.nodes.push(json!({"name": scene.name, "children": [], "extras": {"note": note}}));
    let mut top = Vec::new();
    for &r in &scene.roots {
        if scene.nodes[r].kind == NodeKind::Layer {
            for &c in &scene.nodes[r].children {
                top.extend(ex.add_node(c));
            }
        } else {
            top.extend(ex.add_node(r));
        }
    }
    ex.nodes[0]["children"] = json!(top);
    ex.bin.align();
    let mut gl = Map::new();
    gl.insert("asset".into(), json!({"version": "2.0", "generator": opts.generator}));
    gl.insert("scenes".into(), json!([{"name": scene.name, "nodes": [0]}]));
    gl.insert("scene".into(), json!(0));
    ex.stats.nodes = ex.nodes.len();
    ex.stats.materials = ex.materials.len();
    gl.insert("nodes".into(), Value::Array(ex.nodes));
    gl.insert("meshes".into(), Value::Array(ex.meshes));
    if !ex.materials.is_empty() {
        gl.insert("materials".into(), Value::Array(ex.materials));
    }
    gl.insert("bufferViews".into(), Value::Array(ex.bin.views));
    gl.insert("accessors".into(), Value::Array(ex.bin.accessors));
    gl.insert("buffers".into(), json!([{"byteLength": ex.bin.data.len()}]));
    let mut js = serde_json::to_vec(&Value::Object(gl))?;
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    let bin = ex.bin.data;
    let total = 12 + 8 + js.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(js.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&js);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    ex.stats.bytes = out.len();
    Ok((out, ex.stats))
}

/// Result of [`check_glb`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlbCheck {
    pub nodes: usize,
    pub meshes: usize,
    pub materials: usize,
    pub triangles: usize,
    pub bytes: usize,
}

fn rd_u32(b: &[u8], o: usize) -> Result<u32, GltfError> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| GltfError::Invalid(format!("read past end at {o}")))
}

/// Structural self-check (port of export_gltf.py `check_glb`): header, chunk
/// sizes, accessor/bufferView sizes and alignment, index bounds, finite
/// positions, node index validity.
pub fn check_glb(b: &[u8]) -> Result<GlbCheck, GltfError> {
    let bad = |s: String| Err(GltfError::Invalid(s));
    if b.len() < 20 || &b[0..4] != b"glTF" || rd_u32(b, 4)? != 2 || rd_u32(b, 8)? as usize != b.len() {
        return bad("header".into());
    }
    let jl = rd_u32(b, 12)? as usize;
    if b.get(16..20) != Some(b"JSON") {
        return bad("JSON chunk tag".into());
    }
    let gl: Value = serde_json::from_slice(b.get(20..20 + jl).ok_or_else(|| GltfError::Invalid("json len".into()))?)?;
    let bl = rd_u32(b, 20 + jl)? as usize;
    if b.get(24 + jl..28 + jl) != Some(b"BIN\0") {
        return bad("BIN chunk tag".into());
    }
    let binb = b.get(28 + jl..28 + jl + bl).ok_or_else(|| GltfError::Invalid("bin len".into()))?;
    if gl["buffers"][0]["byteLength"].as_u64() != Some(bl as u64) {
        return bad("buffer byteLength".into());
    }
    let nodes = gl["nodes"].as_array().map(|a| a.len()).unwrap_or(0);
    for n in gl["nodes"].as_array().into_iter().flatten() {
        for c in n["children"].as_array().into_iter().flatten() {
            if c.as_u64().map(|c| c as usize >= nodes).unwrap_or(true) {
                return bad("child index".into());
            }
        }
    }
    let size = |t: &str| match t {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        _ => 0,
    };
    let csz = |c: u64| match c as u32 {
        FLOAT | UINT => 4,
        USHORT => 2,
        UBYTE => 1,
        _ => 0,
    };
    let acc = |i: &Value| -> Result<(Value, Value), GltfError> {
        let a = gl["accessors"][i.as_u64().unwrap_or(u64::MAX) as usize].clone();
        let v = gl["bufferViews"][a["bufferView"].as_u64().unwrap_or(u64::MAX) as usize].clone();
        if a.is_null() || v.is_null() {
            return Err(GltfError::Invalid("dangling accessor".into()));
        }
        Ok((a, v))
    };
    let mut tris = 0;
    for m in gl["meshes"].as_array().into_iter().flatten() {
        for p in m["primitives"].as_array().into_iter().flatten() {
            let (pa, pv) = acc(&p["attributes"]["POSITION"])?;
            let n = pa["count"].as_u64().unwrap_or(0) as usize;
            let mut all: Vec<&Value> = p["attributes"].as_object().map(|o| o.values().collect()).unwrap_or_default();
            all.push(&p["indices"]);
            for a in all {
                let (a, v) = acc(a)?;
                let off = v["byteOffset"].as_u64().unwrap_or(1) as usize;
                let len = v["byteLength"].as_u64().unwrap_or(0) as usize;
                if !off.is_multiple_of(4) {
                    return bad("bufferView alignment".into());
                }
                let want = a["count"].as_u64().unwrap_or(0) as usize
                    * size(a["type"].as_str().unwrap_or(""))
                    * csz(a["componentType"].as_u64().unwrap_or(0));
                if want != len || off + len > bl {
                    return bad(format!("accessor size {want} vs view {len}"));
                }
            }
            let (ia, iv) = acc(&p["indices"])?;
            let cnt = ia["count"].as_u64().unwrap_or(0) as usize;
            let off = iv["byteOffset"].as_u64().unwrap_or(0) as usize;
            if !cnt.is_multiple_of(3) {
                return bad("index count not multiple of 3".into());
            }
            let wide = ia["componentType"].as_u64() == Some(UINT as u64);
            for k in 0..cnt {
                let x = if wide {
                    rd_u32(binb, off + 4 * k)? as usize
                } else {
                    u16::from_le_bytes([binb[off + 2 * k], binb[off + 2 * k + 1]]) as usize
                };
                if x >= n {
                    return bad("index out of range".into());
                }
            }
            tris += cnt / 3;
            let po = pv["byteOffset"].as_u64().unwrap_or(0) as usize;
            for k in 0..n * 3 {
                let f = f32::from_bits(rd_u32(binb, po + 4 * k)?);
                if !f.is_finite() {
                    return bad("non-finite position".into());
                }
            }
        }
    }
    Ok(GlbCheck {
        nodes,
        meshes: gl["meshes"].as_array().map(|a| a.len()).unwrap_or(0),
        materials: gl["materials"].as_array().map(|a| a.len()).unwrap_or(0),
        triangles: tris,
        bytes: b.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Material, Node, SubMesh};

    #[test]
    fn tiny_scene_exports_valid_glb() {
        let mut s = Scene { name: "t".into(), ..Default::default() };
        s.materials.push(Material::named("m"));
        s.meshes.push(Mesh {
            name: "tri".into(),
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: Some(vec![[0.0, 0.0, 1.0]; 3]),
            indices: vec![0, 1, 2],
            submeshes: vec![SubMesh { material: 0, start: 0, count: 3 }],
            ..Default::default()
        });
        let layer = s.add_node(Node::new("layer", NodeKind::Layer), None);
        let mut n = Node::new("n", NodeKind::Mesh);
        n.mesh = Some(0);
        n.local = Mat4::from_translation(glam::Vec3::new(1.0, 2.0, 3.0));
        s.add_node(n, Some(layer));
        let (b, st) = export_glb(&s, &ExportOptions::default()).unwrap();
        let c = check_glb(&b).unwrap();
        assert_eq!((c.nodes, c.meshes, c.materials, c.triangles), (2, 1, 1, 1));
        assert_eq!(st.nodes, 2);
        // mirrored translation
        let jl = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
        let gl: Value = serde_json::from_slice(&b[20..20 + jl]).unwrap();
        assert_eq!(gl["nodes"][1]["matrix"][12].as_f64(), Some(-1.0));
    }
}
