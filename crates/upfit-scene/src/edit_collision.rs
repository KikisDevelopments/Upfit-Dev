//! Collision (`[COL]`) editing: per-face surface materials, inner-face detection,
//! convex-hull / decimated-shell generation of a part's collision mesh, and the undoable
//! "add a collision mesh node" edit.
//!
//! Data model: a `[COL]` mesh is an ordinary scene node + mesh (ZModeler compound
//! slot mask 32, name `... [COL]`); its per-triangle surface lives in node property
//! [`COL_SURFACE_PROP`] as a run-length list `count:hex` of 32-bit *surface words* in the
//! ZModeler face `aux` layout `flags_hi << 24 | id << 16 | flags_lo << 8` (ZModeler itself only
//! writes `id` and `flags_lo`; the top byte is Upfit's extension for the high flag byte, e.g.
//! NO_RAGDOLL, so every vanilla material record is expressible). Surface edits are plain
//! [`SceneEdit::SetNodeProp`]s (undo + journal for free); a generated collision mesh is a
//! [`CollisionEdit::AddMeshNode`] (node + mesh appended at the end, pure inverse).
//!
//! Material ids/names: Sollumz `ybn/collision_materials.py` (read-only reference) cross-checked
//! with the vanilla corpus records; flag bits: CodeWalker `EBoundMaterialFlags`.

use std::collections::{BTreeMap, HashMap};

use glam::{Mat4, Vec3};

use crate::edit::{EditError, SceneEdit};
use crate::{LodSlot, Mesh, Node, NodeKind, Scene, SubMesh};

/// Node property with the per-triangle surface words (same key the z3d importer writes).
pub const COL_SURFACE_PROP: &str = "upfit.col_surfaces";
/// Node property marking a generated collision mesh (`hull` / `shell`).
pub const COL_GENERATED_PROP: &str = "upfit.col_generated";

/// Vanilla geometry-bound ceilings (no vanilla Geometry child exceeds them; above,
/// the exporter writes a BVH).
pub const MAX_GEOMETRY_VERTS: usize = 224;
pub const MAX_GEOMETRY_POLYS: usize = 254;

/// Material flag bits (CodeWalker `EBoundMaterialFlags`).
pub mod flags {
    pub const STAIRS: u16 = 1;
    pub const NOT_CLIMBABLE: u16 = 1 << 1;
    pub const SEE_THROUGH: u16 = 1 << 2;
    pub const SHOOT_THROUGH: u16 = 1 << 3;
    pub const NOT_COVER: u16 = 1 << 4;
    pub const WALKABLE_PATH: u16 = 1 << 5;
    pub const NO_CAM_COLLISION: u16 = 1 << 6;
    pub const SHOOT_THROUGH_FX: u16 = 1 << 7;
    pub const NO_DECAL: u16 = 1 << 8;
    pub const NO_NAVMESH: u16 = 1 << 9;
    pub const NO_RAGDOLL: u16 = 1 << 10;
    pub const VEHICLE_WHEEL: u16 = 1 << 11;
    pub const NO_PTFX: u16 = 1 << 12;
    pub const TOO_STEEP_FOR_PLAYER: u16 = 1 << 13;
    pub const NO_NETWORK_SPAWN: u16 = 1 << 14;
    pub const NO_CAM_COLLISION_ALLOW_CLIPPING: u16 = 1 << 15;
    pub const NAMES: [(u16, &str); 16] = [
        (STAIRS, "STAIRS"),
        (NOT_CLIMBABLE, "NOT_CLIMBABLE"),
        (SEE_THROUGH, "SEE_THROUGH"),
        (SHOOT_THROUGH, "SHOOT_THROUGH"),
        (NOT_COVER, "NOT_COVER"),
        (WALKABLE_PATH, "WALKABLE_PATH"),
        (NO_CAM_COLLISION, "NO_CAM_COLLISION"),
        (SHOOT_THROUGH_FX, "SHOOT_THROUGH_FX"),
        (NO_DECAL, "NO_DECAL"),
        (NO_NAVMESH, "NO_NAVMESH"),
        (NO_RAGDOLL, "NO_RAGDOLL"),
        (VEHICLE_WHEEL, "VEHICLE_WHEEL"),
        (NO_PTFX, "NO_PTFX"),
        (TOO_STEEP_FOR_PLAYER, "TOO_STEEP_FOR_PLAYER"),
        (NO_NETWORK_SPAWN, "NO_NETWORK_SPAWN"),
        (NO_CAM_COLLISION_ALLOW_CLIPPING, "NO_CAM_COLLISION_ALLOW_CLIPPING"),
    ];
}

