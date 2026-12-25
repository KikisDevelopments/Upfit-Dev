//! Bodies of [`crate::create`] (primitives, hand-built polygons) and the shared ear clipper.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};

use glam::{DVec3, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::{default_surface, encode_runs, is_col_node, CollisionEdit, COL_GENERATED_PROP, COL_SURFACE_PROP};
use upfit_scene::edit_lod::{LodNodeEntry, LodNodesEdit};
use upfit_scene::{LodSlot, Material, Mesh, Node, NodeKind, Scene, SubMesh};

use crate::build::{scene_edit, Channels, Src, WFace, Work, SPLIT_GROUP_PROP};
use crate::copy_impl::Taken;
use crate::create::*;
use crate::{node_mesh, MeshError, OpOutcome, Topology};

fn inv(s: impl Into<String>) -> MeshError {
    MeshError::Invalid(s.into())
}

// ------------------------------------------------------------- ear clipping --

/// Newell normal (not normalised) of a closed loop.
pub(crate) fn newell(pts: &[Vec3]) -> Vec3 {
    let c = pts.iter().copied().sum::<Vec3>() / pts.len().max(1) as f32;
    let mut n = DVec3::ZERO;
    for i in 0..pts.len() {
        let (a, b) = ((pts[i] - c).as_dvec3(), (pts[(i + 1) % pts.len()] - c).as_dvec3());
        n += a.cross(b);
    }
    n.as_vec3()
}

/// Ear clipping of a simple polygon given in 2D, counter-clockwise. None when it gets stuck.
fn ear_clip_2d(p: &[[f64; 2]]) -> Option<Vec<[u32; 3]>> {
    let n = p.len();
    if n < 3 {
        return Some(Vec::new());
    }
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let scale = {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in p {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        ((hi[0] - lo[0]).max(hi[1] - lo[1])).max(1e-12)
    };
    let eps = 1e-12 * scale * scale;
    let inside = |a: [f64; 2], b: [f64; 2], c: [f64; 2], q: [f64; 2]| cross(a, b, q) > -eps && cross(b, c, q) > -eps && cross(c, a, q) > -eps;
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    let mut relax = false;
    while idx.len() > 3 {
        let m = idx.len();
        let mut found = None;
        // only reflex (or flat) corners can sit inside an ear of a simple polygon
        let reflex: Vec<usize> = (0..m).filter(|&i| cross(p[idx[(i + m - 1) % m]], p[idx[i]], p[idx[(i + 1) % m]]) <= eps).map(|i| idx[i]).collect();
        // the ear with the largest smallest angle: nicer triangles
        let mut best = f64::MIN;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (p[ia], p[ib], p[ic]);
            let cr = cross(a, b, c);
            if cr <= eps && !(relax && cr > -eps) {
                continue;
            }
            let blocked = reflex.iter().any(|&j| j != ia && j != ib && j != ic && p[j] != a && p[j] != b && p[j] != c && inside(a, b, c, p[j]));
            if blocked {
                continue;
            }
            let q = min_angle_2d(a, b, c);
            if q > best {
                best = q;
                found = Some(i);
            }
        }
        match found {
            Some(i) => {
                let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
                out.push([ia as u32, ib as u32, ic as u32]);
                idx.remove(i);
                relax = false;
            }
            None if !relax => relax = true,
            None => return None,
        }
    }
    out.push([idx[0] as u32, idx[1] as u32, idx[2] as u32]);
    Some(out)
}

fn min_angle_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let ang = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        let u = [q[0] - p[0], q[1] - p[1]];
        let v = [r[0] - p[0], r[1] - p[1]];
        let d = (u[0] * v[0] + u[1] * v[1]) / (u[0].hypot(u[1]) * v[0].hypot(v[1])).max(1e-30);
        d.clamp(-1.0, 1.0).acos()
    };
    ang(a, b, c).min(ang(b, c, a)).min(ang(c, a, b))
}

/// Triangulate a 3D loop: (triangles, unit normal, used the fan fallback).
pub(crate) fn triangulate_loop(pts: &[Vec3]) -> (Vec<[u32; 3]>, Vec3, bool) {
    let n = pts.len();
    if n < 3 {
        return (Vec::new(), Vec3::Y, false);
    }
    let nrm = newell(pts).normalize_or(Vec3::Y);
    if n == 3 {
        return (vec![[0, 1, 2]], nrm, false);
    }
    let u = nrm.any_orthonormal_vector();
    let v = nrm.cross(u);
    let p2: Vec<[f64; 2]> = pts.iter().map(|p| [p.dot(u) as f64, p.dot(v) as f64]).collect();
    match ear_clip_2d(&p2) {
        Some(t) => (t, nrm, false),
        None => ((1..n as u32 - 1).map(|i| [0, i, i + 1]).collect(), nrm, true),
    }
}

pub fn triangulate(pts: &[Vec3]) -> (Vec<[u32; 3]>, Vec3) {
    let (t, n, _) = triangulate_loop(pts);
    (t, n)
}

// --------------------------------------------------------------- primitives --

struct B {
    pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    uv: Vec<[f32; 2]>,
    idx: Vec<u32>,
    /// split group per vertex (the back side of a two-sided plane = 1)
    grp: Vec<u32>,
    cur_grp: u32,
}

