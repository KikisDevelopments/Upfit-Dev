//! `rmcDrawable`: shader group, skeleton, joints, LOD model lists, models, geometries,
//! vertex/index buffers. Shared by `.ydr` drawables and fragment drawables.

use serde::Serialize;
use upfit_limits::check_count;

use crate::bounds::Bound;
use crate::common::FileBase;
use crate::error::{Error, Result};
use crate::reader::{RawBlock, Reader, View};
use crate::texture::{TextureBase, TextureDictionary};

// ---------------------------------------------------------------------------------------------
// Shader group
// ---------------------------------------------------------------------------------------------

/// Value of one shader parameter.
#[derive(Clone, Debug, Serialize)]
pub enum ParamValue {
    /// Texture reference (by name; `None` when the slot is empty).
    Texture(Option<TextureBase>),
    /// One or more float4 registers.
    Vectors(Vec<[f32; 4]>),
}

/// One `grmShaderParameter` (16-byte entry + its data + the name hash from the trailing table).
#[derive(Clone, Debug, Serialize)]
pub struct ShaderParam {
    /// JOAAT of the parameter name (e.g. `DiffuseSampler`).
    pub name_hash: u32,
    /// 0 = texture, n >= 1 = number of float4 registers.
    pub data_type: u8,
    pub unknown_1: u8,
    pub unknown_2: u16,
    pub unknown_4: u32,
    pub data_ptr: u64,
    pub value: ParamValue,
}

impl ShaderParam {
    pub fn texture_name(&self) -> Option<&str> {
        match &self.value {
            ParamValue::Texture(Some(t)) => t.name.as_deref(),
            _ => None,
        }
    }
}

/// `grmShaderFx` (48 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct Shader {
    pub addr: u64,
    /// JOAAT of the shader name, e.g. `vehicle_paint1`.
    pub name_hash: u32,
    /// JOAAT of the preset file, e.g. `vehicle_paint1.sps`.
    pub file_name_hash: u32,
    pub render_bucket: u8,
    pub render_bucket_mask: u32,
    pub parameter_size: u16,
    pub parameter_data_size: u16,
    pub texture_parameters_count: u8,
    pub params_ptr: u64,
    pub params: Vec<ShaderParam>,
    /// The whole parameter block (entries + inline data + hash table).
    #[serde(skip)]
    pub params_raw: Vec<u8>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub const SHADER_SIZE: usize = 48;
/// Most bones (and bone-tag entries) of one skeleton the reader accepts.
pub const MAX_SKELETON_BONES: usize = 4096;

impl Shader {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, SHADER_SIZE, "Shader")?;
        let params_ptr = v.u64(0);
        let count = v.u8(0x10) as usize;
        let mut params = Vec::with_capacity(count);
        let mut params_raw = Vec::new();
        if params_ptr != 0 && count > 0 {
            let entries = r.view(params_ptr, count * 16, "shader param entries")?;
            let mut data_len = 0usize;
            for i in 0..count {
                let t = entries.u8(i * 16) as usize;
                data_len += 16 * t;
            }
            let hashes = r.u32s(params_ptr + (count * 16 + data_len) as u64, count, "shader param hashes")?;
            for i in 0..count {
                let e = i * 16;
                let data_type = entries.u8(e);
                let data_ptr = entries.u64(e + 8);
                let value = if data_type == 0 {
                    ParamValue::Texture(if data_ptr != 0 { Some(TextureBase::read(r, data_ptr)?) } else { None })
                } else {
                    ParamValue::Vectors(r.vec4s(data_ptr, data_type as usize, "shader param vectors")?)
                };
                params.push(ShaderParam {
                    name_hash: hashes[i],
                    data_type,
                    unknown_1: entries.u8(e + 1),
                    unknown_2: entries.u16(e + 2),
                    unknown_4: entries.u32(e + 4),
                    data_ptr,
                    value,
                });
            }
            params_raw = r.slice(params_ptr, count * 20 + data_len, "shader params")?.to_vec();
        }
        Ok(Shader {
            addr: ptr,
            name_hash: v.u32(8),
            file_name_hash: v.u32(0x18),
            render_bucket: v.u8(0x11),
            render_bucket_mask: v.u32(0x20),
            parameter_size: v.u16(0x14),
            parameter_data_size: v.u16(0x16),
            texture_parameters_count: v.u8(0x27),
            params_ptr,
            params,
            params_raw,
            raw: v.b.to_vec(),
        })
    }
}

