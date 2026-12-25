//! Binary emission of a vehicle fragment into a flat system segment (bump allocation), which is
//! then parsed back with `upfit_rage::Yft` and re-laid out by `Yft::write` (page packing).
//!
//! Struct layouts and constant fields come from the vanilla files (constants
//! observed in police/police2 and the corpus).

use glam::Vec3;
use upfit_rage::rsc::{PageFlags, Resource, Rsc7Header, RSC7_MAGIC, SYSTEM_BASE};

use crate::mesh::{element_count, GeoOut, GTAV1_TYPES};
use crate::rig::Rig;
use crate::templates::ShaderTemplate;

/// Resource "vtable" ids found in every vanilla PC file (fixed up by the engine on load).
pub mod vft {
    pub const FRAGMENT: u32 = 0x4057_1138;
    pub const FRAG_DRAWABLE: u32 = 0x4060_4BC8;
    pub const SHADER_GROUP: u32 = 0x4061_17F0;
    pub const SKELETON: u32 = 0x4061_1CA0;
    pub const MODEL: u32 = 0x4060_EA98;
    pub const GEOMETRY: u32 = 0x4061_6798;
    pub const VERTEX_BUFFER: u32 = 0x4061_B3F8;
    pub const INDEX_BUFFER: u32 = 0x4061_B158;
    pub const TEXTURE_REF: u32 = 0x4061_87F8;
    pub const PHYS_LOD_GROUP: u32 = 0x4060_36B0;
    pub const PHYS_LOD: u32 = 0x4060_36D8;
    pub const PHYS_CHILD: u32 = 0x4060_4F10;
    pub const EVT_SET: u32 = 0x4060_48A8;
    /// Vanilla base-era value (corpus: 0x40600810 base/patchday1, 0x40602830 later packs);
    /// M1 wrote 0x406007C0, which no vanilla file has.
    pub const FRAG_TRANSFORMS: u32 = 0x4060_0810;
    pub const JOINTS: u32 = 0x4061_5C60;
    pub const ARCHETYPE: u32 = 0x4062_A988;
    pub const BOUND_COMPOSITE: u32 = 0x4062_9AA8;
    pub const BOUND_BOX: u32 = 0x4062_BD48;
    pub const BOUND_DISC: u32 = 0x4062_E038;
}

/// `0x7F800001`: the marker vanilla stores in unused w lanes of vectors/matrices.
const W_MARK: u32 = 0x7F80_0001;
/// `0x7FC00001`: marker in some physics vectors.
const W_MARK_Q: u32 = 0x7FC0_0001;

/// Bump-allocated system segment.
pub struct Flat {
    pub buf: Vec<u8>,
}

impl Flat {
    pub fn new() -> Self {
        Flat { buf: Vec::with_capacity(1 << 20) }
    }
    pub fn alloc(&mut self, size: usize, align: usize) -> u64 {
        let a = align.max(1);
        let off = self.buf.len().div_ceil(a) * a;
        self.buf.resize(off + size.max(1), 0);
        SYSTEM_BASE + off as u64
    }
    pub fn at(&mut self, addr: u64, n: usize) -> &mut [u8] {
        let o = (addr - SYSTEM_BASE) as usize;
        &mut self.buf[o..o + n]
    }
    pub fn u8(&mut self, a: u64, v: u8) {
        self.at(a, 1)[0] = v;
    }
    pub fn u16(&mut self, a: u64, v: u16) {
        self.at(a, 2).copy_from_slice(&v.to_le_bytes());
    }
    pub fn u32(&mut self, a: u64, v: u32) {
        self.at(a, 4).copy_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, a: u64, v: u64) {
        self.at(a, 8).copy_from_slice(&v.to_le_bytes());
    }
    pub fn f32(&mut self, a: u64, v: f32) {
        self.u32(a, v.to_bits());
    }
    pub fn v3(&mut self, a: u64, v: Vec3) {
        self.f32(a, v.x);
        self.f32(a + 4, v.y);
        self.f32(a + 8, v.z);
    }
    /// vec3 + raw u32 in the w lane.
    pub fn v3w(&mut self, a: u64, v: Vec3, w: u32) {
        self.v3(a, v);
        self.u32(a + 12, w);
    }
    /// Read back a little-endian value (splicing).
    pub fn get_u8(&self, a: u64) -> u8 {
        self.buf[(a - SYSTEM_BASE) as usize]
    }
    pub fn get_u16(&self, a: u64) -> u16 {
        let o = (a - SYSTEM_BASE) as usize;
        u16::from_le_bytes([self.buf[o], self.buf[o + 1]])
    }
    pub fn get_u32(&self, a: u64) -> u32 {
        let o = (a - SYSTEM_BASE) as usize;
        u32::from_le_bytes(self.buf[o..o + 4].try_into().unwrap())
    }
    pub fn get_u64(&self, a: u64) -> u64 {
        let o = (a - SYSTEM_BASE) as usize;
        u64::from_le_bytes(self.buf[o..o + 8].try_into().unwrap())
    }
    pub fn get_f32(&self, a: u64) -> f32 {
        f32::from_bits(self.get_u32(a))
    }
    pub fn get_v3(&self, a: u64) -> Vec3 {
        Vec3::new(self.get_f32(a), self.get_f32(a + 4), self.get_f32(a + 8))
    }
    pub fn get_bytes(&self, a: u64, n: usize) -> Vec<u8> {
        let o = (a - SYSTEM_BASE) as usize;
        self.buf[o..o + n].to_vec()
    }
    pub fn bytes(&mut self, data: &[u8], align: usize) -> u64 {
        let a = self.alloc(data.len(), align);
        if !data.is_empty() {
            self.at(a, data.len()).copy_from_slice(data);
        }
        a
    }
    pub fn cstr(&mut self, s: &str) -> u64 {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        self.bytes(&b, 1)
    }
    pub fn head(&mut self, a: u64, vft: u32) {
        self.u32(a, vft);
        self.u32(a + 4, 1);
    }
    /// Identity 3x3 + translation as 4 rows of (x, y, z, marker).
    fn matrix_rows(&mut self, a: u64, t: Vec3, w: u32) {
        self.v3w(a, Vec3::X, w);
        self.v3w(a + 16, Vec3::Y, w);
        self.v3w(a + 32, Vec3::Z, w);
        self.v3w(a + 48, t, w);
    }
    fn pages_info(&mut self) -> u64 {
        let p = self.alloc(24, 16);
        self.u8(p + 8, 1);
        p
    }
}

