//! L2, L3 and L4: the whole car reduced as ONE surface, then handed back to its parts.
//!
//! Reducing every part on its own has a floor. To keep panels from tearing apart, each part must
//! hold every edge that touches a neighbour, and on the measured cars those held edges alone were
//! 1.2 to 1.7 times the L3 target (`examples/lod_why`). At L4 the floor was material borders and a
//! few hundred loose pieces. Here neighbours are sewn together first, so an edge between two
//! panels is an ordinary edge that can be shortened on both sides at once:
//!
//! 1. **Leave out** what nobody can see from outside, including the folded lips inside panel gaps
//!    ([`visibility`]), and loose pieces smaller than a pixel at the level's distance.
//! 2. **Sew**: vertices are welded, open edges closer than [`FarParams::stitch`] are joined
//!    (a vertex beside an edge splits that edge, so both sides share it).
//! 3. **Collapse edges** by quadric error (Garland and Heckbert 1997), cheapest first over the
//!    whole car. Material, light-ID, texture-chart and part borders cost extra instead of being
//!    locked. A collapse that would turn a face over, pinch the surface or remove the last face of
//!    a part or of a lamp is refused.
//! 4. **Hand back**: every triangle still knows its part, material, texture chart and light ID.
//!    UVs, colours and normals are read from the nearest point of the same L0 region, so a texture
//!    never bleeds from one chart into another.
//!
//! At L2, seen from 25 m, some of the car is not for reducing here: lamps, sirens and all glass come
//! in finished ([`FarPart::stays`]). Their corners are held, the rest is sewn to them and pays for
//! its own reduction only, and they are handed back untouched. Windows are looked through
//! ([`FarParams::clear`]), so the cabin stays.
//!
//! Deterministic: no hash order and no threading reaches the result.

use glam::{DVec3, Mat4, Vec3};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use upfit_scene::{Mesh, SubMesh};

/// What a material is, as far as the far levels care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Paint,
    Glass,
    /// Lamps: the last face of such a material in a part is never removed.
    Emissive,
    Other,
}

/// One input part.
#[derive(Debug, Clone)]
pub struct FarPart {
    pub mesh: Mesh,
    /// Per-vertex GTA IDs (light ID / dial group).
    pub ids: Option<Vec<u32>>,
    pub world: Mat4,
    /// Can be switched off or taken away (extras): hides nothing behind it, is sewn to nothing.
    pub detachable: bool,
    /// Doors, bonnet, boot: with [`FarParams::clear`], what shows when they stand open stays too.
    pub opens: bool,
    /// Lamps and sirens: seen through their own glass, reduced more gently.
    pub lamp: bool,
    /// More than 1 keeps more detail than an average part.
    pub weight: f32,
    /// Finished faces with their GTA IDs, handed back untouched; the rest of the car is fitted to
    /// them. They take the place of the glass and emissive faces of `mesh`. Not counted in
    /// [`FarParams::target`].
    pub stays: Option<(Mesh, Option<Vec<u32>>)>,
}

#[derive(Debug, Clone)]
pub struct FarParams {
    /// Triangles of all parts together.
    pub target: usize,
    /// Size of one screen pixel at the level's distance (metres).
    pub pixel: f32,
    /// Vertices closer than this are one vertex (metres).
    pub weld: f32,
    /// Open edges closer than this are sewn together (metres).
    pub stitch: f32,
    /// A collapse may move the surface this far (metres).
    pub max_error: f32,
    /// Leave out what cannot be seen from outside.
    pub hide: bool,
    /// Close enough to look into the car: what shows through the windows or behind an open door
    /// ([`FarPart::opens`]) stays, with less detail.
    pub clear: bool,
    /// Family per material index (missing = `Other`).
    pub families: Vec<Family>,
    /// The dark filling ([`core`]): the part it goes into, its material and texture position.
    pub core: Option<(usize, usize, [f32; 2])>,
}

/// Result of one part.
#[derive(Debug, Clone)]
pub struct FarPartOut {
    pub mesh: Mesh,
    pub ids: Option<Vec<u32>>,
    /// Per input triangle: it was visible and went into the reduction.
    pub used: Vec<bool>,
    /// Largest distance from a used input vertex to the finished surface (metres).
    pub error: f32,
}

#[derive(Debug, Clone)]
pub struct FarOut {
    pub parts: Vec<FarPartOut>,
    /// Why the result is above the target, if it is.
    pub floor: Option<String>,
}

/// Seen from outside? (index = triangle)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Seen {
    No,
    /// Only from below the car.
    Below,
    Yes,
}

const DIRS: usize = 48;

fn directions() -> Vec<Vec3> {
    (0..DIRS)
        .map(|i| {
            let y = 1.0 - (i as f32 + 0.5) / (DIRS as f32 / 2.0);
            let r = (1.0 - y * y).max(0.0).sqrt();
            let phi = i as f32 * 2.399_963_1;
            Vec3::new(r * phi.cos(), y, r * phi.sin())
        })
        .collect()
}

/// One depth image: the surface seen from far away along `-dir`, front faces only.
struct Depth {
    x: Vec3,
    y: Vec3,
    dir: Vec3,
    cell: f32,
    off: Vec3,
    w: usize,
    h: usize,
    z: Vec<f32>,
}

impl Depth {
    /// An empty image big enough for `around`.
    fn new(dir: Vec3, cell: f32, around: &[[Vec3; 3]]) -> Depth {
        let up = if dir.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
        let x = dir.cross(up).normalize();
        let mut d = Depth { x, y: x.cross(dir), dir, cell, off: Vec3::ZERO, w: 0, h: 0, z: vec![] };
        let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
        for p in around.iter().flatten() {
            let q = d.at(*p);
            lo = lo.min(q);
            hi = hi.max(q);
        }
        d.off = Vec3::new(lo.x - 3.0, lo.y - 3.0, 0.0);
        d.w = (hi.x - lo.x).ceil().max(0.0) as usize + 7;
        d.h = (hi.y - lo.y).ceil().max(0.0) as usize + 7;
        d.z = vec![f32::MAX; d.w * d.h];
        d
    }
    /// Image position; z grows away from the viewer.
    fn at(&self, p: Vec3) -> Vec3 {
        Vec3::new(p.dot(self.x) / self.cell, p.dot(self.y) / self.cell, -p.dot(self.dir)) - self.off
    }
    fn draw(&mut self, t: &[Vec3; 3]) {
        if (t[1] - t[0]).cross(t[2] - t[0]).dot(self.dir) <= 0.0 {
            return;
        }
        let q = t.map(|p| self.at(p));
        let area = (q[1].x - q[0].x) * (q[2].y - q[0].y) - (q[2].x - q[0].x) * (q[1].y - q[0].y);
        if area.abs() < 1e-9 {
            return;
        }
        let far = Vec3::new(self.w as f32 - 1.0, self.h as f32 - 1.0, f32::MAX);
        let (a, b) = (q[0].min(q[1]).min(q[2]).max(Vec3::splat(0.5)), q[0].max(q[1]).max(q[2]).min(far));
        if a.x > b.x || a.y > b.y {
            return;
        }
        for y in (a.y - 0.5).ceil() as usize..((b.y - 0.5).floor() + 1.0).max(0.0) as usize {
            for x in (a.x - 0.5).ceil() as usize..((b.x - 0.5).floor() + 1.0).max(0.0) as usize {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let e = |i: usize, j: usize| ((q[j].x - q[i].x) * (p[1] - q[i].y) - (p[0] - q[i].x) * (q[j].y - q[i].y)) / area;
                let l = [e(1, 2), e(2, 0), e(0, 1)];
                if l.iter().all(|v| *v >= 0.0) {
                    let c = &mut self.z[y * self.w + x];
                    *c = c.min(l[0] * q[0].z + l[1] * q[1].z + l[2] * q[2].z);
                }
            }
        }
    }
    /// Nearest (`f32::min`) or farthest (`f32::max`) of every cell and its eight neighbours.
    fn spread(&mut self, f: fn(f32, f32) -> f32) {
        let (w, h) = (self.w, self.h);
        let mut a = self.z.clone();
        for y in 0..h {
            for x in 1..w - 1 {
                a[y * w + x] = f(f(self.z[y * w + x - 1], self.z[y * w + x]), self.z[y * w + x + 1]);
            }
        }
        self.z.copy_from_slice(&a);
        for y in 1..h - 1 {
            for x in 0..w {
                self.z[y * w + x] = f(f(a[(y - 1) * w + x], a[y * w + x]), a[(y + 1) * w + x]);
            }
        }
    }
    fn sees(&self, t: &[Vec3; 3]) -> bool {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let c = n.dot(self.dir) / n.length().max(1e-20);
        if c < 0.2 {
            return false;
        }
        // a slanted face changes depth inside one cell
        let tol = self.cell * (1.0 - c * c).sqrt() / c * 0.8 + self.cell * 0.5;
        let seen = |p: Vec3| {
            let q = self.at(p);
            q.z <= self.z[q.y as usize * self.w + q.x as usize] + tol
        };
        let mid = (t[0] + t[1] + t[2]) / 3.0;
        if [mid, mid.lerp(t[0], 0.7), mid.lerp(t[1], 0.7), mid.lerp(t[2], 0.7)].into_iter().any(seen) {
            return true;
        }
        // a large face may show only a part of itself
        let long = t[0].distance(t[1]).max(t[1].distance(t[2])).max(t[2].distance(t[0]));
        let n = ((long / self.cell / 4.0) as usize).min(16);
        (0..n).any(|i| (0..n - i).any(|j| {
            let (a, b) = ((i as f32 + 0.33) / n as f32, (j as f32 + 0.33) / n as f32);
            seen(t[0] + (t[1] - t[0]) * a + (t[2] - t[0]) * b)
        }))
    }
}