/// `grmShaderGroup` (64 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct ShaderGroup {
    pub addr: u64,
    pub vft: u32,
    pub texture_dictionary: Option<TextureDictionary>,
    pub shaders_ptr: u64,
    pub shaders_capacity: u16,
    pub shaders: Vec<Shader>,
    pub blocks_size: u32,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl ShaderGroup {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 64, "ShaderGroup")?;
        let txd_ptr = v.u64(8);
        let shaders_ptr = v.u64(0x10);
        let count = v.u16(0x18) as usize;
        let ptrs = r.u64s(shaders_ptr, count, "shader pointers")?;
        let mut shaders = Vec::with_capacity(ptrs.len());
        for p in ptrs {
            shaders.push(Shader::read(r, p)?);
        }
        Ok(ShaderGroup {
            addr: ptr,
            vft: v.u32(0),
            texture_dictionary: if txd_ptr != 0 { Some(TextureDictionary::read(r, txd_ptr)?) } else { None },
            shaders_ptr,
            shaders_capacity: v.u16(0x1A),
            shaders,
            blocks_size: v.u32(0x30),
            raw: v.b.to_vec(),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Skeleton
// ---------------------------------------------------------------------------------------------

/// `crBoneData` (80 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct Bone {
    pub name: String,
    /// Quaternion x, y, z, w.
    pub rotation: [f32; 4],
    pub translation: [f32; 3],
    pub scale: [f32; 3],
    pub unknown_1c: u32,
    pub unknown_2c: f32,
    pub next_sibling: i16,
    pub parent: i16,
    pub unknown_34: u32,
    pub flags: u16,
    pub index: i16,
    /// Bone id/tag (hash of the name, or the conventional ids for root etc.).
    pub tag: u16,
    pub index2: i16,
    pub unknown_48: u64,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

/// Entry of the bone-tag hash table (16 bytes).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct BoneTagEntry {
    pub addr: u64,
    pub tag: u32,
    pub bone_index: u32,
    pub next_ptr: u64,
}

/// `crSkeletonData` (112 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct Skeleton {
    pub addr: u64,
    pub vft: u32,
    pub bones: Vec<Bone>,
    /// Header that precedes the bone array (count + 3 unknown u32s).
    pub bones_header: [u32; 4],
    pub bones_ptr: u64,
    /// Bucketed hash table: `bone_tags_capacity` slots, each a chain of entries.
    pub bone_tag_buckets: Vec<Vec<BoneTagEntry>>,
    pub bone_tags_ptr: u64,
    pub bone_tags_capacity: u16,
    pub bone_tags_count: u16,
    pub transformations_inverted: Vec<[[f32; 4]; 4]>,
    pub transformations: Vec<[[f32; 4]; 4]>,
    pub parent_indices: Vec<i16>,
    pub child_indices: Vec<i16>,
    pub unknown_50: u32,
    pub unknown_54: u32,
    pub unknown_58: u32,
    pub unknown_5c: u16,
    pub unknown_62: u16,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl Skeleton {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 112, "Skeleton")?;
        let bone_tags_ptr = v.u64(0x10);
        let bone_tags_capacity = v.u16(0x18);
        let bones_ptr = v.u64(0x20);
        let inv_ptr = v.u64(0x28);
        let tr_ptr = v.u64(0x30);
        let par_ptr = v.u64(0x38);
        let child_ptr = v.u64(0x40);
        let bones_count = v.u16(0x5E) as usize;
        let child_count = v.u16(0x60) as usize;

        // rules and lookups compare bones with each other; real skeletons have a few hundred
        check_count("bones of one skeleton", bones_count, MAX_SKELETON_BONES)?;
        let mut bones = Vec::new();
        let mut bones_header = [0u32; 4];
        if bones_ptr != 0 {
            let h = r.view(bones_ptr.wrapping_sub(16), 16, "bones header")?;
            bones_header = [h.u32(0), h.u32(4), h.u32(8), h.u32(12)];
            for i in 0..bones_count {
                let b = r.view(bones_ptr + (i * 80) as u64, 80, "Bone")?;
                bones.push(read_bone(r, &b)?);
            }
        }
        let mut bone_tag_buckets = Vec::new();
        if bone_tags_ptr != 0 {
            let slots = r.u64s(bone_tags_ptr, bone_tags_capacity as usize, "bone tag slots")?;
            let mut entries = 0usize;
            for s in slots {
                let mut chain = Vec::new();
                let mut p = s;
                while p != 0 {
                    // one entry per bone in real files; a cyclic chain ends here too
                    entries += 1;
                    if entries > MAX_SKELETON_BONES {
                        return Err(Error::invalid("bone tags", format!("more than {MAX_SKELETON_BONES} entries (cyclic chain?)")));
                    }
                    let t = r.view(p, 16, "BoneTag")?;
                    let e = BoneTagEntry { addr: p, tag: t.u32(0), bone_index: t.u32(4), next_ptr: t.u64(8) };
                    p = e.next_ptr;
                    chain.push(e);
                }
                bone_tag_buckets.push(chain);
            }
        }
        Ok(Skeleton {
            addr: ptr,
            vft: v.u32(0),
            bones,
            bones_header,
            bones_ptr,
            bone_tag_buckets,
            bone_tags_ptr,
            bone_tags_capacity,
            bone_tags_count: v.u16(0x1A),
            transformations_inverted: r.mat4s(inv_ptr, bones_count, "bone inverse transforms")?,
            transformations: r.mat4s(tr_ptr, bones_count, "bone transforms")?,
            parent_indices: r.i16s(par_ptr, bones_count, "bone parent indices")?,
            child_indices: r.i16s(child_ptr, child_count, "bone child indices")?,
            unknown_50: v.u32(0x50),
            unknown_54: v.u32(0x54),
            unknown_58: v.u32(0x58),
            unknown_5c: v.u16(0x5C),
            unknown_62: v.u16(0x62),
            raw: v.b.to_vec(),
        })
    }

    /// Bone index by tag via the hash table.
    pub fn bone_by_tag(&self, tag: u32) -> Option<u32> {
        self.bone_tag_buckets.iter().flatten().find(|e| e.tag == tag).map(|e| e.bone_index)
    }
}