impl Default for Flat {
    fn default() -> Self {
        Self::new()
    }
}

/// `.sps` preset hash of `vehicle_paint1` in draw bucket 4 (`vehicle_nosplash.sps`, 0x1b469612)
/// or 5 (`vehicle_nowater.sps`, 0xd7dcab7c); None for every other shader/bucket (template's).
pub fn paint1_preset(shader_hash: u32, bucket: u8) -> Option<u32> {
    if shader_hash != upfit_rage::joaat("vehicle_paint1") {
        return None;
    }
    match bucket {
        4 => Some(upfit_rage::joaat("vehicle_nosplash.sps")),
        5 => Some(upfit_rage::joaat("vehicle_nowater.sps")),
        _ => None,
    }
}

/// A shader instance to emit.
#[derive(Clone, Debug)]
pub struct ShaderOut<'a> {
    pub template: &'a ShaderTemplate,
    pub bucket: u8,
    /// Per template parameter: vector data (for data_type > 0) or texture name (data_type 0).
    pub vectors: Vec<Option<Vec<[f32; 4]>>>,
    pub textures: Vec<Option<String>>,
}

/// One physics child (and its group: group i <-> child i, as in every vanilla vehicle).
#[derive(Clone, Debug)]
pub struct ChildOut {
    pub bone: usize,
    pub mass: f32,
    pub bound: BoundOut,
    /// Child drawable LOD geometries (bone-local, unskinned), e.g. the wheel.
    pub drawable: [Option<Vec<GeoOut>>; 4],
    /// Index (in the children list) of the parent group's child; `None` = the root group 0
    /// (vanilla: every part hangs off `chassis` except windows, which hang off their door).
    pub parent: Option<usize>,
    /// Bound material type (vanilla: 116 body, 120 side glass, 121 rear screen, 122 windscreen).
    pub material: u8,
    /// Part with joint limits (doors, bonnet, boot): its own articulated link, so its frag
    /// transform is relative to its own centre of mass (vanilla rule), not the root COG.
    pub own_link: bool,
}

/// A limit (`crJointData` record) for one bone: rotation in radians, or translation in metres.
#[derive(Clone, Copy, Debug)]
pub struct JointOut {
    pub bone: usize,
    /// Translation record instead of a rotation record.
    pub slide: bool,
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Clone, Debug)]
pub enum BoundOut {
    /// Box centred at `center` (model space) with half extents.
    Box { center: Vec3, half: Vec3 },
    /// Disc (wheel) around the local X axis at `center`.
    Disc { center: Vec3, radius: f32, half_width: f32 },
    /// Triangle-mesh geometry / BVH bound from a `[COL]` mesh, placed at its
    /// `origin` (the part's bone position, as vanilla).
    Geometry(std::sync::Arc<crate::collision::GeomBound>),
}

impl BoundOut {
    /// Composite translation of the child (vanilla: the bone position for geometry bounds,
    /// the shape centre for boxes/discs).
    pub fn origin(&self) -> Vec3 {
        match self {
            BoundOut::Box { center, .. } | BoundOut::Disc { center, .. } => *center,
            BoundOut::Geometry(g) => g.origin,
        }
    }
    /// Bound box in child-local space (vanilla composite AABB array stores exactly this).
    pub fn local_box(&self) -> (Vec3, Vec3) {
        match self {
            BoundOut::Geometry(g) => (g.bmin, g.bmax),
            _ => {
                let h = self.half();
                (-h, h)
            }
        }
    }
    /// Centre of gravity in model space.
    pub fn cog(&self) -> Vec3 {
        match self {
            BoundOut::Geometry(g) => g.origin + g.cg,
            _ => self.origin(),
        }
    }
    fn half(&self) -> Vec3 {
        match self {
            BoundOut::Box { half, .. } => *half,
            BoundOut::Disc { radius, half_width, .. } => Vec3::new(*half_width, *radius, *radius),
            BoundOut::Geometry(g) => (g.bmax - g.bmin) * 0.5,
        }
    }
    pub fn margin(&self) -> f32 {
        match self {
            BoundOut::Box { .. } => 0.04,
            BoundOut::Disc { half_width, .. } => *half_width,
            BoundOut::Geometry(g) => g.margin,
        }
    }
    pub fn volume(&self) -> f32 {
        match self {
            BoundOut::Box { half, .. } => 8.0 * half.x * half.y * half.z,
            BoundOut::Disc { radius, half_width, .. } => std::f32::consts::PI * radius * radius * 2.0 * half_width,
            BoundOut::Geometry(g) => g.volume,
        }
    }
    /// Inertia per unit mass (vanilla stores it at bound +0x60).
    pub fn unit_inertia(&self) -> Vec3 {
        match self {
            BoundOut::Box { half, .. } => {
                let s = *half * 2.0;
                Vec3::new(s.y * s.y + s.z * s.z, s.x * s.x + s.z * s.z, s.x * s.x + s.y * s.y) / 12.0
            }
            BoundOut::Disc { radius, half_width, .. } => {
                let (r2, h2) = (radius * radius, 4.0 * half_width * half_width);
                Vec3::new((3.0 * r2 + h2) / 12.0, r2 / 2.0, (3.0 * r2 + h2) / 12.0)
            }
            BoundOut::Geometry(g) => g.inertia_unit,
        }
    }
}

pub struct FragmentIn<'a> {
    /// Fragment name without `pack:/` (e.g. `mycar_hi`).
    pub name: String,
    /// Archetype name (vehicle model name).
    pub archetype: String,
    pub rig: &'a Rig,
    pub shaders: Vec<ShaderOut<'a>>,
    /// Main skinned model per LOD slot.
    pub lods: [Option<Vec<GeoOut>>; 4],
    /// Low byte of the per-LOD render-mask word (vanilla base 3,3,3,3; _hi 3,0,0,0).
    pub lod_flags: [u8; 4],
    pub children: Vec<ChildOut>,
    /// Rotation limits of openable parts (vanilla: every vehicle with door/bonnet/boot bones
    /// has a `crJointData` block; 1328/1328 corpus files).
    pub joints: Vec<JointOut>,
    /// Write the `VehicleGlassWindows` block (base `.yft` only, never `_hi`).
    pub glass_windows: bool,
    /// Main drawable skinned (every vanilla vehicle) or not (vanilla mod part files).
    pub skinned: bool,
}

