//! JSON dump matching `python tools/z3d/z3d.py dump` key-for-key.

use crate::nodes::{Layer, NodeExtra, NodeRec, ShapeData, TreeNode, UserProp};
use crate::polymesh::{FieldKind, MeshStats, PolyMesh};
use crate::project::{hx, InfoRec, Project};
use serde_json::{json, Map, Value};

fn f(x: f32) -> Value {
    json!(x as f64)
}

fn fl(v: &[f32]) -> Value {
    Value::Array(v.iter().map(|&x| f(x)).collect())
}

fn props(p: &[UserProp]) -> Value {
    Value::Array(p.iter().map(|p| json!({"key": p.key, "value": p.value, "unk": hx(&p.unk)})).collect())
}

pub fn mesh_stats_json(s: &MeshStats) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("fmt".into(), json!(format!("{:#x}", s.fmt)));
    m.insert("face_mode".into(), json!(s.face_mode));
    m.insert("vertices".into(), json!(s.vertices));
    m.insert("faces".into(), json!(s.faces));
    m.insert("triangles".into(), json!(s.triangles));
    m.insert("attributes".into(), json!(s.attributes));
    m.insert("materials".into(), json!(s.materials));
    m.insert("degenerate_faces".into(), json!(s.degenerate_faces));
    m.insert("warnings".into(), json!(s.warnings));
    m
}

fn tree_json(n: &TreeNode) -> Value {
    json!({"id": n.id, "children": n.children.iter().map(tree_json).collect::<Vec<_>>()})
}

fn layers_json(l: &[Layer]) -> Value {
    Value::Array(
        l.iter().map(|l| json!({"index": l.index, "layer": l.layer, "unk": l.unk, "root": tree_json(&l.root)})).collect(),
    )
}

pub fn node_json(n: &NodeRec) -> Value {
    let b = &n.base;
    let mut m = Map::new();
    m.insert("id".into(), json!(n.id));
    m.insert("cls".into(), json!(n.cls));
    m.insert("flags".into(), json!(b.flags));
    m.insert("u1".into(), json!(b.u1));
    m.insert("u2".into(), json!(b.u2));
    m.insert("alt_name".into(), json!(b.alt_name));
    m.insert("name".into(), json!(b.name));
    m.insert("unk".into(), json!(b.unk));
    m.insert("shape".into(), json!(b.shape));
    m.insert(
        "shape_data".into(),
        match &b.shape_data {
            None => Value::Null,
            Some(ShapeData::BBox(v)) => fl(v),
            Some(ShapeData::Raw(r)) => json!(hx(r)),
        },
    );
    m.insert("matrix".into(), fl(&b.matrix));
    match &n.extra {
        NodeExtra::Plain => {}
        NodeExtra::Mesh { mesh_hdr, bbox, render_technique, polymesh, user_props, owner_node } => {
            m.insert("mesh_hdr".into(), json!(mesh_hdr));
            m.insert("bbox".into(), fl(bbox));
            m.insert("render_technique".into(), json!(render_technique));
            m.insert("polymesh".into(), json!(polymesh));
            if let Some(p) = user_props {
                m.insert("user_props".into(), props(p));
            }
            if let Some(o) = owner_node {
                m.insert("owner_node".into(), json!(o));
            }
        }
        NodeExtra::Compound { slots } => {
            m.insert(
                "slots".into(),
                Value::Array(
                    slots
                        .iter()
                        .map(|s| json!({"lod_mask": s.lod_mask, "node": s.node, "ref_positions": s.ref_positions}))
                        .collect(),
                ),
            );
        }
        NodeExtra::Dummy { dummy_raw, user_props } => {
            if let Some(r) = dummy_raw {
                m.insert("dummy_raw".into(), json!(hx(r)));
            }
            if let Some(p) = user_props {
                m.insert("user_props".into(), props(p));
            }
        }
    }
    m.insert("tail_raw".into(), json!(hx(&n.tail_raw)));
    if let Some(l) = n.lod_mask {
        m.insert("lod_mask".into(), json!(l));
    }
    m.insert("parent".into(), json!(n.parent));
    if let Some(s) = &n.mesh_stats {
        m.insert("mesh_stats".into(), Value::Object(mesh_stats_json(s)));
    }
    if let Some(ok) = n.bbox_matches_vertices {
        m.insert("bbox_matches_vertices".into(), json!(ok));
    }
    Value::Object(m)
}

