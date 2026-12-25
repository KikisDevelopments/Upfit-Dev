//! Mesh data in GTA space and skinned / unskinned geometry building.

use std::collections::{BTreeMap, HashMap};

use glam::{Mat4, Vec2, Vec3};
use upfit_scene::Scene;

use crate::rig::to_gta;

/// Vertex declaration component types of every vanilla vehicle geometry (GTAV1).
pub const GTAV1_TYPES: u64 = 0x7755_5555_5599_6996;
/// Max vertices / indices per geometry (u16 indices).
pub const MAX_VERTS: usize = 65535;
pub const MAX_INDICES: usize = 65535;
/// Vertex-buffer byte budget per geometry. Every vanilla vehicle geometry (1548 `.yft`, all
/// LODs) has `vertices * stride < 256 KiB`: max 5040 x 52 = 262,080 and 3854 x 68 = 262,072
/// bytes, i.e. Rockstar splits at `256 KiB / stride - 1` vertices. M1 wrote up to 1.32 MB.
pub const VB_BYTES: usize = 256 * 1024;

/// Vertex cap of one geometry for a stride (vanilla split rule; see [`VB_BYTES`]).
pub fn max_verts_for(stride: usize) -> usize {
    (VB_BYTES / stride.max(1)).saturating_sub(1).min(MAX_VERTS)
}

/// One mesh node converted to GTA model space (minus `origin`).
#[derive(Clone, Debug, Default)]
pub struct PartData {
    pub pos: Vec<Vec3>,
    pub nrm: Vec<Vec3>,
    pub tan: Vec<[f32; 4]>,
    /// RGBA8
    pub col0: Vec<[u8; 4]>,
    pub col1: Vec<[u8; 4]>,
    pub uvs: Vec<Vec<Vec2>>,
    /// Triangles (GTA winding) + scene material index.
    pub tris: Vec<([u32; 3], usize)>,
    pub derived_tangents: bool,
    /// ZModeler per-vertex GTA ID (light ID / dial group), from the importer's
    /// [`VERTEX_ID_PROP`]; None when the z3d has none for this mesh.
    pub vertex_ids: Option<Vec<u8>>,
    /// ID used for vertices without a z3d ID (light ID inferred from the bone name, else 0).
    pub default_id: u8,
}

/// Node property written by the z3d importer (`upfit_z3d::to_scene::VERTEX_ID_PROP`): per-vertex
/// ZModeler GTA ID, `count:hex` runs in mesh vertex order.
pub const VERTEX_ID_PROP: &str = "upfit.vertex_ids";

/// Shaders whose Colour0 alpha is a per-vertex ID rather than a colour (vanilla
/// corpus): `vehicle_lightsemissive` light ID 0..18, `vehicle_dash_emissive` dial group 0..2.
/// ZModeler writes its polygon/vertex ID there (author's reference_hi).
pub fn alpha_is_id(shader: &str) -> bool {
    matches!(shader, "vehicle_lightsemissive" | "vehicle_dash_emissive")
}

/// Vanilla light ID of a light bone (Sollumz `VehicleLightID` order, corpus range 0..18):
/// 1/2 headlights L/R, 3/4 taillights, 5-8 indicators lf/rf/lr/rr, 9-11 brake l/r/m, 12/13
/// reverse, 14-17 extralight_1..4, 18 taxi. The reference car z3d agrees on every light bone it carries.
pub fn light_id_for_bone(bone: &str) -> Option<u8> {
    let b = bone.to_ascii_lowercase();
    Some(match b.as_str() {
        "headlight_l" => 1,
        "headlight_r" => 2,
        "taillight_l" => 3,
        "taillight_r" => 4,
        "indicator_lf" => 5,
        "indicator_rf" => 6,
        "indicator_lr" => 7,
        "indicator_rr" => 8,
        "brakelight_l" => 9,
        "brakelight_r" => 10,
        "brakelight_m" => 11,
        "reversinglight_l" => 12,
        "reversinglight_r" => 13,
        "extralight_1" => 14,
        "extralight_2" => 15,
        "extralight_3" => 16,
        "extralight_4" => 17,
        "taxi" => 18,
        _ => return None,
    })
}