/// Emit a whole fragment. Returns an inflated resource (flat system segment).
pub fn emit(f: &FragmentIn) -> Resource {
    let mut w = Flat::new();
    let frag = w.alloc(304, 16);
    w.head(frag, vft::FRAGMENT);
    let pi = w.pages_info();
    w.u64(frag + 8, pi);
    let name = w.cstr(&format!("pack:/{}", f.name));
    w.u64(frag + 0x58, name);
    w.u32(frag + 0x4C, 0xFFFF_FFFF);
    w.u32(frag + 0xC0, 0xFF00);
    w.u32(frag + 0xC4, 0x43);
    w.u32(frag + 0xC8, 0xFFFF_FFFF);
    w.f32(frag + 0xD0, 1.0);
    w.f32(frag + 0xD4, 1.0);

    let skel = emit_skeleton(&mut w, f.rig);
    let sg = emit_shader_group(&mut w, &f.shaders);

    // main drawable
    let nb = f.rig.bones.len();
    let (bmin, bmax) = bbox_of(f.lods.iter().flatten().flatten());
    let dr = emit_frag_drawable(&mut w, Some(sg), skel, &f.lods, f.skinned, nb, f.lod_flags.map(|x| x as u32), (bmin, bmax), Vec3::ZERO, Some("skel"), 0);
    w.u64(frag + 0x30, dr);
    if !f.joints.is_empty() {
        let j = emit_joints(&mut w, f.rig, &f.joints);
        w.u64(dr + 0x90, j);
    }
    let center = (bmin + bmax) * 0.5;
    let radius = (bmax - bmin).length() * 0.5;
    w.v3(frag + 0x20, center);
    w.f32(frag + 0x2C, radius);

    // bone transforms (identity per bone, as vanilla police)
    let bt = w.alloc(32 + 48 * nb, 16);
    w.u8(bt + 0x10, nb as u8);
    w.u8(bt + 0x11, nb as u8);
    w.u8(bt + 0x12, 1);
    for i in 0..nb as u64 {
        let m = bt + 32 + 48 * i;
        w.f32(m, 1.0);
        w.f32(m + 20, 1.0);
        w.f32(m + 40, 1.0);
    }
    w.u64(frag + 0xA8, bt);

    let pg = emit_physics(&mut w, f, skel);
    w.u64(frag + 0xF0, pg);

    // breakable glass: one window per all-glass child, glass in the High model
    if f.glass_windows {
        let high: &[GeoOut] = f.lods[0].as_deref().unwrap_or(&[]);
        let (windows, _skipped) = crate::glass::plan_windows(&f.children, high, &f.shaders);
        if let Some(b) = crate::glass::windows_block(windows) {
            let a = w.bytes(&b, 16);
            w.u64(frag + 0x120, a);
        }
    }

    let header = Rsc7Header {
        magic: RSC7_MAGIC,
        version: upfit_rage::versions::YFT,
        system_flags: PageFlags::for_size(w.buf.len() as u64, upfit_rage::versions::YFT >> 4).unwrap_or(PageFlags(0)),
        graphics_flags: PageFlags(upfit_rage::versions::YFT & 0xF),
    };
    let size = header.system_flags.size() as usize;
    let mut sys = w.buf;
    sys.resize(size.max(sys.len()), 0);
    Resource { header, system: sys, graphics: Vec::new() }
}

fn bbox_of<'a>(geoms: impl Iterator<Item = &'a GeoOut>) -> (Vec3, Vec3) {
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for g in geoms {
        mn = mn.min(g.min);
        mx = mx.max(g.max);
    }
    if mn.x > mx.x {
        (Vec3::ZERO, Vec3::ZERO)
    } else {
        (mn, mx)
    }
}

// ------------------------------------------------------------------------------- skeleton