fn read_bone(r: &Reader, b: &View) -> Result<Bone> {
    let name_ptr = b.u64(0x38);
    Ok(Bone {
        name: r.cstring(name_ptr, "bone name")?.unwrap_or_default(),
        rotation: b.vec4(0),
        translation: b.vec3(0x10),
        unknown_1c: b.u32(0x1C),
        scale: b.vec3(0x20),
        unknown_2c: b.f32(0x2C),
        next_sibling: b.i16(0x30),
        parent: b.i16(0x32),
        unknown_34: b.u32(0x34),
        flags: b.u16(0x40),
        index: b.i16(0x42),
        tag: b.u16(0x44),
        index2: b.i16(0x46),
        unknown_48: b.u64(0x48),
        raw: b.b.to_vec(),
    })
}

/// `crJointData` (64 bytes) with its raw limit arrays (rotation limits 192 B, translation 64 B).
#[derive(Clone, Debug, Serialize)]
pub struct Joints {
    pub addr: u64,
    pub rotation_limits: Vec<RawBlock>,
    pub translation_limits: Vec<RawBlock>,
    /// Bone ids the rotation limits apply to (u16 at +8 of each limit).
    pub rotation_limit_bones: Vec<u16>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl Joints {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 64, "Joints")?;
        let rp = v.u64(0x10);
        let tp = v.u64(0x18);
        let rc = v.u16(0x30) as usize;
        let tc = v.u16(0x32) as usize;
        let mut rotation_limits = Vec::new();
        let mut rotation_limit_bones = Vec::new();
        for i in 0..rc {
            let a = rp + (i * 192) as u64;
            let b = r.view(a, 192, "JointRotationLimit")?;
            rotation_limit_bones.push(b.u16(8));
            rotation_limits.push(RawBlock { addr: a, bytes: b.b.to_vec() });
        }
        let mut translation_limits = Vec::new();
        for i in 0..tc {
            let a = tp + (i * 64) as u64;
            translation_limits.push(RawBlock { addr: a, bytes: r.bytes(a, 64, "JointTranslationLimit")? });
        }
        Ok(Joints { addr: ptr, rotation_limits, translation_limits, rotation_limit_bones, raw: v.b.to_vec() })
    }
}

// ---------------------------------------------------------------------------------------------
// Vertex declaration / buffers
// ---------------------------------------------------------------------------------------------

/// Vertex semantics in declaration-bit order.
pub const SEMANTICS: [&str; 16] = [
    "Position",
    "BlendWeights",
    "BlendIndices",
    "Normal",
    "Colour0",
    "Colour1",
    "TexCoord0",
    "TexCoord1",
    "TexCoord2",
    "TexCoord3",
    "TexCoord4",
    "TexCoord5",
    "TexCoord6",
    "TexCoord7",
    "Tangent",
    "Binormal",
];

/// Component storage type (4-bit code in the declaration's `types` word).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ComponentType {
    Nothing,
    Half2,
    Float,
    Half4,
    FloatUnk,
    Float2,
    Float3,
    Float4,
    UByte4,
    Colour,
    Rgba8SNorm,
    Unknown(u8),
}

