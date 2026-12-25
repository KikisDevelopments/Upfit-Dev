//! Vertex-colour editing primitives: sparse colour deltas, channel masks, and the
//! geometry tools behind the app's Vertex Paint panel (smooth, nearest-vertex transfer between
//! LODs, ambient-occlusion bake). Pure functions over [`Mesh`] data so they are testable without
//! a GPU; the app supplies display-space positions where it has them.
//!
//! GTA V Colour0 meaning: R = ambient occlusion (255 = none), G = crash
//! deformation weight, B = burn mask, A = shader-dependent (light ID 0..18 on
//! `vehicle_lightsemissive`, dial group 0..2 on `vehicle_dash_emissive`, tint switch 0/255 on
//! `vehicle_vehglass`, opacity on badges, snow on `*_enveff`).

use crate::Mesh;

pub type Rgba = [u8; 4];

/// Colour the exporter writes for a mesh without a colour set (vanilla default).
pub const DEFAULT_COLOR: Rgba = [255, 255, 255, 255];

/// Which Colour0 channels a tool writes (bit 0 = R ... bit 3 = A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChannelMask(pub u8);

impl ChannelMask {
    pub const R: ChannelMask = ChannelMask(1);
    pub const G: ChannelMask = ChannelMask(2);
    pub const B: ChannelMask = ChannelMask(4);
    pub const A: ChannelMask = ChannelMask(8);
    pub const RGB: ChannelMask = ChannelMask(7);
    pub const RGBA: ChannelMask = ChannelMask(15);

    pub fn has(self, ch: usize) -> bool {
        self.0 & (1 << ch) != 0
    }
    pub fn parse(s: &str) -> Option<ChannelMask> {
        let mut m = 0u8;
        for c in s.trim().to_ascii_lowercase().chars() {
            m |= match c {
                'r' => 1,
                'g' => 2,
                'b' => 4,
                'a' => 8,
                _ => return None,
            };
        }
        (m != 0).then_some(ChannelMask(m))
    }
    pub fn label(self) -> String {
        let mut s = String::new();
        for (k, c) in ['R', 'G', 'B', 'A'].into_iter().enumerate() {
            if self.has(k) {
                s.push(c);
            }
        }
        s
    }
}

/// `old` moved toward `value` by `w` (0..1) on the masked channels (rounded; w = 1 sets exactly).
pub fn blend(old: Rgba, value: Rgba, mask: ChannelMask, w: f32) -> Rgba {
    let w = w.clamp(0.0, 1.0);
    let mut out = old;
    for k in 0..4 {
        if mask.has(k) {
            out[k] = if w >= 1.0 { value[k] } else { (old[k] as f32 + (value[k] as f32 - old[k] as f32) * w).round().clamp(0.0, 255.0) as u8 };
        }
    }
    out
}

/// Sparse change of one colour set: strictly increasing vertex indices with the colour before
/// and after. This is what undo steps and journal ops store (never the whole buffer).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VcolDelta {
    pub verts: Vec<u32>,
    pub from: Vec<Rgba>,
    pub to: Vec<Rgba>,
}

impl VcolDelta {
    /// Build from (vertex, old, new) triples in any order; later duplicates win for `to`, the
    /// first one for `from`; unchanged vertices are dropped.
    pub fn from_changes(mut ch: Vec<(u32, Rgba, Rgba)>) -> VcolDelta {
        ch.sort_by_key(|c| c.0);
        let mut d = VcolDelta::default();
        for (v, f, t) in ch {
            if d.verts.last() == Some(&v) {
                *d.to.last_mut().unwrap() = t;
            } else {
                d.verts.push(v);
                d.from.push(f);
                d.to.push(t);
            }
        }
        d.prune();
        d
    }

    /// Delta that turns `colors` into `new` at `verts` (vertices whose value would not change are
    /// skipped).
    pub fn between(colors: &[Rgba], changes: impl IntoIterator<Item = (u32, Rgba)>) -> VcolDelta {
        VcolDelta::from_changes(changes.into_iter().filter_map(|(v, t)| colors.get(v as usize).map(|&f| (v, f, t))).collect())
    }