impl B {
    fn new() -> B {
        B { pos: Vec::new(), nrm: Vec::new(), uv: Vec::new(), idx: Vec::new(), grp: Vec::new(), cur_grp: 0 }
    }
    fn v(&mut self, p: Vec3, n: Vec3, uv: [f32; 2]) -> u32 {
        self.pos.push(p);
        self.nrm.push(n.normalize_or(Vec3::Y));
        self.uv.push([uv[0].clamp(0.0, 1.0), uv[1].clamp(0.0, 1.0)]);
        self.grp.push(self.cur_grp);
        (self.pos.len() - 1) as u32
    }
    fn tri(&mut self, a: u32, b: u32, c: u32) {
        let (pa, pb, pc) = (self.pos[a as usize], self.pos[b as usize], self.pos[c as usize]);
        if (pb - pa).cross(pc - pa).length_squared() <= 1e-20 {
            return;
        }
        self.idx.extend([a, b, c]);
    }
    /// Grid on the parallelogram origin + du * s + dv * t (s, t in 0..1), facing du x dv; UV
    /// rect `uv0` + `size` with V running down (dv up = smaller v).
    #[allow(clippy::too_many_arguments)]
    fn grid(&mut self, origin: Vec3, du: Vec3, dv: Vec3, nu: u32, nv: u32, uv0: [f32; 2], size: [f32; 2]) {
        let n = du.cross(dv).normalize_or(Vec3::Y);
        let base = self.pos.len() as u32;
        for j in 0..=nv {
            for i in 0..=nu {
                let (s, t) = (i as f32 / nu as f32, j as f32 / nv as f32);
                self.v(origin + du * s + dv * t, n, [uv0[0] + s * size[0], uv0[1] + (1.0 - t) * size[1]]);
            }
        }
        let w = nu + 1;
        for j in 0..nv {
            for i in 0..nu {
                let a = base + j * w + i;
                let (b, c, d) = (a + 1, a + 1 + w, a + w);
                self.tri(a, b, c);
                self.tri(a, c, d);
            }
        }
    }
    /// Surface of revolution about +Y: `prof` = (radius, y, normal radial, normal y, v) from
    /// top to bottom; UV u = angle, v from the profile, mapped into `uv0` + `size`.
    fn revolve(&mut self, prof: &[(f32, f32, f32, f32, f32)], sides: u32, uv0: [f32; 2], size: [f32; 2]) {
        let base = self.pos.len() as u32;
        let w = sides + 1;
        for &(r, y, nr, ny, v) in prof {
            for j in 0..=sides {
                let a = j as f32 / sides as f32 * TAU;
                let (c, s) = if j == sides { (1.0f32, 0.0f32) } else { (a.cos(), a.sin()) };
                self.v(Vec3::new(r * c, y, r * s), Vec3::new(nr * c, ny, nr * s), [uv0[0] + (j as f32 / sides as f32) * size[0], uv0[1] + v * size[1]]);
            }
        }
        for k in 0..prof.len() as u32 - 1 {
            for j in 0..sides {
                let a = base + k * w + j;
                let (b, c, d) = (a + 1, a + 1 + w, a + w);
                self.tri(a, b, c);
                self.tri(a, c, d);
            }
        }
    }
    /// Flat disc at height `y`, facing +Y (`up`) or -Y; UV disc centre / radius.
    fn disc(&mut self, r: f32, y: f32, sides: u32, up: bool, uc: [f32; 2], ur: f32) {
        let n = if up { Vec3::Y } else { Vec3::NEG_Y };
        let c = self.v(Vec3::new(0.0, y, 0.0), n, uc);
        let ring: Vec<u32> = (0..sides)
            .map(|j| {
                let a = j as f32 / sides as f32 * TAU;
                // mirror U on the bottom so both caps read the right way round from outside
                let su = if up { a.cos() } else { -a.cos() };
                self.v(Vec3::new(r * a.cos(), y, r * a.sin()), n, [uc[0] + ur * su, uc[1] + ur * a.sin()])
            })
            .collect();
        for j in 0..sides as usize {
            let (p, q) = (ring[j], ring[(j + 1) % sides as usize]);
            if up {
                self.tri(c, q, p);
            } else {
                self.tri(c, p, q);
            }
        }
    }
}

fn positive(name: &str, x: f32) -> Result<f32, MeshError> {
    if x.is_finite() && x > 0.0 {
        Ok(x)
    } else {
        Err(inv(format!("{name} must be a positive number of metres (got {x})")))
    }
}

/// UV area of the side of a capped cylinder / cone: the top half; the caps are discs below.
const SIDE_UV: ([f32; 2], [f32; 2]) = ([0.005, 0.005], [0.99, 0.49]);

