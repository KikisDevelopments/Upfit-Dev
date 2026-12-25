//! Fragments (`.yft`, `fragType`): the main drawable, extra drawables, cloth, glass windows,
//! vehicle glass windows and the physics LOD group (groups, children, archetypes, bounds).
//!
//! Geometry and skeleton are fully parsed (via [`FragDrawable`]); physics structs decode the
//! fields whose meaning is established and keep every struct's bytes for the writer.

use serde::Serialize;

use crate::bounds::Bound;
use crate::drawable::{read_lights, DrawableBase, LightAttr, DRAWABLE_BASE_SIZE};
use crate::error::{Error, Result};
use crate::reader::{RawBlock, Reader};

/// `fragDrawable` (336 bytes): a drawable base + frag matrix, bound and extra matrices.
#[derive(Clone, Debug, Serialize)]
pub struct FragDrawable {
    pub base: DrawableBase,
    pub name: Option<String>,
    pub unknown_a8: u64,
    pub frag_matrix: [[f32; 4]; 4],
    pub bound: Option<Bound>,
    /// u64 ids (often bone ids) parallel to `frag_matrices`.
    pub frag_matrices_inds: Vec<u64>,
    pub frag_matrices_inds_ptr: u64,
    pub frag_matrices_capacity: u16,
    pub frag_matrices: Vec<[[f32; 4]; 4]>,
    pub frag_matrices_ptr: u64,
    pub frag_matrices_count: u16,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub const FRAG_DRAWABLE_SIZE: usize = 336;

impl FragDrawable {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, FRAG_DRAWABLE_SIZE, "FragDrawable")?;
        let base = DrawableBase::read_view(r, &v)?;
        let inds_ptr = v.u64(0xF8);
        let inds_n = v.u16(0x100) as usize;
        let cap = v.u16(0x102);
        let mats_ptr = v.u64(0x108);
        Ok(FragDrawable {
            base,
            name: r.cstring(v.u64(0x130), "frag drawable name")?,
            unknown_a8: v.u64(DRAWABLE_BASE_SIZE),
            frag_matrix: v.mat4(0xB0),
            bound: Bound::read_opt(r, v.u64(0xF0))?,
            frag_matrices_inds: r.u64s(inds_ptr, inds_n, "frag matrix ids")?,
            frag_matrices_inds_ptr: inds_ptr,
            frag_matrices_capacity: cap,
            frag_matrices: r.mat4s(mats_ptr, cap as usize, "frag matrices")?,
            frag_matrices_ptr: mats_ptr,
            frag_matrices_count: v.u16(0x110),
            raw: v.b.to_vec(),
        })
    }
}

/// One `fragTypeGroup` (176 bytes). Name is a fixed 40-byte char array at +0x80.
#[derive(Clone, Debug, Serialize)]
pub struct PhysGroup {
    pub addr: u64,
    pub name: String,
    pub strength: f32,
    pub mass: f32,
    pub child_group_index: u8,
    pub parent_index: u8,
    pub child_index: u8,
    pub child_count: u8,
    pub child_group_count: u8,
    pub glass_window_index: u8,
    pub glass_flags: u8,
    pub min_damage_force: f32,
    pub damage_health: f32,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

/// One `fragTypeChild` (256 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct PhysChild {
    pub addr: u64,
    pub pristine_mass: f32,
    pub damaged_mass: f32,
    pub group_index: u16,
    pub bone_tag: u16,
    /// Undamaged drawable of this part.
    pub drawable1: Option<FragDrawable>,
    /// Damaged drawable.
    pub drawable2: Option<FragDrawable>,
    /// `evtSet` (48 bytes) kept raw.
    pub evt_set: Option<RawBlock>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

/// `phArchetypeDamp` (224 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct PhysArchetype {
    pub addr: u64,
    pub name: Option<String>,
    pub bound: Option<Bound>,
    pub mass: f32,
    pub mass_inv: f32,
    pub inertia_tensor: [f32; 3],
    pub inertia_tensor_inv: [f32; 3],
    #[serde(skip)]
    pub raw: Vec<u8>,
}