    fn prune(&mut self) {
        let mut k = 0;
        for i in 0..self.verts.len() {
            if self.from[i] != self.to[i] {
                self.verts[k] = self.verts[i];
                self.from[k] = self.from[i];
                self.to[k] = self.to[i];
                k += 1;
            }
        }
        self.verts.truncate(k);
        self.from.truncate(k);
        self.to.truncate(k);
    }

    pub fn len(&self) -> usize {
        self.verts.len()
    }
    pub fn is_empty(&self) -> bool {
        self.verts.is_empty()
    }

    pub fn invert(&self) -> VcolDelta {
        VcolDelta { verts: self.verts.clone(), from: self.to.clone(), to: self.from.clone() }
    }

    /// `self` followed by `next` as one delta (union; `from` of the first touch, `to` of the
    /// last). Vertices that end where they started are dropped.
    pub fn then(&self, next: &VcolDelta) -> VcolDelta {
        let mut out = VcolDelta::default();
        let (mut i, mut j) = (0, 0);
        while i < self.verts.len() || j < next.verts.len() {
            let a = self.verts.get(i).copied().unwrap_or(u32::MAX);
            let b = next.verts.get(j).copied().unwrap_or(u32::MAX);
            if a < b {
                out.push(a, self.from[i], self.to[i]);
                i += 1;
            } else if b < a {
                out.push(b, next.from[j], next.to[j]);
                j += 1;
            } else {
                out.push(a, self.from[i], next.to[j]);
                i += 1;
                j += 1;
            }
        }
        out.prune();
        out
    }

    fn push(&mut self, v: u32, f: Rgba, t: Rgba) {
        self.verts.push(v);
        self.from.push(f);
        self.to.push(t);
    }

    /// Precondition check: every `from` equals the current colour.
    pub fn check(&self, colors: &[Rgba]) -> Result<(), String> {
        if !self.verts.windows(2).all(|w| w[0] < w[1]) || self.from.len() != self.verts.len() || self.to.len() != self.verts.len() {
            return Err("vertex colour delta is malformed (indices must be strictly increasing, one from/to per vertex)".into());
        }
        for (k, &v) in self.verts.iter().enumerate() {
            match colors.get(v as usize) {
                None => return Err(format!("vertex {v} out of range ({} vertices)", colors.len())),
                Some(c) if *c != self.from[k] => return Err(format!("vertex {v} colour is {c:?}, expected {:?}", self.from[k])),
                _ => {}
            }
        }
        Ok(())
    }

    /// Write `to` (after [`VcolDelta::check`]).
    pub fn write(&self, colors: &mut [Rgba]) {
        for (k, &v) in self.verts.iter().enumerate() {
            colors[v as usize] = self.to[k];
        }
    }

    /// Smallest and largest vertex touched.
    pub fn span(&self) -> Option<(u32, u32)> {
        Some((*self.verts.first()?, *self.verts.last()?))
    }
}

/// The colours the exporter writes for set `set` (the set, or [`DEFAULT_COLOR`] when missing).
pub fn colors_or_default(m: &Mesh, set: usize) -> Vec<Rgba> {
    m.colors.get(set).cloned().unwrap_or_else(|| vec![DEFAULT_COLOR; m.positions.len()])
}

// ----------------------------------------------------------------------- compact text codec

/// Compact text form used by the project journal: `verts` as ranges (`"0-41,57,60-63"`),
/// colours as runs of `count*rrggbbaa` (`"3*ffffffff,1*0c0c0cff"`).
pub fn encode_verts(v: &[u32]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j + 1 < v.len() && v[j + 1] == v[j] + 1 {
            j += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        if j > i {
            out.push_str(&format!("{}-{}", v[i], v[j]));
        } else {
            out.push_str(&v[i].to_string());
        }
        i = j + 1;
    }
    out
}

pub fn decode_verts(s: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for p in s.split(',').filter(|p| !p.is_empty()) {
        match p.split_once('-') {
            Some((a, b)) => {
                let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                if b < a {
                    return None;
                }
                out.extend(a..=b);
            }
            None => out.push(p.trim().parse().ok()?),
        }
    }
    Some(out)
}