fn build(shape: &PrimitiveShape) -> Result<B, MeshError> {
    let mut b = B::new();
    match *shape {
        PrimitiveShape::Box { size, segments } => {
            let (sx, sy, sz) = (positive("box width", size.x)?, positive("box height", size.y)?, positive("box depth", size.z)?);
            let [nx, ny, nz] = segments.map(|s| s.clamp(1, 64));
            let (hx, hy, hz) = (sx / 2.0, sy / 2.0, sz / 2.0);
            let cell = |c: u32, r: u32| ([c as f32 / 3.0 + 0.01, r as f32 / 2.0 + 0.01], [1.0 / 3.0 - 0.02, 0.5 - 0.02]);
            let faces = [
                (Vec3::new(hx, -hy, hz), Vec3::new(0.0, 0.0, -sz), Vec3::new(0.0, sy, 0.0), nz, ny, cell(0, 0)),
                (Vec3::new(-hx, -hy, -hz), Vec3::new(0.0, 0.0, sz), Vec3::new(0.0, sy, 0.0), nz, ny, cell(1, 0)),
                (Vec3::new(-hx, hy, hz), Vec3::new(sx, 0.0, 0.0), Vec3::new(0.0, 0.0, -sz), nx, nz, cell(2, 0)),
                (Vec3::new(-hx, -hy, -hz), Vec3::new(sx, 0.0, 0.0), Vec3::new(0.0, 0.0, sz), nx, nz, cell(0, 1)),
                (Vec3::new(-hx, -hy, hz), Vec3::new(sx, 0.0, 0.0), Vec3::new(0.0, sy, 0.0), nx, ny, cell(1, 1)),
                (Vec3::new(hx, -hy, -hz), Vec3::new(-sx, 0.0, 0.0), Vec3::new(0.0, sy, 0.0), nx, ny, cell(2, 1)),
            ];
            for (o, du, dv, nu, nv, (uv0, sz2)) in faces {
                b.grid(o, du, dv, nu, nv, uv0, sz2);
            }
        }
        PrimitiveShape::Plane { size, segments, two_sided } => {
            let (sx, sz) = (positive("plane width", size[0])?, positive("plane depth", size[1])?);
            let [nu, nv] = segments.map(|s| s.clamp(1, 256));
            if two_sided {
                b.grid(Vec3::new(-sx / 2.0, 0.0, sz / 2.0), Vec3::new(sx, 0.0, 0.0), Vec3::new(0.0, 0.0, -sz), nu, nv, [0.005, 0.005], [0.49, 0.99]);
                b.cur_grp = 1;
                b.grid(Vec3::new(sx / 2.0, 0.0, sz / 2.0), Vec3::new(-sx, 0.0, 0.0), Vec3::new(0.0, 0.0, -sz), nu, nv, [0.505, 0.005], [0.49, 0.99]);
                b.cur_grp = 0;
            } else {
                b.grid(Vec3::new(-sx / 2.0, 0.0, sz / 2.0), Vec3::new(sx, 0.0, 0.0), Vec3::new(0.0, 0.0, -sz), nu, nv, [0.005, 0.005], [0.99, 0.99]);
            }
        }
        PrimitiveShape::Cylinder { radius, height, sides, height_segments, caps, centered } => {
            cone_like(&mut b, positive("cylinder radius", radius)?, radius, positive("cylinder height", height)?, sides, height_segments, caps, centered);
        }
        PrimitiveShape::Cone { radius_bottom, radius_top, height, sides, height_segments, caps, centered } => {
            if !(radius_bottom.is_finite() && radius_top.is_finite() && radius_bottom >= 0.0 && radius_top >= 0.0 && radius_bottom.max(radius_top) > 0.0) {
                return Err(inv("cone radii must be >= 0 and at least one > 0"));
            }
            cone_like(&mut b, radius_bottom, radius_top, positive("cone height", height)?, sides, height_segments, caps, centered);
        }
        PrimitiveShape::Sphere { radius, segments, rings } => {
            let r = positive("sphere radius", radius)?;
            let (sides, rings) = (segments.clamp(3, 256), rings.clamp(2, 128));
            let prof: Vec<_> = (0..=rings)
                .map(|k| {
                    let th = PI * k as f32 / rings as f32;
                    let (s, c) = if k == rings { (0.0, -1.0) } else if k == 0 { (0.0, 1.0) } else { (th.sin(), th.cos()) };
                    (r * s, r * c, s, c, k as f32 / rings as f32)
                })
                .collect();
            b.revolve(&prof, sides, [0.005, 0.005], [0.99, 0.99]);
        }
        PrimitiveShape::Capsule { radius, height, sides, rings, height_segments } => {
            let r = positive("capsule radius", radius)?;
            let h = positive("capsule height", height)?;
            if h < 2.0 * r - 1e-6 {
                return Err(inv(format!("capsule height {h} is shorter than its diameter {}", 2.0 * r)));
            }
            let (sides, rings, hs) = (sides.clamp(3, 256), rings.clamp(1, 64), height_segments.clamp(1, 64));
            let l = (h - 2.0 * r).max(0.0);
            let mut prof = Vec::new();
            for k in 0..=rings {
                let th = PI / 2.0 * k as f32 / rings as f32;
                let (s, c) = if k == 0 { (0.0, 1.0) } else if k == rings { (1.0, 0.0) } else { (th.sin(), th.cos()) };
                prof.push((r * s, l / 2.0 + r * c, s, c, 0.0));
            }
            if l > 1e-6 {
                for i in 1..=hs {
                    prof.push((r, l / 2.0 - l * i as f32 / hs as f32, 1.0, 0.0, 0.0));
                }
            }
            for k in 1..=rings {
                let th = PI / 2.0 + PI / 2.0 * k as f32 / rings as f32;
                let (s, c) = if k == rings { (0.0, -1.0) } else { (th.sin(), th.cos()) };
                prof.push((r * s, -l / 2.0 + r * c, s, c, 0.0));
            }
            // v by arc length
            let mut acc = vec![0.0f32; prof.len()];
            for i in 1..prof.len() {
                acc[i] = acc[i - 1] + Vec3::new(prof[i].0 - prof[i - 1].0, prof[i].1 - prof[i - 1].1, 0.0).length();
            }
            let tot = acc[prof.len() - 1].max(1e-9);
            for (p, a) in prof.iter_mut().zip(acc) {
                p.4 = a / tot;
            }
            b.revolve(&prof, sides, [0.005, 0.005], [0.99, 0.99]);
        }
    }
    Ok(b)
}