/// `f` for every direction, on all cores; results in the order of [`directions`].
fn every_side<T: Send>(f: impl Fn(Vec3) -> T + Sync) -> Vec<(Vec3, T)> {
    let dirs = directions();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    std::thread::scope(|s| {
        let f = &f;
        let hs: Vec<_> = dirs.chunks(dirs.len().div_ceil(threads)).map(|c| s.spawn(move || c.iter().map(|d| (*d, f(*d))).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

/// Which triangles can be seen from outside? The surface is drawn from 48 sides into depth images
/// with cells of `cell` metres, front faces only. `wall[t]` = the triangle hides others.
/// `close_slits`: slits narrower than about three cells are closed first, so the folded lips
/// inside a panel gap count as hidden.
pub fn visibility(tris: &[[Vec3; 3]], wall: &[bool], cell: f32, close_slits: bool) -> Vec<Seen> {
    let sides = every_side(|dir| {
        let mut d = Depth::new(dir, cell, tris);
        tris.iter().zip(wall).filter(|x| *x.1).for_each(|(t, _)| d.draw(t));
        if close_slits {
            d.spread(f32::min);
            d.spread(f32::max);
        }
        tris.iter().map(|t| d.sees(t)).collect::<Vec<bool>>()
    });
    let mut out = vec![Seen::No; tris.len()];
    for (dir, seen) in sides {
        let v = if dir.y < -0.15 { Seen::Below } else { Seen::Yes };
        for (o, s) in out.iter_mut().zip(seen) {
            if s {
                *o = (*o).max(v);
            }
        }
    }
    out
}

/// [`visibility`] with the doors open: the car as if they were gone, and the doors on their own.
fn ajar(tris: &[[Vec3; 3]], wall: &[bool], opens: &dyn Fn(usize) -> bool, cell: f32, close_slits: bool) -> Vec<Seen> {
    let mut out = vec![Seen::No; tris.len()];
    for doors in [false, true] {
        let of: Vec<usize> = (0..tris.len()).filter(|i| opens(*i) == doors).collect();
        let t: Vec<[Vec3; 3]> = of.iter().map(|i| tris[*i]).collect();
        let w: Vec<bool> = of.iter().map(|i| wall[*i]).collect();
        for (i, s) in of.iter().zip(visibility(&t, &w, cell, close_slits)) {
            out[*i] = s;
        }
    }
    out
}

/// How much of the car can be seen THROUGH after the reduction? Share of the picture cells well
/// inside the outline of `before` where `after` shows nothing, over all sides except from below.
/// 0 = no hole anywhere. Front faces only, as the game draws them, so a flipped face is a hole.
pub fn see_through(before: &[[Vec3; 3]], after: &[[Vec3; 3]], cell: f32) -> f32 {
    let sides = every_side(|dir| {
        if dir.y < -0.15 {
            return (0, 0);
        }
        let mut a = Depth::new(dir, cell, before);
        let mut b = Depth::new(dir, cell, before);
        before.iter().for_each(|t| a.draw(t));
        after.iter().for_each(|t| b.draw(t));
        // two cells inside the outline
        a.spread(f32::max);
        a.spread(f32::max);
        let inside = a.z.iter().zip(&b.z).filter(|(a, _)| **a < f32::MAX);
        inside.fold((0usize, 0usize), |n, (_, b)| (n.0 + 1, n.1 + (*b == f32::MAX) as usize))
    });
    let n = sides.iter().fold((0, 0), |n, s| (n.0 + s.1 .0, n.1 + s.1 .1));
    n.1 as f32 / (n.0 as f32).max(1.0)
}

/// How much did the outline change? Share of the picture, over all sides except from below, that
/// only one of the two shows (relative to what `before` covers).
pub fn outline_change(before: &[[Vec3; 3]], after: &[[Vec3; 3]], cell: f32) -> f32 {
    let both: Vec<[Vec3; 3]> = before.iter().chain(after).copied().collect();
    let sides = every_side(|dir| {
        if dir.y < -0.15 {
            return (0, 0);
        }
        let (mut a, mut b) = (Depth::new(dir, cell, &both), Depth::new(dir, cell, &both));
        before.iter().for_each(|t| a.draw(t));
        after.iter().for_each(|t| b.draw(t));
        a.z.iter().zip(&b.z).fold((0usize, 0usize), |n, (a, b)| (n.0 + (*a < f32::MAX) as usize, n.1 + ((*a < f32::MAX) != (*b < f32::MAX)) as usize))
    });
    let n = sides.iter().fold((0, 0), |n, s| (n.0 + s.1 .0, n.1 + s.1 .1));
    n.1 as f32 / (n.0 as f32).max(1.0)
}

/// Where on the triangle is the point closest to `p`? Barycentric (Ericson, Real-Time Collision
/// Detection, 5.1.5).
pub(crate) fn closest(p: Vec3, [a, b, c]: [Vec3; 3]) -> [f32; 3] {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3).max(1e-30);
        return [1.0 - v, v, 0.0];
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6).max(1e-30);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(1e-30);
        return [0.0, 1.0 - w, w];
    }
    let s = 1.0 / (va + vb + vc);
    [1.0 - (vb + vc) * s, vb * s, vc * s]
}

/// Symmetric quadric `x'Ax + 2b'x + c`, with the summed area for the mean distance.
#[derive(Debug, Clone, Copy, Default)]
struct Quadric {
    a: [f64; 6],
    b: DVec3,
    c: f64,
    w: f64,
}

impl Quadric {
    fn plane(n: DVec3, p: DVec3, w: f64) -> Quadric {
        let d = -n.dot(p);
        Quadric { a: [n.x * n.x * w, n.x * n.y * w, n.x * n.z * w, n.y * n.y * w, n.y * n.z * w, n.z * n.z * w], b: n * d * w, c: d * d * w, w }
    }
    fn add(&mut self, o: &Quadric) {
        for k in 0..6 {
            self.a[k] += o.a[k];
        }
        self.b += o.b;
        self.c += o.c;
        self.w += o.w;
    }
    fn mul(&self, x: DVec3) -> DVec3 {
        let a = &self.a;
        DVec3::new(a[0] * x.x + a[1] * x.y + a[2] * x.z, a[1] * x.x + a[3] * x.y + a[4] * x.z, a[2] * x.x + a[4] * x.y + a[5] * x.z)
    }
    fn at(&self, x: DVec3) -> f64 {
        (self.mul(x).dot(x) + 2.0 * self.b.dot(x) + self.c).max(0.0)
    }
    /// The cheapest point, held near `mid` where the surface is flat.
    fn best(&self, mid: DVec3) -> Option<DVec3> {
        let l = (self.a[0] + self.a[3] + self.a[5]) * 2e-3;
        let (a, b, c, d, e, f) = (self.a[0] + l, self.a[1], self.a[2], self.a[3] + l, self.a[4], self.a[5] + l);
        let r = mid * l - self.b;
        let (c0, c1, c2) = (d * f - e * e, c * e - b * f, b * e - c * d);
        let det = a * c0 + b * c1 + c * c2;
        if det.abs() < 1e-30 {
            return None;
        }
        let x = DVec3::new(c0 * r.x + c1 * r.y + c2 * r.z, c1 * r.x + (a * f - c * c) * r.y + (b * c - a * e) * r.z, c2 * r.x + (b * c - a * e) * r.y + (a * d - b * b) * r.z) / det;
        x.is_finite().then_some(x)
    }
}

/// Same part, material, light ID and texture chart.
#[derive(Debug, Clone)]
struct Region {
    part: usize,
    mat: usize,
    id: u32,
    /// Source triangles (into `Src`).
    src: Vec<u32>,
    /// Finished faces ([`FarPart::stays`]).
    stays: bool,
}

struct Src {
    part: usize,
    v: [u32; 3],
    p: [Vec3; 3],
}

struct Surface {
    pos: Vec<DVec3>,
    tri: Vec<[u32; 3]>,
    region: Vec<u32>,
    /// How much this triangle matters.
    weight: Vec<f32>,
}

fn normal(p: [DVec3; 3]) -> DVec3 {
    (p[1] - p[0]).cross(p[2] - p[0])
}

fn root(p: &mut [u32], mut x: u32) -> u32 {
    while p[x as usize] != x {
        p[x as usize] = p[p[x as usize] as usize];
        x = p[x as usize];
    }
    x
}

type Cell = [i32; 3];
fn cell_of(p: DVec3, s: f64) -> Cell {
    [(p.x / s).floor() as i32, (p.y / s).floor() as i32, (p.z / s).floor() as i32]
}

/// Edges with their triangles, in a fixed order.
fn edges(tri: &[[u32; 3]]) -> Vec<(u32, u32, u32)> {
    let mut e: Vec<(u32, u32, u32)> = tri.iter().enumerate().flat_map(|(i, t)| [0, 1, 2].map(|k| (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3]), i as u32))).collect();
    e.sort_unstable();
    e
}