impl ComponentType {
    pub fn from_code(c: u8) -> Self {
        match c {
            0 => ComponentType::Nothing,
            1 => ComponentType::Half2,
            2 => ComponentType::Float,
            3 => ComponentType::Half4,
            4 => ComponentType::FloatUnk,
            5 => ComponentType::Float2,
            6 => ComponentType::Float3,
            7 => ComponentType::Float4,
            8 => ComponentType::UByte4,
            9 => ComponentType::Colour,
            10 => ComponentType::Rgba8SNorm,
            x => ComponentType::Unknown(x),
        }
    }
    pub fn size(self) -> usize {
        match self {
            ComponentType::Half2 | ComponentType::Float | ComponentType::UByte4 | ComponentType::Colour | ComponentType::Rgba8SNorm => 4,
            ComponentType::Half4 | ComponentType::Float2 => 8,
            ComponentType::Float3 => 12,
            ComponentType::Float4 => 16,
            _ => 0,
        }
    }
}

/// `grcFvf` vertex declaration (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VertexDecl {
    /// Bit k set = semantic `SEMANTICS[k]` present.
    pub flags: u32,
    pub stride: u16,
    pub unknown_6: u8,
    pub count: u8,
    /// 16 x 4-bit component type codes, indexed by semantic bit.
    pub types: u64,
}

/// One element of a resolved vertex layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VertexElement {
    pub semantic: usize,
    pub name: &'static str,
    pub ty: ComponentType,
    pub offset: usize,
}

impl VertexDecl {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 16, "VertexDecl")?;
        Ok(VertexDecl { flags: v.u32(0), stride: v.u16(4), unknown_6: v.u8(6), count: v.u8(7), types: v.u64(8) })
    }
    pub fn component_type(&self, semantic: usize) -> ComponentType {
        ComponentType::from_code(((self.types >> (semantic * 4)) & 0xF) as u8)
    }
    /// Present elements in storage order, with byte offsets.
    pub fn layout(&self) -> Vec<VertexElement> {
        let mut off = 0;
        let mut out = Vec::new();
        for (k, name) in SEMANTICS.iter().enumerate() {
            if self.flags & (1 << k) != 0 {
                let ty = self.component_type(k);
                out.push(VertexElement { semantic: k, name, ty, offset: off });
                off += ty.size();
            }
        }
        out
    }
    /// Stride computed from the layout (should equal `stride`).
    pub fn computed_stride(&self) -> usize {
        self.layout().iter().map(|e| e.ty.size()).sum()
    }
    /// Named declaration family as in the CodeWalker XML (`GTAV1`..`GTAV4`).
    pub fn type_name(&self) -> String {
        match self.types {
            0x7755_5555_5599_6996 => "GTAV1".into(),
            0x0300_0000_0199_A006 => "GTAV2".into(),
            0x0300_0000_0199_6006 => "GTAV3".into(),
            0x7655_5555_5599_6996 => "GTAV4".into(),
            t => format!("{t:016X}"),
        }
    }
}