/// A collision surface: GTA material id + 16 flag bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Surface {
    pub id: u8,
    pub flags: u16,
}

impl Surface {
    pub const fn new(id: u8, flags: u16) -> Self {
        Surface { id, flags }
    }
    /// Surface word (ZModeler `aux` layout + high flag byte in bits 24..31).
    pub fn word(self) -> u32 {
        ((self.flags as u32 >> 8) << 24) | (self.id as u32) << 16 | (self.flags as u32 & 0xFF) << 8
    }
    /// None for id 0 (ZModeler: "no surface set").
    pub fn from_word(w: u32) -> Option<Surface> {
        let id = ((w >> 16) & 0xFF) as u8;
        (id != 0).then(|| Surface { id, flags: (((w >> 24) & 0xFF) << 8 | ((w >> 8) & 0xFF)) as u16 })
    }
    /// 8-byte `phMaterialMgr` record word: `id | flags_lo << 24 | flags_hi << 32`.
    pub fn record(self) -> u64 {
        self.id as u64 | (((self.flags & 0xFF) as u64) << 24) | (((self.flags >> 8) as u64) << 32)
    }
    pub fn name(self) -> &'static str {
        material_name(self.id).unwrap_or("?")
    }
    pub fn flag_names(self) -> Vec<&'static str> {
        flags::NAMES.iter().filter(|(b, _)| self.flags & b != 0).map(|(_, n)| *n).collect()
    }
    pub fn is_glass(self) -> bool {
        (120..=123).contains(&self.id)
    }
    pub fn label(self) -> String {
        let f = self.flag_names();
        if f.is_empty() {
            format!("{} {}", self.id, self.name())
        } else {
            format!("{} {} + {}", self.id, self.name(), f.join("|"))
        }
    }
}

/// Vehicle collision materials offered by the editor: (surface with the vanilla flags, note).
/// Ids/names: Sollumz `collision_materials.py`; flags + usage: vanilla corpus.
pub const VEHICLE_SURFACES: &[(Surface, &str)] = &[
    (Surface::new(116, 0), "body panels (vanilla 20,794 records)"),
    (Surface::new(116, flags::NOT_CLIMBABLE), "body, not climbable (632)"),
    (Surface::new(116, flags::NO_RAGDOLL), "body, no ragdoll (96)"),
    (Surface::new(117, 0), "bumpers / trim plastic (606)"),
    (Surface::new(118, 0), "soft top"),
    (Surface::new(119, 0), "soft top, clear"),
    (Surface::new(120, flags::SEE_THROUGH | flags::SHOOT_THROUGH_FX), "side windows (5,622)"),
    (Surface::new(121, flags::SEE_THROUGH | flags::SHOOT_THROUGH_FX), "rear screen (1,056)"),
    (Surface::new(122, flags::SEE_THROUGH | flags::SHOOT_THROUGH_FX), "windscreen (2,164)"),
    (Surface::new(123, flags::SEE_THROUGH), "bulletproof glass (486)"),
    (Surface::new(124, 0), "opaque glass"),
    (Surface::new(142, flags::SEE_THROUGH | flags::SHOOT_THROUGH), "inner faces / cabin void (4,274)"),
    (Surface::new(172, 0), "engine"),
    (Surface::new(93, 0), "rubber (tyres, seals)"),
];

/// Sollumz name of a material id (the vehicle-relevant subset; others None).
pub fn material_name(id: u8) -> Option<&'static str> {
    Some(match id {
        0 => "DEFAULT",
        55 => "METAL_SOLID_SMALL",
        86 => "PLASTIC",
        93 => "RUBBER",
        94 => "RUBBER_HOLLOW",
        116 => "CAR_METAL",
        117 => "CAR_PLASTIC",
        118 => "CAR_SOFTTOP",
        119 => "CAR_SOFTTOP_CLEAR",
        120 => "CAR_GLASS_WEAK",
        121 => "CAR_GLASS_MEDIUM",
        122 => "CAR_GLASS_STRONG",
        123 => "CAR_GLASS_BULLETPROOF",
        124 => "CAR_GLASS_OPAQUE",
        142 => "PHYS_CAR_VOID",
        172 => "CAR_ENGINE",
        _ => return None,
    })
}

