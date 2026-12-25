//! Collision bounds from `[COL]` meshes: `phBoundGeometry` (and `phBoundBVH` above the vanilla
//! polygon ceiling) with per-polygon surface materials, quantised vertices, shrunk vertices,
//! octant lists and the header words, built to the rules measured on all 1,548 vanilla vehicle
//! `.yft` (`examples/bounds_corpus`). Clean-room: rules come from the corpus data;
//! CodeWalker/Sollumz were only read as structure references.
//!
//! Corpus rules implemented here (41,746 composite children):
//! * vehicle parts are Geometry bounds made of triangles only (1,201,796 polygons, no
//!   box/sphere/capsule prims); BVH only for big meshes (geometry never exceeds 254 polygons /
//!   224 vertices; BVH chassis go to 624), wheels are Discs, chassis_dummy a Box (1542/1542);
//! * box = vertex AABB +- 0.04 on every axis whatever the margin (32,482/32,482); quantum =
//!   half box / 32767 and geometry centre = box centre (32,482/32,482);
//! * margin 0.04 when the mesh can be shrunk by 0.04, else 0.025 with the shrink distance
//!   halved (0.02, 0.01, 0.005, ...) until valid; shrunk vertices = vertices pushed inward so
//!   every adjacent face plane moves by the shrink distance (box corner -> 0.04 * sqrt 3);
//! * octant items = per octant the shrunk vertices not dominated by another vertex in that
//!   octant's direction, in index order (27,126/27,126 geometries, all 8 lists, order too);
//! * triangle record: area word = triangle area (type 0 in the low 3 bits), edge words = index
//!   of the neighbouring polygon across edge k (v[k], v[k+1]) or 0xFFFF (99.97 %);
//! * header: 0x14/0x40 an enclosing sphere of the vertices, 0x50 = centre of gravity, 0x60 =
//!   inertia per unit mass about it, 0x6C = solid volume (99.3 %), 0x3C = 2, 0x9C = 0x3523D852,
//!   0xAC = 0.02, material index 0, no vertex/material colours;
//! * BVH bounds: margin 0.04, no shrunk vertices/octants, volume 1, inertia (1,1,1), polygons
//!   reordered into leaves of 1..4, node box = bound box, subtree headers of <= 128 nodes.

use std::collections::HashMap;

use glam::{DVec3, Vec3};

use crate::yft::Flat;

/// `phBound*` vtable ids of the base-game family used by the exporter's composite (0x40629AA8).
pub mod vft {
    pub const GEOMETRY: u32 = 0x4062_D258;
    pub const BVH: u32 = 0x4062_DAB8;
    pub const BVH_STRUCT: u32 = 0;
}

/// Vanilla collision material ids (Sollumz `collision_materials.py` order, cross-checked with the
/// corpus part usage).
pub mod mat {
    pub const CAR_METAL: u8 = 116;
    pub const CAR_PLASTIC: u8 = 117;
    pub const CAR_GLASS_WEAK: u8 = 120;
    pub const CAR_GLASS_MEDIUM: u8 = 121;
    pub const CAR_GLASS_STRONG: u8 = 122;
    pub const CAR_GLASS_BULLETPROOF: u8 = 123;
    pub const PHYS_CAR_VOID: u8 = 142;
    /// Material flags vanilla puts on breakable car glass: SEE_THROUGH | SHOOT_THROUGH_FX.
    pub const GLASS_FLAGS: u16 = 0x84;
    /// Vanilla flags on 142 (inner chassis): SEE_THROUGH | SHOOT_THROUGH.
    pub const VOID_FLAGS: u16 = 0x0C;
    /// Vanilla flags on 123 (bulletproof glass): SEE_THROUGH.
    pub const BULLETPROOF_FLAGS: u16 = 0x04;
}

/// Polygon count above which vanilla uses a BVH bound (no vanilla Geometry child has more).
pub const MAX_GEOMETRY_POLYS: usize = 254;
/// Box padding applied to the vertex AABB of every geometry/BVH bound.
pub const BOX_PAD: f32 = 0.04;
/// Margins vanilla uses on geometry bounds.
pub const MARGIN_FULL: f32 = 0.04;
pub const MARGIN_THIN: f32 = 0.025;

/// Packed 8-byte material record (`phMaterialMgr` id): type | flags_lo << 24 | flags_hi << 32.
pub fn material_word(id: u8, flags: u16) -> u64 {
    id as u64 | (((flags & 0xFF) as u64) << 24) | (((flags >> 8) as u64) << 32)
}

pub fn material_id(word: u64) -> u8 {
    (word & 0xFF) as u8
}