pub fn encode_colors(c: &[Rgba]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let mut j = i;
        while j + 1 < c.len() && c[j + 1] == c[i] {
            j += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        let x = c[i];
        out.push_str(&format!("{}*{:02x}{:02x}{:02x}{:02x}", j - i + 1, x[0], x[1], x[2], x[3]));
        i = j + 1;
    }
    out
}

pub fn decode_colors(s: &str) -> Option<Vec<Rgba>> {
    let mut out = Vec::new();
    for p in s.split(',').filter(|p| !p.is_empty()) {
        let (n, h) = p.split_once('*')?;
        let n: usize = n.trim().parse().ok()?;
        let h = h.trim();
        if h.len() != 8 {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()?;
        out.extend(std::iter::repeat_n(v.to_be_bytes(), n));
    }
    Some(out)
}

// ------------------------------------------------------------------------------- geometry

/// Vertex -> representative of its position group (UV / normal seams split vertices that the
/// paint tools must treat as one point). Exact float equality on the source positions.
pub fn weld_groups(positions: &[[f32; 3]]) -> Vec<u32> {
    let mut map: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::with_capacity(positions.len());
    positions
        .iter()
        .enumerate()
        .map(|(i, p)| *map.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(i as u32))
        .collect()
}

/// One-ring neighbours over the welded mesh (neighbour lists hold representatives).
pub fn adjacency(indices: &[u32], weld: &[u32]) -> Vec<Vec<u32>> {
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); weld.len()];
    for t in indices.chunks_exact(3) {
        let r = [weld[t[0] as usize], weld[t[1] as usize], weld[t[2] as usize]];
        for a in 0..3 {
            for b in 0..3 {
                if r[a] != r[b] && !adj[r[a] as usize].contains(&r[b]) {
                    adj[r[a] as usize].push(r[b]);
                }
            }
        }
    }
    adj
}

/// Laplacian smoothing of the masked channels on the vertices with `weight > 0` (`weights`
/// per vertex, e.g. brush falloff or 1 for a whole node). `iterations` passes; each pass moves
/// a vertex toward the average of its welded one-ring by `strength * weight`. Returns the new
/// colours of the affected vertices (all members of a welded group get the same value).
pub fn smooth(indices: &[u32], positions: &[[f32; 3]], colors: &[Rgba], weights: &[f32], mask: ChannelMask, strength: f32, iterations: u32) -> Vec<(u32, Rgba)> {
    let weld = weld_groups(positions);
    let adj = adjacency(indices, &weld);
    let n = colors.len();
    // working colour per representative (float)
    let mut cur: Vec<[f32; 4]> = vec![[0.0; 4]; n];
    let mut cnt = vec![0u32; n];
    for v in 0..n {
        let r = weld[v] as usize;
        for k in 0..4 {
            cur[r][k] += colors[v][k] as f32;
        }
        cnt[r] += 1;
    }
    let mut wrep = vec![0f32; n];
    for v in 0..n {
        let r = weld[v] as usize;
        wrep[r] = wrep[r].max(weights.get(v).copied().unwrap_or(0.0));
    }
    for r in 0..n {
        if cnt[r] > 0 {
            for k in 0..4 {
                cur[r][k] /= cnt[r] as f32;
            }
        }
    }
    for _ in 0..iterations.max(1) {
        let prev = cur.clone();
        for r in 0..n {
            let w = wrep[r] * strength.clamp(0.0, 1.0);
            if cnt[r] == 0 || w <= 0.0 || adj[r].is_empty() {
                continue;
            }
            let mut avg = [0f32; 4];
            for &nb in &adj[r] {
                for k in 0..4 {
                    avg[k] += prev[nb as usize][k];
                }
            }
            for k in 0..4 {
                if mask.has(k) {
                    let a = avg[k] / adj[r].len() as f32;
                    cur[r][k] = prev[r][k] + (a - prev[r][k]) * w;
                }
            }
        }
    }
    let mut out = Vec::new();
    for v in 0..n {
        if weights.get(v).copied().unwrap_or(0.0) <= 0.0 && wrep[weld[v] as usize] <= 0.0 {
            continue;
        }
        let r = weld[v] as usize;
        let mut c = colors[v];
        for k in 0..4 {
            if mask.has(k) {
                c[k] = cur[r][k].round().clamp(0.0, 255.0) as u8;
            }
        }
        if c != colors[v] {
            out.push((v as u32, c));
        }
    }
    out
}