/// Vanilla default surface of a part with no source surface: windscreen 122, windscreen_r 121,
/// side windows 120 (glass flags), everything else 116.
pub fn default_surface(part: &str) -> Surface {
    let p = part.to_ascii_lowercase();
    let glass = flags::SEE_THROUGH | flags::SHOOT_THROUGH_FX;
    if p == "windscreen" {
        Surface::new(122, glass)
    } else if p == "windscreen_r" {
        Surface::new(121, glass)
    } else if p.starts_with("window_") {
        Surface::new(120, glass)
    } else {
        Surface::new(116, 0)
    }
}

/// Run-length `count:hex,...` (same encoding as the z3d importer).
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

pub fn decode_runs(s: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for part in s.split(',').filter(|p| !p.is_empty()) {
        let (n, h) = part.split_once(':')?;
        let n: usize = n.trim().parse().ok()?;
        let h = u32::from_str_radix(h.trim(), 16).ok()?;
        out.extend(std::iter::repeat_n(h, n));
    }
    Some(out)
}

/// Is this node a collision mesh (`[COL]` name or compound slot mask 32, with geometry).
pub fn is_col_node(n: &Node) -> bool {
    n.mesh.is_some() && (n.name.to_ascii_lowercase().contains("[col]") || n.lod.is_some_and(|l| l.mask == 32))
}

/// Per-triangle surface words of a collision node; missing/short lists pad with 0 ("no surface"
/// -> the exporter uses the part default).
pub fn node_surface_words(s: &Scene, node: usize) -> Vec<u32> {
    let n = &s.nodes[node];
    let tris = n.mesh.map(|m| s.meshes[m].triangle_count()).unwrap_or(0);
    let mut v = n.props.iter().rev().find(|(k, _)| k == COL_SURFACE_PROP).and_then(|(_, v)| decode_runs(v)).unwrap_or_default();
    v.resize(tris, 0);
    v
}

/// Effective surface per triangle (source word, else the part default).
pub fn node_surfaces(s: &Scene, node: usize, part: &str) -> Vec<Surface> {
    let def = default_surface(part);
    node_surface_words(s, node).into_iter().map(|w| Surface::from_word(w).unwrap_or(def)).collect()
}

/// Edit: set `faces` of collision node `node` to `surface` (one undoable SetNodeProp). None when
/// nothing changes.
pub fn set_face_surfaces(s: &Scene, node: usize, faces: impl IntoIterator<Item = u32>, surface: Surface) -> Option<SceneEdit> {
    let n = s.nodes.get(node)?;
    n.mesh?;
    let from = n.props.iter().rev().find(|(k, _)| k == COL_SURFACE_PROP).map(|(_, v)| v.clone());
    let mut words = node_surface_words(s, node);
    let w = surface.word();
    let mut changed = false;
    for f in faces {
        if let Some(x) = words.get_mut(f as usize) {
            if *x != w {
                *x = w;
                changed = true;
            }
        }
    }
    if !changed {
        return None;
    }
    Some(SceneEdit::SetNodeProp { node, key: COL_SURFACE_PROP.into(), from, to: Some(encode_runs(&words)) })
}

/// Faces of a collision node with this material id (any flags).
pub fn faces_with_id(s: &Scene, node: usize, part: &str, id: u8) -> Vec<u32> {
    node_surfaces(s, node, part).iter().enumerate().filter(|(_, x)| x.id == id).map(|(i, _)| i as u32).collect()
}

fn ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let t0 = o - a;
    let u = t0.dot(p) * inv;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    let q = t0.cross(e1);
    let v = d.dot(q) * inv;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