/// `fragPhysicsLOD` (304 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct PhysicsLod {
    pub addr: u64,
    pub position_offset: [f32; 3],
    pub groups: Vec<PhysGroup>,
    /// Group-name pointer table block (pointers into the groups + 8 trailing bytes), raw.
    pub group_names: Option<RawBlock>,
    pub children: Vec<PhysChild>,
    pub archetype1: Option<PhysArchetype>,
    pub archetype2: Option<PhysArchetype>,
    pub bound: Option<Bound>,
    pub children_unk_floats: Vec<f32>,
    pub children_inertia_tensors: Vec<[f32; 4]>,
    pub children_unk_vecs: Vec<[f32; 4]>,
    /// `fragTypeTransforms`: 32-byte header + 64-byte matrices.
    pub frag_transforms: Option<RawBlock>,
    /// `phArticulatedBodyType` (176 bytes) + joint records + vectors, all raw.
    pub articulated_body: Option<ArticulatedBody>,
    pub unknown_data1: Option<RawBlock>,
    pub unknown_data2: Option<RawBlock>,
    pub root_groups_count: u8,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ArticulatedBody {
    pub block: RawBlock,
    /// Each joint: (type 0 = 1-DOF 176 B, 1 = 3-DOF 240 B) raw.
    pub joints: Vec<(u8, RawBlock)>,
    pub unknown_vectors: Vec<[f32; 4]>,
}

/// `fragPhysicsLODGroup` (48 bytes): up to three physics LODs.
#[derive(Clone, Debug, Serialize)]
pub struct PhysicsLodGroup {
    pub addr: u64,
    pub lods: [Option<PhysicsLod>; 3],
    #[serde(skip)]
    pub raw: Vec<u8>,
}

/// One shatter-map row: up to two runs of bytes (`start..=end` columns each). Bytes outside
/// both runs mean "no glass"; columns between run 1 and run 2 are "solid" (CodeWalker prints
/// them as `--`). `start2 == 255` = no second run. Layout on disk: `start1 end1 data1[]` then,
/// only when run 1 is non-empty, `start2` and (when `start2 != 255`) `end2 data2[]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ShatterRow {
    pub start1: u8,
    pub end1: u8,
    pub data1: Vec<u8>,
    pub start2: u8,
    pub end2: u8,
    pub data2: Vec<u8>,
}

impl ShatterRow {
    fn parse(b: &[u8], mut o: usize) -> Option<(ShatterRow, usize)> {
        let mut r = ShatterRow { start1: *b.get(o)?, end1: *b.get(o + 1)?, start2: 255, ..Default::default() };
        o += 2;
        let n = r.end1 as i32 - r.start1 as i32 + 1;
        if n > 0 {
            r.data1 = b.get(o..o + n as usize)?.to_vec();
            o += n as usize;
            r.start2 = *b.get(o)?;
            o += 1;
            if r.start2 != 255 {
                r.end2 = *b.get(o)?;
                o += 1;
                let n2 = r.end2 as i32 - r.start2 as i32 + 1;
                if n2 > 0 {
                    r.data2 = b.get(o..o + n2 as usize)?.to_vec();
                    o += n2 as usize;
                }
            }
        }
        Some((r, o))
    }
    /// Serialized byte length.
    pub fn byte_len(&self) -> usize {
        let mut n = 2;
        if self.end1 as i32 - self.start1 as i32 + 1 > 0 {
            n += self.data1.len() + 1;
            if self.start2 != 255 {
                n += 1 + self.data2.len();
            }
        }
        n
    }
    fn write(&self, out: &mut Vec<u8>) {
        out.push(self.start1);
        out.push(self.end1);
        if self.end1 as i32 - self.start1 as i32 + 1 > 0 {
            out.extend_from_slice(&self.data1);
            out.push(self.start2);
            if self.start2 != 255 {
                out.push(self.end2);
                out.extend_from_slice(&self.data2);
            }
        }
    }
    /// Value at column `x`: `Some(byte)` inside a run, `None` = no glass. Columns between the
    /// runs (solid glass, CodeWalker `--`) report `Some(255)`.
    pub fn value(&self, x: usize) -> Option<u8> {
        if !self.data1.is_empty() && x >= self.start1 as usize && x < self.start1 as usize + self.data1.len() {
            return Some(self.data1[x - self.start1 as usize]);
        }
        if !self.data2.is_empty() {
            if x >= self.start1 as usize + self.data1.len() && x < self.start2 as usize {
                return Some(255);
            }
            if x >= self.start2 as usize && x < self.start2 as usize + self.data2.len() {
                return Some(self.data2[x - self.start2 as usize]);
            }
        }
        None
    }
}

