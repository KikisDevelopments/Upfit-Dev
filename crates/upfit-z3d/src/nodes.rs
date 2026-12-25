//! Scene nodes, user-props, scene tree (port of z3d.py decode_node*,
//! decode_userprops, decode_scene).

use crate::prim::{f32s, rstr, u32_at, u32s, R};
use crate::Z3dError;

pub const NODE_CLASSES: [&str; 5] =
    ["scene::CNode", "scene::CMeshNode", "scene::CDummyNode", "scene::CCompoundNode", "scene::CUVMeshNode"];
pub const USERPROPS_HDR: &[u8; 12] = b"DATA\x00\x00\x00\x00\x21\x02\x00\x00";

#[derive(Debug, Clone, PartialEq)]
pub struct UserProp {
    pub key: String,
    pub value: String,
    pub unk: [u8; 12],
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShapeData {
    /// shape 4: bbox min vec4 + max vec4
    BBox([f32; 8]),
    /// other shapes (0 -> empty, 0x40 -> 36 unknown bytes)
    Raw(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeBase {
    pub flags: u32,
    pub u1: u32,
    pub u2: u32,
    pub alt_name: String,
    pub name: String,
    pub unk: u32,
    /// None for CCompoundNode (no shape field).
    pub shape: Option<u32>,
    pub shape_data: Option<ShapeData>,
    /// Row-major, row-vector convention (translation in [12..15]).
    pub matrix: [f32; 16],
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompoundSlot {
    pub lod_mask: u32,
    pub node: u32,
    pub ref_positions: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeExtra {
    Plain,
    Mesh {
        mesh_hdr: [u32; 3],
        bbox: [f32; 8],
        render_technique: u32,
        polymesh: u32,
        /// CMeshNode
        user_props: Option<Vec<UserProp>>,
        /// CUVMeshNode
        owner_node: Option<u32>,
    },
    Compound {
        slots: Vec<CompoundSlot>,
    },
    Dummy {
        dummy_raw: Option<Vec<u8>>,
        user_props: Option<Vec<UserProp>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeRec {
    pub id: u32,
    pub cls: String,
    pub base: NodeBase,
    pub extra: NodeExtra,
    pub tail_raw: Vec<u8>,
    // --- filled by Project assembly ---
    pub lod_mask: Option<u32>,
    pub parent: Option<u32>,
    pub mesh_stats: Option<crate::polymesh::MeshStats>,
    pub bbox_matches_vertices: Option<bool>,
}

impl NodeRec {
    pub fn polymesh(&self) -> Option<u32> {
        match &self.extra {
            NodeExtra::Mesh { polymesh, .. } => Some(*polymesh),
            _ => None,
        }
    }
    pub fn bbox(&self) -> Option<&[f32; 8]> {
        match &self.extra {
            NodeExtra::Mesh { bbox, .. } => Some(bbox),
            _ => None,
        }
    }
    pub fn slots(&self) -> &[CompoundSlot] {
        match &self.extra {
            NodeExtra::Compound { slots } => slots,
            _ => &[],
        }
    }
    pub fn user_props(&self) -> &[UserProp] {
        match &self.extra {
            NodeExtra::Mesh { user_props: Some(p), .. } | NodeExtra::Dummy { user_props: Some(p), .. } => p,
            _ => &[],
        }
    }
    pub fn is_uv_mesh(&self) -> bool {
        self.cls == "scene::CUVMeshNode"
    }
}

fn fmt_err(s: impl Into<String>) -> Z3dError {
    Z3dError::Format(s.into())
}

fn decode_node_base(b: &[u8], mut o: usize, has_shape: bool) -> R<(NodeBase, usize)> {
    let [flags, u1, u2] = u32s::<3>(b, o)?;
    o += 12;
    let (alt_name, o2) = rstr(b, o)?;
    let (name, o3) = rstr(b, o2)?;
    o = o3;
    let unk = u32_at(b, o)?;
    o += 4;
    let (mut shape, mut shape_data) = (None, None);
    if has_shape {
        let s = u32_at(b, o)?;
        o += 4;
        let sz = match s {
            0 => 0,
            4 => 32,
            0x40 => 36,
            _ => return Err(fmt_err(format!("unknown node shape type {s:#x}"))),
        };
        shape_data = Some(if s == 4 {
            ShapeData::BBox(f32s::<8>(b, o)?)
        } else {
            ShapeData::Raw(crate::prim::slice(b, o, sz)?.to_vec())
        });
        shape = Some(s);
        o += sz;
    }
    let matrix = f32s::<16>(b, o)?;
    o += 64;
    Ok((NodeBase { flags, u1, u2, alt_name, name, unk, shape, shape_data, matrix }, o))
}

/// 'DATA' id=0 flags=0x221 sub-chunk: u32 n, n * (str key, str value, 12 bytes).
pub fn decode_userprops(b: &[u8], o: usize) -> R<(Vec<UserProp>, usize)> {
    if b.get(o..o + 12) != Some(&USERPROPS_HDR[..]) {
        return Err(fmt_err(format!("expected user-props chunk at {o:#x}")));
    }
    let size = u32_at(b, o + 12)? as usize;
    let body = crate::prim::slice(b, o + 16, size)?;
    let n = u32_at(body, 0)?;
    let mut p = 4;
    let mut props = Vec::new();
    for _ in 0..n {
        let (key, p1) = rstr(body, p)?;
        let (value, p2) = rstr(body, p1)?;
        let unk: [u8; 12] = crate::prim::slice(body, p2, 12)?.try_into().unwrap();
        props.push(UserProp { key, value, unk });
        p = p2 + 12;
    }
    if p != size {
        return Err(fmt_err("user-props size mismatch"));
    }
    Ok((props, o + 16 + size))
}

fn rfind(h: &[u8], n: &[u8]) -> Option<usize> {
    if h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).rev().find(|&i| &h[i..i + n.len()] == n)
}

pub fn decode_node(id: u32, cls: &str, b: &[u8]) -> R<NodeRec> {
    let (base, mut o) = if b.get(..4) == Some(b"DATA") {
        let size = u32_at(b, 12)? as usize;
        let (base, o) = decode_node_base(b, 16, true)?;
        if o != 16 + size {
            return Err(fmt_err(format!("node base size mismatch in {id:#x}")));
        }
        (base, o)
    } else {
        decode_node_base(b, 0, cls != "scene::CCompoundNode")?
    };
    let extra = match cls {
        "scene::CMeshNode" | "scene::CUVMeshNode" => {
            let a = u32s::<4>(b, o)?;
            o += 16;
            if a[3] != 4 {
                return Err(fmt_err(format!("mesh node bbox tag {} != 4", a[3])));
            }
            let bbox = f32s::<8>(b, o)?;
            o += 32;
            let [render_technique, polymesh] = u32s::<2>(b, o)?;
            o += 8;
            let (mut user_props, mut owner_node) = (None, None);
            if cls == "scene::CMeshNode" {
                let (p, o2) = decode_userprops(b, o)?;
                user_props = Some(p);
                o = o2;
            } else {
                owner_node = Some(u32_at(b, o)?);
                o += 4;
            }
            NodeExtra::Mesh { mesh_hdr: [a[0], a[1], a[2]], bbox, render_technique, polymesh, user_props, owner_node }
        }
        "scene::CCompoundNode" => {
            let n = u32_at(b, o)?;
            o += 4;
            let mut slots = Vec::new();
            for _ in 0..n {
                let u = u32s::<20>(b, o)?;
                o += 80;
                let mut ids: Vec<u32> = u[1..].iter().copied().filter(|&x| x != 0).collect();
                ids.sort_unstable();
                ids.dedup();
                if ids.len() != 1 {
                    return Err(fmt_err(format!("compound slot refers to {} nodes", ids.len())));
                }
                let ref_positions = u[1..].iter().enumerate().filter(|(_, &x)| x != 0).map(|(i, _)| i).collect();
                slots.push(CompoundSlot { lod_mask: u[0], node: ids[0], ref_positions });
            }
            NodeExtra::Compound { slots }
        }
        "scene::CDummyNode" => match rfind(b, USERPROPS_HDR) {
            Some(i) if i >= o => {
                let raw = b[o..i].to_vec();
                let (p, o2) = decode_userprops(b, i)?;
                o = o2;
                NodeExtra::Dummy { dummy_raw: Some(raw), user_props: Some(p) }
            }
            _ => NodeExtra::Dummy { dummy_raw: None, user_props: None },
        },
        _ => NodeExtra::Plain,
    };
    Ok(NodeRec {
        id,
        cls: cls.to_string(),
        base,
        extra,
        tail_raw: b.get(o..).unwrap_or(&[]).to_vec(),
        lod_mask: None,
        parent: None,
        mesh_stats: None,
        bbox_matches_vertices: None,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct TreeNode {
    pub id: u32,
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub index: u32,
    /// CSceneLayer object id
    pub layer: u32,
    pub unk: u32,
    pub root: TreeNode,
}

/// ZModeler::Scene DATA: u32 nlayers; per layer {u32 index, u32 layer_id,
/// u32 unk, node}; node = {u32 id, u32 nchildren, node[nchildren]}.
pub fn decode_scene(b: &[u8]) -> R<Vec<Layer>> {
    fn node(b: &[u8], o: usize, depth: usize) -> R<(TreeNode, usize)> {
        if depth > upfit_limits::MAX_SCENE_DEPTH {
            return Err(fmt_err("scene tree too deep"));
        }
        let [id, nc] = u32s::<2>(b, o)?;
        let mut o = o + 8;
        let mut children = Vec::new();
        for _ in 0..nc {
            let (c, o2) = node(b, o, depth + 1)?;
            children.push(c);
            o = o2;
        }
        Ok((TreeNode { id, children }, o))
    }
    let mut o = 4;
    let mut layers = Vec::new();
    for _ in 0..u32_at(b, 0)? {
        let [index, layer, unk] = u32s::<3>(b, o)?;
        o += 12;
        let (root, o2) = node(b, o, 0)?;
        o = o2;
        layers.push(Layer { index, layer, unk, root });
    }
    if o != b.len() {
        return Err(fmt_err("scene tree not fully consumed"));
    }
    Ok(layers)
}