/// Static k-d tree over points (nearest-neighbour queries for LOD transfer).
pub struct PointGrid {
    pts: Vec<[f32; 3]>,
    /// point indices in tree order (implicit balanced tree: median of each range is the node)
    order: Vec<u32>,
    /// split axis per tree position
    axis: Vec<u8>,
}

impl PointGrid {
    pub fn new(pts: &[[f32; 3]]) -> PointGrid {
        let mut order: Vec<u32> = (0..pts.len() as u32).collect();
        let mut axis = vec![0u8; pts.len()];
        fn build(pts: &[[f32; 3]], ord: &mut [u32], ax: &mut [u8]) {
            if ord.len() <= 1 {
                return;
            }
            let mut mn = [f32::MAX; 3];
            let mut mx = [f32::MIN; 3];
            for &i in ord.iter() {
                for k in 0..3 {
                    mn[k] = mn[k].min(pts[i as usize][k]);
                    mx[k] = mx[k].max(pts[i as usize][k]);
                }
            }
            let e = [mx[0] - mn[0], mx[1] - mn[1], mx[2] - mn[2]];
            let a = if e[0] >= e[1] && e[0] >= e[2] { 0 } else if e[1] >= e[2] { 1 } else { 2 };
            let mid = ord.len() / 2;
            ord.select_nth_unstable_by(mid, |x, y| pts[*x as usize][a].total_cmp(&pts[*y as usize][a]));
            ax[mid] = a as u8;
            let (l, r) = ord.split_at_mut(mid);
            let (al, ar) = ax.split_at_mut(mid);
            build(pts, l, al);
            build(pts, &mut r[1..], &mut ar[1..]);
        }
        build(pts, &mut order, &mut axis);
        PointGrid { pts: pts.to_vec(), order, axis }
    }

    /// Nearest point index and its distance.
    pub fn nearest(&self, p: [f32; 3]) -> Option<(u32, f32)> {
        if self.pts.is_empty() {
            return None;
        }
        let mut best = (u32::MAX, f32::MAX);
        self.search(0, self.order.len(), p, &mut best);
        Some((best.0, best.1.sqrt()))
    }

    fn search(&self, lo: usize, hi: usize, p: [f32; 3], best: &mut (u32, f32)) {
        if lo >= hi {
            return;
        }
        let mid = lo + (hi - lo) / 2;
        let i = self.order[mid];
        let q = self.pts[i as usize];
        let d2 = (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2);
        if d2 < best.1 {
            *best = (i, d2);
        }
        if hi - lo == 1 {
            return;
        }
        let a = self.axis[mid] as usize;
        let diff = p[a] - q[a];
        let (near, far) = if diff < 0.0 { ((lo, mid), (mid + 1, hi)) } else { ((mid + 1, hi), (lo, mid)) };
        self.search(near.0, near.1, p, best);
        if diff * diff < best.1 {
            self.search(far.0, far.1, p, best);
        }
    }
}

/// Copy the masked channels from the nearest source vertex (ZModeler workflow: paint L0, copy
/// to L1..L4). Positions must be in one common space (world). Returns new colours for `dst`
/// plus the largest source distance used.
pub fn transfer_nearest(src_pos: &[[f32; 3]], src_col: &[Rgba], dst_pos: &[[f32; 3]], dst_col: &[Rgba], mask: ChannelMask) -> (Vec<Rgba>, f32) {
    let g = PointGrid::new(src_pos);
    let mut worst = 0f32;
    let out = dst_pos
        .iter()
        .zip(dst_col)
        .map(|(p, c)| match g.nearest(*p) {
            Some((i, d)) => {
                worst = worst.max(d);
                blend(*c, src_col[i as usize], mask, 1.0)
            }
            None => *c,
        })
        .collect();
    (out, worst)
}

// ------------------------------------------------------------------------------ AO bake

/// Triangle BVH for occlusion rays (median split, 4 triangles per leaf).
pub struct Bvh {
    tris: Vec<[[f32; 3]; 3]>,
    nodes: Vec<BvhNode>,
    order: Vec<u32>,
}