/// One window of the vehicle glass windows block (112-byte "VGWC" header + shatter map).
/// Field names follow CodeWalker's `FragVehicleGlassWindows.Window`; meanings are measured on
/// the vanilla corpus.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VehicleWindow {
    /// Byte offset of this window inside the block.
    pub offset: u32,
    /// Model-space -> shatter-map projection (4 rows as stored).
    pub projection: [[f32; 4]; 4],
    /// Physics child index of the window part.
    pub item_id: u16,
    /// Index of the window's `vehicle_vehglass` geometry in the High LOD model.
    pub unk_ushort1: u16,
    pub shatter_map_width: u16,
    /// Number of shatter-map rows.
    pub shatter_map_rows: u16,
    /// Byte length of row offsets + rows.
    pub item_data_byte_length: u16,
    pub unk_ushort3: u16,
    pub unk_uint2: u32,
    pub unk_uint3: u32,
    /// `UnkFloat17` / `UnkFloat18` (Sollumz `data_min` / `data_max`).
    pub data_min: f32,
    pub data_max: f32,
    pub unk_ushort4: u16,
    pub unk_ushort5: u16,
    pub cracks_texture_tiling: f32,
    pub unk_uint4: u32,
    pub unk_uint5: u32,
    pub row_offsets: Vec<u16>,
    pub rows: Vec<ShatterRow>,
    /// Bytes between the end of the shatter map and the next 16-byte boundary (vanilla: zero).
    pub padding: Vec<u8>,
}

pub const VGWH_MAGIC: u32 = 0x5647_5748;
pub const VGWC_MAGIC: u32 = 0x5647_5743;

impl VehicleWindow {
    /// Serialized length without the trailing padding.
    pub fn byte_len(&self) -> usize {
        112 + if self.item_data_byte_length != 0 { 2 * self.rows.len() + self.rows.iter().map(ShatterRow::byte_len).sum::<usize>() } else { 0 }
    }
    /// Fill `row_offsets`, `item_data_byte_length`, `shatter_map_rows` and the width from the rows
    /// (vanilla rule: offsets are row byte positions after the offsets array, width = max end + 1).
    pub fn build_offsets(&mut self) {
        let mut o = 0usize;
        let mut w = 0usize;
        self.row_offsets.clear();
        for r in &self.rows {
            self.row_offsets.push(o as u16);
            o += r.byte_len();
            if !r.data1.is_empty() {
                w = w.max(r.end1 as usize + 1);
            }
            if !r.data2.is_empty() {
                w = w.max(r.end2 as usize + 1);
            }
        }
        self.shatter_map_rows = self.rows.len() as u16;
        self.item_data_byte_length = (o + 2 * self.rows.len()) as u16;
        self.shatter_map_width = w as u16;
    }
}