/// Inner faces of a collision mesh: faces whose front side looks at other faces of the same mesh
/// (a ray from the centroid along the face normal - outward winding, as vanilla - hits the mesh
/// again). Vanilla gives such faces 142 PHYS_CAR_VOID (chassis 1,584 / 5,812 bounds).
pub fn inner_faces(m: &Mesh) -> Vec<u32> {
    let p: Vec<Vec3> = m.positions.iter().map(|v| Vec3::from(*v)).collect();
    let tris: Vec<[usize; 3]> = m.indices.chunks_exact(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in &p {
        mn = mn.min(*v);
        mx = mx.max(*v);
    }
    let eps = ((mx - mn).length() * 1e-4).max(1e-5);
    // orientation guard: a mesh whose signed volume is negative has inward winding in this
    // space (mirrored sources) - use the opposite normals
    let c0 = (mn + mx) * 0.5;
    let vol: f32 = tris.iter().map(|t| (p[t[0]] - c0).dot((p[t[1]] - c0).cross(p[t[2]] - c0))).sum();
    let sign = if vol < 0.0 { -1.0 } else { 1.0 };
    let mut out = Vec::new();
    for (fi, t) in tris.iter().enumerate() {
        let (a, b, c) = (p[t[0]], p[t[1]], p[t[2]]);
        let n = (b - a).cross(c - a) * sign;
        if n.length() < 1e-12 {
            continue;
        }
        let n = n.normalize();
        let o = (a + b + c) / 3.0 + n * eps;
        let hit = tris.iter().enumerate().any(|(gi, u)| gi != fi && ray_tri(o, n, p[u[0]], p[u[1]], p[u[2]]).is_some());
        if hit {
            out.push(fi as u32);
        }
    }
    out
}

// ------------------------------------------------------------------------------- generation

/// Convex hull of a point set (incremental hull with horizon stitching; outward winding).
/// Returns (vertices, triangles) or None for degenerate (flat / < 4 distinct points) input.
pub fn convex_hull(points: &[Vec3]) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let pts: Vec<Vec3> = points.to_vec();
    if pts.len() < 4 {
        return None;
    }
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in &pts {
        mn = mn.min(*v);
        mx = mx.max(*v);
    }
    let scale = (mx - mn).length().max(1e-6);
    let eps = scale * 1e-6;
    // initial tetrahedron: two extreme points, the farthest from their line, the farthest from
    // that plane
    let i0 = (0..pts.len()).min_by(|&a, &b| pts[a].x.partial_cmp(&pts[b].x).unwrap())?;
    let i1 = (0..pts.len()).max_by(|&a, &b| (pts[a] - pts[i0]).length_squared().partial_cmp(&(pts[b] - pts[i0]).length_squared()).unwrap())?;
    let dir = (pts[i1] - pts[i0]).normalize_or_zero();
    let line_d = |p: Vec3| {
        let v = p - pts[i0];
        (v - dir * v.dot(dir)).length()
    };
    let i2 = (0..pts.len()).max_by(|&a, &b| line_d(pts[a]).partial_cmp(&line_d(pts[b])).unwrap())?;
    if line_d(pts[i2]) < eps * 10.0 {
        return None;
    }
    let nrm = (pts[i1] - pts[i0]).cross(pts[i2] - pts[i0]).normalize();
    let i3 = (0..pts.len()).max_by(|&a, &b| (pts[a] - pts[i0]).dot(nrm).abs().partial_cmp(&(pts[b] - pts[i0]).dot(nrm).abs()).unwrap())?;
    if (pts[i3] - pts[i0]).dot(nrm).abs() < eps * 10.0 {
        return None;
    }
    let mut faces: Vec<[usize; 3]> = Vec::new();
    let centroid = (pts[i0] + pts[i1] + pts[i2] + pts[i3]) / 4.0;
    let add = |faces: &mut Vec<[usize; 3]>, a: usize, b: usize, c: usize| {
        let n = (pts[b] - pts[a]).cross(pts[c] - pts[a]);
        if n.dot(pts[a] - centroid) < 0.0 {
            faces.push([a, c, b]);
        } else {
            faces.push([a, b, c]);
        }
    };
    add(&mut faces, i0, i1, i2);
    add(&mut faces, i0, i1, i3);
    add(&mut faces, i0, i2, i3);
    add(&mut faces, i1, i2, i3);
    let plane = |f: &[usize; 3]| {
        let n = (pts[f[1]] - pts[f[0]]).cross(pts[f[2]] - pts[f[0]]);
        let l = n.length();
        if l < 1e-20 {
            (Vec3::ZERO, 0.0)
        } else {
            let n = n / l;
            (n, n.dot(pts[f[0]]))
        }
    };
    let mut planes: Vec<(Vec3, f32)> = faces.iter().map(plane).collect();
    // process points farthest-first (fewer temporary faces)
    let mut order: Vec<usize> = (0..pts.len()).filter(|&i| ![i0, i1, i2, i3].contains(&i)).collect();
    order.sort_by(|&a, &b| (pts[b] - centroid).length_squared().partial_cmp(&(pts[a] - centroid).length_squared()).unwrap());
    for pi in order {
        let p = pts[pi];
        let visible: Vec<usize> = (0..faces.len()).filter(|&f| planes[f].0.dot(p) - planes[f].1 > eps).collect();
        if visible.is_empty() {
            continue;
        }
        let mut edges: HashMap<(usize, usize), usize> = HashMap::new();
        for &f in &visible {
            let t = faces[f];
            for k in 0..3 {
                *edges.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
            }
        }
        let mut horizon: Vec<(usize, usize)> = edges.keys().copied().filter(|&(a, b)| !edges.contains_key(&(b, a))).collect();
        horizon.sort();
        let vis: std::collections::HashSet<usize> = visible.iter().copied().collect();
        let mut nf = Vec::with_capacity(faces.len());
        let mut np = Vec::with_capacity(faces.len());
        for (i, f) in faces.iter().enumerate() {
            if !vis.contains(&i) {
                nf.push(*f);
                np.push(planes[i]);
            }
        }
        for (a, b) in horizon {
            let f = [a, b, pi];
            np.push(plane(&f));
            nf.push(f);
        }
        faces = nf;
        planes = np;
    }
    // compact vertices
    let mut map: BTreeMap<usize, u32> = BTreeMap::new();
    let mut verts = Vec::new();
    let mut tris = Vec::with_capacity(faces.len());
    for f in &faces {
        let mut t = [0u32; 3];
        for k in 0..3 {
            t[k] = *map.entry(f[k]).or_insert_with(|| {
                verts.push(pts[f[k]]);
                (verts.len() - 1) as u32
            });
        }
        tris.push(t);
    }
    Some((verts, tris))
}