/// `grcVertexBufferD3D11` (128 bytes) + its declaration and vertex bytes.
#[derive(Clone, Debug, Serialize)]
pub struct VertexBuffer {
    pub addr: u64,
    pub vft: u32,
    pub stride: u16,
    pub flags: u16,
    pub vertex_count: u32,
    pub data_ptr1: u64,
    pub data_ptr2: u64,
    pub decl_ptr: u64,
    pub decl: VertexDecl,
    #[serde(serialize_with = "crate::reader::ser_len")]
    pub data: Vec<u8>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl VertexBuffer {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 128, "VertexBuffer")?;
        let stride = v.u16(8);
        let data_ptr1 = v.u64(0x10);
        let vertex_count = v.u32(0x18);
        let data_ptr2 = v.u64(0x20);
        let decl_ptr = v.u64(0x30);
        let decl = VertexDecl::read(r, decl_ptr)?;
        let dp = if data_ptr1 != 0 { data_ptr1 } else { data_ptr2 };
        let data = r.bytes(dp, vertex_count as usize * stride as usize, "vertex data")?;
        if data.is_empty() && vertex_count > 0 {
            return Err(Error::invalid("VertexBuffer", format!("{vertex_count} vertices of 0 bytes")));
        }
        Ok(VertexBuffer {
            addr: ptr,
            vft: v.u32(0),
            stride,
            flags: v.u16(0xA),
            vertex_count,
            data_ptr1,
            data_ptr2,
            decl_ptr,
            decl,
            data,
            raw: v.b.to_vec(),
        })
    }

    /// The element of `semantic`, when it has a known size and every vertex really holds it: the
    /// declaration, the stride and the count are three independent claims of the file.
    fn element(&self, semantic: usize) -> Option<VertexElement> {
        let el = self.decl.layout().into_iter().find(|e| e.semantic == semantic)?;
        let (s, size) = (self.stride as usize, el.ty.size());
        let ok = size > 0 && el.offset + size <= s && self.data.len() / s >= self.vertex_count as usize;
        ok.then_some(el)
    }

    /// Decode one semantic for all vertices as up to 4 floats (UByte4/Colour normalised to 0..1,
    /// RGBA8SNorm to -1..1). Returns `None` if the semantic is absent.
    pub fn read_attribute(&self, semantic: usize) -> Option<Vec<[f32; 4]>> {
        let el = self.element(semantic)?;
        let s = self.stride as usize;
        let mut out = Vec::with_capacity(self.vertex_count as usize);
        for i in 0..self.vertex_count as usize {
            let b = &self.data[i * s + el.offset..];
            let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
            let h = |o: usize| half_to_f32(u16::from_le_bytes([b[o], b[o + 1]]));
            out.push(match el.ty {
                ComponentType::Float => [f(0), 0.0, 0.0, 0.0],
                ComponentType::Float2 => [f(0), f(4), 0.0, 0.0],
                ComponentType::Float3 => [f(0), f(4), f(8), 0.0],
                ComponentType::Float4 => [f(0), f(4), f(8), f(12)],
                ComponentType::Half2 => [h(0), h(2), 0.0, 0.0],
                ComponentType::Half4 => [h(0), h(2), h(4), h(6)],
                ComponentType::UByte4 | ComponentType::Colour => {
                    [b[0] as f32 / 255.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0, b[3] as f32 / 255.0]
                }
                ComponentType::Rgba8SNorm => {
                    let n = |x: u8| (x as i8 as f32 / 127.0).max(-1.0);
                    [n(b[0]), n(b[1]), n(b[2]), n(b[3])]
                }
                _ => [0.0; 4],
            });
        }
        Some(out)
    }

    /// Raw 4 bytes per vertex for a byte-typed semantic (e.g. BlendIndices).
    pub fn read_bytes4(&self, semantic: usize) -> Option<Vec<[u8; 4]>> {
        let el = self.element(semantic)?;
        if el.ty.size() != 4 {
            return None;
        }
        let s = self.stride as usize;
        Some(
            (0..self.vertex_count as usize)
                .map(|i| {
                    let o = i * s + el.offset;
                    [self.data[o], self.data[o + 1], self.data[o + 2], self.data[o + 3]]
                })
                .collect(),
        )
    }

    pub fn positions(&self) -> Vec<[f32; 3]> {
        self.read_attribute(0).unwrap_or_default().into_iter().map(|p| [p[0], p[1], p[2]]).collect()
    }
}

/// IEEE 754 binary16 -> f32.
pub fn half_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1F) as u32;
    let man = (h & 0x3FF) as u32;
    let bits = if exp == 0 {
        if man == 0 {
            sign
        } else {
            // subnormal: normalise
            let mut e = 127 - 15 + 1;
            let mut m = man;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | ((e as u32) << 23) | ((m & 0x3FF) << 13)
        }
    } else if exp == 31 {
        sign | 0x7F80_0000 | (man << 13)
    } else {
        sign | ((exp + 127 - 15) << 23) | (man << 13)
    };
    f32::from_bits(bits)
}