/// `VehicleGlassWindows` block ("VGWH" header): `u32 magic, u16 112, u16 count, u32 total`,
/// then `count (+1 when odd)` x `{u32 item id, u32 offset from block start}`, `u32 0`, then the
/// windows, each padded to 16 bytes.
#[derive(Clone, Debug, Serialize)]
pub struct VehicleGlassWindows {
    pub block: RawBlock,
    pub header_size: u16,
    pub total_length: u32,
    /// Offset table as stored (including the zero pad entry for odd counts).
    pub table: Vec<(u32, u32)>,
    pub unk_uint0: u32,
    pub windows: Vec<VehicleWindow>,
}

impl VehicleGlassWindows {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let h = r.slice(ptr, 12, "VehicleGlassWindows header")?;
        let total = u32::from_le_bytes([h[8], h[9], h[10], h[11]]) as usize;
        if total < 16 {
            return Err(Error::invalid("VehicleGlassWindows", format!("total length {total}")));
        }
        let block = RawBlock { addr: ptr, bytes: r.bytes(ptr, total, "VehicleGlassWindows")? };
        let mut v = Self::parse(&block.bytes)?;
        v.block = block;
        Ok(v)
    }

    /// Decode a block from its bytes.
    pub fn parse(b: &[u8]) -> Result<Self> {
        let bad = |m: String| Error::invalid("VehicleGlassWindows", m);
        if b.len() < 16 {
            return Err(bad(format!("block of {} bytes", b.len())));
        }
        let u16_ = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let u32_ = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let f32_ = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let count = u16_(6) as usize;
        let total = u32_(8);
        if total as usize > b.len() {
            return Err(bad(format!("total length {total} of a block of {} bytes", b.len())));
        }
        let nt = count + (count & 1);
        if 16 + 8 * nt > b.len() {
            return Err(bad(format!("offset table of {nt} entries overruns {} bytes", b.len())));
        }
        let table: Vec<(u32, u32)> = (0..nt).map(|i| (u32_(12 + 8 * i), u32_(16 + 8 * i))).collect();
        let unk_uint0 = u32_(12 + 8 * nt);
        let mut windows = Vec::with_capacity(count);
        // windows are separate parts of the block, so together they cannot be longer than it
        let mut used = 0usize;
        for (i, &(_, off)) in table.iter().take(count).enumerate() {
            let w = off as usize;
            if w + 112 > b.len() {
                return Err(bad(format!("window {i} offset {off} out of range")));
            }
            let item_data_byte_length = u16_(w + 0x4C);
            let nrows = u16_(w + 0x4A) as usize;
            let mut row_offsets = Vec::new();
            let mut rows = Vec::new();
            let mut end = w + 112;
            if item_data_byte_length != 0 {
                if end + 2 * nrows > b.len() {
                    return Err(bad(format!("window {i} row offsets out of range")));
                }
                row_offsets = (0..nrows).map(|k| u16_(end + 2 * k)).collect();
                end += 2 * nrows;
                for k in 0..nrows {
                    let (row, e) = ShatterRow::parse(b, end).ok_or_else(|| bad(format!("window {i} row {k} out of range")))?;
                    rows.push(row);
                    end = e;
                }
            }
            used += end - w;
            if used > b.len() {
                return Err(bad(format!("window {i} overlaps other windows")));
            }
            let pad_end = ((end + 15) & !15).min(b.len());
            windows.push(VehicleWindow {
                offset: off,
                projection: std::array::from_fn(|row| std::array::from_fn(|c| f32_(w + row * 16 + c * 4))),
                item_id: u16_(w + 0x44),
                unk_ushort1: u16_(w + 0x46),
                shatter_map_width: u16_(w + 0x48),
                shatter_map_rows: nrows as u16,
                item_data_byte_length,
                unk_ushort3: u16_(w + 0x4E),
                unk_uint2: u32_(w + 0x50),
                unk_uint3: u32_(w + 0x54),
                data_min: f32_(w + 0x58),
                data_max: f32_(w + 0x5C),
                unk_ushort4: u16_(w + 0x60),
                unk_ushort5: u16_(w + 0x62),
                cracks_texture_tiling: f32_(w + 0x64),
                unk_uint4: u32_(w + 0x68),
                unk_uint5: u32_(w + 0x6C),
                row_offsets,
                rows,
                padding: b[end.min(pad_end)..pad_end].to_vec(),
            });
            if u32_(w + 0x40) != VGWC_MAGIC {
                return Err(bad(format!("window {i}: no VGWC tag")));
            }
        }
        Ok(VehicleGlassWindows {
            block: RawBlock { addr: 0, bytes: b.to_vec() },
            header_size: u16_(4),
            total_length: total,
            table,
            unk_uint0,
            windows,
        })
    }

    /// Build a block from windows with the vanilla layout: table entries in window order (zero
    /// pad entry for odd counts), windows back to back from `16 + 8 * entries`, each padded to
    /// 16 bytes, total length = end of the last window's padding.
    pub fn from_windows(windows: Vec<VehicleWindow>) -> Self {
        let mut v = VehicleGlassWindows {
            block: RawBlock { addr: 0, bytes: Vec::new() },
            header_size: 112,
            total_length: 0,
            table: Vec::new(),
            unk_uint0: 0,
            windows,
        };
        let nt = v.windows.len() + (v.windows.len() & 1);
        let mut o = 16 + 8 * nt;
        for w in &mut v.windows {
            w.offset = o as u32;
            let len = w.byte_len();
            w.padding = vec![0; (16 - len % 16) % 16];
            o += len + w.padding.len();
        }
        v.table = v.windows.iter().map(|w| (w.item_id as u32, w.offset)).collect();
        if v.windows.len() & 1 == 1 {
            v.table.push((0, 0));
        }
        v.total_length = o as u32;
        v.block.bytes = v.to_bytes();
        v
    }

    /// Serialize (header, table, windows at their recorded offsets, padding).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.total_length as usize];
        let put = |out: &mut Vec<u8>, o: usize, d: &[u8]| {
            if out.len() < o + d.len() {
                out.resize(o + d.len(), 0);
            }
            out[o..o + d.len()].copy_from_slice(d);
        };
        put(&mut out, 0, &VGWH_MAGIC.to_le_bytes());
        put(&mut out, 4, &self.header_size.to_le_bytes());
        put(&mut out, 6, &(self.windows.len() as u16).to_le_bytes());
        put(&mut out, 8, &self.total_length.to_le_bytes());
        for (i, (id, off)) in self.table.iter().enumerate() {
            put(&mut out, 12 + 8 * i, &id.to_le_bytes());
            put(&mut out, 16 + 8 * i, &off.to_le_bytes());
        }
        put(&mut out, 12 + 8 * self.table.len(), &self.unk_uint0.to_le_bytes());
        for w in &self.windows {
            let mut b = Vec::with_capacity(w.byte_len() + 16);
            for row in &w.projection {
                for c in row {
                    b.extend_from_slice(&c.to_le_bytes());
                }
            }
            b.extend_from_slice(&VGWC_MAGIC.to_le_bytes());
            for x in [w.item_id, w.unk_ushort1, w.shatter_map_width, w.shatter_map_rows, w.item_data_byte_length, w.unk_ushort3] {
                b.extend_from_slice(&x.to_le_bytes());
            }
            for x in [w.unk_uint2, w.unk_uint3] {
                b.extend_from_slice(&x.to_le_bytes());
            }
            for x in [w.data_min, w.data_max] {
                b.extend_from_slice(&x.to_le_bytes());
            }
            b.extend_from_slice(&w.unk_ushort4.to_le_bytes());
            b.extend_from_slice(&w.unk_ushort5.to_le_bytes());
            b.extend_from_slice(&w.cracks_texture_tiling.to_le_bytes());
            b.extend_from_slice(&w.unk_uint4.to_le_bytes());
            b.extend_from_slice(&w.unk_uint5.to_le_bytes());
            if w.item_data_byte_length != 0 {
                for o in &w.row_offsets {
                    b.extend_from_slice(&o.to_le_bytes());
                }
                for r in &w.rows {
                    r.write(&mut b);
                }
            }
            b.extend_from_slice(&w.padding);
            put(&mut out, w.offset as usize, &b);
        }
        out
    }
}