/// Vertex clustering: representative per grid cell (the point farthest from `center`, so a hull
/// of the representatives stays close to the original outline).
pub fn cluster_points(points: &[Vec3], cell: f32, center: Vec3) -> Vec<Vec3> {
    let mut best: HashMap<[i64; 3], Vec3> = HashMap::new();
    for &p in points {
        let k = [(p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64];
        best.entry(k)
            .and_modify(|q| {
                if (p - center).length_squared() > (*q - center).length_squared() {
                    *q = p;
                }
            })
            .or_insert(p);
    }
    let mut v: Vec<([i64; 3], Vec3)> = best.into_iter().collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

/// Decimated shell: vertex clustering of a triangle mesh (cell size `cell`), degenerate and
/// duplicate triangles dropped. Keeps the open/concave shape the hull fills in.
pub fn decimate(points: &[Vec3], tris: &[[u32; 3]], cell: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut key_of: HashMap<[i64; 3], u32> = HashMap::new();
    let mut sum: Vec<(Vec3, u32)> = Vec::new();
    let remap: Vec<u32> = points
        .iter()
        .map(|p| {
            let k = [(p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64];
            let i = *key_of.entry(k).or_insert_with(|| {
                sum.push((Vec3::ZERO, 0));
                (sum.len() - 1) as u32
            });
            sum[i as usize].0 += *p;
            sum[i as usize].1 += 1;
            i
        })
        .collect();
    let reps: Vec<Vec3> = sum.iter().map(|(s, n)| *s / *n as f32).collect();
    let mut seen = std::collections::HashSet::new();
    let mut out_t = Vec::new();
    for t in tris {
        let r = [remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]];
        if r[0] == r[1] || r[1] == r[2] || r[0] == r[2] {
            continue;
        }
        let (a, b, c) = (reps[r[0] as usize], reps[r[1] as usize], reps[r[2] as usize]);
        if (b - a).cross(c - a).length() < 1e-10 {
            continue;
        }
        let mut k = r;
        k.sort();
        if seen.insert(k) {
            out_t.push(r);
        }
    }
    let mut map: HashMap<u32, u32> = HashMap::new();
    let mut verts = Vec::new();
    for t in out_t.iter_mut() {
        for x in t.iter_mut() {
            *x = *map.entry(*x).or_insert_with(|| {
                verts.push(reps[*x as usize]);
                (verts.len() - 1) as u32
            });
        }
    }
    (verts, out_t)
}

/// How a collision mesh is generated from a part's render mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenMode {
    /// Convex hull of the (clustered) render vertices: closed and solid, vanilla-like for flat
    /// panels (doors, bonnet, boot, bumpers).
    Hull,
    /// Decimated render mesh (vertex clustering): follows concave parts (wings, arches).
    Shell,
}

impl GenMode {
    pub fn as_str(self) -> &'static str {
        match self {
            GenMode::Hull => "hull",
            GenMode::Shell => "shell",
        }
    }
    pub fn parse(s: &str) -> Option<GenMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hull" | "convex" => Some(GenMode::Hull),
            "shell" | "decimate" | "decimated" => Some(GenMode::Shell),
            _ => None,
        }
    }
}