/// Vanilla default material for a part when the source carries no surface ids: glass by part
/// name (windscreen 122, windscreen_r 121, side windows 120, all with the glass flags), else
/// car metal (vanilla: chassis/doors/bonnet/boot/wings/bumpers 116).
pub fn default_material(part: &str) -> u64 {
    let p = part.to_ascii_lowercase();
    if p == "windscreen" {
        material_word(mat::CAR_GLASS_STRONG, mat::GLASS_FLAGS)
    } else if p == "windscreen_r" {
        material_word(mat::CAR_GLASS_MEDIUM, mat::GLASS_FLAGS)
    } else if p.starts_with("window_") {
        material_word(mat::CAR_GLASS_WEAK, mat::GLASS_FLAGS)
    } else {
        material_word(mat::CAR_METAL, 0)
    }
}

/// Material word from a ZModeler `[COL]` face surface word (`aux`: id in bits 16..23, low flag
/// byte in bits 8..15; reference.z3d 0x740000 -> 116, 0x788400 -> 120 + 0x84, 0x8E0C00 -> 142 +
/// 0x0C, identical to the words in the author's own export). Bits 24..31 carry the high flag
/// byte (NO_RAGDOLL 0x04, ...) - Upfit's Collision panel extension
/// (`upfit_scene::edit_collision::Surface`); ZModeler leaves them 0.
pub fn material_from_zm_surface(aux: u32) -> Option<u64> {
    upfit_scene::edit_collision::Surface::from_word(aux).map(|s| s.record())
}

/// Key of the scene-node property holding the per-triangle surface words (written by the
/// z3d importer, `upfit_z3d::to_scene::COL_SURFACE_PROP`).
pub const COL_SURFACE_PROP: &str = "upfit.col_surfaces";