/// `fragType` (304 bytes) - the root of a `.yft`.
#[derive(Clone, Debug, Serialize)]
pub struct Fragment {
    pub addr: u64,
    pub file: crate::common::FileBase,
    pub name: Option<String>,
    pub bounding_sphere_center: [f32; 3],
    pub bounding_sphere_radius: f32,
    pub drawable: Option<FragDrawable>,
    pub drawable_array: Vec<Option<FragDrawable>>,
    pub drawable_array_names: Vec<Option<String>>,
    pub drawable_array_flag: i32,
    /// `ResourcePointerList64<EnvironmentCloth>` entries, raw (cloth sim data; not parsed).
    pub cloths_ptr: u64,
    pub cloths_count: u16,
    pub drawable_cloth: Option<FragDrawable>,
    /// `fragBoneTransforms`: 32-byte header + 48-byte 3x4 matrices.
    pub bone_transforms: Option<RawBlock>,
    pub unknown_b0: [i32; 7],
    pub unknown_cc: f32,
    pub gravity_factor: f32,
    pub buoyancy_factor: f32,
    pub unknown_d8: u8,
    /// `fragGlassWindow` records (112 bytes each), raw.
    pub glass_windows: Vec<RawBlock>,
    pub physics: Option<PhysicsLodGroup>,
    pub lights: Vec<LightAttr>,
    pub vehicle_glass_windows: Option<VehicleGlassWindows>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub const FRAGMENT_SIZE: usize = 304;

impl Fragment {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, FRAGMENT_SIZE, "Fragment")?;
        let dp = v.u64(0x30);
        let arr_ptr = v.u64(0x38);
        let names_ptr = v.u64(0x40);
        let arr_n = v.u32(0x48) as usize;
        let mut drawable_array = Vec::new();
        for p in r.u64s(arr_ptr, arr_n, "frag drawable array")? {
            drawable_array.push(if p != 0 { Some(FragDrawable::read(r, p)?) } else { None });
        }
        let mut drawable_array_names = Vec::new();
        for p in r.u64s(names_ptr, arr_n, "frag drawable names")? {
            drawable_array_names.push(r.cstring(p, "frag drawable array name")?);
        }
        let cloths_ptr = v.u64(0x60);
        let cloths_count = v.u16(0x68);
        if cloths_ptr != 0 {
            r.u64s(cloths_ptr, cloths_count as usize, "cloth pointers")?;
        }
        let bt = v.u64(0xA8);
        let bone_transforms = if bt != 0 {
            let n = r.slice(bt, 32, "frag bone transforms")?[0x10] as usize;
            r.opt_bytes(bt, 32 + 48 * n, "frag bone transforms")?
        } else {
            None
        };
        let gw_n = v.u8(0xD9) as usize;
        let mut glass_windows = Vec::new();
        for p in r.u64s(v.u64(0xE0), gw_n, "glass window pointers")? {
            if p != 0 {
                glass_windows.push(RawBlock { addr: p, bytes: r.bytes(p, 112, "FragGlassWindow")? });
            }
        }
        let pg = v.u64(0xF0);
        let dc = v.u64(0xF8);
        let (_, _, lights) = read_lights(r, &v, 0x110)?;
        let vgw = v.u64(0x120);
        Ok(Fragment {
            addr: ptr,
            file: crate::common::FileBase::read(r, &v)?,
            name: r.cstring(v.u64(0x58), "fragment name")?,
            bounding_sphere_center: v.vec3(0x20),
            bounding_sphere_radius: v.f32(0x2C),
            drawable: if dp != 0 { Some(FragDrawable::read(r, dp)?) } else { None },
            drawable_array,
            drawable_array_names,
            drawable_array_flag: v.i32(0x4C),
            cloths_ptr,
            cloths_count,
            drawable_cloth: if dc != 0 { Some(FragDrawable::read(r, dc)?) } else { None },
            bone_transforms,
            unknown_b0: std::array::from_fn(|i| v.i32(0xB0 + i * 4)),
            unknown_cc: v.f32(0xCC),
            gravity_factor: v.f32(0xD0),
            buoyancy_factor: v.f32(0xD4),
            unknown_d8: v.u8(0xD8),
            glass_windows,
            physics: if pg != 0 { Some(read_lod_group(r, pg)?) } else { None },
            lights,
            vehicle_glass_windows: if vgw != 0 { Some(VehicleGlassWindows::read(r, vgw)?) } else { None },
            raw: v.b.to_vec(),
        })
    }
}