/// Generate collision geometry for points/triangles (any space) within `max_tris` triangles
/// (vanilla geometry ceiling 254; part medians are 20-68). Coarsens the cluster
/// grid until the budget holds.
pub fn generate(points: &[Vec3], tris: &[[u32; 3]], mode: GenMode, max_tris: usize) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    if points.len() < 4 {
        return None;
    }
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in points {
        mn = mn.min(*v);
        mx = mx.max(*v);
    }
    let center = (mn + mx) * 0.5;
    let diag = (mx - mn).length().max(1e-4);
    let max_tris = max_tris.clamp(12, MAX_GEOMETRY_POLYS);
    let mut cell = diag / 64.0;
    let mut last = None;
    for _ in 0..24 {
        let r = match mode {
            GenMode::Hull => convex_hull(&cluster_points(points, cell, center)),
            GenMode::Shell => Some(decimate(points, tris, cell)).filter(|(v, t)| v.len() >= 3 && !t.is_empty()),
        };
        if let Some((v, t)) = r {
            if t.len() <= max_tris && v.len() <= MAX_GEOMETRY_VERTS {
                return Some((v, t));
            }
            last = Some((v, t));
        }
        cell *= 1.35;
    }
    last.filter(|(v, t)| t.len() <= MAX_GEOMETRY_POLYS && v.len() <= MAX_GEOMETRY_VERTS)
}

/// Undoable add/remove of a collision mesh node. The node and its mesh are appended at the end
/// of the scene's node/mesh lists (existing indices stay stable) and linked under `parent` at
/// child position `pos`; the remove is the exact inverse (only the last node/mesh).
#[derive(Debug, Clone)]
pub enum CollisionEdit {
    AddMeshNode { node_index: usize, parent: usize, pos: usize, node: Box<Node>, mesh_index: usize, mesh: Box<Mesh> },
    RemoveMeshNode { node_index: usize, parent: usize, pos: usize, node: Box<Node>, mesh_index: usize, mesh: Box<Mesh> },
}

fn err<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