fn emit_skeleton(w: &mut Flat, rig: &Rig) -> u64 {
    let n = rig.bones.len();
    let sk = w.alloc(112, 16);
    w.head(sk, vft::SKELETON);
    // bones (16-byte header + 80 each)
    let ba = w.alloc(16 + 80 * n, 16);
    w.u32(ba, n as u32);
    let bones = ba + 16;
    for (i, b) in rig.bones.iter().enumerate() {
        let a = bones + 80 * i as u64;
        let (lrot, local) = rig.local(i);
        w.f32(a, lrot.x);
        w.f32(a + 4, lrot.y);
        w.f32(a + 8, lrot.z);
        w.f32(a + 12, lrot.w);
        w.v3(a + 0x10, local);
        w.v3(a + 0x20, Vec3::ONE);
        w.f32(a + 0x2C, 1.0);
        let sib = b.parent.and_then(|p| {
            let ch = &rig.bones[p].children;
            ch.iter().position(|&c| c == i).and_then(|k| ch.get(k + 1).copied())
        });
        w.u16(a + 0x30, sib.map(|s| s as u16).unwrap_or(0xFFFF));
        w.u16(a + 0x32, b.parent.map(|p| p as u16).unwrap_or(0xFFFF));
        let nm = w.cstr(&b.name);
        w.u64(a + 0x38, nm);
        w.u16(a + 0x40, b.flags);
        w.u16(a + 0x42, i as u16);
        w.u16(a + 0x44, b.tag);
        w.u16(a + 0x46, i as u16);
    }
    // bone-tag hash table: vanilla capacity is the first of 11/29/59/107/191 greater than the
    // bone count (1536/1536 corpus skeletons); M1 used next_prime(1.15 n) = 83 for 70 bones
    let cap = tag_table_capacity(n);
    let slots = w.alloc(8 * cap, 16);
    let mut heads: Vec<Vec<usize>> = vec![Vec::new(); cap];
    for (i, b) in rig.bones.iter().enumerate() {
        heads[b.tag as usize % cap].push(i);
    }
    for (s, chain) in heads.iter().enumerate() {
        let mut next = 0u64;
        for &i in chain.iter().rev() {
            let e = w.alloc(16, 16);
            w.u32(e, rig.bones[i].tag as u32);
            w.u32(e + 4, i as u32);
            w.u64(e + 8, next);
            next = e;
        }
        w.u64(slots + 8 * s as u64, next);
    }
    // transforms: local (rows = rotated X/Y/Z axes with w markers 0 / 4 / -3, then t,0 - as
    // vanilla and ZModeler) and inverse world (R^T rows, -R^T t, w 0)
    let tr = w.alloc(64 * n, 16);
    let inv = w.alloc(64 * n, 16);
    for (i, b) in rig.bones.iter().enumerate() {
        let (lrot, local) = rig.local(i);
        let m = glam::Mat3::from_quat(lrot);
        let a = tr + 64 * i as u64;
        w.v3(a, m.x_axis);
        w.v3(a + 16, m.y_axis);
        w.f32(a + 28, 4.0);
        w.v3(a + 32, m.z_axis);
        w.f32(a + 44, -3.0);
        w.v3(a + 48, local);
        let r = glam::Mat3::from_quat(b.rot).transpose();
        let a = inv + 64 * i as u64;
        w.v3(a, r.x_axis);
        w.v3(a + 16, r.y_axis);
        w.v3(a + 32, r.z_axis);
        w.v3(a + 48, -(r * b.world));
    }
    let par = w.alloc(2 * n, 16);
    for (i, b) in rig.bones.iter().enumerate() {
        w.u16(par + 2 * i as u64, b.parent.map(|p| p as u16).unwrap_or(0xFFFF));
    }
    let nc = 2 * (n - 1);
    // a one-bone skeleton (mod part files) has no child/parent pairs: null pointer
    let ch = if nc == 0 { 0 } else { w.alloc(2 * nc, 16) };
    for (k, (i, b)) in rig.bones.iter().enumerate().skip(1).enumerate() {
        w.u16(ch + 4 * k as u64, i as u16);
        w.u16(ch + 4 * k as u64 + 2, b.parent.unwrap_or(0) as u16);
    }
    w.u64(sk + 0x10, slots);
    w.u16(sk + 0x18, cap as u16);
    w.u16(sk + 0x1A, n as u16);
    w.u8(sk + 0x1F, 1);
    w.u64(sk + 0x20, bones);
    w.u64(sk + 0x28, inv);
    w.u64(sk + 0x30, tr);
    w.u64(sk + 0x38, par);
    w.u64(sk + 0x40, ch);
    // signature words: engine meaning unknown; deterministic JOAAT of the bone table (UNVERIFIED)
    let s50: String = rig.bones.iter().map(|b| format!("{} {} ", b.tag, b.flags)).collect();
    let s54: String = rig.bones.iter().map(|b| format!("{} ", b.parent.map(|p| p as i32).unwrap_or(-1))).collect();
    let s58: String = rig.bones.iter().map(|b| format!("{} {} {:.4} {:.4} {:.4} ", b.tag, b.flags, b.world.x, b.world.y, b.world.z)).collect();
    w.u32(sk + 0x50, upfit_rage::joaat(&s50));
    w.u32(sk + 0x54, upfit_rage::joaat(&s54));
    w.u32(sk + 0x58, upfit_rage::joaat(&s58));
    w.u16(sk + 0x5C, 1);
    w.u16(sk + 0x5E, n as u16);
    w.u16(sk + 0x60, nc as u16);
    sk
}

/// Bone-tag hash-table capacity: the first prime of the vanilla size table greater than `n`.
pub fn tag_table_capacity(n: usize) -> usize {
    const TABLE: [usize; 10] = [11, 29, 59, 107, 191, 331, 563, 953, 1609, 2711];
    TABLE.iter().copied().find(|&p| p > n).unwrap_or_else(|| {
        let mut m = n + 1;
        while !(2..).take_while(|d| d * d <= m).all(|d| m % d != 0) {
            m += 1;
        }
        m
    })
}

/// `crJointData` (64 bytes) + one 192-byte rotation-limit record per bone. Record layout and
/// constants as in every vanilla police-family file: tag at +8, 1 at +0xC, 3 at
/// +0x10, identity rows, (-pi, pi, 1) at +0x50, min xyz at +0x5C, max xyz at +0x68, then
/// (pi, -pi, pi) filler and 0x100 at +0xBC.
///
/// Sliding parts get one 64-byte translation record each instead: tag at +8, min xyz (metres) at
/// +0x20, max xyz at +0x30, everything else 0 (54/54 vanilla records).
fn emit_joints(w: &mut Flat, rig: &Rig, joints: &[JointOut]) -> u64 {
    use std::f32::consts::PI;
    let (slides, joints): (Vec<JointOut>, Vec<JointOut>) = joints.iter().partition(|j| j.slide);
    let j = w.alloc(64, 16);
    w.head(j, vft::JOINTS);
    if !slides.is_empty() {
        let recs = w.alloc(64 * slides.len(), 16);
        for (i, s) in slides.iter().enumerate() {
            let a = recs + 64 * i as u64;
            w.u32(a + 8, rig.bones[s.bone].tag as u32);
            w.v3(a + 0x20, s.min);
            w.v3(a + 0x30, s.max);
        }
        w.u64(j + 0x18, recs);
        w.u16(j + 0x32, slides.len() as u16);
    }
    w.u16(j + 0x36, 1);
    if joints.is_empty() {
        return j;
    }
    let recs = w.alloc(192 * joints.len(), 16);
    for (i, jt) in joints.iter().enumerate() {
        let a = recs + 192 * i as u64;
        w.u32(a + 8, rig.bones[jt.bone].tag as u32);
        w.u32(a + 0xC, 1);
        w.u32(a + 0x10, 3);
        w.f32(a + 0x2C, 1.0);
        w.f32(a + 0x40, 1.0);
        w.f32(a + 0x50, -PI);
        w.f32(a + 0x54, PI);
        w.f32(a + 0x58, 1.0);
        w.v3(a + 0x5C, jt.min);
        w.v3(a + 0x68, jt.max);
        let mut o = a + 0x74;
        while o + 12 <= a + 0xBC {
            w.f32(o, PI);
            w.f32(o + 4, -PI);
            w.f32(o + 8, PI);
            o += 12;
        }
        w.u32(a + 0xBC, 0x100);
    }
    w.u64(j + 0x10, recs);
    w.u16(j + 0x30, joints.len() as u16);
    j
}

// ------------------------------------------------------------------------------- shaders