pub fn part_data(scene: &Scene, node: usize, origin: Vec3) -> PartData {
    let Some(mi) = scene.nodes[node].mesh else { return PartData::default() };
    let m = &scene.meshes[mi];
    let w: Mat4 = scene.world_transform(node);
    let nm = w.inverse().transpose();
    let n = m.positions.len();
    let mut d = PartData {
        pos: m.positions.iter().map(|p| to_gta(w.transform_point3(Vec3::from(*p))) - origin).collect(),
        nrm: match &m.normals {
            Some(ns) => ns
                .iter()
                .map(|v| {
                    let t = to_gta(nm.transform_vector3(Vec3::from(*v)));
                    if t.length_squared() > 1e-12 && t.is_finite() { t.normalize() } else { Vec3::Z }
                })
                .collect(),
            None => vec![Vec3::Z; n],
        },
        tan: Vec::new(),
        col0: m.colors.first().cloned().unwrap_or_else(|| vec![[255, 255, 255, 255]; n]),
        col1: m.colors.get(1).cloned().unwrap_or_else(|| vec![[255, 255, 255, 255]; n]),
        uvs: m.uvs.iter().map(|u| u.iter().map(|x| Vec2::from(*x)).collect()).collect(),
        tris: Vec::new(),
        derived_tangents: false,
        vertex_ids: scene.nodes[node]
            .props
            .iter()
            .find(|(k, _)| k == VERTEX_ID_PROP)
            .and_then(|(_, v)| crate::collision::decode_surface_runs(v))
            .filter(|v| v.len() == n)
            .map(|v| v.into_iter().map(|x| x.min(255) as u8).collect()),
        default_id: 0,
    };
    if d.uvs.is_empty() {
        d.uvs.push(vec![Vec2::ZERO; n]);
    }
    for sm in &m.submeshes {
        let s = sm.start as usize;
        for t in m.indices[s..s + sm.count as usize].chunks_exact(3) {
            // reflection (det = -1): reverse winding
            d.tris.push(([t[0], t[2], t[1]], sm.material));
        }
    }
    d.tan = match &m.tangents {
        Some(ts) if ts.len() == n && std::env::var_os("UPFIT_DERIVE_TANGENTS").is_none() => ts
            .iter()
            .map(|t| {
                let v = to_gta(w.transform_vector3(Vec3::new(t[0], t[1], t[2])));
                let v = if v.length_squared() > 1e-12 { v.normalize() } else { Vec3::X };
                // the mirror flips handedness
                [v.x, v.y, v.z, -t[3].signum()]
            })
            .collect(),
        _ => {
            d.derived_tangents = true;
            derive_tangents(&d)
        }
    };
    d
}

/// Per-vertex tangents from UV0 (Lengyel's method), orthogonalised against the normal.
pub fn derive_tangents(d: &PartData) -> Vec<[f32; 4]> {
    let n = d.pos.len();
    let mut t1 = vec![Vec3::ZERO; n];
    let mut t2 = vec![Vec3::ZERO; n];
    let uv = &d.uvs[0];
    for (t, _) in &d.tris {
        let [a, b, c] = t.map(|i| i as usize);
        let (e1, e2) = (d.pos[b] - d.pos[a], d.pos[c] - d.pos[a]);
        let (w1, w2) = (uv[b] - uv[a], uv[c] - uv[a]);
        let den = w1.x * w2.y - w2.x * w1.y;
        if den.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / den;
        let sd = (e1 * w2.y - e2 * w1.y) * r;
        let td = (e2 * w1.x - e1 * w2.x) * r;
        for i in [a, b, c] {
            t1[i] += sd;
            t2[i] += td;
        }
    }
    (0..n)
        .map(|i| {
            let nn = d.nrm[i];
            let mut t = t1[i] - nn * nn.dot(t1[i]);
            if t.length_squared() < 1e-12 || !t.is_finite() {
                t = if nn.x.abs() < 0.9 { nn.cross(Vec3::X) } else { nn.cross(Vec3::Y) };
            }
            let t = t.normalize();
            let h = if nn.cross(t).dot(t2[i]) < 0.0 { -1.0 } else { 1.0 };
            [t.x, t.y, t.z, h]
        })
        .collect()
}

/// A finished geometry.
#[derive(Clone, Debug)]
pub struct GeoOut {
    pub shader: u16,
    pub flags: u32,
    pub stride: u16,
    pub vertex_count: usize,
    pub vertices: Vec<u8>,
    pub indices: Vec<u16>,
    pub min: Vec3,
    pub max: Vec3,
}

/// Byte size of a semantic in GTAV1.
fn sem_size(k: usize) -> usize {
    match k {
        0 | 3 => 12,
        1 | 2 | 4 | 5 => 4,
        6..=13 => 8,
        _ => 16,
    }
}

pub fn stride_of(flags: u32) -> usize {
    (0..16).filter(|k| flags & (1 << k) != 0).map(sem_size).sum()
}