impl CollisionEdit {
    pub fn invert(&self) -> CollisionEdit {
        match self.clone() {
            CollisionEdit::AddMeshNode { node_index, parent, pos, node, mesh_index, mesh } => CollisionEdit::RemoveMeshNode { node_index, parent, pos, node, mesh_index, mesh },
            CollisionEdit::RemoveMeshNode { node_index, parent, pos, node, mesh_index, mesh } => CollisionEdit::AddMeshNode { node_index, parent, pos, node, mesh_index, mesh },
        }
    }
    pub fn label(&self) -> String {
        match self {
            CollisionEdit::AddMeshNode { node, .. } => format!("Add {}", node.name),
            CollisionEdit::RemoveMeshNode { node, .. } => format!("Remove {}", node.name),
        }
    }
    /// Old -> new node index map (appended node: identity; removed last node: None).
    pub fn remap(&self, n_before: usize) -> Vec<Option<usize>> {
        match self {
            CollisionEdit::AddMeshNode { .. } => (0..n_before).map(Some).collect(),
            CollisionEdit::RemoveMeshNode { node_index, .. } => (0..n_before).map(|i| (i != *node_index).then_some(i)).collect(),
        }
    }
    pub fn apply(&self, s: &mut Scene) -> Result<(), EditError> {
        match self {
            CollisionEdit::AddMeshNode { node_index, parent, pos, node, mesh_index, mesh } => {
                if *node_index != s.nodes.len() || *mesh_index != s.meshes.len() {
                    return err(format!("add {}: expected node/mesh {node_index}/{mesh_index}, scene has {}/{}", node.name, s.nodes.len(), s.meshes.len()));
                }
                if *parent >= s.nodes.len() || *pos > s.nodes[*parent].children.len() {
                    return err(format!("add {}: parent {parent} / position {pos} out of range", node.name));
                }
                if mesh.submeshes.iter().any(|sm| sm.material >= s.materials.len()) {
                    return err(format!("add {}: mesh material out of range", node.name));
                }
                s.meshes.push((**mesh).clone());
                let mut n = (**node).clone();
                n.parent = Some(*parent);
                n.children.clear();
                n.mesh = Some(*mesh_index);
                s.nodes.push(n);
                s.nodes[*parent].children.insert(*pos, *node_index);
            }
            CollisionEdit::RemoveMeshNode { node_index, parent, pos, node, mesh_index, .. } => {
                if *node_index + 1 != s.nodes.len() || *mesh_index + 1 != s.meshes.len() {
                    return err(format!("remove {}: only the last node/mesh can be removed (nodes/meshes were added after it)", node.name));
                }
                let cur = &s.nodes[*node_index];
                if cur.name != node.name || cur.mesh != Some(*mesh_index) || !cur.children.is_empty() || cur.parent != Some(*parent) {
                    return err(format!("remove {}: node differs from the recorded one", node.name));
                }
                if s.nodes[*parent].children.get(*pos) != Some(node_index) {
                    return err(format!("remove {}: not at the recorded child position", node.name));
                }
                s.nodes[*parent].children.remove(*pos);
                s.nodes.pop();
                s.meshes.pop();
            }
        }
        Ok(())
    }
}