impl Surface {
    fn clean(&mut self) {
        let mut seen = std::collections::HashSet::new();
        let keep: Vec<bool> = self
            .tri
            .iter()
            .map(|t| {
                // the same face twice (same side): one is enough
                let k = (0..3).min_by_key(|k| t[*k]).unwrap();
                t[0] != t[1] && t[1] != t[2] && t[0] != t[2] && normal(t.map(|v| self.pos[v as usize])).length_squared() > 1e-18 && seen.insert([t[k], t[(k + 1) % 3], t[(k + 2) % 3]])
            })
            .collect();
        self.retain(&keep);
    }
    fn retain(&mut self, keep: &[bool]) {
        let mut i = keep.iter();
        self.tri.retain(|_| *i.next().unwrap());
        let mut i = keep.iter();
        self.region.retain(|_| *i.next().unwrap());
        let mut i = keep.iter();
        self.weight.retain(|_| *i.next().unwrap());
    }

    /// Add source triangles; vertices closer than `weld` to one of their group become one.
    #[allow(clippy::too_many_arguments)]
    fn insert(&mut self, group: &mut Vec<u32>, weld: f64, which: &[usize], src: &[Src], region: &[u32], weight: &dyn Fn(usize) -> f32, parts: &[FarPart]) {
        let e = weld.max(1e-6);
        let mut grid: HashMap<(u32, Cell), Vec<u32>> = HashMap::new();
        for (v, p) in self.pos.iter().enumerate() {
            grid.entry((group[v], cell_of(*p, e))).or_default().push(v as u32);
        }
        for &i in which {
            let part = src[i].part;
            let g = if parts[part].detachable { part as u32 + 1 } else { 0 };
            let t = src[i].p.map(|p| {
                let p = p.as_dvec3();
                let c = cell_of(p, e);
                for d in 0..27 {
                    let q = [c[0] + d % 3 - 1, c[1] + d / 3 % 3 - 1, c[2] + d / 9 - 1];
                    if let Some(v) = grid.get(&(g, q)).into_iter().flatten().find(|v| self.pos[**v as usize].distance(p) <= e) {
                        return *v;
                    }
                }
                let v = self.pos.len() as u32;
                self.pos.push(p);
                group.push(g);
                grid.entry((g, c)).or_default().push(v);
                v
            });
            self.tri.push(t);
            self.region.push(region[i]);
            self.weight.push(weight(i));
        }
    }

    /// Triangles that are to be reduced.
    fn count(&self, regions: &[Region]) -> usize {
        self.region.iter().filter(|r| !regions[**r as usize].stays).count()
    }

    /// Per vertex: a corner of a finished face, which must not move.
    fn held(&self, regions: &[Region]) -> Vec<bool> {
        let mut h = vec![false; self.pos.len()];
        for (t, _) in self.tri.iter().zip(&self.region).filter(|x| regions[*x.1 as usize].stays) {
            t.iter().for_each(|v| h[*v as usize] = true);
        }
        h
    }

    /// Edges with one triangle only, and per vertex whether it lies on one.
    fn open(&self) -> (Vec<(u32, u32, u32)>, Vec<bool>) {
        let e = edges(&self.tri);
        let mut open = Vec::new();
        let mut on = vec![false; self.pos.len()];
        let mut i = 0;
        while i < e.len() {
            let mut j = i + 1;
            while j < e.len() && (e[j].0, e[j].1) == (e[i].0, e[i].1) {
                j += 1;
            }
            if j == i + 1 {
                open.push(e[i]);
                on[e[i].0 as usize] = true;
                on[e[i].1 as usize] = true;
            }
            i = j;
        }
        (open, on)
    }

    /// Sew open edges together; `group[vertex]` = only vertices of the same group are joined.
    fn sew(&mut self, dist: f64, group: &[u32], regions: &[Region]) {
        // vertex to vertex; inside one part only what nearly touches (its thin strips stay)
        let (_, on) = self.open();
        let mut part = vec![usize::MAX; self.pos.len()];
        for (t, r) in self.tri.iter().zip(&self.region) {
            t.iter().for_each(|v| part[*v as usize] = regions[*r as usize].part);
        }
        let mut grid: HashMap<Cell, Vec<u32>> = HashMap::new();
        let mut to: Vec<u32> = (0..self.pos.len() as u32).collect();
        // finished corners first: the others come to them
        let held = self.held(regions);
        for v in (0..self.pos.len()).filter(|v| held[*v]).chain((0..self.pos.len()).filter(|v| !held[*v])) {
            if !on[v] {
                continue;
            }
            let p = self.pos[v];
            let c = cell_of(p, dist);
            let mut best: Option<(f64, u32)> = None;
            for d in 0..if held[v] { 0 } else { 27 } {
                let q = [c[0] + d % 3 - 1, c[1] + d / 3 % 3 - 1, c[2] + d / 9 - 1];
                for &o in grid.get(&q).into_iter().flatten() {
                    let l = p.distance(self.pos[o as usize]);
                    let same = part[o as usize] == part[v];
                    if group[o as usize] == group[v] && l <= if same { dist * 0.2 } else { dist } && best.is_none_or(|b| l < b.0) {
                        best = Some((l, o));
                    }
                }
            }
            match best {
                Some((_, o)) => to[v] = o,
                None => grid.entry(c).or_default().push(v as u32),
            }
        }
        for t in &mut self.tri {
            *t = t.map(|v| to[v as usize]);
        }
        self.clean();
        // two outlines that zigzag past each other could go on for ever
        for _ in 0..4 {
            if !self.split(dist, group, regions) {
                break;
            }
        }
        self.clean();
    }

    /// A vertex beside an open edge: split the edge there. True when another round is needed.
    fn split(&mut self, dist: f64, group: &[u32], regions: &[Region]) -> bool {
        let (mut open, on) = self.open();
        // finished edges stay whole; what runs beside them gets as simple while it is reduced
        open.retain(|e| !regions[self.region[e.2 as usize] as usize].stays);
        let size = dist.max(0.05);
        let mut grid: HashMap<Cell, Vec<u32>> = HashMap::new();
        for v in (0..self.pos.len()).filter(|v| on[*v]) {
            grid.entry(cell_of(self.pos[v], size)).or_default().push(v as u32);
        }
        let mut cuts: BTreeMap<u32, Vec<(usize, f64, u32)>> = BTreeMap::new();
        for (a, b, t) in open {
            let (pa, pb) = (self.pos[a as usize], self.pos[b as usize]);
            let len = pa.distance(pb);
            let (lo, hi) = (cell_of(pa.min(pb) - DVec3::splat(dist), size), cell_of(pa.max(pb) + DVec3::splat(dist), size));
            let k = (0..3).find(|k| !([a, b].contains(&self.tri[t as usize][*k]))).unwrap();
            // the triangle's own direction along the edge
            let flip = self.tri[t as usize][(k + 1) % 3] == b;
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        for &v in grid.get(&[x, y, z]).into_iter().flatten() {
                            if v == a || v == b || group[v as usize] != group[a as usize] || self.tri[t as usize].contains(&v) {
                                continue;
                            }
                            let p = self.pos[v as usize];
                            let s = (p - pa).dot(pb - pa) / (len * len);
                            if s * len > dist * 0.2 && (1.0 - s) * len > dist * 0.2 && p.distance(pa.lerp(pb, s)) <= dist {
                                cuts.entry(t).or_default().push((k, if flip { 1.0 - s } else { s }, v));
                            }
                        }
                    }
                }
            }
        }
        let mut again = false;
        let mut gone = vec![true; self.tri.len()];
        for (t, mut c) in cuts {
            c.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)).then(x.2.cmp(&y.2)));
            // one open edge per triangle and round
            let k = c[0].0;
            let all = c.len();
            c.retain(|x| x.0 == k);
            again |= c.len() < all;
            c.dedup_by_key(|x| x.2);
            let o = self.tri[t as usize];
            let (tip, end) = (o[k], o[(k + 2) % 3]);
            let mut from = o[(k + 1) % 3];
            for v in c.iter().map(|x| x.2).chain([end]) {
                self.tri.push([tip, from, v]);
                self.region.push(self.region[t as usize]);
                self.weight.push(self.weight[t as usize]);
                gone.push(true);
                from = v;
            }
            gone[t as usize] = false;
        }
        self.retain(&gone);
        again
    }

    /// Connected pieces: per triangle its piece number, per piece (area, box size).
    fn pieces(&self) -> (Vec<u32>, Vec<(f64, f64)>) {
        let mut p: Vec<u32> = (0..self.pos.len() as u32).collect();
        for t in &self.tri {
            for k in 1..3 {
                let (a, b) = (root(&mut p, t[0]), root(&mut p, t[k]));
                p[a.max(b) as usize] = a.min(b);
            }
        }
        let mut num: BTreeMap<u32, u32> = BTreeMap::new();
        let mut boxes: Vec<(DVec3, DVec3, f64)> = Vec::new();
        let of = self
            .tri
            .iter()
            .map(|t| {
                let n = num.len() as u32;
                let k = *num.entry(root(&mut p, t[0])).or_insert(n) as usize;
                if k == boxes.len() {
                    boxes.push((DVec3::MAX, DVec3::MIN, 0.0));
                }
                let q = t.map(|v| self.pos[v as usize]);
                let b = &mut boxes[k];
                for x in q {
                    b.0 = b.0.min(x);
                    b.1 = b.1.max(x);
                }
                b.2 += normal(q).length() * 0.5;
                k as u32
            })
            .collect();
        (of, boxes.iter().map(|b| (b.2, (b.1 - b.0).length())).collect())
    }
}