/// Decode the `count:hex,...` run list of [`COL_SURFACE_PROP`].
pub fn decode_surface_runs(s: &str) -> Option<Vec<u32>> {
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

/// Triangle soup in model space with one material word per triangle.
#[derive(Clone, Debug, Default)]
pub struct ColInput {
    pub verts: Vec<Vec3>,
    pub tris: Vec<[u32; 3]>,
    pub mats: Vec<u64>,
}

impl ColInput {
    pub fn push(&mut self, verts: &[Vec3], tris: &[[u32; 3]], mats: &[u64]) {
        let base = self.verts.len() as u32;
        self.verts.extend_from_slice(verts);
        self.tris.extend(tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
        self.mats.extend_from_slice(mats);
    }

    /// 12-triangle closed box (outward winding), the fallback when a part has no `[COL]` mesh.
    pub fn aabb_box(mn: Vec3, mx: Vec3, material: u64) -> Self {
        let c = |x: bool, y: bool, z: bool| Vec3::new(if x { mx.x } else { mn.x }, if y { mx.y } else { mn.y }, if z { mx.z } else { mn.z });
        let verts: Vec<Vec3> = (0..8).map(|i| c(i & 1 != 0, i & 2 != 0, i & 4 != 0)).collect();
        // faces as quads (outward, counter-clockwise seen from outside)
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let mut tris = Vec::new();
        for q in quads {
            tris.push([q[0], q[1], q[2]]);
            tris.push([q[0], q[2], q[3]]);
        }
        let n = tris.len();
        ColInput { verts, tris, mats: vec![material; n] }
    }
}

/// A finished geometry (or BVH) bound, in bound-local space (relative to `origin`, the
/// composite translation = the part's bone position, as vanilla).
#[derive(Clone, Debug)]
pub struct GeomBound {
    pub origin: Vec3,
    /// Dequantised local vertices.
    pub verts: Vec<Vec3>,
    pub verts_q: Vec<[i16; 3]>,
    pub shrunk_q: Vec<[i16; 3]>,
    pub tris: Vec<[u16; 3]>,
    pub edges: Vec<[u16; 3]>,
    pub areas: Vec<f32>,
    pub tri_mat: Vec<u8>,
    pub materials: Vec<u64>,
    pub margin: f32,
    pub shrink: f32,
    pub bmin: Vec3,
    pub bmax: Vec3,
    pub quantum: Vec3,
    pub center: Vec3,
    pub sphere_center: Vec3,
    pub sphere_radius: f32,
    pub cg: Vec3,
    pub inertia_unit: Vec3,
    pub volume: f32,
    pub octants: Option<[Vec<u32>; 8]>,
    /// BVH bound (polygons already in leaf order): nodes (min q, max q, a, b) + subtree headers.
    pub bvh: Option<BvhOut>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct BvhOut {
    pub nodes: Vec<([i16; 3], [i16; 3], u16, u16)>,
    /// (min q, max q, first node, end node).
    pub trees: Vec<([i16; 3], [i16; 3], u16, u16)>,
}

#[derive(Debug, thiserror::Error)]
pub enum ColError {
    #[error("collision mesh has no triangles")]
    Empty,
    #[error("collision mesh has {0} vertices (max 32767)")]
    TooManyVertices(usize),
    #[error("collision mesh has {0} materials (max 255)")]
    TooManyMaterials(usize),
    #[error("collision mesh has {0} polygons (max 65535)")]
    TooManyPolygons(usize),
}

impl GeomBound {
    /// Build a bound from model-space triangles; `origin` is the composite translation.
    pub fn build(input: &ColInput, origin: Vec3) -> Result<GeomBound, ColError> {
        let mut notes = Vec::new();
        // weld (1e-5 m grid) and drop degenerate triangles
        let mut index: HashMap<[i64; 3], u32> = HashMap::new();
        let mut verts: Vec<Vec3> = Vec::new();
        let mut remap = Vec::with_capacity(input.verts.len());
        for v in &input.verts {
            let l = *v - origin;
            let key = [(l.x as f64 * 1e5).round() as i64, (l.y as f64 * 1e5).round() as i64, (l.z as f64 * 1e5).round() as i64];
            let i = *index.entry(key).or_insert_with(|| {
                verts.push(l);
                (verts.len() - 1) as u32
            });
            remap.push(i);
        }
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let mut tmats: Vec<u64> = Vec::new();
        let mut dropped = 0;
        for (t, m) in input.tris.iter().zip(input.mats.iter()) {
            let r = [remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]];
            let (a, b, c) = (verts[r[0] as usize], verts[r[1] as usize], verts[r[2] as usize]);
            if r[0] == r[1] || r[1] == r[2] || r[0] == r[2] || (b - a).cross(c - a).length() < 1e-10 {
                dropped += 1;
                continue;
            }
            tris.push(r);
            tmats.push(*m);
        }
        if dropped > 0 {
            notes.push(format!("{dropped} degenerate collision triangles dropped"));
        }
        if tris.is_empty() {
            return Err(ColError::Empty);
        }
        // drop unreferenced vertices (keeps vertex order = first use)
        let mut used = vec![u32::MAX; verts.len()];
        let mut vv = Vec::new();
        for t in tris.iter_mut() {
            for k in t.iter_mut() {
                if used[*k as usize] == u32::MAX {
                    used[*k as usize] = vv.len() as u32;
                    vv.push(verts[*k as usize]);
                }
                *k = used[*k as usize];
            }
        }
        let verts = vv;
        if verts.len() > 0x7FFF {
            return Err(ColError::TooManyVertices(verts.len()));
        }
        if tris.len() > 0xFFFE {
            return Err(ColError::TooManyPolygons(tris.len()));
        }
        // outward winding: a closed mesh with negative volume is inside-out -> flip
        let closed = edge_neighbours(&tris).iter().all(|e| e.iter().all(|&x| x != 0xFFFF));
        let (vol0, _, _) = mass_props(&verts, &tris);
        if closed && vol0 < 0.0 {
            for t in tris.iter_mut() {
                t.swap(1, 2);
            }
            notes.push("collision mesh was inside-out: winding flipped".into());
        }
        // material table (first use order)
        let mut materials: Vec<u64> = Vec::new();
        let mut tri_mat = Vec::with_capacity(tris.len());
        for m in &tmats {
            let i = materials.iter().position(|x| x == m).unwrap_or_else(|| {
                materials.push(*m);
                materials.len() - 1
            });
            tri_mat.push(i);
        }
        if materials.len() > 255 {
            return Err(ColError::TooManyMaterials(materials.len()));
        }
        let tri_mat: Vec<u8> = tri_mat.into_iter().map(|i| i as u8).collect();
        // box, quantum, centre
        let (mut vmin, mut vmax) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for v in &verts {
            vmin = vmin.min(*v);
            vmax = vmax.max(*v);
        }
        let bmin = vmin - Vec3::splat(BOX_PAD);
        let bmax = vmax + Vec3::splat(BOX_PAD);
        let center = (bmin + bmax) * 0.5;
        let quantum = (bmax - bmin) * 0.5 / 32767.0;
        let quant = |p: Vec3| -> [i16; 3] {
            let q = (p - center) / quantum;
            [q.x, q.y, q.z].map(|x| x.round().clamp(-32767.0, 32767.0) as i16)
        };
        let deq = |q: [i16; 3]| center + Vec3::new(q[0] as f32, q[1] as f32, q[2] as f32) * quantum;
        let verts_q: Vec<[i16; 3]> = verts.iter().map(|v| quant(*v)).collect();
        let verts: Vec<Vec3> = verts_q.iter().map(|q| deq(*q)).collect();
        let use_bvh = tris.len() > MAX_GEOMETRY_POLYS;

        // shrink + margin (geometry only)
        let (margin, shrink, shrunk_q) = if use_bvh {
            (MARGIN_FULL, 0.0, Vec::new())
        } else {
            let mut d = MARGIN_FULL;
            let mut found = None;
            while d >= 1e-4 {
                let s = shrink_vertices(&verts, &tris, d);
                if shrink_valid(&verts, &s, &tris) {
                    found = Some((d, s));
                    break;
                }
                d *= 0.5;
            }
            let (d, s) = found.unwrap_or_else(|| (0.0, verts.clone()));
            let margin = if d >= MARGIN_FULL { MARGIN_FULL } else { MARGIN_THIN };
            (margin, d, s.iter().map(|v| quant(*v)).collect())
        };
        // octants over the quantised shrunk vertices
        let octants = if use_bvh { None } else { Some(octant_lists(&shrunk_q)) };

        // mass properties and enclosing sphere
        let (vol, cg, inertia) = mass_props(&verts, &tris);
        let (volume, cg, inertia_unit) = if use_bvh {
            (1.0, (vmin + vmax) * 0.5, Vec3::ONE)
        } else if vol.abs() > 1e-9 {
            (vol.abs() as f32, cg, inertia)
        } else {
            // flat open sheet: no enclosed volume; use the padded box as a slab
            let s = bmax - bmin;
            notes.push("collision mesh encloses no volume: box mass properties".into());
            (s.x * s.y * s.z, center, Vec3::new(s.y * s.y + s.z * s.z, s.x * s.x + s.z * s.z, s.x * s.x + s.y * s.y) / 12.0)
        };
        let (sphere_center, sphere_radius) = enclosing_sphere(&verts);

        // BVH: reorder polygons into leaves
        let (tris, tri_mat, bvh) = if use_bvh {
            let (order, bvh) = build_bvh(&verts, &tris, bmin, bmax);
            let t2: Vec<[u32; 3]> = order.iter().map(|&i| tris[i]).collect();
            let m2: Vec<u8> = order.iter().map(|&i| tri_mat[i]).collect();
            (t2, m2, Some(bvh))
        } else {
            (tris, tri_mat, None)
        };
        let edges = edge_neighbours(&tris);
        let areas = tris
            .iter()
            .map(|t| {
                let a = 0.5 * (verts[t[1] as usize] - verts[t[0] as usize]).cross(verts[t[2] as usize] - verts[t[0] as usize]).length();
                f32::from_bits(a.to_bits() & !7)
            })
            .collect();
        Ok(GeomBound {
            origin,
            verts,
            verts_q,
            shrunk_q,
            tris: tris.iter().map(|t| [t[0] as u16, t[1] as u16, t[2] as u16]).collect(),
            edges,
            areas,
            tri_mat,
            materials,
            margin,
            shrink,
            bmin,
            bmax,
            quantum,
            center,
            sphere_center,
            sphere_radius,
            cg,
            inertia_unit,
            volume,
            octants,
            bvh,
            notes,
        })
    }

    pub fn is_bvh(&self) -> bool {
        self.bvh.is_some()
    }

    pub fn material_ids(&self) -> Vec<u8> {
        self.materials.iter().map(|m| material_id(*m)).collect()
    }
}

/// Neighbour polygon across each edge (v[k], v[k+1]), 0xFFFF on open edges.
fn edge_neighbours(tris: &[[u32; 3]]) -> Vec<[u16; 3]> {
    let mut map: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            map.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    tris.iter()
        .enumerate()
        .map(|(i, t)| {
            std::array::from_fn(|k| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                map.get(&(a.min(b), a.max(b))).and_then(|l| l.iter().copied().find(|&j| j != i)).map(|j| j as u16).unwrap_or(0xFFFF)
            })
        })
        .collect()
}

/// Solid volume, centre of gravity and inertia per unit mass about it (uniform density,
/// divergence theorem over the triangles).
fn mass_props(verts: &[Vec3], tris: &[[u32; 3]]) -> (f64, Vec3, Vec3) {
    let (mut vol, mut cg, mut s) = (0f64, DVec3::ZERO, DVec3::ZERO);
    for t in tris {
        let (a, b, c) = (verts[t[0] as usize].as_dvec3(), verts[t[1] as usize].as_dvec3(), verts[t[2] as usize].as_dvec3());
        let d = a.dot(b.cross(c)) / 6.0;
        vol += d;
        cg += d * (a + b + c) / 4.0;
        let sq = |k: usize| (a[k] * a[k] + b[k] * b[k] + c[k] * c[k] + a[k] * b[k] + a[k] * c[k] + b[k] * c[k]) * d / 10.0;
        s += DVec3::new(sq(0), sq(1), sq(2));
    }
    if vol.abs() < 1e-12 {
        return (vol, Vec3::ZERO, Vec3::ONE);
    }
    let g = cg / vol;
    let m = s / vol - g * g;
    (vol, g.as_vec3(), DVec3::new(m.y + m.z, m.x + m.z, m.x + m.y).as_vec3())
}

/// Ritter enclosing sphere, grown until every vertex is inside.
fn enclosing_sphere(v: &[Vec3]) -> (Vec3, f32) {
    let far = |from: Vec3| v.iter().copied().max_by(|a, b| a.distance_squared(from).total_cmp(&b.distance_squared(from))).unwrap_or(from);
    let a = far(v[0]);
    let b = far(a);
    let mut c = (a + b) * 0.5;
    let mut r = a.distance(b) * 0.5;
    for p in v {
        let d = p.distance(c);
        if d > r {
            let nr = (r + d) * 0.5;
            c += (*p - c) * ((nr - r) / d);
            r = nr;
        }
    }
    let r = v.iter().map(|p| p.distance(c)).fold(r, f32::max);
    (c, r * 1.000_01 + 1e-6)
}

/// Push every vertex inward so each adjacent face plane moves by `d` (least squares over the
/// distinct adjacent normals; flat vertex -> d along the normal, edge/corner -> the plane
/// intersection, e.g. d * sqrt(3) at a box corner).
fn shrink_vertices(verts: &[Vec3], tris: &[[u32; 3]], d: f32) -> Vec<Vec3> {
    let mut normals: Vec<Vec<DVec3>> = vec![Vec::new(); verts.len()];
    for t in tris {
        let (a, b, c) = (verts[t[0] as usize].as_dvec3(), verts[t[1] as usize].as_dvec3(), verts[t[2] as usize].as_dvec3());
        let n = (b - a).cross(c - a);
        if n.length() < 1e-14 {
            continue;
        }
        let n = n.normalize();
        for &k in t {
            let l = &mut normals[k as usize];
            if !l.iter().any(|m| m.dot(n) > 0.9999) {
                l.push(n);
            }
        }
    }
    let d = d as f64;
    verts
        .iter()
        .zip(normals.iter())
        .map(|(v, ns)| {
            if ns.is_empty() {
                return *v;
            }
            // (sum n n^T + lambda I) o = -d sum n
            let lambda = 1e-6;
            let mut m = [[0f64; 3]; 3];
            let mut rhs = DVec3::ZERO;
            for n in ns {
                for i in 0..3 {
                    for j in 0..3 {
                        m[i][j] += n[i] * n[j];
                    }
                }
                rhs -= d * *n;
            }
            for (i, row) in m.iter_mut().enumerate() {
                row[i] += lambda;
            }
            let o = solve3(m, rhs).unwrap_or(-d * ns.iter().copied().sum::<DVec3>().normalize_or_zero());
            // vanilla moves every adjacent plane by at least d (offsets -0.040 .. -0.049 at
            // corners whose planes are not orthogonal): project onto the violated half-spaces
            let mut o = o;
            for _ in 0..16 {
                let mut moved = false;
                for n in ns {
                    let s = n.dot(o) + d;
                    if s > 1e-9 {
                        o -= s * *n;
                        moved = true;
                    }
                }
                if !moved {
                    break;
                }
            }
            let o = if o.length() > 4.0 * d { o.normalize_or_zero() * 4.0 * d } else { o };
            (v.as_dvec3() + o).as_vec3()
        })
        .collect()
}

fn solve3(m: [[f64; 3]; 3], b: DVec3) -> Option<DVec3> {
    let mat = glam::DMat3::from_cols(DVec3::new(m[0][0], m[1][0], m[2][0]), DVec3::new(m[0][1], m[1][1], m[2][1]), DVec3::new(m[0][2], m[1][2], m[2][2]));
    let det = mat.determinant();
    if det.abs() < 1e-18 {
        return None;
    }
    Some(mat.inverse() * b)
}

/// A shrink is valid when no vertex's path from its original to its shrunk position crosses a
/// non-adjacent triangle of the original mesh (thin slabs and double-sided glass sheets fail at
/// large distances; vanilla then uses a smaller one).
fn shrink_valid(verts: &[Vec3], shrunk: &[Vec3], tris: &[[u32; 3]]) -> bool {
    // (a triangle flipping in the shrunk hull is fine: vanilla's adder chassis shrinks by 0.04
    // although small triangles invert; only the vertices are used, as the convex core)
    for (i, (p, q)) in verts.iter().zip(shrunk.iter()).enumerate() {
        if p.distance_squared(*q) < 1e-14 {
            continue;
        }
        for t in tris {
            if t.contains(&(i as u32)) {
                continue;
            }
            if segment_hits_triangle(*p, *q, verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]) {
                if std::env::var("UPFIT_SHRINK_DEBUG").is_ok() {
                    eprintln!("shrink: vertex {i} path crosses triangle {t:?}");
                }
                return false;
            }
        }
    }
    true
}