fn emit_shader_group(w: &mut Flat, shaders: &[ShaderOut]) -> u64 {
    let n = shaders.len();
    let sg = w.alloc(64, 16);
    w.head(sg, vft::SHADER_GROUP);
    let arr = w.alloc(8 * n.max(1), 16);
    w.u64(sg + 0x10, arr);
    w.u16(sg + 0x18, n as u16);
    w.u16(sg + 0x1A, n as u16);
    // shader-group block size / 16: group + pointer array (pad 16) + 48-byte shaders, stored
    // contiguously by the writer (vanilla rule, 1548/1548 corpus files)
    w.u32(sg + 0x30, ((64 + (8 * n).div_ceil(16) * 16 + 48 * n) / 16) as u32);
    for (i, s) in shaders.iter().enumerate() {
        let sh = w.alloc(48, 16);
        let raw = s.template.raw();
        w.at(sh, 48).copy_from_slice(&raw[..48]);
        w.u8(sh + 0x11, s.bucket);
        // vehicle_paint1 is the one shader whose bucket varies; the .sps preset goes with it
        // (vanilla 1033/81/49: paint1.sps -> 0, nosplash.sps -> 4, nowater.sps -> 5)
        if let Some(sps) = paint1_preset(s.template.hash, s.bucket) {
            w.u32(sh + 0x18, sps);
        }
        w.u32(sh + 0x20, 0xFF00 | (1u32 << s.bucket));
        let params = &s.template.params;
        let count = params.len();
        let data_len: usize = params.iter().map(|p| 16 * p.data_type as usize).sum();
        // parameter block (+32 trailer) followed by the zeroed run-time reserve of
        // 4 x ParameterDataSize that every vanilla shader keeps free
        let base = count * 20 + data_len + 32;
        let pdsize = base.div_ceil(16) * 16;
        w.u16(sh + 0x14, (16 * count + data_len) as u16);
        w.u16(sh + 0x16, pdsize as u16);
        let pb = w.alloc(base + 4 * pdsize, 16);
        let mut data = pb + 16 * count as u64;
        for (k, p) in params.iter().enumerate() {
            let e = pb + 16 * k as u64;
            w.u8(e, p.data_type);
            w.u8(e + 1, p.unknown_1);
            w.u16(e + 2, p.unknown_2);
            w.u32(e + 4, p.unknown_4);
            if p.data_type == 0 {
                if let Some(name) = s.textures.get(k).cloned().flatten() {
                    let t = w.alloc(80, 16);
                    w.head(t, vft::TEXTURE_REF);
                    let nm = w.cstr(&name);
                    w.u64(t + 0x28, nm);
                    w.u16(t + 0x30, 1);
                    w.u16(t + 0x32, 2);
                    w.u64(e + 8, t);
                }
            } else {
                w.u64(e + 8, data);
                let v = s.vectors.get(k).cloned().flatten().unwrap_or_default();
                for r in 0..p.data_type as usize {
                    let x = v.get(r).copied().unwrap_or([0.0; 4]);
                    for (c, f) in x.iter().enumerate() {
                        w.f32(data + 16 * r as u64 + 4 * c as u64, *f);
                    }
                }
                data += 16 * p.data_type as u64;
            }
        }
        for (k, p) in params.iter().enumerate() {
            w.u32(data + 4 * k as u64, p.hash);
        }
        w.u64(sh, pb);
        w.u64(arr + 8 * i as u64, sh);
    }
    sg
}

// ------------------------------------------------------------------------------- drawables

#[allow(clippy::too_many_arguments)]
fn emit_frag_drawable(
    w: &mut Flat,
    sg: Option<u64>,
    skel: u64,
    lods: &[Option<Vec<GeoOut>>; 4],
    skinned: bool,
    nbones: usize,
    lod_flags: [u32; 4],
    bbox: (Vec3, Vec3),
    translation: Vec3,
    name: Option<&str>,
    bound: u64,
) -> u64 {
    let d = w.alloc(336, 16);
    w.head(d, vft::FRAG_DRAWABLE);
    w.u64(d + 0x10, sg.unwrap_or(0));
    w.u64(d + 0x18, skel);
    let any = lods.iter().any(|l| l.as_ref().is_some_and(|g| !g.is_empty()));
    if any {
        let (mn, mx) = bbox;
        w.v3(d + 0x20, (mn + mx) * 0.5);
        w.f32(d + 0x2C, (mx - mn).length() * 0.5);
        w.v3w(d + 0x30, mn, W_MARK);
        w.v3w(d + 0x40, mx, W_MARK);
    }
    let mut lod_pals: Vec<Vec<Vec<usize>>> = Vec::new();
    for (i, l) in lods.iter().enumerate() {
        let Some(geoms) = l.as_ref().filter(|g| !g.is_empty()) else { continue };
        let lm = w.alloc(16, 16);
        let arr = w.alloc(8, 16);
        let m = emit_model(w, geoms, skinned, nbones);
        w.u64(arr, m);
        w.u64(lm, arr);
        w.u16(lm + 8, 1);
        w.u16(lm + 10, 1);
        w.u64(d + 0x50 + 8 * i as u64, lm);
        // one model per LOD; bone palette per geometry = every bone when skinned, else none
        lod_pals.push(vec![vec![if skinned { nbones } else { 0 }; geoms.len()]]);
        w.u32(d + 0x80 + 4 * i as u64, lod_flags[i] | 0xFF00);
    }
    for i in 0..4u64 {
        w.f32(d + 0x70 + 4 * i, if any { 9998.0 } else { 0.0 });
    }
    // models-blocks size / 16: the vanilla rule (exact for all 43,294 corpus drawables).
    // Early versions wrote a guess without bone palettes and with 152-byte geometries
    // (about half the real size); the engine sizes a copy of the model tree with this word.
    let blocks = upfit_rage::drawable::models_blocks_size(&lod_pals) as usize;
    w.u16(d + 0x9A, (blocks / 16) as u16);
    let high = {
        let mut b = [0u8; 8];
        b.copy_from_slice(w.at(d + 0x50, 8));
        u64::from_le_bytes(b)
    };
    w.u64(d + 0xA0, high);
    w.matrix_rows(d + 0xB0, translation, W_MARK);
    w.u64(d + 0xF0, bound);
    w.u16(d + 0x112, 1);
    if let Some(n) = name {
        let s = w.cstr(n);
        w.u64(d + 0x130, s);
    }
    d
}