/// What a triangle's removal must leave behind: `(part)` and, for lamps, `(part, material, id)`.
struct Guard {
    part: Vec<u32>,
    lamp: Vec<Option<u32>>,
    parts: Vec<u32>,
    lamps: Vec<u32>,
}

impl Guard {
    fn new(s: &Surface, regions: &[Region], fam: &dyn Fn(usize) -> Family, parts: usize) -> Guard {
        let mut lamp_no: BTreeMap<(usize, usize, u32), u32> = BTreeMap::new();
        let lamp: Vec<Option<u32>> = regions
            .iter()
            .map(|r| {
                (!r.stays && (fam(r.mat) == Family::Emissive || r.id != 0)).then(|| {
                    let n = lamp_no.len() as u32;
                    *lamp_no.entry((r.part, r.mat, r.id)).or_insert(n)
                })
            })
            .collect();
        let mut g = Guard { part: regions.iter().map(|r| if r.stays { u32::MAX } else { r.part as u32 }).collect(), lamp, parts: vec![0; parts], lamps: vec![0; lamp_no.len()] };
        for &r in &s.region {
            g.count(r, 1);
        }
        g
    }
    fn count(&mut self, region: u32, by: i32) {
        // finished faces are never removed
        if self.part[region as usize] == u32::MAX {
            return;
        }
        let add = |x: &mut u32| *x = (*x as i32 + by) as u32;
        add(&mut self.parts[self.part[region as usize] as usize]);
        if let Some(l) = self.lamp[region as usize] {
            add(&mut self.lamps[l as usize]);
        }
    }
    /// Sewing and cleaning can empty a part (or a lamp) made of slivers: its largest source
    /// triangle comes back, a visible one if there is any.
    fn restore(&mut self, s: &mut Surface, group: &mut Vec<u32>, regions: &[Region], src: &[Src], seen: &[Seen], parts: &[FarPart]) {
        // lamps first: that may already bring the part back
        for lamps in [true, false] {
            let mut best: BTreeMap<u32, (Seen, f64, Reverse<u32>, u32)> = BTreeMap::new();
            for (r, x) in regions.iter().enumerate().filter(|x| !x.1.stays) {
                let key = match self.lamp[r] {
                    Some(l) if lamps && self.lamps[l as usize] == 0 => l,
                    None if lamps => continue,
                    _ if !lamps && self.parts[x.part] == 0 => x.part as u32,
                    _ => continue,
                };
                for &t in &x.src {
                    let c = (seen[t as usize], normal(src[t as usize].p.map(|p| p.as_dvec3())).length(), Reverse(t), r as u32);
                    // a hidden lamp of a part that is there anyway is no loss
                    if c.1 > 1e-9 && (!lamps || c.0 != Seen::No) && best.get(&key).is_none_or(|b| c.0.cmp(&b.0).then(c.1.total_cmp(&b.1)).then(c.2.cmp(&b.2)).is_gt()) {
                        best.insert(key, c);
                    }
                }
            }
            for (_, _, Reverse(t), r) in best.into_values() {
                let (n, k) = (s.pos.len() as u32, src[t as usize].part);
                s.pos.extend(src[t as usize].p.map(|p| p.as_dvec3()));
                group.extend([if parts[k].detachable { k as u32 + 1 } else { 0 }; 3]);
                s.tri.push([n, n + 1, n + 2]);
                s.region.push(r);
                s.weight.push(if lamps { 4.0 } else { 0.02 });
                self.count(r, 1);
            }
        }
    }
    fn may_remove(&mut self, regions: &[u32]) -> bool {
        regions.iter().for_each(|r| self.count(*r, -1));
        let ok = regions.iter().all(|r| self.part[*r as usize] != u32::MAX && self.parts[self.part[*r as usize] as usize] >= 1 && self.lamp[*r as usize].is_none_or(|l| self.lamps[l as usize] >= 1));
        regions.iter().for_each(|r| self.count(*r, 1));
        ok
    }
}