#[allow(clippy::too_many_arguments)]
fn cone_like(b: &mut B, rb: f32, rt: f32, h: f32, sides: u32, hs: u32, caps: bool, centered: bool) {
    let (sides, hs) = (sides.clamp(3, 256), hs.clamp(1, 64));
    let y0 = if centered { -h / 2.0 } else { 0.0 };
    let y1 = y0 + h;
    let len = (h * h + (rb - rt) * (rb - rt)).sqrt().max(1e-9);
    let (nr, ny) = (h / len, (rb - rt) / len);
    let prof: Vec<_> = (0..=hs)
        .map(|i| {
            let t = i as f32 / hs as f32;
            (rt + (rb - rt) * t, y1 - h * t, nr, ny, t)
        })
        .collect();
    let (uv0, size) = if caps { SIDE_UV } else { ([0.005, 0.005], [0.99, 0.99]) };
    b.revolve(&prof, sides, uv0, size);
    if caps {
        if rt > 0.0 {
            b.disc(rt, y1, sides, true, [0.25, 0.75], 0.24);
        }
        if rb > 0.0 {
            b.disc(rb, y0, sides, false, [0.75, 0.75], 0.24);
        }
    }
}

pub fn primitive_mesh(shape: &PrimitiveShape, uv_channels: u8, vertex_colors: bool, material: usize) -> Result<Mesh, MeshError> {
    Ok(mesh_of(&build(shape)?, shape, uv_channels, vertex_colors, material))
}

fn mesh_of(b: &B, shape: &PrimitiveShape, uv_channels: u8, vertex_colors: bool, material: usize) -> Mesh {
    let n = b.pos.len();
    let ch = uv_channels.clamp(1, 8) as usize;
    Mesh {
        name: shape.kind_name().to_string(),
        positions: b.pos.iter().map(|p| p.to_array()).collect(),
        normals: Some(b.nrm.iter().map(|p| p.to_array()).collect()),
        tangents: None,
        uvs: vec![b.uv.clone(); ch],
        colors: if vertex_colors { vec![vec![[255, 255, 255, 255]; n]] } else { Vec::new() },
        indices: b.idx.clone(),
        submeshes: vec![SubMesh { material, start: 0, count: b.idx.len() as u32 }],
        source_id: None,
    }
}

fn subtree(scene: &Scene, node: usize, out: &mut Vec<usize>) {
    out.push(node);
    for &c in &scene.nodes[node].children {
        subtree(scene, c, out);
    }
}

pub fn default_material(scene: &Scene, parent: Option<usize>) -> Option<usize> {
    if scene.materials.is_empty() {
        return None;
    }
    let count = |nodes: &mut dyn Iterator<Item = usize>| {
        let mut tally: BTreeMap<usize, usize> = BTreeMap::new();
        for i in nodes {
            let n = &scene.nodes[i];
            if is_col_node(n) {
                continue;
            }
            if let Some(m) = n.mesh.and_then(|m| scene.meshes.get(m)) {
                for s in &m.submeshes {
                    if s.material < scene.materials.len() {
                        *tally.entry(s.material).or_default() += s.count as usize / 3;
                    }
                }
            }
        }
        tally.into_iter().max_by_key(|&(m, c)| (c, std::cmp::Reverse(m))).map(|(m, _)| m)
    };
    if let Some(p) = parent.filter(|&p| p < scene.nodes.len()) {
        let mut sub = Vec::new();
        subtree(scene, p, &mut sub);
        if let Some(m) = count(&mut sub.into_iter()) {
            return Some(m);
        }
    }
    count(&mut (0..scene.nodes.len())).or(Some(0))
}

/// Name for a new node: `base` when free, else `base_2`, `base_3`, ... (the copy naming rule's
/// uniqueness test: never a taken raw name, never a taken bone name).
pub(crate) fn fresh_name(scene: &Scene, base: &str) -> String {
    let t = Taken::of(scene);
    if t.free(base, true) {
        return base.to_string();
    }
    (2..).map(|k| format!("{base}_{k}")).find(|c| t.free(c, true)).expect("a free name")
}

fn default_new_material() -> Material {
    let mut m = Material::named("upfit_default");
    m.shader = Some("vehicle_mesh".into());
    m.base_color = Some([0.6, 0.6, 0.6, 1.0]);
    m
}