/// How triangles are grouped into geometries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grouping {
    /// One geometry per shader index (vanilla / Sollumz layout).
    PerShader,
    /// One geometry per (bone, shader).
    PerBoneShader,
}

/// Build geometries for one model. `parts` = (data, bone index). `shader_of` maps a scene
/// material to a shader index; `layout_of` gives the semantic mask per shader index.
pub fn build_geometries(
    parts: &[(&PartData, u8)],
    shader_of: &dyn Fn(usize) -> u16,
    layout_of: &dyn Fn(u16) -> u32,
    id_alpha: &dyn Fn(u16) -> bool,
    skinned: bool,
    grouping: Grouping,
) -> Vec<GeoOut> {
    let mut groups: BTreeMap<(u16, u8), Vec<(usize, [u32; 3])>> = BTreeMap::new();
    for (pi, (d, bone)) in parts.iter().enumerate() {
        for (t, m) in &d.tris {
            let s = shader_of(*m);
            let b = if grouping == Grouping::PerBoneShader { *bone } else { 0 };
            groups.entry((s, b)).or_default().push((pi, *t));
        }
    }
    let mut out = Vec::new();
    for ((s, _), tris) in groups {
        let mut flags = layout_of(s);
        if !skinned {
            flags &= !0x6;
        }
        let stride = stride_of(flags);
        let vmax = max_verts_for(stride);
        let ida = id_alpha(s);
        let mut i = 0;
        while i < tris.len() {
            let mut remap: HashMap<(usize, u32), u16> = HashMap::new();
            let mut verts: Vec<(usize, u32)> = Vec::new();
            let mut idx: Vec<u16> = Vec::new();
            while i < tris.len() {
                let (pi, t) = tris[i];
                let new = t.iter().filter(|v| !remap.contains_key(&(pi, **v))).count();
                if verts.len() + new > vmax || idx.len() + 3 > MAX_INDICES {
                    break;
                }
                for v in t {
                    let k = *remap.entry((pi, v)).or_insert_with(|| {
                        verts.push((pi, v));
                        (verts.len() - 1) as u16
                    });
                    idx.push(k);
                }
                i += 1;
            }
            let mut vb = Vec::with_capacity(verts.len() * stride);
            let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for &(pi, v) in &verts {
                let (d, bone) = parts[pi];
                let v = v as usize;
                mn = mn.min(d.pos[v]);
                mx = mx.max(d.pos[v]);
                encode_vertex(&mut vb, flags, d, v, bone, ida);
            }
            out.push(GeoOut { shader: s, flags, stride: stride as u16, vertex_count: verts.len(), vertices: vb, indices: idx, min: mn, max: mx });
        }
    }
    out.sort_by_key(|g| g.shader);
    out
}

fn f3(o: &mut Vec<u8>, v: Vec3) {
    for x in [v.x, v.y, v.z] {
        o.extend_from_slice(&x.to_le_bytes());
    }
}

fn encode_vertex(o: &mut Vec<u8>, flags: u32, d: &PartData, v: usize, bone: u8, id_alpha: bool) {
    for k in 0..16 {
        if flags & (1 << k) == 0 {
            continue;
        }
        match k {
            0 => f3(o, d.pos[v]),
            // D3DCOLOR byte order (B,G,R,A): weight / index in the R byte = first component
            1 => o.extend_from_slice(&[0, 0, 255, 0]),
            2 => o.extend_from_slice(&[0, 0, bone, 0]),
            3 => f3(o, d.nrm[v]),
            4 | 5 => {
                let c = if k == 4 { d.col0[v] } else { d.col1[v] };
                // Colour0 alpha of ID shaders = ZModeler vertex ID (else the bone's light ID)
                let a = if k == 4 && id_alpha { d.vertex_ids.as_ref().map(|i| i[v]).unwrap_or(d.default_id) } else { c[3] };
                o.extend_from_slice(&[c[2], c[1], c[0], a]);
            }
            6..=13 => {
                let ch = k - 6;
                // missing UV channels repeat the last available one
                let set = d.uvs.get(ch).or(d.uvs.last()).unwrap();
                let uv = set[v];
                o.extend_from_slice(&uv.x.to_le_bytes());
                o.extend_from_slice(&uv.y.to_le_bytes());
            }
            _ => {
                for x in d.tan[v] {
                    o.extend_from_slice(&x.to_le_bytes());
                }
            }
        }
    }
}

/// Number of elements present in a semantic mask.
pub fn element_count(flags: u32) -> u8 {
    flags.count_ones() as u8
}