/// Collapse edges until as many triangles as `target` are left; finished faces do not count. Returns false when cancelled.
#[allow(clippy::too_many_arguments)]
fn collapse(s: &mut Surface, regions: &[Region], guard: &mut Guard, fam: &dyn Fn(usize) -> Family, target: usize, max_error: f64, pixel: f64, loose: bool, cancel: Option<&AtomicBool>) -> bool {
    let nv = s.pos.len();
    let mut q = vec![Quadric::default(); nv];
    for (t, w) in s.tri.iter().zip(&s.weight) {
        let p = t.map(|v| s.pos[v as usize]);
        let n = normal(p);
        let l = n.length();
        let k = Quadric::plane(n / l, p[0], l * 0.5 / 3.0 * *w as f64);
        t.iter().for_each(|v| q[*v as usize].add(&k));
    }
    // edges that should stay where they are: planes standing on them
    let es = edges(&s.tri);
    let mut i = 0;
    while i < es.len() {
        let mut j = i + 1;
        while j < es.len() && (es[j].0, es[j].1) == (es[i].0, es[i].1) {
            j += 1;
        }
        let (a, b) = (es[i].0 as usize, es[i].1 as usize);
        let rs: Vec<&Region> = es[i..j].iter().map(|e| &regions[s.region[e.2 as usize] as usize]).collect();
        let hold = if j - i == 1 {
            1.0
        } else if rs.iter().any(|r| r.id != rs[0].id || (fam(r.mat) == Family::Glass) != (fam(rs[0].mat) == Family::Glass) || (fam(r.mat) == Family::Emissive) != (fam(rs[0].mat) == Family::Emissive)) {
            0.6
        } else if rs.iter().any(|r| r.mat != rs[0].mat) {
            0.3
        } else if rs.iter().any(|r| r.part != rs[0].part) {
            0.05
        } else if es[i..j].iter().any(|e| s.region[e.2 as usize] != s.region[es[i].2 as usize]) {
            0.01
        } else {
            0.0
        };
        if hold > 0.0 {
            let d = s.pos[b] - s.pos[a];
            for e in &es[i..j] {
                let n = normal(s.tri[e.2 as usize].map(|v| s.pos[v as usize])).cross(d).normalize_or_zero();
                let mut k = Quadric::plane(n, s.pos[a], d.length_squared() * hold * s.weight[e.2 as usize] as f64 / (j - i) as f64);
                k.w = 0.0;
                q[a].add(&k);
                q[b].add(&k);
            }
        }
        i = j;
    }
    let mut at: Vec<Vec<u32>> = vec![Vec::new(); nv];
    for (i, t) in s.tri.iter().enumerate() {
        t.iter().for_each(|v| at[*v as usize].push(i as u32));
    }
    let mut dead = vec![false; s.tri.len()];
    let mut stamp = vec![0u32; nv];
    let mut live: usize = s.count(regions);
    let mut held = s.held(regions);
    let place = |q: &[Quadric], pos: &[DVec3], held: &[bool], a: u32, b: u32| -> (f64, DVec3, f64) {
        let (pa, pb) = (pos[a as usize], pos[b as usize]);
        let mut k = q[a as usize];
        k.add(&q[b as usize]);
        let (mid, len) = ((pa + pb) * 0.5, pa.distance(pb));
        let mut c = vec![pa, pb, mid];
        if let Some(x) = k.best(mid).filter(|x| x.distance(mid) <= len.max(0.01)) {
            c.push(x);
        }
        let x = match (held[a as usize], held[b as usize]) {
            (true, _) => pa,
            (_, true) => pb,
            _ => c.into_iter().min_by(|x, y| k.at(*x).total_cmp(&k.at(*y))).unwrap(),
        };
        let e = k.at(x);
        // a whisper of edge length orders flat areas
        (e + k.w * len * len * 1e-5 + 1e-18 * len, x, (e / k.w.max(1e-12)).sqrt())
    };
    let mut heap: BinaryHeap<Reverse<(u64, u32, u32, u32, u32, u8)>> = BinaryHeap::new();
    let mut last = (u32::MAX, u32::MAX);
    for (a, b, _) in &es {
        if last != (*a, *b) && !(held[*a as usize] && held[*b as usize]) {
            last = (*a, *b);
            heap.push(Reverse((place(&q, &s.pos, &held, *a, *b).0.to_bits(), *a, *b, 0, 0, 0)));
        }
    }
    let around = |s: &Surface, at: &[Vec<u32>], v: u32| -> Vec<u32> {
        let mut n: Vec<u32> = at[v as usize].iter().flat_map(|t| s.tri[*t as usize]).filter(|x| *x != v).collect();
        n.sort_unstable();
        n
    };
    let mut steps = 0u32;
    while live > target {
        let Some(Reverse((cost, a, b, sa, sb, tries))) = heap.pop() else { break };
        if stamp[a as usize] != sa || stamp[b as usize] != sb {
            continue;
        }
        steps += 1;
        if steps % 512 == 0 && cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return false;
        }
        let (_, x, dist) = place(&q, &s.pos, &held, a, b);
        if dist > max_error {
            continue;
        }
        let short = s.pos[a as usize].distance(s.pos[b as usize]) < pixel;
        let gone: Vec<u32> = at[a as usize].iter().copied().filter(|t| s.tri[*t as usize].contains(&b)).collect();
        let pinch = !short && !loose && {
            // the ring must close: common neighbours are exactly the tips of the removed triangles
            let (na, nb) = (around(s, &at, a), around(s, &at, b));
            let mut tips: Vec<u32> = gone.iter().flat_map(|t| s.tri[*t as usize]).filter(|v| *v != a && *v != b).collect();
            tips.sort_unstable();
            tips.dedup();
            let mut common: Vec<u32> = na.iter().copied().filter(|v| *v != b && nb.binary_search(v).is_ok()).collect();
            common.dedup();
            // two outlines may only meet along an open edge (a neighbour seen once = open edge)
            let open = |n: &[u32]| n.iter().enumerate().any(|(i, v)| (i == 0 || n[i - 1] != *v) && n.get(i + 1) != Some(v));
            common != tips || gone.len() > 1 && open(&na) && open(&nb)
        };
        // no face may turn over or become a needle; faces far below a pixel do not matter
        let speck = (pixel * pixel * 0.1).powi(2);
        let bad = pinch
            || [a, b].iter().any(|v| {
                at[*v as usize].iter().filter(|t| !gone.contains(t)).any(|t| {
                    let c = s.tri[*t as usize];
                    let old = c.map(|i| s.pos[i as usize]);
                    let new = c.map(|i| if i == *v { x } else { s.pos[i as usize] });
                    let (n0, n1) = (normal(old), normal(new));
                    let shape = |p: [DVec3; 3], n: DVec3| n.length() / (p[0].distance_squared(p[1]) + p[1].distance_squared(p[2]) + p[2].distance_squared(p[0])).max(1e-30);
                    let (q0, q1) = (shape(old, n0), shape(new, n1));
                    let small = n0.length_squared() < speck && n1.length_squared() < speck;
                    !small && (n0.dot(n1) < 0.35 * n0.length() * n1.length() || (q1 < 0.02 && q1 < q0))
                })
            });
        let rs: Vec<u32> = gone.iter().map(|t| s.region[*t as usize]).collect();
        if bad || !guard.may_remove(&rs) {
            // the neighbourhood may have changed for the better later on
            if tries < 8 {
                heap.push(Reverse(((f64::from_bits(cost) * 3.0 + 1e-12).to_bits(), a, b, sa, sb, tries + 1)));
            }
            continue;
        }
        for t in &gone {
            dead[*t as usize] = true;
            guard.count(s.region[*t as usize], -1);
            live -= 1;
            for v in s.tri[*t as usize] {
                at[v as usize].retain(|y| y != t);
            }
        }
        for t in std::mem::take(&mut at[b as usize]) {
            s.tri[t as usize] = s.tri[t as usize].map(|v| if v == b { a } else { v });
            at[a as usize].push(t);
        }
        s.pos[a as usize] = x;
        // two faces on the same three corners and the same side: one is enough
        let mut fan: Vec<([u32; 3], u32)> = at[a as usize]
            .iter()
            .map(|t| {
                let mut k = s.tri[*t as usize];
                k.sort_unstable();
                (k, *t)
            })
            .collect();
        fan.sort_unstable();
        for w in 0..fan.len().saturating_sub(1) {
            let (mut t, mut o) = (fan[w].1, fan[w + 1].1);
            if regions[s.region[o as usize] as usize].stays {
                (t, o) = (o, t);
            }
            if fan[w].0 != fan[w + 1].0 || dead[t as usize] || dead[o as usize] {
                continue;
            }
            let c = s.tri[o as usize];
            let k = c.iter().position(|v| *v == s.tri[t as usize][0]).unwrap();
            let same = c[(k + 1) % 3] == s.tri[t as usize][1];
            let r = s.region[o as usize];
            if same && guard.may_remove(&[r]) {
                dead[o as usize] = true;
                guard.count(r, -1);
                live -= 1;
                for v in s.tri[o as usize] {
                    at[v as usize].retain(|y| *y != o);
                }
            }
        }
        let qb = q[b as usize];
        q[a as usize].add(&qb);
        held[a as usize] |= held[b as usize];
        stamp[b as usize] = u32::MAX;
        // every edge of the moved vertex is offered again, refused ones included
        let mut ring = around(s, &at, a);
        ring.dedup();
        stamp[a as usize] += 1;
        for v in ring.into_iter().filter(|v| !(held[a as usize] && held[*v as usize])) {
            let (lo, hi) = (a.min(v), a.max(v));
            heap.push(Reverse((place(&q, &s.pos, &held, lo, hi).0.to_bits(), lo, hi, stamp[lo as usize], stamp[hi as usize], 0)));
        }
    }
    let keep: Vec<bool> = dead.iter().map(|d| !d).collect();
    s.retain(&keep);
    true
}

/// A plain body well inside the car, as modellers put a black box into the cabin of a far level:
/// whatever opens up (a clear window or lens without anything behind it, a grille, a gap) then
/// shows dark instead of the sky. Made of the cells that are one and a half cells behind the
/// surface from every side above the ground, so an open bed or cabin stays open.
fn core(walls: &[[Vec3; 3]], h: f32, triangles: usize) -> Option<Surface> {
    let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
    for p in walls.iter().flatten() {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    if !(hi - lo).is_finite() || walls.is_empty() {
        return None;
    }
    let n = ((hi - lo) / h).to_array().map(|x| x.ceil() as usize + 2);
    let cell = |x: usize, y: usize, z: usize| (z * n[1] + y) * n[0] + x;
    let mid = |i: usize| lo + (Vec3::new((i % n[0]) as f32, (i / n[0] % n[1]) as f32, (i / n[0] / n[1]) as f32) - Vec3::splat(0.5)) * h;
    let total = n[0] * n[1] * n[2];
    let sides = every_side(|dir| {
        // from below only a floor that is there counts: many cars have none
        let below = dir.y < -0.15;
        let mut d = Depth::new(dir, h * 0.25, walls);
        walls.iter().for_each(|t| d.draw(t));
        (0..total)
            .map(|i| {
                let q = d.at(mid(i));
                q.x >= 0.0 && q.y >= 0.0 && (q.x as usize) < d.w && (q.y as usize) < d.h && {
                    let z = d.z[q.y as usize * d.w + q.x as usize];
                    if z == f32::MAX { below } else { q.z >= z + 1.5 * h }
                }
            })
            .collect::<Vec<bool>>()
    });
    let mut full = vec![true; total];
    for (_, s) in &sides {
        full.iter_mut().zip(s).for_each(|(a, b)| *a &= b);
    }
    let mut s = Surface { pos: vec![], tri: vec![], region: vec![], weight: vec![] };
    let mut found: HashMap<[usize; 3], u32> = HashMap::new();
    for i in (0..total).filter(|i| full[*i]) {
        let c = [i % n[0], i / n[0] % n[1], i / n[0] / n[1]];
        for axis in 0..3 {
            for up in [false, true] {
                // the outermost layer is never full, so the neighbour exists
                let mut o = c;
                if !up && o[axis] == 0 {
                    continue;
                }
                o[axis] = if up { o[axis] + 1 } else { o[axis] - 1 };
                if o[axis] < n[axis] && full[cell(o[0], o[1], o[2])] {
                    continue;
                }
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let mut q = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|d| {
                    let mut k = c;
                    k[axis] += up as usize;
                    k[u] += d[0];
                    k[v] += d[1];
                    *found.entry(k).or_insert_with(|| {
                        s.pos.push((lo + (Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32) - Vec3::ONE) * h).as_dvec3());
                        s.pos.len() as u32 - 1
                    })
                });
                if !up {
                    q.reverse();
                }
                for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                    s.tri.push(t);
                    s.region.push(0);
                    s.weight.push(1.0);
                }
            }
        }
    }
    // only bodies worth filling
    let (of, size) = s.pieces();
    let keep: Vec<bool> = of.iter().map(|p| size[*p as usize].0 > 60.0 * (h * h) as f64).collect();
    s.retain(&keep);
    if s.tri.is_empty() {
        return None;
    }
    let regions = [Region { part: 0, mat: 0, id: 0, src: vec![], stays: false }];
    let fam = |_: usize| Family::Other;
    let mut guard = Guard::new(&s, &regions, &fam, 1);
    for loose in [false, true] {
        collapse(&mut s, &regions, &mut guard, &fam, triangles, h as f64, h as f64 * 0.1, loose, None);
    }
    s.clean();
    (s.tri.len() <= triangles * 2).then_some(s)
}