pub fn add_primitive(scene: &Scene, o: &PrimitiveOptions) -> Result<CreateOutcome, MeshError> {
    if let Some(p) = o.parent {
        if p >= scene.nodes.len() {
            return Err(MeshError::NoNode(p));
        }
    }
    if !o.transform.is_finite() || o.transform.determinant().abs() < 1e-12 {
        return Err(inv("the primitive's transform is not usable (zero scale or not finite)"));
    }
    let b = build(&o.shape)?;
    let mut notes = Vec::new();
    let mut edits = Vec::new();
    let kind = o.shape.kind_name();
    match o.target {
        PrimitiveTarget::Collision { surface } => {
            let Some(part) = o.parent else { return Err(inv("a collision primitive needs the part it belongs to (pick a parent)")) };
            let pn = &scene.nodes[part];
            if is_col_node(pn) {
                return Err(inv(format!("'{}' is itself a collision mesh: pick its part", pn.name)));
            }
            // weld the shape's split vertices: a collision mesh is positions only, closed
            let raw: Vec<[f32; 3]> = b.pos.iter().map(|p| p.to_array()).collect();
            let (map, reps) = crate::topo::logical_map(&raw, crate::LOGICAL_EPS, Some(&b.grp));
            let verts: Vec<Vec3> = reps.iter().map(|p| o.transform.transform_point3(*p)).collect();
            let mut tris: Vec<[u32; 3]> = b.idx.chunks_exact(3).map(|t| [map[t[0] as usize], map[t[1] as usize], map[t[2] as usize]]).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).collect();
            if (o.transform.determinant() < 0.0) ^ (winding_sign(scene, None) < 0.0) {
                for t in tris.iter_mut() {
                    t.swap(1, 2);
                }
            }
            let part_name = crate::copy_impl::split_lod(pn.name.trim()).0.trim().to_string();
            let surf = surface.unwrap_or_else(|| default_surface(&part_name));
            let material = scene.nodes.iter().filter(|n| is_col_node(n)).find_map(|n| scene.meshes.get(n.mesh?)?.submeshes.first().map(|m| m.material)).or_else(|| default_material(scene, Some(part)));
            let material = match material {
                Some(m) => m,
                None => {
                    let mat = default_new_material();
                    notes.push(format!("the scene had no materials: added '{}'", mat.name));
                    edits.push(SceneEdit::AddMaterial { index: 0, material: Box::new(mat) });
                    0
                }
            };
            let taken = Taken::of(scene);
            let mut name = format!("{part_name} [COL]");
            if !taken.free(&name, false) {
                name = (1..).map(|k| format!("{part_name} {kind}{k} [COL]")).find(|c| taken.free(c, false)).expect("a free name");
            }
            let mesh = Mesh {
                name: name.clone(),
                positions: verts.iter().map(|v| v.to_array()).collect(),
                normals: None,
                tangents: None,
                uvs: Vec::new(),
                colors: Vec::new(),
                indices: tris.iter().flatten().copied().collect(),
                submeshes: vec![SubMesh { material, start: 0, count: (tris.len() * 3) as u32 }],
                source_id: None,
            };
            let mut node = Node::new(name.clone(), NodeKind::Mesh);
            node.lod = Some(LodSlot::from_mask(32));
            node.props.push((COL_SURFACE_PROP.into(), encode_runs(&vec![surf.word(); tris.len()])));
            node.props.push((COL_GENERATED_PROP.into(), format!("primitive:{kind}")));
            let (maxp, maxv) = (upfit_scene::edit_collision::MAX_GEOMETRY_POLYS, upfit_scene::edit_collision::MAX_GEOMETRY_VERTS);
            if tris.len() > maxp || verts.len() > maxv {
                notes.push(format!("{} triangles / {} vertices is above the vanilla geometry-bound ceiling ({maxp} / {maxv}): the exporter writes a BVH; use fewer segments for a cheaper shape", tris.len(), verts.len()));
            }
            notes.push(format!("collision surface {}", surf.label()));
            notes.push("Upfit's collision model has no native box / sphere / capsule bounds: the shape is a collision mesh (geometry bound)".to_string());
            let (ni, mi) = (scene.nodes.len(), scene.meshes.len());
            let (nt, nv) = (tris.len(), verts.len());
            edits.push(SceneEdit::Collision(Box::new(CollisionEdit::AddMeshNode { node_index: ni, parent: part, pos: scene.nodes[part].children.len(), node: Box::new(node), mesh_index: mi, mesh: Box::new(mesh) })));
            let label = format!("Add collision {kind} to {part_name}");
            Ok(CreateOutcome { edit: SceneEdit::Batch { label, edits }, node: ni, mesh: mi, name, material, triangles: nt, vertices: nv, notes })
        }
        PrimitiveTarget::Mesh => {
            let Some(parent) = o.parent else { return Err(inv("pick a parent node for the new primitive (top-level mesh nodes are not supported, as for detach)")) };
            if is_col_node(&scene.nodes[parent]) {
                return Err(inv(format!("'{}' is a collision mesh: pick a part or a dummy as the parent", scene.nodes[parent].name)));
            }
            let material = match o.material {
                PrimitiveMaterial::Existing(m) if m < scene.materials.len() => m,
                PrimitiveMaterial::Existing(m) => return Err(inv(format!("material {m} does not exist (the scene has {})", scene.materials.len()))),
                PrimitiveMaterial::Default => match default_material(scene, Some(parent)) {
                    Some(m) => {
                        notes.push(format!("material: '{}' (most used under '{}')", scene.materials[m].name, scene.nodes[parent].name));
                        m
                    }
                    None => {
                        let mat = default_new_material();
                        notes.push(format!("the scene had no materials: added '{}' (vehicle_mesh)", mat.name));
                        edits.push(SceneEdit::AddMaterial { index: 0, material: Box::new(mat) });
                        0
                    }
                },
            };
            let shader = scene.materials.get(material).and_then(|m| m.shader.clone()).unwrap_or_else(|| "vehicle_mesh".into());
            let sname = shader.trim().to_ascii_lowercase();
            let need = crate::uv::shader_uv(sname.trim_end_matches(".sps")).map_or(1, |s| s.read().max(1));
            let ch = o.uv_channels.unwrap_or(need).clamp(1, 8);
            if ch > 1 {
                notes.push(format!("{ch} UV channels ({sname} samples {need}); channels 1+ are copies of channel 0"));
            }
            let mut mesh = mesh_of(&b, &o.shape, ch, o.vertex_colors, material);
            if winding_sign(scene, None) < 0.0 {
                for t in mesh.indices.chunks_exact_mut(3) {
                    t.swap(1, 2);
                }
                notes.push("faces wound clockwise (seen from outside) to match this scene's mirrored ZModeler convention".to_string());
            }
            let name = fresh_name(scene, o.name.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(kind));
            mesh.name = name.clone();
            let mut node = Node::new(name.clone(), NodeKind::Mesh);
            node.local = o.transform;
            if b.grp.iter().any(|&g| g != 0) {
                node.props.push((SPLIT_GROUP_PROP.into(), encode_runs(&b.grp)));
            }
            if scene.nodes[parent].kind == NodeKind::Compound {
                notes.push(format!("'{}' is a compound part: the primitive is added as its own part under it (not as one of its LOD slots); attach it to a slot mesh to merge it into the part", scene.nodes[parent].name));
            }
            if crate::copy_impl::game_bone(&name) {
                notes.push(format!("'{name}' is a GTA bone name: the part will act as that bone in game"));
            }
            let (ni, mi) = (scene.nodes.len(), scene.meshes.len());
            let (nt, nv) = (mesh.indices.len() / 3, mesh.positions.len());
            let label = format!("Add {kind} {name}");
            edits.push(SceneEdit::LodNodes(Box::new(LodNodesEdit { label: label.clone(), remove: vec![], insert: vec![LodNodeEntry { index: ni, parent, pos: scene.nodes[parent].children.len(), node, mesh_index: mi, mesh }] })));
            Ok(CreateOutcome { edit: SceneEdit::Batch { label, edits }, node: ni, mesh: mi, name, material, triangles: nt, vertices: nv, notes })
        }
    }
}