/// `polymesh.to_jsonable`: full vertex/face arrays.
pub fn geometry_json(m: &PolyMesh, out: &mut Map<String, Value>) {
    let nv = m.vertex_count();
    let mut d = Map::new();
    for fld in &m.layout.fields {
        let col: Vec<Value> = (0..nv)
            .map(|i| {
                let raw = m.attr_raw(&fld.name, i).unwrap_or(&[]);
                match fld.kind {
                    FieldKind::U32 => json!(u32::from_le_bytes(raw.try_into().unwrap_or([0; 4]))),
                    FieldKind::F32(_) => Value::Array(
                        raw.as_chunks::<4>().0.iter()
                            .map(|c| f(f32::from_le_bytes([c[0], c[1], c[2], c[3]])))
                            .collect(),
                    ),
                    FieldKind::Bytes(_) => json!(hx(raw)),
                }
            })
            .collect();
        d.insert(fld.name.clone(), Value::Array(col));
    }
    let mut faces = Vec::with_capacity(m.face_count());
    let mut s = 0usize;
    for i in 0..m.face_count() {
        let n = m.face_counts[i] as usize;
        faces.push(json!({"material": m.face_material[i], "flags": m.face_flags[i], "aux": m.face_aux[i],
                          "type": m.face_type[i], "indices": &m.face_indices[s..s + n]}));
        s += n;
    }
    out.insert("vertex_data".into(), Value::Object(d));
    out.insert("face_data".into(), Value::Array(faces));
}