fn emit_model(w: &mut Flat, geoms: &[GeoOut], skinned: bool, nbones: usize) -> u64 {
    let n = geoms.len();
    let m = w.alloc(48, 16);
    w.head(m, vft::MODEL);
    let garr = w.alloc(8 * n, 16);
    let na = if n > 1 { n + 1 } else { n };
    let aabbs = w.alloc(32 * na, 16);
    let map = w.alloc(2 * n, 16);
    let (mn, mx) = bbox_of(geoms.iter());
    let mut k = 0u64;
    if n > 1 {
        w.v3w(aabbs, mn, mn.x.to_bits());
        w.v3w(aabbs + 16, mx, mx.x.to_bits());
        k = 1;
    }
    // bone palette (blend index -> bone): one array per geometry, as every vanilla file
    // (police_hi: 26 geometries, 26 arrays); early versions shared one array across all of them
    let palette: Vec<u8> = (0..nbones as u16).flat_map(|i| i.to_le_bytes()).collect();
    for (i, g) in geoms.iter().enumerate() {
        let a = aabbs + 32 * (k + i as u64);
        w.v3w(a, g.min, g.min.x.to_bits());
        w.v3w(a + 16, g.max, g.max.x.to_bits());
        w.u16(map + 2 * i as u64, g.shader);
        let pal = if skinned { w.bytes(&palette, 16) } else { 0 };
        let ge = emit_geometry(w, g, if skinned { Some((pal, nbones)) } else { None });
        w.u64(garr + 8 * i as u64, ge);
    }
    w.u64(m + 8, garr);
    w.u16(m + 0x10, n as u16);
    w.u16(m + 0x12, n as u16);
    w.u64(m + 0x18, aabbs);
    w.u64(m + 0x20, map);
    if skinned {
        w.u32(m + 0x28, (nbones as u32 & 0xFF) | (1 << 8));
        w.u16(m + 0x2C, 0x01FF);
    } else {
        w.u16(m + 0x2C, 0x00FF);
    }
    w.u16(m + 0x2E, n as u16);
    m
}

fn emit_geometry(w: &mut Flat, g: &GeoOut, palette: Option<(u64, usize)>) -> u64 {
    let ge = w.alloc(152, 16);
    w.head(ge, vft::GEOMETRY);
    let vb = w.alloc(128, 16);
    let decl = w.alloc(16, 16);
    let vdata = w.bytes(&g.vertices, 16);
    let ib = w.alloc(96, 16);
    let idx: Vec<u8> = g.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let idata = w.bytes(&idx, 16);
    w.head(vb, vft::VERTEX_BUFFER);
    w.u16(vb + 8, g.stride);
    w.u64(vb + 0x10, vdata);
    w.u32(vb + 0x18, g.vertex_count as u32);
    w.u64(vb + 0x20, vdata);
    w.u64(vb + 0x30, decl);
    w.u32(decl, g.flags);
    w.u16(decl + 4, g.stride);
    w.u8(decl + 7, element_count(g.flags));
    w.u64(decl + 8, GTAV1_TYPES);
    w.head(ib, vft::INDEX_BUFFER);
    w.u32(ib + 8, g.indices.len() as u32);
    w.u64(ib + 0x10, idata);
    w.u64(ge + 0x18, vb);
    w.u64(ge + 0x38, ib);
    w.u32(ge + 0x58, g.indices.len() as u32);
    w.u32(ge + 0x5C, (g.indices.len() / 3) as u32);
    w.u16(ge + 0x60, g.vertex_count as u16);
    w.u16(ge + 0x62, 3);
    if let Some((pal, n)) = palette {
        w.u64(ge + 0x68, pal);
        w.u16(ge + 0x72, n as u16);
    }
    w.u16(ge + 0x70, g.stride);
    w.u64(ge + 0x78, vdata);
    ge
}

// ------------------------------------------------------------------------------- physics

fn emit_bound_head(w: &mut Flat, a: u64, vft_id: u32, ty: u8, radius: f32, mn: Vec3, mx: Vec3, margin: f32, center: Vec3, material: u8, sphere: Vec3, unk60: Vec3, volume: f32) {
    w.head(a, vft_id);
    w.u8(a + 0x10, ty);
    w.f32(a + 0x14, radius);
    w.v3(a + 0x20, mx);
    w.f32(a + 0x2C, margin);
    w.v3(a + 0x30, mn);
    w.u32(a + 0x3C, 2);
    w.v3(a + 0x40, center);
    w.u8(a + 0x4C, material);
    w.v3(a + 0x50, sphere);
    w.v3(a + 0x60, unk60);
    w.f32(a + 0x6C, volume);
}

fn emit_child_bound(w: &mut Flat, b: &BoundOut, material: u8) -> u64 {
    let h = b.half();
    match b {
        BoundOut::Geometry(g) => crate::collision::emit_geometry(w, g),
        BoundOut::Box { .. } => {
            let a = w.alloc(112, 16);
            emit_bound_head(w, a, vft::BOUND_BOX, 3, h.length(), -h, h, b.margin(), Vec3::ZERO, material, Vec3::ZERO, b.unit_inertia(), b.volume());
            a
        }
        BoundOut::Disc { radius, .. } => {
            let a = w.alloc(128, 16);
            emit_bound_head(w, a, vft::BOUND_DISC, 12, *radius, -h, h, b.margin(), Vec3::ZERO, 0, Vec3::ZERO, b.unit_inertia(), b.volume());
            a
        }
    }
}

fn quantize(p: Vec3, center: Vec3, qinv: Vec3) -> [i16; 3] {
    let q = (p - center) * qinv;
    [q.x, q.y, q.z].map(|x| x.round().clamp(-32767.0, 32767.0) as i16)
}