/// Reduce all `parts` together to about [`FarParams::target`] triangles. `None` = cancelled.
pub fn simplify_far(parts: &[FarPart], prm: &FarParams, cancel: Option<&AtomicBool>) -> Option<FarOut> {
    let fam = |m: usize| prm.families.get(m).copied().unwrap_or(Family::Other);
    // ---- triangles in world space, faces turned outward
    let mut src: Vec<Src> = Vec::new();
    let mut mat: Vec<usize> = Vec::new();
    let mut first = Vec::new();
    for (k, part) in parts.iter().enumerate() {
        first.push(src.len());
        let m = &part.mesh;
        let turned = part.world.determinant() < 0.0;
        let w: Vec<Vec3> = m.positions.iter().map(|p| part.world.transform_point3(Vec3::from(*p))).collect();
        let mut mats = vec![0; m.indices.len() / 3];
        for s in &m.submeshes {
            let end = ((s.start + s.count) as usize / 3).min(mats.len());
            mats[(s.start as usize / 3).min(end)..end].fill(s.material);
        }
        for (t, mt) in m.indices.chunks_exact(3).zip(mats) {
            let v = if turned { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] };
            src.push(Src { part: k, v, p: v.map(|i| w[i as usize]) });
            mat.push(mt);
        }
    }
    first.push(src.len());
    let own = src.len();
    // glass and lamp faces that come finished
    let given: Vec<bool> = (0..own).map(|i| parts[src[i].part].stays.is_some() && matches!(fam(mat[i]), Family::Glass | Family::Emissive)).collect();
    for (k, part) in parts.iter().enumerate() {
        let Some((m, _)) = &part.stays else { continue };
        let turned = part.world.determinant() < 0.0;
        for sm in &m.submeshes {
            for t in m.indices[sm.start as usize..(sm.start + sm.count) as usize].chunks_exact(3) {
                let v = if turned { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] };
                src.push(Src { part: k, v, p: v.map(|i| part.world.transform_point3(Vec3::from(m.positions[i as usize]))) });
                mat.push(sm.material);
            }
        }
    }
    // ---- what can be seen
    let lampish = |i: usize| parts[src[i].part].lamp || fam(mat[i]) == Family::Emissive;
    let cell = (prm.pixel * 0.16).max(1e-4);
    let look = |close: bool| -> Vec<Seen> {
        let clear = prm.clear;
        let p: Vec<[Vec3; 3]> = src.iter().map(|s| s.p).collect();
        let fixed: Vec<bool> = src.iter().map(|s| !parts[s.part].detachable).collect();
        // what hides others: not the faces that were replaced, nor a clear window
        let solid: Vec<bool> = (0..src.len()).map(|i| (i >= own || !given[i]) && !(clear && fam(mat[i]) == Family::Glass)).collect();
        let both: Vec<bool> = fixed.iter().zip(&solid).map(|(a, b)| *a && *b).collect();
        let mut seen = visibility(&p, &both, cell, close);
        if fixed.iter().any(|f| !f) {
            let all = visibility(&p, &solid, cell, close);
            (0..seen.len()).filter(|i| !fixed[*i]).for_each(|i| seen[i] = all[i]);
        }
        if clear && parts.iter().any(|p| p.opens) {
            for (s, o) in seen.iter_mut().zip(ajar(&p, &both, &|i| parts[src[i].part].opens, cell, close)) {
                *s = (*s).max(o);
            }
        }
        if !clear && (0..src.len()).any(lampish) {
            // lamps sit behind clear lenses
            let walls: Vec<bool> = (0..src.len()).map(|i| both[i] && fam(mat[i]) != Family::Glass).collect();
            let s = visibility(&p, &walls, cell, close);
            (0..seen.len()).filter(|i| lampish(*i)).for_each(|i| seen[i] = seen[i].max(s[i]));
        }
        seen
    };
    let hide = prm.hide && src.len() >= 64;
    let mut seen = if hide { look(true) } else { vec![Seen::Yes; src.len()] };
    // only seen through a window or an open door
    let behind: Vec<bool> = if hide && prm.clear {
        let p: Vec<[Vec3; 3]> = src.iter().map(|s| s.p).collect();
        let wall: Vec<bool> = (0..src.len()).map(|i| !parts[src[i].part].detachable && (i >= own || !given[i])).collect();
        visibility(&p, &wall, cell, true).iter().zip(&seen).map(|(a, b)| *a != Seen::Yes && *b == Seen::Yes).collect()
    } else {
        vec![false; src.len()]
    };
    seen[own..].fill(Seen::Yes);
    let mut part_seen: Vec<bool> = (0..parts.len()).map(|k| seen[first[k]..first[k + 1]].iter().any(|s| *s != Seen::No)).collect();
    // ---- regions: part, material, light ID, texture chart
    let mut chart: Vec<u32> = (0..src.len() as u32).collect();
    {
        let mut by: HashMap<(usize, usize, u32), u32> = HashMap::new();
        for (i, s) in src[..own].iter().enumerate() {
            for v in s.v {
                let o = *by.entry((s.part, mat[i], v)).or_insert(i as u32);
                let (a, b) = (root(&mut chart, o), root(&mut chart, i as u32));
                chart[a.max(b) as usize] = a.min(b);
            }
        }
    }
    let mut regions: Vec<Region> = Vec::new();
    let mut number: HashMap<(usize, usize, u32, u32), u32> = HashMap::new();
    let region: Vec<u32> = (0..src.len())
        .map(|i| {
            let s = &src[i];
            if i >= own {
                // all that matters is that they stay
                let r = *number.entry((s.part, mat[i], 0, u32::MAX)).or_insert_with(|| {
                    regions.push(Region { part: s.part, mat: mat[i], id: 0, src: vec![], stays: true });
                    regions.len() as u32 - 1
                });
                return r;
            }
            let id = parts[s.part].ids.as_ref().map(|d| s.v.map(|v| d[v as usize])).map(|d| if d[1] == d[2] { d[1] } else { d[0] }).unwrap_or(0);
            let c = root(&mut chart, i as u32);
            let r = *number.entry((s.part, mat[i], id, c)).or_insert_with(|| {
                regions.push(Region { part: s.part, mat: mat[i], id, src: vec![], stays: false });
                regions.len() as u32 - 1
            });
            if !given[i] {
                regions[r as usize].src.push(i as u32);
            }
            r
        })
        .collect();
    // ---- one surface
    let mut s = Surface { pos: vec![], tri: vec![], region: vec![], weight: vec![] };
    let mut group: Vec<u32> = Vec::new();
    let weigh = |i: usize, seen: Seen| {
        let w = if lampish(i) {
            4.0
        } else if prm.clear || matches!(fam(mat[i]), Family::Paint | Family::Glass) {
            1.0
        } else {
            0.4
        };
        let w = match seen {
            Seen::Yes => w,
            Seen::Below => w * 0.1,
            Seen::No => 0.02,
        };
        w * parts[src[i].part].weight * if behind[i] { 0.1 } else { 1.0 }
    };
    // finished faces first: the others are welded to them
    let first_in: Vec<usize> = (own..src.len()).chain((0..own).filter(|i| !given[*i] && (seen[*i] != Seen::No || !part_seen[src[*i].part]))).collect();
    s.insert(&mut group, prm.weld as f64, &first_in, &src, &region, &|i| weigh(i, seen[i]), parts);
    s.clean();
    if prm.stitch > 0.0 {
        s.sew(prm.stitch as f64, &group, &regions);
    }
    if hide {
        // what only shows through a slit (the lips of a panel gap, the back of a grille): needed
        // where the gap was not sewn shut, and only there
        let raw = look(false);
        let slit: Vec<usize> = (0..own).filter(|i| !given[*i] && seen[*i] == Seen::No && raw[*i] == Seen::Yes && part_seen[src[*i].part]).collect();
        let mut p: Vec<[Vec3; 3]> = s.tri.iter().map(|t| t.map(|v| s.pos[v as usize].as_vec3())).collect();
        let n = p.len();
        p.extend(slit.iter().map(|i| src[*i].p));
        let mats = s.region.iter().map(|r| regions[*r as usize].mat).chain(slit.iter().map(|i| mat[*i]));
        let wall: Vec<bool> = mats.map(|m| !prm.clear || fam(m) != Family::Glass).collect();
        let still = visibility(&p, &wall, cell, false);
        let slit: Vec<usize> = slit.iter().zip(&still[n..]).filter(|x| *x.1 == Seen::Yes).map(|x| *x.0).collect();
        s.insert(&mut group, prm.weld as f64, &slit, &src, &region, &|i| weigh(i, Seen::Yes) * 0.1, parts);
        s.clean();
    }
    let mut guard = Guard::new(&s, &regions, &fam, parts.len());
    guard.restore(&mut s, &mut group, &regions, &src, &seen, parts);
    for (k, p) in part_seen.iter_mut().enumerate() {
        *p &= first[k] < first[k + 1];
    }
    // ---- loose pieces smaller than a pixel
    let drop_pieces = |s: &mut Surface, guard: &mut Guard, max_area: f64, down_to: usize| {
        let (of, size) = s.pieces();
        let mut tris: Vec<Vec<usize>> = vec![Vec::new(); size.len()];
        of.iter().enumerate().for_each(|(i, p)| tris[*p as usize].push(i));
        let mut order: Vec<usize> = (0..size.len()).filter(|p| size[*p].0 < max_area).collect();
        order.sort_by(|a, b| size[*a].0.total_cmp(&size[*b].0).then(a.cmp(b)));
        let mut keep = vec![true; s.tri.len()];
        let mut live: usize = s.count(&regions);
        for p in order {
            if live <= down_to {
                break;
            }
            let rs: Vec<u32> = tris[p].iter().map(|t| s.region[*t]).collect();
            if rs.iter().any(|r| regions[*r as usize].stays) {
                continue;
            }
            if guard.may_remove(&rs) {
                for (t, r) in tris[p].iter().zip(&rs) {
                    keep[*t] = false;
                    guard.count(*r, -1);
                    live -= 1;
                }
            }
        }
        s.retain(&keep);
    };
    let px = prm.pixel as f64;
    if prm.hide {
        drop_pieces(&mut s, &mut guard, px * px * 0.5, 0);
    }
    if prm.clear {
        // plates, badges and door handles are small but still many pixels wide at L2: the error is
        // counted by area, so without this they are the first to turn into chips
        let (of, size) = s.pieces();
        for (w, p) in s.weight.iter_mut().zip(of) {
            *w *= (0.2 / size[p as usize].0.max(1e-9)).sqrt().clamp(1.0, 3.0) as f32;
        }
    }
    // ---- the filling, part of the budget
    let filling = prm.core.filter(|_| hide).and_then(|_| {
        let wall: Vec<[Vec3; 3]> = src.iter().filter(|s| !parts[s.part].detachable).map(|s| s.p).collect();
        core(&wall, prm.pixel, (prm.target / 16).clamp(60, 260))
    });
    let target = prm.target.saturating_sub(filling.as_ref().map_or(0, |c| c.tri.len()));
    // ---- reduce
    let count = |s: &Surface| s.count(&regions);
    if hide {
        // half way: outlines that drew closer while they got simpler are sewn as well, and what
        // ended up behind other faces goes
        for (much, reach) in [(5, 0.3), (3, 0.45)] {
            if count(&s) <= target * much {
                continue;
            }
            if !collapse(&mut s, &regions, &mut guard, &fam, target * much, prm.max_error as f64, px, false, cancel) {
                return None;
            }
            s.sew(px * reach, &group, &regions);
            let p: Vec<[Vec3; 3]> = s.tri.iter().map(|t| t.map(|v| s.pos[v as usize].as_vec3())).collect();
            // lenses and extras do not hide what is behind them
            let wall: Vec<bool> = s.region.iter().map(|r| fam(regions[*r as usize].mat) != Family::Glass && !parts[regions[*r as usize].part].detachable).collect();
            let mut see = visibility(&p, &wall, cell, false);
            if prm.clear {
                let doors = |i: usize| parts[regions[s.region[i] as usize].part].opens;
                see.iter_mut().zip(ajar(&p, &wall, &doors, cell, false)).for_each(|(a, b)| *a = (*a).max(b));
            }
            guard = Guard::new(&s, &regions, &fam, parts.len());
            let mut keep = vec![true; s.tri.len()];
            for i in 0..see.len() {
                if see[i] == Seen::No && !regions[s.region[i] as usize].stays && guard.may_remove(&[s.region[i]]) {
                    keep[i] = false;
                    guard.count(s.region[i], -1);
                }
            }
            s.retain(&keep);
            guard.restore(&mut s, &mut group, &regions, &src, &seen, parts);
        }
    }
    for (limit, loose) in [(1.0, false), (1.0, true), (2.0, true)] {
        if count(&s) > target && !collapse(&mut s, &regions, &mut guard, &fam, target, prm.max_error as f64 * limit, px, loose, cancel) {
            return None;
        }
        if count(&s) > target && prm.hide {
            drop_pieces(&mut s, &mut guard, px * px * 2.0 * limit, target);
        }
    }
    s.clean();
    Guard::new(&s, &regions, &fam, parts.len()).restore(&mut s, &mut group, &regions, &src, &seen, parts);
    let floor = (count(&s) as f32 > target as f32 * 1.05 + 2.0).then(|| {
        let (_, size) = s.pieces();
        format!("{} separate pieces, each part and each lamp keeps at least one face, and no change larger than {:.0} cm", size.len(), prm.max_error * 200.0)
    });
    // ---- hand back
    let normals = corner_normals(&s);
    let mut out: Vec<Builder> = parts.iter().map(Builder::new).collect();
    for (i, t) in s.tri.iter().enumerate() {
        let r = &regions[s.region[i] as usize];
        if r.stays {
            continue;
        }
        let p = t.map(|v| s.pos[v as usize].as_vec3());
        let f = normal(t.map(|v| s.pos[v as usize])).normalize().as_vec3();
        let near = [0, 1, 2].map(|k| nearest(&src, r, p[k]));
        let c = [0, 1, 2].map(|k| {
            let (st, bary) = near[k];
            out[r.part].corner(&parts[r.part], &src[st], bary, r, p[k], normals[i][k], f, t[k])
        });
        out[r.part].tris.entry(r.mat).or_default().push(c);
    }
    if let (Some((to, m, uv)), Some(c)) = (prm.core, &filling) {
        for (t, n) in c.tri.iter().zip(corner_normals(c)) {
            let k = [0, 1, 2].map(|k| out[to].plain(c.pos[t[k] as usize].as_vec3(), n[k], uv, t[k], m));
            out[to].tris.entry(m).or_default().push(k);
        }
    }
    // ---- largest distance from what was visible to the result
    let all: Vec<[Vec3; 3]> = s.tri.iter().map(|t| t.map(|v| s.pos[v as usize].as_vec3())).collect();
    let mut grid = crate::metrics::SurfaceGrid::new(all);
    let parts = out
        .into_iter()
        .enumerate()
        .map(|(k, b)| {
            let used: Vec<bool> = (first[k]..first[k + 1]).map(|i| seen[i] == Seen::Yes && part_seen[k]).collect();
            let mut vs: Vec<(u32, Vec3)> = (first[k]..first[k + 1]).filter(|i| used[*i - first[k]]).flat_map(|i| [0, 1, 2].map(|c| (src[i].v[c], src[i].p[c]))).collect();
            vs.sort_by_key(|v| v.0);
            vs.dedup_by_key(|v| v.0);
            let error = vs.iter().map(|v| grid.distance_within(v.1, 1.0).min(1.0)).fold(0.0, f32::max);
            let (mesh, ids) = b.finish(&parts[k]);
            // input triangle order: a mirrored part only swapped corners, not triangles
            FarPartOut { mesh, ids, used, error }
        })
        .collect();
    Some(FarOut { parts, floor })
}

