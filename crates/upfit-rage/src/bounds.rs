//! Physics bounds (`phBound*`): standalone `.ybn` content and bounds embedded in drawables and
//! fragments. Shapes are decoded far enough to recover geometry; everything else is kept raw.

use serde::Serialize;

use crate::common::FileBase;
use crate::error::{Error, Result};
use crate::reader::{Reader, View};

/// `phBound` type byte at +0x10.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum BoundType {
    Sphere,
    Capsule,
    Box,
    Geometry,
    Bvh,
    Composite,
    Disc,
    Cylinder,
    Cloth,
    Unknown(u8),
}

impl BoundType {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => BoundType::Sphere,
            1 => BoundType::Capsule,
            3 => BoundType::Box,
            4 => BoundType::Geometry,
            8 => BoundType::Bvh,
            10 => BoundType::Composite,
            12 => BoundType::Disc,
            13 => BoundType::Cylinder,
            15 => BoundType::Cloth,
            x => BoundType::Unknown(x),
        }
    }
    pub fn code(self) -> u8 {
        match self {
            BoundType::Sphere => 0,
            BoundType::Capsule => 1,
            BoundType::Box => 3,
            BoundType::Geometry => 4,
            BoundType::Bvh => 8,
            BoundType::Composite => 10,
            BoundType::Disc => 12,
            BoundType::Cylinder => 13,
            BoundType::Cloth => 15,
            BoundType::Unknown(x) => x,
        }
    }
    /// Struct size of the bound block for this type.
    pub fn block_size(self) -> Option<usize> {
        Some(match self {
            BoundType::Sphere | BoundType::Box => 112,
            BoundType::Capsule | BoundType::Disc | BoundType::Cylinder | BoundType::Cloth => 128,
            BoundType::Geometry => 304,
            BoundType::Bvh => 336,
            BoundType::Composite => 176,
            BoundType::Unknown(_) => return None,
        })
    }
}

/// Common 112-byte head of every bound.
#[derive(Clone, Debug, Serialize)]
pub struct BoundHeader {
    pub file: FileBase,
    pub bound_type: BoundType,
    pub sphere_radius: f32,
    pub box_max: [f32; 3],
    pub margin: f32,
    pub box_min: [f32; 3],
    pub unknown_3c: u32,
    pub box_center: [f32; 3],
    pub material_index: u8,
    pub procedural_id: u8,
    pub room_and_ped_density: u8,
    pub unk_flags: u8,
    pub sphere_center: [f32; 3],
    pub poly_flags: u8,
    pub material_color_index: u8,
    pub unknown_60: [f32; 3],
    pub volume: f32,
}

/// A decoded collision polygon (16 bytes each on disk).
#[derive(Clone, Debug, Serialize)]
pub enum BoundPolygon {
    /// Vertex indices (flag bits masked off) + raw edge indices.
    Triangle { area: f32, v: [u16; 3], flags: [u8; 3], edges: [u16; 3] },
    Sphere { v: u16, radius: f32 },
    Capsule { v: [u16; 2], radius: f32 },
    Box { v: [i16; 4] },
    Cylinder { v: [u16; 2], radius: f32 },
    Unknown { kind: u8 },
}

impl BoundPolygon {
    fn decode(b: &[u8]) -> Self {
        let u16_ = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let i16_ = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]);
        let f32_ = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        match b[0] & 7 {
            0 => {
                let r = [u16_(4), u16_(6), u16_(8)];
                BoundPolygon::Triangle {
                    // the low 3 bits of the area hold the type; harmless for a float
                    area: f32_(0),
                    v: [r[0] & 0x7FFF, r[1] & 0x7FFF, r[2] & 0x7FFF],
                    flags: [(r[0] >> 15) as u8, (r[1] >> 15) as u8, (r[2] >> 15) as u8],
                    edges: [u16_(10), u16_(12), u16_(14)],
                }
            }
            1 => BoundPolygon::Sphere { v: u16_(2), radius: f32_(4) },
            2 => BoundPolygon::Capsule { v: [u16_(2), u16_(8)], radius: f32_(4) },
            3 => BoundPolygon::Box { v: [i16_(4), i16_(6), i16_(8), i16_(10)] },
            4 => BoundPolygon::Cylinder { v: [u16_(2), u16_(8)], radius: f32_(4) },
            k => BoundPolygon::Unknown { kind: k },
        }
    }
}