/// Quantised BVH over item AABBs: nodes in depth-first order, internal nodes store the subtree
/// size (escape index) with item count 0, leaves store (item index, 1).
pub fn emit_bvh(w: &mut Flat, items: &[(Vec3, Vec3)], bmin: Vec3, bmax: Vec3) -> u64 {
    let center = (bmin + bmax) * 0.5;
    let half = ((bmax - bmin) * 0.5).max(Vec3::splat(1e-4));
    let qinv = Vec3::splat(32767.0) / half;
    let mut nodes: Vec<([i16; 3], [i16; 3], u16, u16)> = Vec::new();
    fn build(items: &[(Vec3, Vec3)], idx: &mut [usize], nodes: &mut Vec<([i16; 3], [i16; 3], u16, u16)>, c: Vec3, q: Vec3) {
        let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &i in idx.iter() {
            mn = mn.min(items[i].0);
            mx = mx.max(items[i].1);
        }
        let me = nodes.len();
        let (qmn, qmx) = (quantize(mn, c, q), quantize(mx, c, q));
        if idx.len() == 1 {
            nodes.push((qmn, qmx, idx[0] as u16, 1));
            return;
        }
        nodes.push((qmn, qmx, 0, 0));
        let ext = mx - mn;
        let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
        idx.sort_by(|&a, &b| {
            let ca = (items[a].0 + items[a].1)[axis];
            let cb = (items[b].0 + items[b].1)[axis];
            ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
        });
        let mid = idx.len() / 2;
        let (l, r) = idx.split_at_mut(mid);
        build(items, l, nodes, c, q);
        build(items, r, nodes, c, q);
        let size = nodes.len() - me;
        nodes[me].2 = size as u16;
    }
    let mut idx: Vec<usize> = (0..items.len()).collect();
    build(items, &mut idx, &mut nodes, center, qinv);
    let bvh = w.alloc(128, 16);
    let na = w.alloc(16 * nodes.len(), 16);
    for (i, (mn, mx, a, b)) in nodes.iter().enumerate() {
        let o = na + 16 * i as u64;
        for k in 0..3 {
            w.u16(o + 2 * k as u64, mn[k] as u16);
            w.u16(o + 6 + 2 * k as u64, mx[k] as u16);
        }
        w.u16(o + 12, *a);
        w.u16(o + 14, *b);
    }
    let tr = w.alloc(16, 16);
    let (rmn, rmx) = (nodes[0].0, nodes[0].1);
    for k in 0..3 {
        w.u16(tr + 2 * k as u64, rmn[k] as u16);
        w.u16(tr + 6 + 2 * k as u64, rmx[k] as u16);
    }
    w.u16(tr + 12, 0);
    w.u16(tr + 14, nodes.len() as u16);
    w.u64(bvh, na);
    w.u32(bvh + 8, nodes.len() as u32);
    w.u32(bvh + 12, nodes.len() as u32);
    w.v3w(bvh + 0x20, bmin, W_MARK);
    w.v3w(bvh + 0x30, bmax, W_MARK);
    w.v3w(bvh + 0x40, center, W_MARK);
    w.v3w(bvh + 0x50, qinv, W_MARK);
    w.v3w(bvh + 0x60, Vec3::ONE / qinv, W_MARK);
    w.u64(bvh + 0x70, tr);
    w.u16(bvh + 0x78, 1);
    w.u16(bvh + 0x7A, 1);
    bvh
}