fn segment_hits_triangle(p: Vec3, q: Vec3, a: Vec3, b: Vec3, c: Vec3) -> bool {
    let (p, q, a, b, c) = (p.as_dvec3(), q.as_dvec3(), a.as_dvec3(), b.as_dvec3(), c.as_dvec3());
    let dir = q - p;
    let (e1, e2) = (b - a, c - a);
    let h = dir.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-15 {
        return false;
    }
    let f = 1.0 / det;
    let s = p - a;
    let u = f * s.dot(h);
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return false;
    }
    let qv = s.cross(e1);
    let v = f * dir.dot(qv);
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return false;
    }
    let t = f * e2.dot(qv);
    (-1e-9..=1.0 + 1e-9).contains(&t)
}

/// Per octant (sign pattern x fastest: +++, -++, +-+, --+, ++-, -+-, +--, ---) the vertices
/// not dominated by another vertex further out in that direction (ties: the first index wins),
/// in index order. Matches all 27,126 vanilla octant tables exactly.
pub fn octant_lists(v: &[[i16; 3]]) -> [Vec<u32>; 8] {
    std::array::from_fn(|o| {
        let f = [if o & 1 == 0 { 1i32 } else { -1 }, if o & 2 == 0 { 1 } else { -1 }, if o & 4 == 0 { 1 } else { -1 }];
        let mut keep = Vec::new();
        'a: for (i, a) in v.iter().enumerate() {
            for (j, b) in v.iter().enumerate() {
                if i == j {
                    continue;
                }
                let d = [(b[0] as i32 - a[0] as i32) * f[0], (b[1] as i32 - a[1] as i32) * f[1], (b[2] as i32 - a[2] as i32) * f[2]];
                if d.iter().all(|&x| x >= 0) && (d.iter().any(|&x| x > 0) || j < i) {
                    continue 'a;
                }
            }
            keep.push(i as u32);
        }
        keep
    })
}