/// `phBoundGeometry` payload (also the head of BVH bounds).
#[derive(Clone, Debug, Serialize)]
pub struct BoundGeometryData {
    pub quantum: [f32; 3],
    pub center_geom: [f32; 3],
    /// Quantised vertices (i16 x3); position = q * quantum (+ center_geom in world use).
    pub vertices_q: Vec<[i16; 3]>,
    pub vertices_shrunk_q: Vec<[i16; 3]>,
    pub vertex_colours: Vec<u32>,
    pub polygons: Vec<BoundPolygon>,
    #[serde(skip)]
    pub polygons_raw: Vec<u8>,
    /// 8-byte material records (`phMaterialMgr` packed id + flags).
    pub materials: Vec<u64>,
    pub material_colours: Vec<u32>,
    pub polygon_material_indices: Vec<u8>,
    pub octants: Option<Octants>,
    pub unknown_d8: [u32; 6],
}

impl BoundGeometryData {
    /// Dequantised vertex positions (without `center_geom`).
    pub fn vertices(&self) -> Vec<[f32; 3]> {
        self.vertices_q
            .iter()
            .map(|q| [q[0] as f32 * self.quantum[0], q[1] as f32 * self.quantum[1], q[2] as f32 * self.quantum[2]])
            .collect()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Octants {
    pub counts: [u32; 8],
    pub items: Vec<Vec<u32>>,
}

/// Quantised BVH (`phOptimizedBvh`, 128 bytes) shared by BVH and composite bounds.
#[derive(Clone, Debug, Serialize)]
pub struct Bvh {
    pub addr: u64,
    pub nodes_count: u32,
    pub nodes_capacity: u32,
    pub bb_min: [f32; 4],
    pub bb_max: [f32; 4],
    pub bb_center: [f32; 4],
    pub quantum_inverse: [f32; 4],
    pub quantum: [f32; 4],
    /// 16-byte nodes: min xyz i16, max xyz i16, item id u16, item count u16.
    #[serde(serialize_with = "crate::reader::ser_len")]
    pub nodes_raw: Vec<u8>,
    #[serde(serialize_with = "crate::reader::ser_len")]
    pub trees_raw: Vec<u8>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl Bvh {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, 128, "Bvh")?;
        let nodes_ptr = v.u64(0);
        let nodes_count = v.u32(8);
        let nodes_capacity = v.u32(12);
        let trees_ptr = v.u64(0x70);
        let trees_count = v.u16(0x78) as usize;
        let nodes_raw = if nodes_ptr != 0 {
            r.bytes(nodes_ptr, nodes_capacity as usize * 16, "bvh nodes")?
        } else {
            Vec::new()
        };
        let trees_raw = if trees_ptr != 0 { r.bytes(trees_ptr, trees_count * 16, "bvh trees")? } else { Vec::new() };
        Ok(Bvh {
            addr: ptr,
            nodes_count,
            nodes_capacity,
            bb_min: v.vec4(0x20),
            bb_max: v.vec4(0x30),
            bb_center: v.vec4(0x40),
            quantum_inverse: v.vec4(0x50),
            quantum: v.vec4(0x60),
            nodes_raw,
            trees_raw,
            raw: v.b.to_vec(),
        })
    }
}

/// One child of a composite bound.
#[derive(Clone, Debug, Serialize)]
pub struct CompositeChild {
    pub bound: Option<Box<Bound>>,
    /// 3x4 column matrix (+ flags words) as `[[f32;4];4]`.
    pub transform1: Option<[[f32; 4]; 4]>,
    pub transform2: Option<[[f32; 4]; 4]>,
    pub aabb: Option<[[f32; 4]; 2]>,
    pub flags1: Option<[u32; 2]>,
    pub flags2: Option<[u32; 2]>,
}

/// Type-specific bound payload.
#[derive(Clone, Debug, Serialize)]
pub enum BoundKind {
    Sphere,
    Box,
    Capsule,
    Disc,
    Cylinder,
    Cloth,
    Geometry(Box<BoundGeometryData>),
    Bvh { geometry: Box<BoundGeometryData>, bvh: Option<Bvh> },
    Composite { children: Vec<CompositeChild>, bvh: Option<Bvh> },
}

/// A bound of any type.
#[derive(Clone, Debug, Serialize)]
pub struct Bound {
    pub addr: u64,
    pub header: BoundHeader,
    pub kind: BoundKind,
    /// The complete struct bytes (112..336 depending on type) for byte-exact writing.
    #[serde(skip)]
    pub raw: Vec<u8>,
}

impl Bound {
    pub fn read_opt(r: &Reader, ptr: u64) -> Result<Option<Bound>> {
        if ptr == 0 {
            Ok(None)
        } else {
            Bound::read(r, ptr, 0).map(Some)
        }
    }