#[derive(Clone, Copy)]
struct BvhNode {
    min: [f32; 3],
    max: [f32; 3],
    /// leaf: first index into `order` and count; inner: left child, count = 0 (right = left + 1 is not
    /// guaranteed, so store both)
    a: u32,
    b: u32,
    leaf: bool,
}

impl Bvh {
    pub fn new(tris: Vec<[[f32; 3]; 3]>) -> Bvh {
        let mut order: Vec<u32> = (0..tris.len() as u32).collect();
        let cent: Vec<[f32; 3]> = tris.iter().map(|t| [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0)).collect();
        let mut nodes = Vec::new();
        fn bounds(tris: &[[[f32; 3]; 3]], ix: &[u32]) -> ([f32; 3], [f32; 3]) {
            let mut mn = [f32::MAX; 3];
            let mut mx = [f32::MIN; 3];
            for &i in ix {
                for p in &tris[i as usize] {
                    for k in 0..3 {
                        mn[k] = mn[k].min(p[k]);
                        mx[k] = mx[k].max(p[k]);
                    }
                }
            }
            (mn, mx)
        }
        fn build(tris: &[[[f32; 3]; 3]], cent: &[[f32; 3]], order: &mut [u32], base: u32, nodes: &mut Vec<BvhNode>) -> u32 {
            let (mn, mx) = bounds(tris, order);
            let id = nodes.len() as u32;
            nodes.push(BvhNode { min: mn, max: mx, a: base, b: order.len() as u32, leaf: true });
            if order.len() <= 4 {
                return id;
            }
            let ext = [0, 1, 2].map(|k| mx[k] - mn[k]);
            let ax = if ext[0] >= ext[1] && ext[0] >= ext[2] { 0 } else if ext[1] >= ext[2] { 1 } else { 2 };
            let mid = order.len() / 2;
            order.select_nth_unstable_by(mid, |a, b| cent[*a as usize][ax].total_cmp(&cent[*b as usize][ax]));
            let (l, r) = order.split_at_mut(mid);
            let li = build(tris, cent, l, base, nodes);
            let ri = build(tris, cent, r, base + mid as u32, nodes);
            nodes[id as usize] = BvhNode { min: mn, max: mx, a: li, b: ri, leaf: false };
            id
        }
        if !tris.is_empty() {
            build(&tris, &cent, &mut order, 0, &mut nodes);
        }
        Bvh { tris, nodes, order }
    }