/// Polygon BVH: median split on the longest axis of the centroid spread, leaves of <= 4
/// polygons, depth-first nodes (internal: a = subtree node count, b = 0; leaf: a = first
/// polygon, b = count), conservative quantisation (floor/ceil) in the bound box frame, subtree
/// headers for maximal subtrees of <= 128 nodes (vanilla cablecar: 4 x 73..91 nodes).
fn build_bvh(verts: &[Vec3], tris: &[[u32; 3]], bmin: Vec3, bmax: Vec3) -> (Vec<usize>, BvhOut) {
    let center = (bmin + bmax) * 0.5;
    let quantum = (bmax - bmin) * 0.5 / 32767.0;
    let qf = |p: Vec3, up: bool| -> [i16; 3] {
        let q = (p - center) / quantum;
        [q.x, q.y, q.z].map(|x| (if up { x.ceil() } else { x.floor() }).clamp(-32767.0, 32767.0) as i16)
    };
    let boxes: Vec<(Vec3, Vec3)> = tris
        .iter()
        .map(|t| {
            let (a, b, c) = (verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]);
            (a.min(b).min(c), a.max(b).max(c))
        })
        .collect();
    let mut order: Vec<usize> = Vec::new();
    let mut nodes = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn rec(
        idx: &mut [usize],
        boxes: &[(Vec3, Vec3)],
        order: &mut Vec<usize>,
        nodes: &mut Vec<([i16; 3], [i16; 3], u16, u16)>,
        qf: &dyn Fn(Vec3, bool) -> [i16; 3],
    ) {
        let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let (mut cmn, mut cmx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &i in idx.iter() {
            mn = mn.min(boxes[i].0);
            mx = mx.max(boxes[i].1);
            let c = (boxes[i].0 + boxes[i].1) * 0.5;
            cmn = cmn.min(c);
            cmx = cmx.max(c);
        }
        let me = nodes.len();
        if idx.len() <= 4 {
            nodes.push((qf(mn, false), qf(mx, true), order.len() as u16, idx.len() as u16));
            order.extend_from_slice(idx);
            return;
        }
        nodes.push((qf(mn, false), qf(mx, true), 0, 0));
        let e = cmx - cmn;
        let axis = if e.x >= e.y && e.x >= e.z { 0 } else if e.y >= e.z { 1 } else { 2 };
        idx.sort_by(|&a, &b| ((boxes[a].0 + boxes[a].1)[axis]).total_cmp(&(boxes[b].0 + boxes[b].1)[axis]));
        let mid = idx.len() / 2;
        let (l, r) = idx.split_at_mut(mid);
        rec(l, boxes, order, nodes, qf);
        rec(r, boxes, order, nodes, qf);
        nodes[me].2 = (nodes.len() - me) as u16;
    }
    let mut idx: Vec<usize> = (0..tris.len()).collect();
    rec(&mut idx, &boxes, &mut order, &mut nodes, &qf);
    // subtree headers
    let mut trees = Vec::new();
    fn headers(nodes: &[([i16; 3], [i16; 3], u16, u16)], i: usize, out: &mut Vec<([i16; 3], [i16; 3], u16, u16)>) {
        let size = if nodes[i].3 > 0 { 1 } else { nodes[i].2 as usize };
        if size <= 128 {
            out.push((nodes[i].0, nodes[i].1, i as u16, (i + size) as u16));
            return;
        }
        let left = i + 1;
        let lsize = if nodes[left].3 > 0 { 1 } else { nodes[left].2 as usize };
        headers(nodes, left, out);
        headers(nodes, left + lsize, out);
    }
    headers(&nodes, 0, &mut trees);
    (order, BvhOut { nodes, trees })
}