/// Smooth normals over the finished surface; an edge sharper than 40 degrees stays hard.
fn corner_normals(s: &Surface) -> Vec<[Vec3; 3]> {
    let mut at: Vec<Vec<(u32, DVec3, f64)>> = vec![Vec::new(); s.pos.len()];
    let faces: Vec<DVec3> = s.tri.iter().map(|t| normal(t.map(|v| s.pos[v as usize])).normalize()).collect();
    for (i, t) in s.tri.iter().enumerate() {
        for k in 0..3 {
            let p = [0, 1, 2].map(|j| s.pos[t[(k + j) % 3] as usize]);
            let angle = (p[1] - p[0]).angle_between(p[2] - p[0]);
            at[t[k] as usize].push((i as u32, faces[i], angle));
        }
    }
    let crease = 40f64.to_radians().cos();
    s.tri.iter().enumerate().map(|(i, t)| t.map(|v| at[v as usize].iter().filter(|x| x.1.dot(faces[i]) >= crease).map(|x| x.1 * x.2).sum::<DVec3>().normalize_or(faces[i]).as_vec3())).collect()
}

/// The point of the region's L0 surface nearest to `p`: (source triangle, barycentric).
fn nearest(src: &[Src], r: &Region, p: Vec3) -> (usize, [f32; 3]) {
    let mut best = (f32::MAX, 0, [1.0, 0.0, 0.0]);
    for &i in &r.src {
        let t = src[i as usize].p;
        let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        if (p - p.clamp(lo, hi)).length_squared() >= best.0 {
            continue;
        }
        let b = closest(p, t);
        let d = p.distance_squared(t[0] * b[0] + t[1] * b[1] + t[2] * b[2]);
        if d < best.0 {
            best = (d, i as usize, b);
        }
    }
    (best.1, best.2)
}

/// Collects one part's result.
struct Builder {
    inv: Mat4,
    turned: bool,
    pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    uvs: Vec<Vec<[f32; 2]>>,
    cols: Vec<Vec<[u8; 4]>>,
    ids: Vec<u32>,
    found: HashMap<(u32, usize, Vec<i32>), u32>,
    tris: BTreeMap<usize, Vec<[u32; 3]>>,
}