// ----------------------------------------------------------------- winding --

/// (agree, disagree) votes of faces of `m` (at most `cap`): stored corner normals vs the
/// right-hand face normal.
fn votes(m: &Mesh, cap: usize) -> (usize, usize) {
    let Some(ns) = m.normals.as_ref() else { return (0, 0) };
    let nf = m.indices.len() / 3;
    let step = (nf / cap.max(1)).max(1);
    let (mut yes, mut no) = (0, 0);
    for f in (0..nf).step_by(step) {
        let t = &m.indices[f * 3..f * 3 + 3];
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        let fnrm = (b - a).cross(c - a);
        let n: Vec3 = t.iter().map(|&v| Vec3::from(ns[v as usize])).sum();
        let d = fnrm.dot(n);
        if d > 1e-12 {
            yes += 1;
        } else if d < -1e-12 {
            no += 1;
        }
    }
    (yes, no)
}

/// Winding convention measured on the faces around an edit (`faces` = triangle ids of `m`);
/// `fallback` when they carry no usable normals. ZModeler's mirror flips the winding of some
/// parts (or of pieces inside a part), so local beats the node-wide vote.
pub(crate) fn local_sign(m: &Mesh, faces: impl Iterator<Item = u32>, fallback: f32) -> f32 {
    let Some(ns) = m.normals.as_ref() else { return fallback };
    let (mut y, mut n) = (0usize, 0usize);
    for f in faces {
        let f = f as usize;
        if f * 3 + 2 >= m.indices.len() {
            continue;
        }
        let t = &m.indices[f * 3..f * 3 + 3];
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        let d = (b - a).cross(c - a).dot(t.iter().map(|&v| Vec3::from(ns[v as usize])).sum::<Vec3>());
        if d > 1e-12 {
            y += 1;
        } else if d < -1e-12 {
            n += 1;
        }
    }
    if y == n {
        fallback
    } else if n > y {
        -1.0
    } else {
        1.0
    }
}

pub fn winding_sign(scene: &Scene, node: Option<usize>) -> f32 {
    if let Some(m) = node.and_then(|n| scene.nodes.get(n)).and_then(|n| n.mesh).and_then(|m| scene.meshes.get(m)) {
        let (y, n) = votes(m, 4096);
        if y + n >= 4 {
            return if n > y { -1.0 } else { 1.0 };
        }
    }
    let (mut y, mut n) = (0, 0);
    for (i, nd) in scene.nodes.iter().enumerate() {
        if is_col_node(nd) {
            continue;
        }
        if let Some(m) = nd.mesh.and_then(|m| scene.meshes.get(m)) {
            let (a, b) = votes(m, 512);
            y += a;
            n += b;
        }
        if y + n > 20_000 || i > 4000 {
            break;
        }
    }
    if n > y { -1.0 } else { 1.0 }
}

// ----------------------------------------------------------------- polygons --

pub fn add_polygons(scene: &Scene, node: usize, points: &[PolyPoint], o: &PolygonOptions) -> Result<Option<OpOutcome>, MeshError> {
    Ok(polygons(scene, node, points, o)?.map(|x| x.0))
}