/// `grcIndexBufferD3D11` (96 bytes) + u16 indices.
#[derive(Clone, Debug, Serialize)]
pub struct IndexBuffer {
    pub addr: u64,
    pub vft: u32,
    pub index_count: u32,
    pub indices_ptr: u64,
    #[serde(skip)]
    pub indices: Vec<u16>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl IndexBuffer {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 96, "IndexBuffer")?;
        let index_count = v.u32(8);
        let indices_ptr = v.u64(0x10);
        Ok(IndexBuffer {
            addr: ptr,
            vft: v.u32(0),
            index_count,
            indices_ptr,
            indices: r.u16s(indices_ptr, index_count as usize, "index data")?,
            raw: v.b.to_vec(),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Models / geometries
// ---------------------------------------------------------------------------------------------

/// `grmGeometryQB` (152 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct Geometry {
    pub addr: u64,
    pub vft: u32,
    pub index_count: u32,
    pub triangle_count: u32,
    pub vertex_count: u16,
    /// Primitive type word at +0x62 (3 = triangle list).
    pub unknown_62: u16,
    pub vertex_stride: u16,
    /// Bone palette: geometry-local blend index -> skeleton bone index.
    pub bone_ids: Vec<u16>,
    pub vertex_buffer: Option<VertexBuffer>,
    pub index_buffer: Option<IndexBuffer>,
    /// Filled from the owning model's shader mapping.
    pub shader_index: u16,
    /// Filled from the owning model's AABB array.
    pub aabb: Option<[[f32; 4]; 2]>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl Geometry {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 152, "Geometry")?;
        let vb = v.u64(0x18);
        let ib = v.u64(0x38);
        let bone_ids_ptr = v.u64(0x68);
        let bone_ids_count = v.u16(0x72) as usize;
        Ok(Geometry {
            addr: ptr,
            vft: v.u32(0),
            index_count: v.u32(0x58),
            triangle_count: v.u32(0x5C),
            vertex_count: v.u16(0x60),
            unknown_62: v.u16(0x62),
            vertex_stride: v.u16(0x70),
            bone_ids: r.u16s(bone_ids_ptr, bone_ids_count, "geometry bone ids")?,
            vertex_buffer: if vb != 0 { Some(VertexBuffer::read(r, vb)?) } else { None },
            index_buffer: if ib != 0 { Some(IndexBuffer::read(r, ib)?) } else { None },
            shader_index: 0,
            aabb: None,
            raw: v.b.to_vec(),
        })
    }

    /// Vertex count as CodeWalker reports it (header field, else vertex buffer count).
    pub fn vertices(&self) -> u32 {
        if self.vertex_count != 0 {
            self.vertex_count as u32
        } else {
            self.vertex_buffer.as_ref().map(|v| v.vertex_count).unwrap_or(0)
        }
    }
}

/// `grmModel` (48 bytes + shader mapping + geometry pointers + AABBs).
#[derive(Clone, Debug, Serialize)]
pub struct Model {
    pub addr: u64,
    pub vft: u32,
    /// `[flags, has_skin, bone_index, matrix_count]` packed LSB first.
    pub skeleton_binding: u32,
    /// Low byte = render mask, high byte = flags.
    pub render_mask_flags: u16,
    pub geometries_count3: u16,
    pub shader_mapping: Vec<u16>,
    /// Model AABB first (if more than one geometry), then one per geometry.
    pub aabbs: Vec<[[f32; 4]; 2]>,
    pub geometries: Vec<Geometry>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl Model {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 48, "Model")?;
        let gptr = v.u64(8);
        let n = v.u16(0x10) as usize;
        let bounds_ptr = v.u64(0x18);
        let map_ptr = v.u64(0x20);
        let shader_mapping = r.u16s(map_ptr, n, "model shader mapping")?;
        let naabb = if n > 1 { n + 1 } else { n };
        let flat = r.vec4s(bounds_ptr, naabb * 2, "model aabbs")?;
        let aabbs: Vec<[[f32; 4]; 2]> = flat.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
        let gptrs = r.u64s(gptr, n, "geometry pointers")?;
        let mut geometries = Vec::with_capacity(gptrs.len());
        for (i, p) in gptrs.into_iter().enumerate() {
            let mut g = Geometry::read(r, p)?;
            g.shader_index = shader_mapping.get(i).copied().unwrap_or(0);
            g.aabb = if aabbs.len() > 1 { aabbs.get(i + 1).copied() } else { aabbs.first().copied() };
            geometries.push(g);
        }
        Ok(Model {
            addr: ptr,
            vft: v.u32(0),
            skeleton_binding: v.u32(0x28),
            render_mask_flags: v.u16(0x2C),
            geometries_count3: v.u16(0x2E),
            shader_mapping,
            aabbs,
            geometries,
            raw: v.b.to_vec(),
        })
    }
    /// Render mask (low byte of `render_mask_flags`).
    pub fn render_mask(&self) -> u8 {
        (self.render_mask_flags & 0xFF) as u8
    }
    /// Model flags (high byte of `render_mask_flags`).
    pub fn flags(&self) -> u8 {
        (self.render_mask_flags >> 8) as u8
    }
    /// Number of skinning matrices = skeleton bone count for skinned vehicle models (byte 0 of
    /// `skeleton_binding`).
    pub fn matrix_count(&self) -> u8 {
        (self.skeleton_binding & 0xFF) as u8
    }
    /// 1 if skinned (byte 1 of `skeleton_binding`).
    pub fn has_skin(&self) -> u8 {
        ((self.skeleton_binding >> 8) & 0xFF) as u8
    }
    /// Byte 2 of `skeleton_binding` (always 0 in the corpus).
    pub fn skeleton_binding_unk2(&self) -> u8 {
        ((self.skeleton_binding >> 16) & 0xFF) as u8
    }
    /// Bone a non-skinned model is attached to (byte 3 of `skeleton_binding`).
    pub fn bone_index(&self) -> u8 {
        ((self.skeleton_binding >> 24) & 0xFF) as u8
    }
}