impl Builder {
    fn new(p: &FarPart) -> Builder {
        let n = p.mesh.positions.len();
        Builder {
            inv: p.world.inverse(),
            turned: p.world.determinant() < 0.0,
            pos: vec![],
            nrm: vec![],
            uvs: vec![vec![]; p.mesh.uvs.iter().filter(|u| u.len() == n).count()],
            cols: vec![vec![]; p.mesh.colors.iter().filter(|c| c.len() == n).count()],
            ids: vec![],
            found: HashMap::new(),
            tris: BTreeMap::new(),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, at: u32, mat: usize, p: Vec3, n: Vec3, uv: Vec<[f32; 2]>, col: Vec<[u8; 4]>, id: u32) -> u32 {
        // the same corner of the same surface vertex: one vertex
        let mut key: Vec<i32> = n.to_array().iter().map(|x| (x * 200.0).round() as i32).collect();
        key.extend(uv.iter().flatten().map(|x| (x * 1024.0).round() as i32));
        key.extend(col.iter().flatten().map(|x| *x as i32 / 8));
        key.push(id as i32);
        let next = self.pos.len() as u32;
        let v = *self.found.entry((at, mat, key)).or_insert(next);
        if v == next {
            self.pos.push(p);
            self.nrm.push(n);
            self.uvs.iter_mut().zip(uv).for_each(|(a, b)| a.push(b));
            self.cols.iter_mut().zip(col).for_each(|(a, b)| a.push(b));
            self.ids.push(id);
        }
        v
    }
    #[allow(clippy::too_many_arguments)]
    fn corner(&mut self, part: &FarPart, s: &Src, b: [f32; 3], r: &Region, p: Vec3, smooth: Vec3, face: Vec3, at: u32) -> u32 {
        let m = &part.mesh;
        let n = m.positions.len();
        let v = s.v.map(|i| i as usize);
        let top = (0..3).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap();
        let uv = m.uvs.iter().filter(|u| u.len() == n).map(|u| [0, 1].map(|k| u[v[0]][k] * b[0] + u[v[1]][k] * b[1] + u[v[2]][k] * b[2])).collect();
        // colours carry data (tint, dirt, burn): taken from a vertex, never mixed
        let col = m.colors.iter().filter(|c| c.len() == n).map(|c| c[v[top]]).collect();
        // the author's normal shades better than flat faces, where it still fits the surface
        let own = m.normals.as_ref().filter(|x| x.len() == n).map(|x| {
            let l = v.map(|i| Vec3::from(x[i]));
            (glam::Mat3::from_mat4(part.world).inverse().transpose() * (l[0] * b[0] + l[1] * b[1] + l[2] * b[2])).normalize_or_zero()
        });
        let nn = match own {
            Some(o) if o.dot(smooth) > 0.8 && o.dot(face) > 0.6 => (o + smooth).normalize(),
            _ => smooth,
        };
        self.push(at, r.mat, p, nn, uv, col, r.id)
    }
    /// A corner of the filling (`at` = its own vertex number, apart from the surface's).
    fn plain(&mut self, p: Vec3, n: Vec3, uv: [f32; 2], at: u32, mat: usize) -> u32 {
        let (u, c) = (vec![uv; self.uvs.len()], vec![[255; 4]; self.cols.len()]);
        self.push(u32::MAX - at, mat, p, n, u, c, 0)
    }
    fn finish(self, part: &FarPart) -> (Mesh, Option<Vec<u32>>) {
        let (mut mesh, mut ids) = self.reduced(part);
        if let Some((m, own)) = &part.stays {
            append(&mut mesh, ids.as_mut(), m, own.as_deref());
            // materials in the order of the source part again
            let place = |x: usize| part.mesh.submeshes.iter().position(|s| s.material == x).unwrap_or(usize::MAX);
            let mut subs = mesh.submeshes.clone();
            subs.sort_by_key(|s| place(s.material));
            let old = std::mem::take(&mut mesh.indices);
            for s in &mut subs {
                let from = s.start as usize;
                s.start = mesh.indices.len() as u32;
                mesh.indices.extend(&old[from..from + s.count as usize]);
            }
            mesh.submeshes = subs;
        }
        (mesh, ids)
    }
    /// The faces that were reduced.
    fn reduced(self, part: &FarPart) -> (Mesh, Option<Vec<u32>>) {
        let m = &part.mesh;
        let nm = glam::Mat3::from_mat4(part.world).transpose();
        let pos: Vec<[f32; 3]> = self.pos.iter().map(|p| self.inv.transform_point3(*p).to_array()).collect();
        // materials in the order of the source part
        let mut order: Vec<usize> = Vec::new();
        for x in m.submeshes.iter().map(|s| s.material).chain(self.tris.keys().copied()) {
            if !order.contains(&x) && self.tris.contains_key(&x) {
                order.push(x);
            }
        }
        let (mut indices, mut submeshes, mut new_of, mut from) = (Vec::new(), Vec::new(), vec![u32::MAX; pos.len()], Vec::<u32>::new());
        for x in order {
            let flat: Vec<u32> = self.tris[&x]
                .iter()
                .map(|t| if self.turned { [t[0], t[2], t[1]] } else { *t })
                .filter(|t| {
                    let p = t.map(|v| Vec3::from(pos[v as usize]));
                    t[0] != t[1] && t[1] != t[2] && t[0] != t[2] && (p[1] - p[0]).cross(p[2] - p[0]).length_squared() > 0.0
                })
                .flatten()
                .collect();
            if flat.is_empty() {
                continue;
            }
            let start = indices.len() as u32;
            for v in meshopt::optimize_vertex_cache(&flat, pos.len()) {
                if new_of[v as usize] == u32::MAX {
                    new_of[v as usize] = from.len() as u32;
                    from.push(v);
                }
                indices.push(new_of[v as usize]);
            }
            submeshes.push(SubMesh { material: x, start, count: indices.len() as u32 - start });
        }
        fn pick<T: Copy>(v: &[T], from: &[u32]) -> Vec<T> {
            from.iter().map(|i| v[*i as usize]).collect()
        }
        let nrm: Vec<[f32; 3]> = self.nrm.iter().map(|n| (nm * *n).normalize_or(Vec3::Y).to_array()).collect();
        let mut mesh = Mesh {
            name: m.name.clone(),
            positions: pick(&pos, &from),
            normals: Some(pick(&nrm, &from)),
            tangents: None,
            uvs: self.uvs.iter().map(|u| pick(u, &from)).collect(),
            colors: self.cols.iter().map(|c| pick(c, &from)).collect(),
            indices,
            submeshes,
            source_id: m.source_id,
        };
        if m.tangents.is_some() {
            mesh.tangents = Some(tangents(&mesh));
        }
        (mesh, part.ids.is_some().then(|| pick(&self.ids, &from)))
    }
}

/// Put the finished faces `m` behind the reduced ones. Channels `m` lacks are filled.
fn append(to: &mut Mesh, ids: Option<&mut Vec<u32>>, m: &Mesh, own: Option<&[u32]>) {
    let (base, n) = (to.positions.len() as u32, m.positions.len());
    fn fill<T: Copy>(v: Option<&Vec<T>>, n: usize, or: T) -> Vec<T> {
        v.filter(|v| v.len() == n).cloned().unwrap_or_else(|| vec![or; n])
    }
    to.positions.extend(&m.positions);
    if let Some(x) = &mut to.normals {
        x.extend(fill(m.normals.as_ref(), n, [0.0, 1.0, 0.0]));
    }
    if let Some(x) = &mut to.tangents {
        x.extend(fill(m.tangents.as_ref(), n, [1.0, 0.0, 0.0, 1.0]));
    }
    for (k, x) in to.uvs.iter_mut().enumerate() {
        x.extend(fill(m.uvs.get(k), n, [0.0; 2]));
    }
    for (k, x) in to.colors.iter_mut().enumerate() {
        x.extend(fill(m.colors.get(k), n, [255; 4]));
    }
    if let Some(x) = ids {
        x.extend(own.filter(|o| o.len() == n).map_or_else(|| vec![0; n], <[u32]>::to_vec));
    }
    let start = to.indices.len() as u32;
    to.indices.extend(m.indices.iter().map(|i| i + base));
    to.submeshes.extend(m.submeshes.iter().map(|s| SubMesh { material: s.material, start: start + s.start, count: s.count }));
}

/// Tangents from UV0 (Lengyel), square to the normal.
fn tangents(m: &Mesh) -> Vec<[f32; 4]> {
    let n = m.positions.len();
    let (mut t1, mut t2) = (vec![Vec3::ZERO; n], vec![Vec3::ZERO; n]);
    if let Some(uv) = m.uvs.first() {
        for t in m.indices.chunks_exact(3) {
            let i = [t[0] as usize, t[1] as usize, t[2] as usize];
            let p = i.map(|v| Vec3::from(m.positions[v]));
            let u = i.map(|v| glam::Vec2::from(uv[v]));
            let (e1, e2, d1, d2) = (p[1] - p[0], p[2] - p[0], u[1] - u[0], u[2] - u[0]);
            let det = d1.x * d2.y - d2.x * d1.y;
            if det.abs() > 1e-12 {
                for v in i {
                    t1[v] += (e1 * d2.y - e2 * d1.y) / det;
                    t2[v] += (e2 * d1.x - e1 * d2.x) / det;
                }
            }
        }
    }
    let ns = m.normals.as_ref().expect("built with normals");
    (0..n)
        .map(|v| {
            let nn = Vec3::from(ns[v]);
            let t = (t1[v] - nn * nn.dot(t1[v])).try_normalize().unwrap_or_else(|| nn.any_orthonormal_vector());
            [t.x, t.y, t.z, if nn.cross(t).dot(t2[v]) < 0.0 { -1.0 } else { 1.0 }]
        })
        .collect()
}