/// [`add_polygons`] plus the new triangles in mesh-local space and the mesh's winding sign (for
/// the preview).
pub(crate) fn polygons(scene: &Scene, node: usize, points: &[PolyPoint], o: &PolygonOptions) -> Result<Option<(OpOutcome, Vec<[Vec3; 3]>, f32)>, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    if let Err(e) = upfit_scene::edit_mesh::check_mesh(m) {
        return Err(MeshError::Layout(format!("mesh {mi} ({}): {e}", m.name)));
    }
    if points.len() < 3 {
        return Err(inv("a polygon needs at least 3 points"));
    }
    let t = Topology::for_node(scene, node, m);
    let inv_world = scene.world_transform(node).inverse();
    let mut pos = Vec::with_capacity(points.len());
    for p in points {
        pos.push(match *p {
            PolyPoint::Vertex(l) => *t.positions.get(l as usize).ok_or_else(|| inv(format!("vertex {l} does not exist (the mesh has {} vertices)", t.vertex_count())))?,
            PolyPoint::Point(q) if o.world => inv_world.transform_point3(q),
            PolyPoint::Point(q) => q,
        });
    }
    for i in 0..pos.len() {
        let j = (i + 1) % pos.len();
        if (o.mode == PolyMode::Single || j != 0) && (pos[i] - pos[j]).length() < 1e-6 {
            return Err(inv(format!("points {i} and {j} are at the same place")));
        }
    }
    let mut tris: Vec<[u32; 3]> = match o.mode {
        PolyMode::Single => {
            let (tr, _, fan) = triangulate_loop(&pos);
            if fan {
                return Err(inv("the polygon crosses itself in its plane: reorder the points or use Fan / Strip"));
            }
            tr
        }
        PolyMode::Fan => (1..pos.len() as u32 - 1).map(|i| [0, i, i + 1]).collect(),
        PolyMode::Strip => (0..pos.len() as u32 - 2).map(|k| if k % 2 == 0 { [k, k + 1, k + 2] } else { [k + 1, k, k + 2] }).collect(),
    };
    tris.retain(|tr| (pos[tr[1] as usize] - pos[tr[0] as usize]).cross(pos[tr[2] as usize] - pos[tr[0] as usize]).length_squared() > 1e-18);
    if tris.is_empty() {
        return Err(inv("the points lie on one line: no face to make"));
    }
    // winding: match an existing edge shared with the new faces
    let lid = |i: u32| match points[i as usize] {
        PolyPoint::Vertex(l) => Some(l),
        _ => None,
    };
    let sign = winding_sign(scene, Some(node));
    let near: Vec<u32> = points.iter().filter_map(|p| if let PolyPoint::Vertex(l) = p { Some(*l) } else { None }).flat_map(|l| t.faces_of_vertex(l).iter().copied()).collect();
    let sign = local_sign(m, near.into_iter(), sign);
    let mut flip = false;
    let mut decided = false;
    'outer: for tr in &tris {
        for k in 0..3 {
            let (Some(a), Some(b)) = (lid(tr[k]), lid(tr[(k + 1) % 3])) else { continue };
            let Some(e) = t.edge_between(a, b) else { continue };
            for &f in t.faces_of_edge(e) {
                let c = t.faces[f as usize];
                for q in 0..3 {
                    if c[q] == a && c[(q + 1) % 3] == b {
                        flip = true; // the existing face runs a -> b: the new one must run b -> a
                        decided = true;
                        break 'outer;
                    }
                    if c[q] == b && c[(q + 1) % 3] == a {
                        decided = true;
                        break 'outer;
                    }
                }
            }
        }
    }
    // free polygons: points counter-clockwise seen from the front face the viewer, in the mesh's
    // own convention (a mirrored ZModeler mesh runs its faces the other way round)
    if !decided && sign < 0.0 {
        flip = true;
    }
    if flip ^ o.flip {
        for tr in tris.iter_mut() {
            tr.swap(1, 2);
        }
    }
    let ch = Channels::of_node(scene, node, m);
    let mut w = Work::new(m, ch);
    let first_l = points.iter().find_map(|p| if let PolyPoint::Vertex(l) = p { Some(*l) } else { None });
    let mat = match o.material {
        Some(x) if x < scene.materials.len() => x,
        Some(x) => return Err(inv(format!("material {x} does not exist"))),
        None => {
            let mut tally: BTreeMap<usize, usize> = BTreeMap::new();
            if let Some(l) = first_l {
                for &f in t.faces_of_vertex(l) {
                    if let Some(s) = m.submeshes.get(t.face_submesh[f as usize] as usize) {
                        *tally.entry(s.material).or_default() += 1;
                    }
                }
            }
            tally.into_iter().max_by_key(|&(k, c)| (c, std::cmp::Reverse(k))).map(|(k, _)| k).or_else(|| m.submeshes.first().map(|s| s.material)).unwrap_or(0)
        }
    };
    let sub = w.sub_for(mat);
    // render vertex to copy for an existing point: a member used by a face of that material
    let source_of = |l: u32| -> u32 {
        let mem = t.members(l);
        let on_mat = |r: u32| t.faces_of_vertex(l).iter().any(|&f| m.submeshes.get(t.face_submesh[f as usize] as usize).is_some_and(|s| s.material == mat) && m.indices[f as usize * 3..f as usize * 3 + 3].contains(&r));
        mem.iter().copied().find(|&r| on_mat(r)).unwrap_or(mem[0])
    };
    let existing: Vec<(usize, u32)> = points.iter().enumerate().filter_map(|(i, p)| if let PolyPoint::Vertex(l) = p { Some((i, source_of(*l))) } else { None }).collect();
    let mut rv = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let src = match *p {
            PolyPoint::Vertex(l) => source_of(l),
            PolyPoint::Point(_) => match existing.iter().min_by(|a, b| (pos[a.0] - pos[i]).length().total_cmp(&(pos[b.0] - pos[i]).length())) {
                Some(&(_, r)) => r,
                None => nearest_render(m, pos[i]).ok_or_else(|| inv("the mesh has no vertices to copy attributes from: add a primitive instead"))?,
            },
        };
        let v = w.copy_vertex(src);
        w.m.positions[v as usize] = pos[i].to_array();
        rv.push(v);
    }
    // UVs of new points: affine fit from the existing points (3+ not in a line), else copied
    let pn = newell(&pos).normalize_or(Vec3::Y);
    let bu = pn.any_orthonormal_vector();
    let bv = pn.cross(bu);
    for c in 0..w.m.uvs.len() {
        let samples: Vec<([f64; 2], [f32; 2])> = existing.iter().map(|&(i, _)| ([pos[i].dot(bu) as f64, pos[i].dot(bv) as f64], w.m.uvs[c][rv[i] as usize])).collect();
        if let Some(fit) = affine_fit(&samples) {
            for (i, p) in points.iter().enumerate() {
                if matches!(p, PolyPoint::Point(_)) {
                    let (x, y) = (pos[i].dot(bu) as f64, pos[i].dot(bv) as f64);
                    w.m.uvs[c][rv[i] as usize] = [(fit[0] * x + fit[1] * y + fit[2]) as f32, (fit[3] * x + fit[4] * y + fit[5]) as f32];
                }
            }
        }
    }
    // normals: area-weighted average of the new faces at each new render vertex
    let mut acc = vec![Vec3::ZERO; points.len()];
    for tr in &tris {
        let fnrm = (pos[tr[1] as usize] - pos[tr[0] as usize]).cross(pos[tr[2] as usize] - pos[tr[0] as usize]) * sign;
        for &k in tr {
            acc[k as usize] += fnrm;
        }
    }
    for (i, a) in acc.iter().enumerate() {
        set_normal(&mut w.m, rv[i] as usize, a.normalize_or(pn * sign));
    }
    let surf = first_l.and_then(|l| t.faces_of_vertex(l).first().copied()).map_or(0, |f| w.faces.get(f as usize).map_or(0, |x| x.surf));
    let surf = if surf == 0 && w.has_surfaces() { w.faces.first().map_or(0, |x| x.surf) } else { surf };
    for tr in &tris {
        w.faces.push(WFace { v: tr.map(|k| rv[k as usize]), sub, src: Src::New, surf });
    }
    let rb = w.finish(false);
    let label = format!(
        "Add {} ({})",
        if tris.len() == 1 { "polygon".to_string() } else { format!("{} triangles", tris.len()) },
        match o.mode {
            PolyMode::Single => "single",
            PolyMode::Fan => "fan",
            PolyMode::Strip => "strip",
        }
    );
    let Some(edit) = scene_edit(scene, node, mi, &label, &rb) else { return Ok(None) };
    let faces_after: BTreeSet<u32> = rb.new_faces();
    let local: Vec<[Vec3; 3]> = faces_after.iter().map(|&f| [0, 1, 2].map(|k| Vec3::from(rb.mesh.positions[rb.mesh.indices[f as usize * 3 + k] as usize]))).collect();
    Ok(Some((OpOutcome { edit, faces_after, new_node: None, face_map: None }.with_face_map(scene, node), local, sign)))
}