/// One LOD slot: a `pgObjectArray<grmModel>` header (16 bytes) and its models.
#[derive(Clone, Debug, Serialize)]
pub struct LodModels {
    pub addr: u64,
    pub list_ptr: u64,
    pub count: u16,
    pub capacity: u16,
    pub unknown_c: u32,
    pub models: Vec<Model>,
}

impl LodModels {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 16, "LodModels")?;
        let list_ptr = v.u64(0);
        let count = v.u16(8);
        let capacity = v.u16(10);
        let ptrs = r.u64s(list_ptr, capacity.max(count) as usize, "model pointers")?;
        let mut models = Vec::new();
        for p in ptrs.into_iter().take(count as usize) {
            if p != 0 {
                models.push(Model::read(r, p)?);
            }
        }
        Ok(LodModels { addr: ptr, list_ptr, count, capacity, unknown_c: v.u32(12), models })
    }
}

// ---------------------------------------------------------------------------------------------
// Drawable
// ---------------------------------------------------------------------------------------------

pub const LOD_NAMES: [&str; 4] = ["High", "Med", "Low", "VLow"];

/// `rmcDrawableBase` + `rmcDrawable` common part (168 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct DrawableBase {
    pub addr: u64,
    pub file: FileBase,
    pub shader_group: Option<ShaderGroup>,
    pub skeleton: Option<Skeleton>,
    pub bounding_center: [f32; 3],
    pub bounding_sphere_radius: f32,
    pub bounding_box_min: [f32; 3],
    pub bounding_box_max: [f32; 3],
    pub unknown_3c: u32,
    pub unknown_4c: u32,
    /// High, Med, Low, VLow.
    pub lods: [Option<LodModels>; 4],
    pub lod_ptrs: [u64; 4],
    pub lod_dist: [f32; 4],
    pub render_mask_flags: [u32; 4],
    pub joints: Option<Joints>,
    pub unknown_98: u16,
    pub models_blocks_size: u16,
    pub unknown_9c: u32,
    pub drawable_models_ptr: u64,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub const DRAWABLE_BASE_SIZE: usize = 0xA8;

impl DrawableBase {
    pub fn read_view(r: &Reader, v: &View) -> Result<Self> {
        let sg = v.u64(0x10);
        let sk = v.u64(0x18);
        let lod_ptrs = [v.u64(0x50), v.u64(0x58), v.u64(0x60), v.u64(0x68)];
        let mut lods: [Option<LodModels>; 4] = [None, None, None, None];
        for (i, p) in lod_ptrs.iter().enumerate() {
            if *p != 0 {
                lods[i] = Some(LodModels::read(r, *p)?);
            }
        }
        let jp = v.u64(0x90);
        Ok(DrawableBase {
            addr: v.addr,
            file: FileBase::read(r, v)?,
            shader_group: if sg != 0 { Some(ShaderGroup::read(r, sg)?) } else { None },
            skeleton: if sk != 0 { Some(Skeleton::read(r, sk)?) } else { None },
            bounding_center: v.vec3(0x20),
            bounding_sphere_radius: v.f32(0x2C),
            bounding_box_min: v.vec3(0x30),
            unknown_3c: v.u32(0x3C),
            bounding_box_max: v.vec3(0x40),
            unknown_4c: v.u32(0x4C),
            lods,
            lod_ptrs,
            lod_dist: [v.f32(0x70), v.f32(0x74), v.f32(0x78), v.f32(0x7C)],
            render_mask_flags: [v.u32(0x80), v.u32(0x84), v.u32(0x88), v.u32(0x8C)],
            joints: if jp != 0 { Some(Joints::read(r, jp)?) } else { None },
            unknown_98: v.u16(0x98),
            models_blocks_size: v.u16(0x9A),
            unknown_9c: v.u32(0x9C),
            drawable_models_ptr: v.u64(0xA0),
            raw: v.b[..DRAWABLE_BASE_SIZE].to_vec(),
        })
    }

    /// Per-LOD flags (low byte of `render_mask_flags[i]`; the next byte is the render mask).
    pub fn lod_flags(&self, i: usize) -> u8 {
        (self.render_mask_flags[i] & 0xFF) as u8
    }
    /// Model `skeleton_binding` documentation: see [`Model::matrix_count`] etc.
    pub fn lod_render_mask(&self, i: usize) -> u8 {
        ((self.render_mask_flags[i] >> 8) & 0xFF) as u8
    }