    /// True when a ray from `o` along unit `d` hits a triangle at distance in (tmin, tmax).
    pub fn occluded(&self, o: [f32; 3], d: [f32; 3], tmin: f32, tmax: f32) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let inv = d.map(|x| if x.abs() > 1e-12 { 1.0 / x } else { 1e12f32.copysign(x) });
        let mut stack = vec![0u32];
        while let Some(n) = stack.pop() {
            let nd = self.nodes[n as usize];
            // slab test
            let mut t0 = tmin;
            let mut t1 = tmax;
            for k in 0..3 {
                let a = (nd.min[k] - o[k]) * inv[k];
                let b = (nd.max[k] - o[k]) * inv[k];
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
            if t0 > t1 {
                continue;
            }
            if nd.leaf {
                for &ti in &self.order[nd.a as usize..(nd.a + nd.b) as usize] {
                    if let Some(t) = ray_tri(o, d, &self.tris[ti as usize]) {
                        if t > tmin && t < tmax {
                            return true;
                        }
                    }
                }
            } else {
                stack.push(nd.a);
                stack.push(nd.b);
            }
        }
        false
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn ray_tri(o: [f32; 3], d: [f32; 3], t: &[[f32; 3]; 3]) -> Option<f32> {
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, t[0]);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(dot(e2, q) * inv)
}

/// Hemisphere ambient occlusion per point: fraction of `samples` cosine-weighted rays around
/// the normal that miss `bvh` within `max_dist` (`two_sided`: also try the flipped normal and
/// keep the more open side - for parts whose normals ZModeler's X-mirror flipped; it makes
/// inner faces of thin shells read as open, so it is off by default). Returns visibility 0 (fully occluded) .. 1 (open). Deterministic
/// (low-discrepancy directions), multithreaded.
///
/// Limits: occluders are only the triangles given (the node or the visible LOD set, not the
/// game world), no bounce light, normals are the mesh's (ZModeler mirror flips are handled by
/// optionally trying both sides).
#[allow(clippy::too_many_arguments)]
pub fn bake_ao(bvh: &Bvh, points: &[[f32; 3]], normals: &[[f32; 3]], samples: u32, max_dist: f32, bias: f32, two_sided: bool) -> Vec<f32> {
    let samples = samples.clamp(4, 512);
    // Fibonacci hemisphere, cosine-weighted, around +Z
    let dirs: Vec<[f32; 3]> = (0..samples)
        .map(|i| {
            let u = (i as f32 + 0.5) / samples as f32;
            let r = u.sqrt();
            let phi = i as f32 * 2.399_963_1;
            [r * phi.cos(), r * phi.sin(), (1.0 - u).max(0.0).sqrt()]
        })
        .collect();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    let chunk = points.len().div_ceil(threads).max(1);
    let mut out = vec![1f32; points.len()];
    std::thread::scope(|sc| {
        for (ci, slot) in out.chunks_mut(chunk).enumerate() {
            let dirs = &dirs;
            sc.spawn(move || {
                for (k, o) in slot.iter_mut().enumerate() {
                    let i = ci * chunk + k;
                    let p = points[i];
                    let mut n = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
                    let l = dot(n, n).sqrt();
                    if l < 1e-8 {
                        n = [0.0, 1.0, 0.0];
                    } else {
                        n = n.map(|x| x / l);
                    }
                    let mut best = 0f32;
                    for side in if two_sided { &[1.0f32, -1.0][..] } else { &[1.0f32][..] } {
                        let nn = n.map(|x| x * *side);
                        // tangent frame
                        let a = if nn[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
                        let t = {
                            let c = cross(a, nn);
                            let l = dot(c, c).sqrt();
                            c.map(|x| x / l)
                        };
                        let b = cross(nn, t);
                        let origin = [p[0] + nn[0] * bias, p[1] + nn[1] * bias, p[2] + nn[2] * bias];
                        let mut open = 0u32;
                        for d in dirs {
                            let w = [0, 1, 2].map(|k| t[k] * d[0] + b[k] * d[1] + nn[k] * d[2]);
                            if !bvh.occluded(origin, w, 0.0, max_dist) {
                                open += 1;
                            }
                        }
                        best = best.max(open as f32 / dirs.len() as f32);
                        if best >= 0.999 {
                            break;
                        }
                    }
                    *o = best;
                }
            });
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_merge_invert_and_codec() {
        let base = vec![[255u8, 255, 255, 255]; 6];
        let a = VcolDelta::between(&base, [(1, [0, 255, 255, 255]), (3, [10, 255, 255, 255])]);
        assert_eq!(a.verts, vec![1, 3]);
        let mut c = base.clone();
        a.check(&c).unwrap();
        a.write(&mut c);
        let b = VcolDelta::between(&c, [(3, [255, 255, 255, 255]), (4, [1, 2, 3, 4])]);
        let m = a.then(&b);
        // vertex 3 went back to its start: dropped
        assert_eq!(m.verts, vec![1, 4]);
        b.write(&mut c);
        let mut d = base.clone();
        m.write(&mut d);
        assert_eq!(c, d);
        m.invert().check(&c).unwrap();
        m.invert().write(&mut c);
        assert_eq!(c, base);
        // stale precondition
        assert!(m.invert().check(&base).is_err());
        // codec
        let v = vec![0, 1, 2, 3, 7, 9, 10];
        assert_eq!(encode_verts(&v), "0-3,7,9-10");
        assert_eq!(decode_verts(&encode_verts(&v)).unwrap(), v);
        let cs = vec![[1, 2, 3, 4], [1, 2, 3, 4], [255, 0, 0, 18]];
        assert_eq!(encode_colors(&cs), "2*01020304,1*ff000012");
        assert_eq!(decode_colors(&encode_colors(&cs)).unwrap(), cs);
        assert_eq!(ChannelMask::parse("rgb"), Some(ChannelMask::RGB));
        assert_eq!(blend([0, 0, 0, 0], [255, 255, 255, 255], ChannelMask::G, 0.5), [0, 128, 0, 0]);
    }

    fn grid_mesh(n: usize) -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut p = Vec::new();
        for y in 0..n {
            for x in 0..n {
                p.push([x as f32, 0.0, y as f32]);
            }
        }
        let mut ix = Vec::new();
        for y in 0..n - 1 {
            for x in 0..n - 1 {
                let a = (y * n + x) as u32;
                ix.extend([a, a + 1, a + n as u32, a + 1, a + n as u32 + 1, a + n as u32]);
            }
        }
        (p, ix)
    }

    #[test]
    fn kdtree_matches_brute_force() {
        let mut x = 12345u32;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x % 10_000) as f32 / 1000.0
        };
        let pts: Vec<[f32; 3]> = (0..2000).map(|_| [rnd(), rnd() * 0.1, rnd()]).collect();
        let g = PointGrid::new(&pts);
        for _ in 0..300 {
            let q = [rnd() * 1.2 - 1.0, rnd(), rnd()];
            let (i, d) = g.nearest(q).unwrap();
            let bd = pts.iter().map(|p| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()).fold(f32::MAX, f32::min);
            assert!((d - bd).abs() < 1e-5, "{i} {d} vs {bd}");
        }
    }

    #[test]
    fn smooth_spreads_and_respects_mask() {
        let (p, ix) = grid_mesh(5);
        let mut c = vec![[255u8, 255, 255, 255]; p.len()];
        c[12] = [0, 0, 0, 0];
        let w = vec![1.0; p.len()];
        let out = smooth(&ix, &p, &c, &w, ChannelMask::R, 1.0, 1);
        let get = |v: u32| out.iter().find(|x| x.0 == v).map(|x| x.1);
        // centre rises, neighbours drop, G/B/A untouched
        assert!(get(12).unwrap()[0] > 0 && get(12).unwrap()[1] == 0);
        assert!(get(11).unwrap()[0] < 255);
        assert!(out.iter().all(|(v, c2)| c2[1] == c[*v as usize][1]));
    }

    #[test]
    fn nearest_transfer_and_ao() {
        let (p, ix) = grid_mesh(6);
        let src_c: Vec<Rgba> = (0..p.len()).map(|i| [i as u8, 7, 7, 7]).collect();
        let dst: Vec<[f32; 3]> = p.iter().map(|q| [q[0] + 0.1, q[1], q[2] - 0.1]).collect();
        let (out, worst) = transfer_nearest(&p, &src_c, &dst, &vec![[0; 4]; dst.len()], ChannelMask::R);
        assert!(worst < 0.2);
        assert!(out.iter().enumerate().all(|(i, c)| c[0] == i as u8 && c[1] == 0));
        // AO: a floor under a roof is occluded, an open floor is not
        let tris: Vec<[[f32; 3]; 3]> = ix.chunks(3).map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]]).collect();
        let mut roof = tris.clone();
        for t in &mut roof {
            for v in t.iter_mut() {
                v[1] = 0.5;
            }
        }
        let open = Bvh::new(tris.clone());
        let covered = Bvh::new([tris, roof].concat());
        let pts = vec![[2.5, 0.0, 2.5]];
        let nrm = vec![[0.0, 1.0, 0.0]];
        let a = bake_ao(&open, &pts, &nrm, 64, 10.0, 1e-3, false);
        let b = bake_ao(&covered, &pts, &nrm, 64, 10.0, 1e-3, false);
        assert!(a[0] > 0.99, "{a:?}");
        // the roof blocks the floor's upper hemisphere (edge rays escape)
        assert!(b[0] < 0.3, "{b:?}");
        // two-sided: the open underside wins
        let b2 = bake_ao(&covered, &pts, &nrm, 64, 10.0, 1e-3, true);
        assert!(b2[0] > 0.99, "{b2:?}");
        let c = bake_ao(&covered, &[[2.5, 0.25, 2.5]], &nrm, 64, 10.0, 1e-3, true);
        assert!(c[0] < 0.2, "{c:?}");
    }
}