fn read_lod_group(r: &Reader, ptr: u64) -> Result<PhysicsLodGroup> {
    let v = r.view(ptr, 48, "PhysicsLodGroup")?;
    let mut lods: [Option<PhysicsLod>; 3] = [None, None, None];
    for (i, off) in [0x10usize, 0x18, 0x20].iter().enumerate() {
        let p = v.u64(*off);
        if p != 0 {
            lods[i] = Some(read_phys_lod(r, p)?);
        }
    }
    Ok(PhysicsLodGroup { addr: ptr, lods, raw: v.b.to_vec() })
}

fn read_archetype(r: &Reader, ptr: u64) -> Result<Option<PhysArchetype>> {
    if ptr == 0 {
        return Ok(None);
    }
    let v = r.view(ptr, 224, "PhysArchetype")?;
    Ok(Some(PhysArchetype {
        addr: ptr,
        name: r.cstring(v.u64(0x18), "archetype name")?,
        bound: Bound::read_opt(r, v.u64(0x20))?,
        mass: v.f32(0x40),
        mass_inv: v.f32(0x44),
        inertia_tensor: v.vec3(0x60),
        inertia_tensor_inv: v.vec3(0x70),
        raw: v.b.to_vec(),
    }))
}

fn read_phys_lod(r: &Reader, ptr: u64) -> Result<PhysicsLod> {
    let v = r.view(ptr, 304, "PhysicsLod")?;
    let groups_n = v.u8(0x11A) as usize;
    let children_n = v.u8(0x11D) as usize;
    let d1n = v.u8(0x118) as usize;
    let d2n = v.u8(0x119) as usize;

    let mut groups = Vec::with_capacity(groups_n);
    for p in r.u64s(v.u64(0xC8), groups_n, "phys group pointers")? {
        let g = r.view(p, 176, "PhysGroup")?;
        let name_bytes = g.bytes(0x80, 40);
        let end = name_bytes.iter().position(|&c| c == 0).unwrap_or(40);
        groups.push(PhysGroup {
            addr: p,
            name: String::from_utf8_lossy(&name_bytes[..end]).into_owned(),
            strength: g.f32(0x10),
            mass: g.f32(0x44),
            child_group_index: g.u8(0x4C),
            parent_index: g.u8(0x4D),
            child_index: g.u8(0x4E),
            child_count: g.u8(0x4F),
            child_group_count: g.u8(0x50),
            glass_window_index: g.u8(0x52),
            glass_flags: g.u8(0x53),
            min_damage_force: g.f32(0x54),
            damage_health: g.f32(0x58),
            raw: g.b.to_vec(),
        });
    }
    let gn = v.u64(0xC0);
    let group_names = r.opt_bytes(gn, groups_n * 8 + 8, "phys group names")?;
    // The name-pointer table is authoritative: vanilla points it at each group's inline name
    // (+0x80), ZModeler3 exports leave the inline array empty/garbage and point at separate
    // strings (reference.yft). Informational only: the writer keeps the raw bytes.
    if gn != 0 {
        for (k, p) in r.u64s(gn, groups_n, "phys group name pointers")?.into_iter().enumerate() {
            if p != 0 {
                if let (Ok(Some(s)), Some(g)) = (r.cstring(p, "phys group name"), groups.get_mut(k)) {
                    g.name = s;
                }
            }
        }
    }

    let mut children = Vec::with_capacity(children_n);
    for p in r.u64s(v.u64(0xD0), children_n, "phys child pointers")? {
        let c = r.view(p, 256, "PhysChild")?;
        let d1 = c.u64(0xA0);
        let d2 = c.u64(0xA8);
        children.push(PhysChild {
            addr: p,
            pristine_mass: c.f32(8),
            damaged_mass: c.f32(0xC),
            group_index: c.u16(0x10),
            bone_tag: c.u16(0x12),
            drawable1: if d1 != 0 { Some(FragDrawable::read(r, d1)?) } else { None },
            drawable2: if d2 != 0 { Some(FragDrawable::read(r, d2)?) } else { None },
            evt_set: r.opt_bytes(c.u64(0xB0), 48, "evtSet")?,
            raw: c.b.to_vec(),
        });
    }

    let ft = v.u64(0x100);
    let frag_transforms = if ft != 0 {
        let n = r.slice(ft, 32, "frag transforms")?;
        let count = u32::from_le_bytes([n[0x10], n[0x11], n[0x12], n[0x13]]) as usize;
        r.opt_bytes(ft, 32 + 64 * count, "frag transforms")?
    } else {
        None
    };

    let ab = v.u64(0x20);
    let articulated_body = if ab != 0 {
        let a = r.view(ab, 176, "ArticulatedBody")?;
        let jp = a.u64(0x78);
        let vp = a.u64(0x80);
        let vn = a.u8(0x88) as usize;
        let jn = a.u8(0x89) as usize;
        let mut joints = Vec::with_capacity(jn);
        for p in r.u64s(jp, jn, "joint pointers")? {
            let t = r.slice(p, 0x16, "joint type")?[0x15];
            let size = match t {
                0 => 176,
                1 => 240,
                x => return Err(Error::Unsupported(format!("frag joint type {x}"))),
            };
            joints.push((t, RawBlock { addr: p, bytes: r.bytes(p, size, "FragJoint")? }));
        }
        Some(ArticulatedBody {
            block: RawBlock { addr: ab, bytes: a.b.to_vec() },
            joints,
            unknown_vectors: r.vec4s(vp, vn, "articulated body vectors")?,
        })
    } else {
        None
    };

    Ok(PhysicsLod {
        addr: ptr,
        position_offset: v.vec3(0x30),
        groups,
        group_names,
        children,
        archetype1: read_archetype(r, v.u64(0xD8))?,
        archetype2: read_archetype(r, v.u64(0xE0))?,
        bound: Bound::read_opt(r, v.u64(0xE8))?,
        children_unk_floats: r.f32s(v.u64(0x28), children_n, "children unk floats")?,
        children_inertia_tensors: r.vec4s(v.u64(0xF0), children_n, "children inertia")?,
        children_unk_vecs: r.vec4s(v.u64(0xF8), children_n, "children unk vecs")?,
        frag_transforms,
        articulated_body,
        unknown_data1: r.opt_bytes(v.u64(0x108), d1n, "phys lod unknown data1")?,
        unknown_data2: r.opt_bytes(v.u64(0x110), d2n, "phys lod unknown data2")?,
        root_groups_count: v.u8(0x11B),
        raw: v.b.to_vec(),
    })
}