/// Set the normal of render vertex `r` and re-orthogonalise its tangent against it.
pub(crate) fn set_normal(m: &mut Mesh, r: usize, n: Vec3) {
    if let Some(ns) = m.normals.as_mut() {
        ns[r] = n.to_array();
    }
    if let Some(ts) = m.tangents.as_mut() {
        let tv = Vec3::new(ts[r][0], ts[r][1], ts[r][2]);
        let tt = (tv - n * n.dot(tv)).try_normalize().unwrap_or_else(|| n.any_orthonormal_vector());
        ts[r] = [tt.x, tt.y, tt.z, ts[r][3]];
    }
}

/// Least-squares affine map 2D -> UV: [a, b, c, d, e, f] with u = a x + b y + c, v = d x + e y + f.
pub(crate) fn affine_fit(samples: &[([f64; 2], [f32; 2])]) -> Option<[f64; 6]> {
    if samples.len() < 3 {
        return None;
    }
    // centre the samples for conditioning
    let n = samples.len() as f64;
    let cx = samples.iter().map(|s| s.0[0]).sum::<f64>() / n;
    let cy = samples.iter().map(|s| s.0[1]).sum::<f64>() / n;
    let mut ata = [[0.0f64; 3]; 3];
    let mut atu = [0.0f64; 3];
    let mut atv = [0.0f64; 3];
    for (p, uv) in samples {
        let r = [p[0] - cx, p[1] - cy, 1.0];
        for i in 0..3 {
            for j in 0..3 {
                ata[i][j] += r[i] * r[j];
            }
            atu[i] += r[i] * uv[0] as f64;
            atv[i] += r[i] * uv[1] as f64;
        }
    }
    // collinear samples: the 2x2 spread matrix is singular
    let (sxx, sxy, syy) = (ata[0][0], ata[0][1], ata[1][1]);
    if sxx * syy - sxy * sxy <= 1e-9 * (sxx + syy).powi(2) {
        return None;
    }
    let mm = glam::DMat3::from_cols_array_2d(&ata);
    let mi = mm.inverse();
    let u = mi * DVec3::from(atu);
    let v = mi * DVec3::from(atv);
    // back to uncentred coordinates: u = a (x - cx) + b (y - cy) + c
    Some([u.x, u.y, u.z - u.x * cx - u.y * cy, v.x, v.y, v.z - v.x * cx - v.y * cy])
}

fn nearest_render(m: &Mesh, p: Vec3) -> Option<u32> {
    m.positions.iter().enumerate().min_by(|a, b| (Vec3::from(*a.1) - p).length_squared().total_cmp(&(Vec3::from(*b.1) - p).length_squared())).map(|(i, _)| i as u32)
}