/// Build the "add generated collision mesh" edit for a part: `verts`/`tris` in the parent
/// node's local space (the exporter places `[COL]` meshes with the parent's world transform),
/// every triangle gets `surface`.
pub fn add_col_mesh_edit(s: &Scene, parent: usize, part: &str, verts: &[Vec3], tris: &[[u32; 3]], surface: Surface, mode: GenMode) -> Option<SceneEdit> {
    if tris.is_empty() || parent >= s.nodes.len() || s.materials.is_empty() {
        return None;
    }
    // material: the one existing collision meshes use (ZModeler's COL material), else 0
    let material = s.nodes.iter().filter(|n| is_col_node(n)).find_map(|n| s.meshes[n.mesh?].submeshes.first().map(|m| m.material)).unwrap_or(0);
    let name = format!("{part} [COL]");
    let mesh = Mesh {
        name: name.clone(),
        positions: verts.iter().map(|v| v.to_array()).collect(),
        normals: None,
        tangents: None,
        uvs: Vec::new(),
        colors: Vec::new(),
        indices: tris.iter().flat_map(|t| t.iter().copied()).collect(),
        submeshes: vec![SubMesh { material, start: 0, count: (tris.len() * 3) as u32 }],
        source_id: None,
    };
    let mut node = Node::new(name, NodeKind::Mesh);
    node.lod = Some(LodSlot::from_mask(32));
    node.local = Mat4::IDENTITY;
    node.props.push((COL_SURFACE_PROP.into(), encode_runs(&vec![surface.word(); tris.len()])));
    node.props.push((COL_GENERATED_PROP.into(), mode.as_str().into()));
    let pos = s.nodes[parent].children.len();
    Some(SceneEdit::Collision(Box::new(CollisionEdit::AddMeshNode { node_index: s.nodes.len(), parent, pos, node: Box::new(node), mesh_index: s.meshes.len(), mesh: Box::new(mesh) })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_words() {
        // ZModeler words (reference.z3d) and the vanilla record words
        assert_eq!(Surface::from_word(0x740000), Some(Surface::new(116, 0)));
        assert_eq!(Surface::from_word(0x8E0C00).unwrap().record(), 0x0C00008E);
        assert_eq!(Surface::from_word(0x788400).unwrap().record(), 0x84000078);
        let nr = Surface::new(116, flags::NO_RAGDOLL);
        assert_eq!(nr.record(), 0x4_0000_0074);
        assert_eq!(Surface::from_word(nr.word()), Some(nr));
        assert_eq!(Surface::from_word(0), None);
        assert_eq!(decode_runs(&encode_runs(&[1, 1, 2, 3, 3, 3])).unwrap(), vec![1, 1, 2, 3, 3, 3]);
        assert_eq!(Surface::new(142, 0x0C).label(), "142 PHYS_CAR_VOID + SEE_THROUGH|SHOOT_THROUGH");
    }

    fn cube() -> Vec<Vec3> {
        (0..8).map(|i| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32)).collect()
    }

    #[test]
    fn hull_of_cube_with_inner_points() {
        let mut pts = cube();
        pts.extend([Vec3::splat(0.5), Vec3::new(0.2, 0.3, 0.4), Vec3::new(0.5, 0.5, 1.0)]);
        let (v, t) = convex_hull(&pts).unwrap();
        assert!(v.len() >= 8 && v.len() <= 9, "{}", v.len());
        let mut e: HashMap<(u32, u32), i32> = HashMap::new();
        for x in &t {
            for k in 0..3 {
                *e.entry((x[k], x[(k + 1) % 3])).or_default() += 1;
            }
        }
        assert!(e.keys().all(|&(a, b)| e.contains_key(&(b, a))), "closed manifold");
        let vol: f32 = t.iter().map(|x| v[x[0] as usize].dot(v[x[1] as usize].cross(v[x[2] as usize])) / 6.0).sum();
        assert!((vol - 1.0).abs() < 1e-4, "volume {vol}");
    }

    #[test]
    fn inner_faces_of_a_box_with_a_partition() {
        // closed unit cube (outward) + an inner quad at x = 0.5 facing +x: the quad looks at the
        // +x wall -> inner; the walls look outside -> not inner
        let v = cube();
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let mut idx = Vec::new();
        for q in quads {
            idx.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
        let mut pos: Vec<[f32; 3]> = v.iter().map(|x| x.to_array()).collect();
        let b = pos.len() as u32;
        pos.extend([[0.5, 0.1, 0.1], [0.5, 0.9, 0.1], [0.5, 0.9, 0.9], [0.5, 0.1, 0.9]]);
        idx.extend([b, b + 1, b + 2, b, b + 2, b + 3]);
        let m = Mesh { positions: pos, indices: idx, ..Default::default() };
        let inner = inner_faces(&m);
        assert_eq!(inner, vec![12, 13], "the partition only");
    }

    #[test]
    fn generate_respects_budget() {
        let mut pts = Vec::new();
        for i in 0..40 {
            for j in 0..40 {
                let (a, b) = (i as f32 / 40.0 * std::f32::consts::TAU, j as f32 / 39.0 * std::f32::consts::PI);
                pts.push(Vec3::new(a.cos() * b.sin(), a.sin() * b.sin(), b.cos()) * 0.8);
            }
        }
        let (v, t) = generate(&pts, &[], GenMode::Hull, 64).unwrap();
        assert!(t.len() <= 64 && v.len() >= 6, "{} tris {} verts", t.len(), v.len());
    }

    #[test]
    fn add_and_remove_mesh_node() {
        let mut s = Scene::default();
        s.materials.push(crate::Material::named("m"));
        let root = s.add_node(Node::new("wing_lf", NodeKind::Dummy), None);
        let (v, t) = convex_hull(&cube()).unwrap();
        let before = format!("{:?}", (&s.nodes.len(), &s.meshes.len(), &s.nodes[root].children));
        let e = add_col_mesh_edit(&s, root, "wing_lf", &v, &t, default_surface("wing_lf"), GenMode::Hull).unwrap();
        e.apply(&mut s).unwrap();
        assert_eq!(s.nodes.len(), 2);
        assert!(is_col_node(&s.nodes[1]));
        assert_eq!(node_surfaces(&s, 1, "wing_lf").len(), 12);
        let e2 = set_face_surfaces(&s, 1, [0, 1], Surface::new(117, 0)).unwrap();
        e2.apply(&mut s).unwrap();
        assert_eq!(faces_with_id(&s, 1, "wing_lf", 117), vec![0, 1]);
        e2.invert().apply(&mut s).unwrap();
        e.invert().apply(&mut s).unwrap();
        assert_eq!(before, format!("{:?}", (&s.nodes.len(), &s.meshes.len(), &s.nodes[root].children)));
    }
}