    pub fn shaders(&self) -> &[Shader] {
        self.shader_group.as_ref().map(|g| g.shaders.as_slice()).unwrap_or(&[])
    }
    pub fn bones(&self) -> &[Bone] {
        self.skeleton.as_ref().map(|s| s.bones.as_slice()).unwrap_or(&[])
    }
    /// Models of LOD slot `i` (0 = High).
    pub fn lod_models(&self, i: usize) -> &[Model] {
        self.lods[i].as_ref().map(|l| l.models.as_slice()).unwrap_or(&[])
    }
    /// The vanilla value of the `+0x9A` word (in bytes, i.e. ×16) for this drawable's model
    /// tree: see [`models_blocks_size`].
    pub fn models_blocks_size_rule(&self) -> u32 {
        let lods: Vec<Vec<Vec<usize>>> = self
            .lods
            .iter()
            .flatten()
            .map(|l| l.models.iter().map(|m| m.geometries.iter().map(|g| g.bone_ids.len()).collect()).collect())
            .collect();
        models_blocks_size(&lods)
    }
}

/// Byte size of a drawable's model tree as Rockstar stores it (÷16) in the drawable word at
/// `+0x9A`. `lods` = per populated LOD slot, per model, the bone-palette length of each geometry.
///
/// Per LOD slot: 16 (LOD list header) + pad16(8 × models); per model: 48 (grmModel) +
/// geometry-pointer array and u16 shader map (pad16(8g) + pad16(2g), or one shared 16-byte slot
/// when g == 1) + AABBs (32 × (g + 1) when g > 1, else 32); per geometry: 160 (the 152-byte
/// struct padded) + pad16(2 × palette). Vertex/index buffers and declarations are not counted.
///
/// VERIFIED: exact for all 43,294 main and child drawables of the 1,548 vanilla vehicle `.yft`
/// (`tools/d9a_rule_check.py`). The engine evidently sizes a copy of the model tree
/// with it; M1/reference car exports wrote about half the real size here and crashed when `_hi` streamed.
pub fn models_blocks_size(lods: &[Vec<Vec<usize>>]) -> u32 {
    let p16 = |n: usize| n.div_ceil(16) * 16;
    let mut t = 0usize;
    for models in lods {
        t += 16 + p16(8 * models.len());
        for pals in models {
            let g = pals.len();
            t += 48;
            t += if g == 1 { 16 } else { p16(8 * g) + p16(2 * g) };
            t += 32 * if g > 1 { g + 1 } else { g };
            t += pals.iter().map(|&p| 160 + p16(2 * p)).sum::<usize>();
        }
    }
    t as u32
}

/// Light attribute record (168 bytes) kept raw with a few decoded fields.
#[derive(Clone, Debug, Serialize)]
pub struct LightAttr {
    pub addr: u64,
    pub position: [f32; 3],
    pub colour: [u8; 3],
    pub intensity: f32,
    pub bone_id: u16,
    pub light_type: u8,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

/// `atArray<CLightAttr>` (16-byte list header).
pub fn read_lights(r: &Reader, v: &View, off: usize) -> Result<(u64, u16, Vec<LightAttr>)> {
    let p = v.u64(off);
    let n = v.u16(off + 8) as usize;
    let cap = v.u16(off + 10);
    let mut out = Vec::new();
    for i in 0..n {
        let a = p + (i * 168) as u64;
        let l = r.view(a, 168, "LightAttr")?;
        out.push(LightAttr {
            addr: a,
            position: l.vec3(8),
            colour: [l.u8(0x18), l.u8(0x19), l.u8(0x1A)],
            intensity: l.f32(0x1C),
            bone_id: l.u16(0x24),
            light_type: l.u8(0x26),
            raw: l.b.to_vec(),
        });
    }
    Ok((p, cap, out))
}

/// Standalone `.ydr` drawable (`gtaDrawable`, 208 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct Drawable {
    pub base: DrawableBase,
    pub name: Option<String>,
    pub lights: Vec<LightAttr>,
    pub lights_ptr: u64,
    pub lights_capacity: u16,
    pub unknown_c0: u64,
    pub bound: Option<Bound>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub const DRAWABLE_SIZE: usize = 0xD0;

impl Drawable {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, DRAWABLE_SIZE, "Drawable")?;
        let base = DrawableBase::read_view(r, &v)?;
        let (lights_ptr, lights_capacity, lights) = read_lights(r, &v, 0xB0)?;
        Ok(Drawable {
            base,
            name: r.cstring(v.u64(0xA8), "drawable name")?,
            lights,
            lights_ptr,
            lights_capacity,
            unknown_c0: v.u64(0xC0),
            bound: Bound::read_opt(r, v.u64(0xC8))?,
            raw: v.b.to_vec(),
        })
    }
}