/// Build the dump JSON (same structure as the Python reference).
pub fn dump_json(p: &Project, with_geometry: bool) -> Value {
    let mut r = Map::new();
    r.insert("file".into(), json!(p.file));
    r.insert("version".into(), json!(p.version));
    r.insert("declared_object_count".into(), json!(p.declared_object_count));
    r.insert("objects".into(), json!(p.objects));
    r.insert(
        "chunks".into(),
        Value::Array(
            p.chunks
                .iter()
                .map(|c| {
                    let mut m = Map::new();
                    m.insert("tag".into(), json!(c.tag));
                    m.insert("size".into(), json!(c.size));
                    if let Some((n, u)) = c.sbst {
                        m.insert("inner_chunks".into(), json!(n));
                        m.insert("uncompressed".into(), json!(u));
                    }
                    Value::Object(m)
                })
                .collect(),
        ),
    );
    match &p.info {
        Some(InfoRec::Parsed { key, raw_tail }) => {
            r.insert("info".into(), json!({"key": key, "raw_tail": hx(raw_tail)}));
        }
        Some(InfoRec::Raw(b)) => {
            r.insert("info".into(), json!({"raw": hx(b)}));
        }
        None => {}
    }
    let mut cls = Map::new();
    for (c, n) in &p.classes {
        cls.insert(c.clone(), json!(n));
    }
    r.insert("classes".into(), Value::Object(cls));
    r.insert(
        "textures".into(),
        json!({
            "search_paths": p.textures.search_paths,
            "textures": p.textures.textures.iter().map(|t| json!({
                "id": t.id, "name": t.name, "source_path": t.source_path, "dictionary": t.dictionary,
                "mip_levels": t.levels.len(), "offset": t.offset,
                "levels": t.levels.iter().map(|l| json!({"format": l.format, "width": l.width, "height": l.height,
                    "pitch": l.pitch, "size": l.size, "offset": l.offset})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }),
    );
    r.insert(
        "materials".into(),
        Value::Array(
            p.materials
                .iter()
                .map(|m| {
                    json!({
                        "id": m.id, "cls": m.cls, "version": m.version, "name": m.name, "shader": m.shader,
                        "diffuse_guess": m.diffuse_guess,
                        "shader_params": m.shader_params.iter().map(|(k, v)| json!({"name": k, "value": v})).collect::<Vec<_>>(),
                        "textures": m.textures.iter().map(|t| json!({"offset": t.offset, "slot_bits": t.slot_bits,
                            "slot": t.slot, "texture_id": t.texture_id, "texture": t.texture})).collect::<Vec<_>>(),
                        "presets": m.presets.iter().map(|t| json!({"offset": t.offset, "preset_id": t.preset_id,
                            "preset": t.preset})).collect::<Vec<_>>(),
                    })
                })
                .collect(),
        ),
    );
    if let Some(l) = &p.material_list {
        r.insert("material_list".into(), json!(l));
    }
    r.insert("scene_tree".into(), layers_json(&p.scene_tree));
    r.insert("nodes".into(), Value::Array(p.nodes.iter().map(node_json).collect()));
    r.insert(
        "meshes".into(),
        Value::Array(
            p.meshes
                .iter()
                .map(|(id, m)| {
                    let mut d = Map::new();
                    d.insert("id".into(), json!(id));
                    d.extend(mesh_stats_json(&m.stats()));
                    if with_geometry {
                        geometry_json(m, &mut d);
                    }
                    Value::Object(d)
                })
                .collect(),
        ),
    );
    let c = &p.counts;
    let mut vf = Map::new();
    for (k, n) in &c.vertex_formats {
        vf.insert(k.clone(), json!(n));
    }
    r.insert(
        "counts".into(),
        json!({
            "nodes": c.nodes, "scene_nodes": c.scene_nodes, "mesh_nodes": c.mesh_nodes,
            "dummy_nodes": c.dummy_nodes, "compound_nodes": c.compound_nodes, "uv_mesh_nodes": c.uv_mesh_nodes,
            "polymeshes": c.polymeshes, "geometry_vertices": c.geometry_vertices,
            "geometry_faces": c.geometry_faces, "geometry_triangles": c.geometry_triangles,
            "materials": c.materials, "textures": c.textures, "embedded_texture_bytes": c.embedded_texture_bytes,
            "vertex_formats": Value::Object(vf), "bbox_oracle_failures": c.bbox_oracle_failures,
        }),
    );
    r.insert("errors".into(), json!(p.errors));
    Value::Object(r)
}

/// Deep-compare two JSON values like tools/z3d/compare_dumps.py: numbers
/// with relative/absolute tolerance (ints exactly), everything else exactly.
/// Returns the list of differing paths (empty = equal).
pub fn compare_json(a: &Value, b: &Value, tol: f64) -> Vec<String> {
    fn rec(a: &Value, b: &Value, path: &str, out: &mut Vec<String>, tol: f64) {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => {
                if !x.is_f64() && !y.is_f64() {
                    if x.as_i64() != y.as_i64() || x.as_u64() != y.as_u64() {
                        out.push(format!("{path}: {x} != {y}"));
                    }
                    return;
                }
                let (p, q) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
                if !(p == q || (p - q).abs() <= tol * 1f64.max(p.abs()).max(q.abs())) {
                    out.push(format!("{path}: {x} != {y}"));
                }
            }
            (Value::Object(x), Value::Object(y)) => {
                let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
                keys.sort();
                keys.dedup();
                for k in keys {
                    match (x.get(k), y.get(k)) {
                        (Some(p), Some(q)) => rec(p, q, &format!("{path}.{k}"), out, tol),
                        (None, _) => out.push(format!("{path}.{k}: missing in oracle")),
                        (_, None) => out.push(format!("{path}.{k}: missing in other")),
                    }
                }
            }
            (Value::Array(x), Value::Array(y)) => {
                if x.len() != y.len() {
                    out.push(format!("{path}: len {} != {}", x.len(), y.len()));
                }
                for (i, (p, q)) in x.iter().zip(y.iter()).enumerate() {
                    rec(p, q, &format!("{path}[{i}]"), out, tol);
                }
            }
            _ => {
                if a != b {
                    let s = |v: &Value| {
                        let t = v.to_string();
                        t.chars().take(80).collect::<String>()
                    };
                    out.push(format!("{path}: {} != {}", s(a), s(b)));
                }
            }
        }
    }
    let mut out = Vec::new();
    rec(a, b, "$", &mut out, tol);
    out
}