/// `0x7F800001`: the marker vanilla stores in unused w lanes.
const W_MARK: u32 = 0x7F80_0001;

/// Emit a geometry (type 4, 304 bytes) or BVH (type 8, 336 bytes) bound. Returns its address.
pub fn emit_geometry(w: &mut Flat, g: &GeomBound) -> u64 {
    let bvh = g.bvh.as_ref();
    let a = w.alloc(if bvh.is_some() { 336 } else { 304 }, 16);
    w.head(a, if bvh.is_some() { vft::BVH } else { vft::GEOMETRY });
    w.u8(a + 0x10, if bvh.is_some() { 8 } else { 4 });
    w.f32(a + 0x14, g.sphere_radius);
    w.v3(a + 0x20, g.bmax);
    w.f32(a + 0x2C, g.margin);
    w.v3(a + 0x30, g.bmin);
    w.u32(a + 0x3C, 2);
    w.v3(a + 0x40, g.sphere_center);
    w.v3(a + 0x50, g.cg);
    w.v3(a + 0x60, g.inertia_unit);
    w.f32(a + 0x6C, g.volume);
    // shrunk vertices
    if !g.shrunk_q.is_empty() {
        let s: Vec<u8> = g.shrunk_q.iter().flat_map(|q| q.iter().flat_map(|x| x.to_le_bytes())).collect();
        let sp = w.bytes(&s, 16);
        w.u64(a + 0x78, sp);
        w.u32(a + 0x84, g.shrunk_q.len() as u32);
    }
    // polygons
    let mut pb = Vec::with_capacity(16 * g.tris.len());
    for i in 0..g.tris.len() {
        pb.extend_from_slice(&g.areas[i].to_le_bytes());
        for k in 0..3 {
            pb.extend_from_slice(&(g.tris[i][k] & 0x7FFF).to_le_bytes());
        }
        for k in 0..3 {
            pb.extend_from_slice(&g.edges[i][k].to_le_bytes());
        }
    }
    let pp = w.bytes(&pb, 16);
    w.u64(a + 0x88, pp);
    w.v3(a + 0x90, g.quantum);
    w.u32(a + 0x9C, 0x3523_D852);
    w.v3(a + 0xA0, g.center);
    w.f32(a + 0xAC, 0.02);
    let vb: Vec<u8> = g.verts_q.iter().flat_map(|q| q.iter().flat_map(|x| x.to_le_bytes())).collect();
    let vp = w.bytes(&vb, 16);
    w.u64(a + 0xB0, vp);
    if let Some(oct) = &g.octants {
        let counts = w.alloc(32, 16);
        let ptrs = w.alloc(64, 16);
        for (i, items) in oct.iter().enumerate() {
            w.u32(counts + 4 * i as u64, items.len() as u32);
            let b: Vec<u8> = items.iter().flat_map(|x| x.to_le_bytes()).collect();
            let ip = if b.is_empty() { 0 } else { w.bytes(&b, 16) };
            w.u64(ptrs + 8 * i as u64, ip);
        }
        w.u64(a + 0xC0, counts);
        w.u64(a + 0xC8, ptrs);
    }
    w.u32(a + 0xD0, g.verts_q.len() as u32);
    w.u32(a + 0xD4, g.tris.len() as u32);
    // materials: at least 4 slots reserved (every vanilla file)
    let mp = w.alloc(8 * g.materials.len().max(4), 16);
    for (i, m) in g.materials.iter().enumerate() {
        w.u64(mp + 8 * i as u64, *m);
    }
    w.u64(a + 0xF0, mp);
    let pm = w.bytes(&g.tri_mat, 16);
    w.u64(a + 0x118, pm);
    w.u8(a + 0x120, g.materials.len() as u8);
    if let Some(b) = bvh {
        let bp = w.alloc(128, 16);
        let na = w.alloc(16 * b.nodes.len(), 16);
        for (i, (mn, mx, x, y)) in b.nodes.iter().enumerate() {
            let o = na + 16 * i as u64;
            for k in 0..3 {
                w.u16(o + 2 * k as u64, mn[k] as u16);
                w.u16(o + 6 + 2 * k as u64, mx[k] as u16);
            }
            w.u16(o + 12, *x);
            w.u16(o + 14, *y);
        }
        let ta = w.alloc(16 * b.trees.len(), 16);
        for (i, (mn, mx, s, e)) in b.trees.iter().enumerate() {
            let o = ta + 16 * i as u64;
            for k in 0..3 {
                w.u16(o + 2 * k as u64, mn[k] as u16);
                w.u16(o + 6 + 2 * k as u64, mx[k] as u16);
            }
            w.u16(o + 12, *s);
            w.u16(o + 14, *e);
        }
        w.u64(bp, na);
        w.u32(bp + 8, b.nodes.len() as u32);
        w.u32(bp + 12, b.nodes.len() as u32);
        let qinv = Vec3::ONE / g.quantum;
        w.v3w(bp + 0x20, g.bmin, W_MARK);
        w.v3w(bp + 0x30, g.bmax, W_MARK);
        w.v3w(bp + 0x40, g.center, W_MARK);
        w.v3w(bp + 0x50, qinv, W_MARK);
        w.v3w(bp + 0x60, g.quantum, W_MARK);
        w.u64(bp + 0x70, ta);
        w.u16(bp + 0x78, b.trees.len() as u16);
        w.u16(bp + 0x7A, b.trees.len() as u16);
        w.u64(a + 0x130, bp);
        w.u16(a + 0x140, 0xFFFF);
    }
    let _ = vft::BVH_STRUCT;
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_words_match_vanilla() {
        assert_eq!(material_word(116, 0), 0x74);
        assert_eq!(material_word(120, 0x84), 0x8400_0078);
        assert_eq!(material_word(142, 0x0C), 0x0C00_008E);
        assert_eq!(material_word(116, 0x400), 0x4_0000_0074);
        assert_eq!(material_from_zm_surface(0x7A_8400), Some(0x8400_007A));
        assert_eq!(material_from_zm_surface(0x8E_0C00), Some(0x0C00_008E));
        assert_eq!(material_from_zm_surface(0), None);
    }

    #[test]
    fn box_geometry_rules() {
        let inp = ColInput::aabb_box(Vec3::new(-1.0, -2.0, -0.5), Vec3::new(1.0, 2.0, 0.5), material_word(116, 0));
        let g = GeomBound::build(&inp, Vec3::new(0.0, 0.0, 0.3)).unwrap();
        assert_eq!(g.tris.len(), 12);
        assert_eq!(g.verts.len(), 8);
        assert!((g.margin - 0.04).abs() < 1e-6 && (g.shrink - 0.04).abs() < 1e-6);
        assert!((g.volume - 8.0).abs() < 1e-3, "{}", g.volume);
        // box = AABB +- 0.04 (local), quantum = half / 32767
        assert!((g.bmax.x - 1.04).abs() < 1e-5 && (g.bmin.z - (-0.84)).abs() < 1e-5, "{:?}", g.bmin);
        assert!((g.quantum.y - 2.04 / 32767.0).abs() < 1e-9);
        assert!(g.edges.iter().all(|e| e.iter().all(|&x| x != 0xFFFF)));
        // box corner shrinks by 0.04 * sqrt 3
        let s0 = g.center + Vec3::new(g.shrunk_q[0][0] as f32, g.shrunk_q[0][1] as f32, g.shrunk_q[0][2] as f32) * g.quantum;
        assert!((s0.distance(g.verts[0]) - 0.04 * 3f32.sqrt()).abs() < 1e-3, "{}", s0.distance(g.verts[0]));
        // octants of a box: one corner each
        assert!(g.octants.as_ref().unwrap().iter().all(|o| o.len() == 1));
    }

    #[test]
    fn thin_glass_uses_thin_margin() {
        // two parallel sheets 8 mm apart (ZModeler/vanilla side window layout)
        let (mn, mx) = (Vec3::new(0.0, -0.4, -0.25), Vec3::new(0.008, 0.4, 0.25));
        let inp = ColInput::aabb_box(mn, mx, default_material("window_lf"));
        let g = GeomBound::build(&inp, Vec3::ZERO).unwrap();
        assert!((g.margin - 0.025).abs() < 1e-6);
        assert!(g.shrink < 0.008, "{}", g.shrink);
        assert_eq!(g.materials, vec![0x8400_0078]);
    }

    #[test]
    fn big_mesh_becomes_bvh() {
        // a 16 x 16 grid sheet (450 triangles)
        let n = 16;
        let mut inp = ColInput::default();
        for y in 0..=n {
            for x in 0..=n {
                inp.verts.push(Vec3::new(x as f32 * 0.1, y as f32 * 0.1, ((x * y) % 3) as f32 * 0.01));
            }
        }
        for y in 0..n {
            for x in 0..n {
                let i = (y * (n + 1) + x) as u32;
                inp.tris.push([i, i + 1, i + n as u32 + 2]);
                inp.tris.push([i, i + n as u32 + 2, i + n as u32 + 1]);
            }
        }
        inp.mats = vec![material_word(116, 0); inp.tris.len()];
        let g = GeomBound::build(&inp, Vec3::ZERO).unwrap();
        let b = g.bvh.as_ref().unwrap();
        assert!(g.octants.is_none() && g.shrunk_q.is_empty());
        let leaves: Vec<_> = b.nodes.iter().filter(|n| n.3 > 0).collect();
        assert!(leaves.iter().all(|l| (1..=4).contains(&l.3)));
        let mut next = 0u16;
        for l in &leaves {
            assert_eq!(l.2, next);
            next += l.3;
        }
        assert_eq!(next as usize, g.tris.len());
        assert_eq!(b.trees.last().unwrap().3 as usize, b.nodes.len());
        assert!(b.trees.iter().all(|t| t.3 - t.2 <= 128));
    }
}