    pub fn read(r: &Reader, ptr: u64, depth: u32) -> Result<Bound> {
        if depth as usize > upfit_limits::MAX_BOUND_DEPTH {
            return Err(upfit_limits::LimitError::Depth { what: "composite bounds", limit: upfit_limits::MAX_BOUND_DEPTH }.into());
        }
        let head = r.slice(ptr, 0x11, "bound type")?;
        let bt = BoundType::from_u8(head[0x10]);
        let size = bt.block_size().ok_or_else(|| Error::Unsupported(format!("bound type {}", bt.code())))?;
        let v = r.view(ptr, size, "Bound")?;
        let header = BoundHeader {
            file: FileBase::read(r, &v)?,
            bound_type: bt,
            sphere_radius: v.f32(0x14),
            box_max: v.vec3(0x20),
            margin: v.f32(0x2C),
            box_min: v.vec3(0x30),
            unknown_3c: v.u32(0x3C),
            box_center: v.vec3(0x40),
            material_index: v.u8(0x4C),
            procedural_id: v.u8(0x4D),
            room_and_ped_density: v.u8(0x4E),
            unk_flags: v.u8(0x4F),
            sphere_center: v.vec3(0x50),
            poly_flags: v.u8(0x5C),
            material_color_index: v.u8(0x5D),
            unknown_60: v.vec3(0x60),
            volume: v.f32(0x6C),
        };
        let kind = match bt {
            BoundType::Sphere => BoundKind::Sphere,
            BoundType::Box => BoundKind::Box,
            BoundType::Capsule => BoundKind::Capsule,
            BoundType::Disc => BoundKind::Disc,
            BoundType::Cylinder => BoundKind::Cylinder,
            BoundType::Cloth => BoundKind::Cloth,
            BoundType::Geometry => BoundKind::Geometry(Box::new(read_geometry(r, &v)?)),
            BoundType::Bvh => {
                let geometry = Box::new(read_geometry(r, &v)?);
                let bp = v.u64(0x130);
                // tiny "pointers" are not pointers (seen in some files); keep raw only
                let bvh = if bp > 0xFFFF { Some(Bvh::read(r, bp)?) } else { None };
                BoundKind::Bvh { geometry, bvh }
            }
            BoundType::Composite => {
                let n = v.u16(0xA0) as usize;
                let children_ptrs = r.u64s(v.u64(0x70), n, "composite children")?;
                let t1 = r.mat4s(v.u64(0x78), n, "composite transforms1")?;
                let t2 = r.mat4s(v.u64(0x80), n, "composite transforms2")?;
                let bb = r.vec4s(v.u64(0x88), n * 2, "composite aabbs")?;
                let f1 = r.u32s(v.u64(0x90), n * 2, "composite flags1")?;
                let f2 = r.u32s(v.u64(0x98), n * 2, "composite flags2")?;
                // children are kept even when their pointer array is null, so count them here
                r.charge((n * std::mem::size_of::<CompositeChild>()) as u64)?;
                let mut children = Vec::with_capacity(n);
                for i in 0..n {
                    let cp = children_ptrs.get(i).copied().unwrap_or(0);
                    let bound = if cp != 0 { Some(Box::new(Bound::read(r, cp, depth + 1)?)) } else { None };
                    children.push(CompositeChild {
                        bound,
                        transform1: t1.get(i).copied(),
                        transform2: t2.get(i).copied(),
                        aabb: if bb.len() >= 2 * (i + 1) { Some([bb[2 * i], bb[2 * i + 1]]) } else { None },
                        flags1: if f1.len() >= 2 * (i + 1) { Some([f1[2 * i], f1[2 * i + 1]]) } else { None },
                        flags2: if f2.len() >= 2 * (i + 1) { Some([f2[2 * i], f2[2 * i + 1]]) } else { None },
                    });
                }
                let bp = v.u64(0xA8);
                let bvh = if bp != 0 { Some(Bvh::read(r, bp)?) } else { None };
                BoundKind::Composite { children, bvh }
            }
            BoundType::Unknown(_) => unreachable!("rejected above"),
        };
        Ok(Bound { addr: ptr, header, kind, raw: v.b.to_vec() })
    }