fn emit_physics(w: &mut Flat, f: &FragmentIn, skel: u64) -> u64 {
    let rig = f.rig;
    let ch = &f.children;
    let n = ch.len();
    // composite space = model space; child i placed at its bound centre
    // vanilla: composite box = union of (translation + child box) (1548/1548)
    let world: Vec<(Vec3, Vec3)> = ch
        .iter()
        .map(|c| {
            let (a, b) = c.bound.local_box();
            (c.bound.origin() + a, c.bound.origin() + b)
        })
        .collect();
    let (mut bmin, mut bmax) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (a, b) in &world {
        bmin = bmin.min(*a);
        bmax = bmax.max(*b);
    }
    let total_mass: f32 = ch.iter().map(|c| c.mass).sum();
    let volume: f32 = ch.iter().map(|c| c.bound.volume()).sum();
    // group tree (group i <-> child i) and articulated links
    let parent: Vec<Option<usize>> = (0..n).map(|i| if i == 0 { None } else { Some(ch[i].parent.unwrap_or(0)) }).collect();
    let link: Vec<usize> = {
        let mut l = vec![0usize; n];
        for i in 0..n {
            l[i] = if i == 0 {
                0
            } else if ch[i].own_link {
                i
            } else {
                // parents precede children (builder order), so the parent's link is known
                l[parent[i].unwrap_or(0)]
            };
        }
        l
    };
    // centre of mass per link (box/disc: their centre; geometry: origin + solid cg)
    let mut link_cog = vec![Vec3::ZERO; n];
    let mut link_mass = vec![0f32; n];
    for i in 0..n {
        link_cog[link[i]] += ch[i].bound.cog() * ch[i].mass;
        link_mass[link[i]] += ch[i].mass;
    }
    for k in 0..n {
        if link_mass[k] > 0.0 {
            link_cog[k] /= link_mass[k];
        }
    }
    // vanilla: physics LOD position offset == composite sphere centre == root-link COG
    let cog = link_cog[0];

    // child bounds + composite
    let child_bounds: Vec<u64> = ch.iter().map(|c| emit_child_bound(w, &c.bound, c.material)).collect();
    let comp = w.alloc(176, 16);
    emit_bound_head(w, comp, vft::BOUND_COMPOSITE, 10, (bmax - bmin).length() * 0.5, bmin, bmax, 0.0, (bmin + bmax) * 0.5, 0, cog, Vec3::ONE, volume);
    let carr = w.alloc(8 * n, 16);
    let tf = w.alloc(64 * n, 16);
    let aabb = w.alloc(32 * n, 16);
    for (i, c) in ch.iter().enumerate() {
        w.u64(carr + 8 * i as u64, child_bounds[i]);
        w.matrix_rows(tf + 64 * i as u64, c.bound.origin(), W_MARK);
        // child-local box, w lanes 2 / margin (41,746/41,746 vanilla children)
        let (lmin, lmax) = c.bound.local_box();
        w.v3w(aabb + 32 * i as u64, lmin, 2);
        w.v3w(aabb + 32 * i as u64 + 16, lmax, c.bound.margin().to_bits());
    }
    w.u64(comp + 0x70, carr);
    w.u64(comp + 0x78, tf);
    w.u64(comp + 0x80, tf);
    w.u64(comp + 0x88, aabb);
    w.u16(comp + 0xA0, n as u16);
    w.u16(comp + 0xA2, n as u16);
    let bvh = emit_bvh(w, &world, bmin, bmax);
    w.u64(comp + 0xA8, bvh);

    // groups
    let gptrs = w.alloc(8 * n, 16);
    let gnames = w.alloc(8 * n + 8, 16);
    for (i, c) in ch.iter().enumerate() {
        let g = w.alloc(176, 16);
        w.f32(g + 0x10, 100.0);
        w.f32(g + 0x14, 0.25);
        w.f32(g + 0x18, 0.25);
        w.f32(g + 0x20, -1.0);
        w.f32(g + 0x24, 1.0);
        w.f32(g + 0x28, 1.0);
        w.f32(g + 0x2C, 1.0);
        w.f32(g + 0x44, c.mass);
        // child groups must be contiguous (vanilla layout; the builder orders them so)
        let kids: Vec<usize> = (0..n).filter(|&j| parent[j] == Some(i)).collect();
        debug_assert!(kids.windows(2).all(|p| p[1] == p[0] + 1), "child groups of {i} not contiguous");
        w.u8(g + 0x4C, kids.first().map(|&k| k as u8).unwrap_or(0xFF));
        w.u8(g + 0x4D, parent[i].map(|p| p as u8).unwrap_or(0xFF));
        w.u8(g + 0x4E, i as u8);
        w.u8(g + 0x4F, 1);
        w.u8(g + 0x50, kids.len() as u8);
        w.u8(g + 0x51, 0xFF);
        w.f32(g + 0x54, 100.0); // min damage force
        w.f32(g + 0x58, 1000.0);
        for k in 0..7u64 {
            w.f32(g + 0x60 + 4 * k, 1.0);
        }
        let name = rig.bones[c.bone].name.as_bytes();
        let nl = name.len().min(39);
        w.at(g + 0x80, nl).copy_from_slice(&name[..nl]);
        w.f32(g + 0xA8, 1.0);
        w.u64(gptrs + 8 * i as u64, g);
        w.u64(gnames + 8 * i as u64, g + 0x80);
    }
    // children
    let cptrs = w.alloc(8 * n, 16);
    let inertia = w.alloc(16 * n, 16);
    let unk_vecs = w.alloc(16 * n, 16);
    let unk_floats = w.alloc(4 * n, 16);
    let mut max_i = 0f32;
    for (i, c) in ch.iter().enumerate() {
        let cp = w.alloc(256, 16);
        w.head(cp, vft::PHYS_CHILD);
        w.f32(cp + 8, c.mass);
        w.f32(cp + 0xC, c.mass);
        w.u16(cp + 0x10, i as u16);
        w.u16(cp + 0x12, rig.bones[c.bone].tag);
        let (dmin, dmax) = bbox_of(c.drawable.iter().flatten().flatten());
        let flags = [1u32, 1, 1, 0];
        let d1 = emit_frag_drawable(w, None, skel, &c.drawable, false, rig.bones.len(), flags, (dmin, dmax), Vec3::ZERO, None, child_bounds[i]);
        w.u64(cp + 0xA0, d1);
        let ev = w.alloc(48, 16);
        w.head(ev, vft::EVT_SET);
        w.u64(cp + 0xB0, ev);
        w.u64(cptrs + 8 * i as u64, cp);
        let it = c.bound.unit_inertia() * c.mass;
        max_i = max_i.max(it.max_element());
        w.v3(inertia + 16 * i as u64, it);
        w.f32(inertia + 16 * i as u64 + 12, c.mass * c.bound.volume());
    }
    let _ = unk_vecs;
    // frag transforms
    let ft = w.alloc(32 + 64 * n, 16);
    w.head(ft, vft::FRAG_TRANSFORMS);
    w.u32(ft + 0x10, n as u32);
    // vanilla rule: composite translation of the child minus its link's centre of mass
    // (police: chassis 0 - LOD offset, bonnet/doors -cg)
    for (i, c) in ch.iter().enumerate() {
        let m = ft + 32 + 64 * i as u64;
        w.f32(m, 1.0);
        w.f32(m + 20, 1.0);
        w.f32(m + 40, 1.0);
        w.v3(m + 48, c.bound.origin() - link_cog[link[i]]);
    }
    // archetype
    let arch = w.alloc(224, 16);
    w.head(arch, vft::ARCHETYPE);
    w.u32(arch + 0x10, 2);
    let an = w.cstr(&f.archetype);
    w.u64(arch + 0x18, an);
    w.u64(arch + 0x20, comp);
    w.u32(arch + 0x28, 1);
    w.u32(arch + 0x2C, 0xFFFF_FFFF);
    w.u16(arch + 0x32, 1);
    w.f32(arch + 0x40, total_mass);
    w.f32(arch + 0x44, 1.0 / total_mass.max(1e-3));
    w.f32(arch + 0x48, 1.0);
    w.f32(arch + 0x4C, 150.0);
    w.f32(arch + 0x50, std::f32::consts::TAU);
    w.f32(arch + 0x54, 1.0);
    let s = bmax - bmin;
    let ai = Vec3::new(s.y * s.y + s.z * s.z, s.x * s.x + s.z * s.z, s.x * s.x + s.y * s.y) * (total_mass / 12.0);
    w.v3w(arch + 0x60, ai, W_MARK_Q);
    w.v3w(arch + 0x70, Vec3::ONE / ai.max(Vec3::splat(1e-6)), W_MARK_Q);
    for k in 0..6u64 {
        w.u32(arch + 0x80 + 16 * k + 12, W_MARK);
    }
    // physics LOD
    let pl = w.alloc(304, 16);
    w.head(pl, vft::PHYS_LOD);
    w.f32(pl + 0x14, max_i / 10000.0);
    w.f32(pl + 0x18, max_i);
    w.u64(pl + 0x28, unk_floats);
    w.v3w(pl + 0x30, cog, W_MARK_Q);
    w.v3w(pl + 0x40, cog, W_MARK_Q);
    w.v3w(pl + 0x50, Vec3::ZERO, W_MARK);
    for (k, v) in [0.02f32, 0.02, 0.01, 0.02, 0.02, 0.01].iter().enumerate() {
        w.v3w(pl + 0x60 + 16 * k as u64, Vec3::splat(*v), W_MARK);
    }
    w.u64(pl + 0xC0, gnames);
    w.u64(pl + 0xC8, gptrs);
    w.u64(pl + 0xD0, cptrs);
    w.u64(pl + 0xD8, arch);
    w.u64(pl + 0xE8, comp);
    w.u64(pl + 0xF0, inertia);
    w.u64(pl + 0xF8, unk_vecs);
    w.u64(pl + 0x100, ft);
    w.u8(pl + 0x11A, n as u8);
    w.u8(pl + 0x11B, 1);
    w.u8(pl + 0x11C, 1);
    w.u8(pl + 0x11D, n as u8);
    w.u8(pl + 0x11E, n as u8);
    let g = w.alloc(48, 16);
    w.head(g, vft::PHYS_LOD_GROUP);
    w.u64(g + 0x10, pl);
    g
}