    /// Children for composites (empty otherwise).
    pub fn children(&self) -> &[CompositeChild] {
        match &self.kind {
            BoundKind::Composite { children, .. } => children,
            _ => &[],
        }
    }

    pub fn geometry(&self) -> Option<&BoundGeometryData> {
        match &self.kind {
            BoundKind::Geometry(g) => Some(g),
            BoundKind::Bvh { geometry, .. } => Some(geometry),
            _ => None,
        }
    }
}

fn read_q(r: &Reader, ptr: u64, n: usize, what: &'static str) -> Result<Vec<[i16; 3]>> {
    if ptr == 0 || n == 0 {
        return Ok(Vec::new());
    }
    let v = r.view(ptr, n * 6, what)?;
    Ok((0..n).map(|i| [v.i16(i * 6), v.i16(i * 6 + 2), v.i16(i * 6 + 4)]).collect())
}

fn read_geometry(r: &Reader, v: &View) -> Result<BoundGeometryData> {
    let shrunk_n = v.u32(0x84) as usize;
    let polys_ptr = v.u64(0x88);
    let verts_ptr = v.u64(0xB0);
    let colours_ptr = v.u64(0xB8);
    let octants_ptr = v.u64(0xC0);
    let octant_items_ptr = v.u64(0xC8);
    let nverts = v.u32(0xD0) as usize;
    let npolys = v.u32(0xD4) as usize;
    let mats_ptr = v.u64(0xF0);
    let matcol_ptr = v.u64(0xF8);
    let polymat_ptr = v.u64(0x118);
    let nmats = v.u8(0x120) as usize;
    let nmatcols = v.u8(0x121) as usize;

    let polygons_raw = if polys_ptr != 0 && npolys > 0 {
        r.bytes(polys_ptr, npolys * 16, "bound polygons")?
    } else {
        Vec::new()
    };
    let polygons = polygons_raw.chunks_exact(16).map(BoundPolygon::decode).collect();
    // materials: files always reserve at least 4 slots
    let mats = if mats_ptr != 0 {
        let n = nmats.max(4);
        // the padding slots may run into the end of the segment in odd files; be lenient
        let n = if r.slice(mats_ptr, n * 8, "bound materials").is_ok() { n } else { nmats };
        let mut m = r.u64s(mats_ptr, n, "bound materials")?;
        m.truncate(nmats);
        m
    } else {
        Vec::new()
    };
    let octants = if octants_ptr != 0 {
        let counts_v = r.view(octants_ptr, 32, "bound octant counts")?;
        let counts: [u32; 8] = std::array::from_fn(|i| counts_v.u32(i * 4));
        let ptrs = r.u64s(octant_items_ptr, 8, "bound octant pointers")?;
        let mut items = Vec::with_capacity(8);
        for i in 0..8 {
            items.push(r.u32s(ptrs.get(i).copied().unwrap_or(0), counts[i] as usize, "bound octant items")?);
        }
        Some(Octants { counts, items })
    } else {
        None
    };
    Ok(BoundGeometryData {
        quantum: v.vec3(0x90),
        center_geom: v.vec3(0xA0),
        vertices_q: read_q(r, verts_ptr, nverts, "bound vertices")?,
        vertices_shrunk_q: read_q(r, v.u64(0x78), shrunk_n, "bound shrunk vertices")?,
        vertex_colours: r.u32s(colours_ptr, nverts, "bound vertex colours")?,
        polygons,
        polygons_raw,
        materials: mats,
        material_colours: r.u32s(matcol_ptr, nmatcols, "bound material colours")?,
        polygon_material_indices: if polymat_ptr != 0 && npolys > 0 {
            r.bytes(polymat_ptr, npolys, "bound polygon material indices")?
        } else {
            Vec::new()
        },
        octants,
        unknown_d8: std::array::from_fn(|i| v.u32(0xD8 + i * 4)),
    })
}
