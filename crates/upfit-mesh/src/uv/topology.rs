//! UV topology of one node + channel: UV vertices, UV edges, islands, seams, boundary loops,
//! pins, and the mapping between the 3D sub-selection and the UV selection (see `uv` docs).

use std::collections::{BTreeSet, HashMap};

use glam::Vec3;
use upfit_scene::edit_collision::decode_runs;
use upfit_scene::{Mesh, Scene};

use super::{pin_prop, SEAM_PROP, UV_EPS};
use crate::select::{ElementKind, SubSelection};
use crate::topo::NO_EDGE;
use crate::{node_mesh, MeshError, Topology};

/// One UV island (faces connected through shared UV edges).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Island {
    /// Triangles, ascending.
    pub faces: Vec<u32>,
    /// UV vertices, ascending.
    pub verts: Vec<u32>,
}

/// UV topology of a node's mesh on one channel. Rebuild after every applied edit (ids are not
/// stable across edits; face ids are).
#[derive(Debug, Clone)]
pub struct UvTopology {
    pub node: usize,
    pub mesh: usize,
    pub channel: u8,
    /// Logical (3D) topology the UV topology refines.
    pub topo: Topology,
    /// Render vertex -> UV vertex.
    pub uv_of_render: Vec<u32>,
    /// UV vertex -> UV value.
    pub uv: Vec<[f32; 2]>,
    /// UV vertex -> logical vertex.
    pub logical: Vec<u32>,
    /// Triangle -> its three UV corners (render order).
    pub faces: Vec<[u32; 3]>,
    /// UV edges `[a, b]`, `a < b`.
    pub edges: Vec<[u32; 2]>,
    /// UV edge -> logical edge ([`NO_EDGE`] for a degenerate side).
    pub edge_logical: Vec<u32>,
    /// Triangle -> UV edge of side `k` (corner k -> k+1), [`NO_EDGE`] when degenerate.
    pub face_edges: Vec<[u32; 3]>,
    /// Triangle -> island.
    pub island_of_face: Vec<u32>,
    pub islands: Vec<Island>,
    /// UV vertex pinned.
    pub pinned: Vec<bool>,
    /// Logical edges marked as seams (`upfit.uv.seams`).
    pub marked_seams: BTreeSet<u32>,
    members_start: Vec<u32>,
    members: Vec<u32>,
    edge_faces_start: Vec<u32>,
    edge_faces: Vec<u32>,
    vert_faces_start: Vec<u32>,
    vert_faces: Vec<u32>,
    /// Logical edge -> is a UV split.
    split_logical: Vec<bool>,
}

fn csr(n: usize, pairs: &[(u32, u32)]) -> (Vec<u32>, Vec<u32>) {
    let mut start = vec![0u32; n + 1];
    for &(k, _) in pairs {
        start[k as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut items = vec![0u32; pairs.len()];
    for &(k, v) in pairs {
        items[fill[k as usize] as usize] = v;
        fill[k as usize] += 1;
    }
    (start, items)
}

fn slice<'a>(start: &[u32], items: &'a [u32], k: u32) -> &'a [u32] {
    let k = k as usize;
    if k + 1 >= start.len() {
        return &[];
    }
    &items[start[k] as usize..start[k + 1] as usize]
}

fn same_uv(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() <= UV_EPS && (a[1] - b[1]).abs() <= UV_EPS || (a[0].is_nan() && b[0].is_nan())
}

/// Union-find with path halving.
pub(crate) struct Dsu(pub Vec<u32>);

impl Dsu {
    pub fn new(n: usize) -> Dsu {
        Dsu((0..n as u32).collect())
    }
    pub fn find(&mut self, mut x: u32) -> u32 {
        while self.0[x as usize] != x {
            let p = self.0[self.0[x as usize] as usize];
            self.0[x as usize] = p;
            x = p;
        }
        x
    }
    pub fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            let (lo, hi) = (a.min(b), a.max(b));
            self.0[hi as usize] = lo;
        }
    }
}

impl UvTopology {
    /// UV topology of `node` on `channel`.
    pub fn build(scene: &Scene, node: usize, channel: u8) -> Result<UvTopology, MeshError> {
        let (mi, m) = node_mesh(scene, node)?;
        let topo = Topology::for_node(scene, node, m);
        let pins = scene.nodes[node].props.iter().find(|(k, _)| *k == pin_prop(channel)).and_then(|(_, v)| decode_runs(v)).filter(|v| v.len() == m.positions.len());
        let seams = scene.nodes[node].props.iter().find(|(k, _)| k == SEAM_PROP).and_then(|(_, v)| decode_runs(v)).filter(|v| v.len() == m.indices.len() / 3);
        UvTopology::from_parts(node, mi, m, channel, topo, pins.as_deref(), seams.as_deref())
    }

    /// Build from an explicit logical topology (tests / tools).
    pub fn from_parts(node: usize, mesh: usize, m: &Mesh, channel: u8, topo: Topology, pins: Option<&[u32]>, seam_bits: Option<&[u32]>) -> Result<UvTopology, MeshError> {
        let uvs = m.uvs.get(channel as usize).ok_or_else(|| MeshError::Invalid(format!("mesh has no UV channel {channel} ({} channels)", m.uvs.len())))?;
        if uvs.len() != m.positions.len() {
            return Err(MeshError::Layout(format!("UV channel {channel} has {} values for {} vertices", uvs.len(), m.positions.len())));
        }
        let nr = m.positions.len();
        let mut uv_of_render = vec![u32::MAX; nr];
        let mut uv: Vec<[f32; 2]> = Vec::new();
        let mut logical: Vec<u32> = Vec::new();
        let mut members_pairs: Vec<(u32, u32)> = Vec::with_capacity(nr);
        for l in 0..topo.vertex_count() as u32 {
            let first = uv.len();
            for &r in topo.members(l) {
                let x = uvs[r as usize];
                let found = (first..uv.len()).find(|&u| same_uv(uv[u], x));
                let u = match found {
                    Some(u) => u,
                    None => {
                        uv.push(x);
                        logical.push(l);
                        uv.len() - 1
                    }
                };
                uv_of_render[r as usize] = u as u32;
                members_pairs.push((u as u32, r));
            }
        }
        // render vertices never referenced by the logical map (cannot happen) stay MAX
        let nu = uv.len();
        let (members_start, members) = csr(nu, &members_pairs);
        let nf = m.indices.len() / 3;
        let faces: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| uv_of_render[t[k] as usize])).collect();
        let mut edge_ix: HashMap<(u32, u32), u32> = HashMap::with_capacity(nf * 2);
        let mut edges = Vec::new();
        let mut edge_logical = Vec::new();
        let mut face_edges = Vec::with_capacity(nf);
        for (f, c) in faces.iter().enumerate() {
            let mut fe = [NO_EDGE; 3];
            for k in 0..3 {
                let le = topo.face_edges[f][k];
                let (a, b) = (c[k], c[(k + 1) % 3]);
                if le == NO_EDGE || a == b {
                    continue;
                }
                let key = (a.min(b), a.max(b));
                let next = edges.len() as u32;
                let e = *edge_ix.entry(key).or_insert(next);
                if e == next {
                    edges.push([key.0, key.1]);
                    edge_logical.push(le);
                }
                fe[k] = e;
            }
            face_edges.push(fe);
        }
        let ef_pairs: Vec<(u32, u32)> = face_edges.iter().enumerate().flat_map(|(f, fe)| fe.iter().filter(|&&e| e != NO_EDGE).map(move |&e| (e, f as u32))).collect();
        let (edge_faces_start, edge_faces) = csr(edges.len(), &ef_pairs);
        let vf_pairs: Vec<(u32, u32)> = faces.iter().enumerate().flat_map(|(f, c)| {
            let c = *c;
            (0..3).filter(move |&k| !c[..k].contains(&c[k])).map(move |k| (c[k], f as u32))
        }).collect();
        let (vert_faces_start, vert_faces) = csr(nu, &vf_pairs);
        // islands through shared UV edges
        let mut dsu = Dsu::new(nf);
        for e in 0..edges.len() as u32 {
            let fs = slice(&edge_faces_start, &edge_faces, e);
            for w in fs.windows(2) {
                dsu.union(w[0], w[1]);
            }
        }
        let mut island_of_root: HashMap<u32, u32> = HashMap::new();
        let mut island_of_face = vec![0u32; nf];
        let mut islands: Vec<Island> = Vec::new();
        for f in 0..nf as u32 {
            let r = dsu.find(f);
            let next = islands.len() as u32;
            let i = *island_of_root.entry(r).or_insert(next);
            if i == next {
                islands.push(Island::default());
            }
            island_of_face[f as usize] = i;
            islands[i as usize].faces.push(f);
        }
        for isl in islands.iter_mut() {
            let vs: BTreeSet<u32> = isl.faces.iter().flat_map(|&f| faces[f as usize]).collect();
            isl.verts = vs.into_iter().collect();
        }
        // splits: logical edge used by >1 UV edge
        let mut count = vec![0u8; topo.edge_count()];
        for &le in &edge_logical {
            count[le as usize] = count[le as usize].saturating_add(1);
        }
        let split_logical = count.iter().map(|&c| c > 1).collect();
        let pinned = (0..nu as u32).map(|u| pins.is_some_and(|p| slice(&members_start, &members, u).iter().any(|&r| p[r as usize] != 0))).collect();
        let mut marked_seams = BTreeSet::new();
        if let Some(bits) = seam_bits {
            for (f, &b) in bits.iter().enumerate() {
                for k in 0..3 {
                    if b & (1 << k) != 0 {
                        let e = topo.face_edges[f][k];
                        if e != NO_EDGE {
                            marked_seams.insert(e);
                        }
                    }
                }
            }
        }
        Ok(UvTopology {
            node,
            mesh,
            channel,
            topo,
            uv_of_render,
            uv,
            logical,
            faces,
            edges,
            edge_logical,
            face_edges,
            island_of_face,
            islands,
            pinned,
            marked_seams,
            members_start,
            members,
            edge_faces_start,
            edge_faces,
            vert_faces_start,
            vert_faces,
            split_logical,
        })
    }

    pub fn vertex_count(&self) -> usize {
        self.uv.len()
    }
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }
    pub fn island_count(&self) -> usize {
        self.islands.len()
    }
    /// Render vertices of UV vertex `u`.
    pub fn members(&self, u: u32) -> &[u32] {
        slice(&self.members_start, &self.members, u)
    }
    /// Triangles having UV edge `e` as a side.
    pub fn faces_of_edge(&self, e: u32) -> &[u32] {
        slice(&self.edge_faces_start, &self.edge_faces, e)
    }
    /// Triangles using UV vertex `u`.
    pub fn faces_of_vertex(&self, u: u32) -> &[u32] {
        slice(&self.vert_faces_start, &self.vert_faces, u)
    }
    /// Mesh-local 3D position of UV vertex `u`.
    pub fn position(&self, u: u32) -> Vec3 {
        self.topo.positions[self.logical[u as usize] as usize]
    }
    /// UV edge `e` lies on a UV split (its 3D edge has a different UV edge on the other side).
    pub fn is_seam(&self, e: u32) -> bool {
        self.split_logical[self.edge_logical[e as usize] as usize]
    }
    /// UV edge `e` has exactly one triangle (island border: a seam side or an open 3D border).
    pub fn is_boundary(&self, e: u32) -> bool {
        self.faces_of_edge(e).len() == 1
    }
    /// UV edge `e` lies on an open border of the 3D mesh (its logical edge has one triangle).
    pub fn is_open_edge(&self, e: u32) -> bool {
        self.topo.faces_of_edge(self.edge_logical[e as usize]).len() == 1
    }
    /// Logical edge `le` is a UV split on this channel.
    pub fn is_split_logical(&self, le: u32) -> bool {
        self.split_logical.get(le as usize).copied().unwrap_or(false)
    }
    /// Logical edges that are UV splits on this channel.
    pub fn seam_edges(&self) -> BTreeSet<u32> {
        (0..self.split_logical.len() as u32).filter(|&e| self.split_logical[e as usize]).collect()
    }
    /// UV edges on the other side(s) of the seam of UV edge `e` (same 3D edge, different UV edge).
    pub fn seam_partners(&self, e: u32) -> Vec<u32> {
        let le = self.edge_logical[e as usize];
        let mut out = Vec::new();
        for &f in self.topo.faces_of_edge(le) {
            for k in 0..3 {
                if self.topo.face_edges[f as usize][k] == le {
                    let x = self.face_edges[f as usize][k];
                    if x != e && x != NO_EDGE && !out.contains(&x) {
                        out.push(x);
                    }
                }
            }
        }
        out
    }
    /// Island of UV vertex `u` (the island of its first face).
    pub fn island_of_vertex(&self, u: u32) -> Option<u32> {
        self.faces_of_vertex(u).first().map(|&f| self.island_of_face[f as usize])
    }
    /// Boundary loops of island `i`: closed chains of boundary UV edges as UV vertex lists
    /// (first vertex not repeated). Open chains (non-manifold spots) are returned as they are.
    pub fn boundary_loops(&self, i: u32) -> Vec<Vec<u32>> {
        let Some(isl) = self.islands.get(i as usize) else { return Vec::new() };
        // directed boundary edges following face winding
        let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut n_edges = 0usize;
        for &f in &isl.faces {
            for k in 0..3 {
                let e = self.face_edges[f as usize][k];
                if e != NO_EDGE && self.is_boundary(e) {
                    let c = self.faces[f as usize];
                    next.entry(c[k]).or_default().push(c[(k + 1) % 3]);
                    n_edges += 1;
                }
            }
        }
        let mut loops = Vec::new();
        let mut starts: Vec<u32> = next.keys().copied().collect();
        starts.sort_unstable();
        for s in starts {
            while next.get(&s).is_some_and(|v| !v.is_empty()) {
                let mut lp = vec![s];
                let mut cur = s;
                for _ in 0..=n_edges {
                    let Some(list) = next.get_mut(&cur) else { break };
                    let Some(n) = list.pop() else { break };
                    if n == s {
                        break;
                    }
                    lp.push(n);
                    cur = n;
                }
                loops.push(lp);
            }
        }
        loops
    }
    /// UV area (signed, + = counter-clockwise) of triangle `f`.
    pub fn face_area_uv(&self, f: u32) -> f32 {
        let [a, b, c] = self.faces[f as usize].map(|u| self.uv[u as usize]);
        0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
    }
    /// 3D area of triangle `f` (mesh-local units).
    pub fn face_area_3d(&self, f: u32) -> f32 {
        0.5 * self.topo.face_normal_raw(f).length()
    }
    /// Bounds (min, max) of UV vertices `verts`.
    pub fn bounds(&self, verts: impl IntoIterator<Item = u32>) -> Option<([f32; 2], [f32; 2])> {
        let mut it = verts.into_iter();
        let first = self.uv[it.next()? as usize];
        let (mut lo, mut hi) = (first, first);
        for u in it {
            let p = self.uv[u as usize];
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        Some((lo, hi))
    }
    /// UV edge between UV vertices `a` and `b`.
    pub fn edge_between(&self, a: u32, b: u32) -> Option<u32> {
        let key = [a.min(b), a.max(b)];
        self.faces_of_vertex(a).iter().flat_map(|&f| self.face_edges[f as usize]).find(|&e| e != NO_EDGE && self.edges[e as usize] == key)
    }
}

/// Selection granularity of the UV view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UvElement {
    #[default]
    Vertex,
    Edge,
    Face,
    Island,
}

/// A selection in the UV view: UV vertex / UV edge / face (triangle) / island ids of one
/// [`UvTopology`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UvSelection {
    pub kind: UvElement,
    pub items: BTreeSet<u32>,
}

impl UvSelection {
    pub fn new(kind: UvElement, items: impl IntoIterator<Item = u32>) -> UvSelection {
        UvSelection { kind, items: items.into_iter().collect() }
    }
    pub fn vertices(items: impl IntoIterator<Item = u32>) -> UvSelection {
        UvSelection::new(UvElement::Vertex, items)
    }
    pub fn faces(items: impl IntoIterator<Item = u32>) -> UvSelection {
        UvSelection::new(UvElement::Face, items)
    }
    pub fn islands(items: impl IntoIterator<Item = u32>) -> UvSelection {
        UvSelection::new(UvElement::Island, items)
    }
    /// Every face of the topology.
    pub fn all(t: &UvTopology) -> UvSelection {
        UvSelection::faces(0..t.face_count() as u32)
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    /// UV vertices covered.
    pub fn verts(&self, t: &UvTopology) -> BTreeSet<u32> {
        match self.kind {
            UvElement::Vertex => self.items.iter().copied().filter(|&u| (u as usize) < t.vertex_count()).collect(),
            UvElement::Edge => self.items.iter().filter_map(|&e| t.edges.get(e as usize)).flatten().copied().collect(),
            UvElement::Face => self.items.iter().filter_map(|&f| t.faces.get(f as usize)).flatten().copied().collect(),
            UvElement::Island => self.items.iter().filter_map(|&i| t.islands.get(i as usize)).flat_map(|i| i.verts.iter().copied()).collect(),
        }
    }
    /// Faces covered: faces / islands as they are; vertices / edges = faces whose corners are
    /// all selected.
    pub fn face_set(&self, t: &UvTopology) -> BTreeSet<u32> {
        match self.kind {
            UvElement::Face => self.items.iter().copied().filter(|&f| (f as usize) < t.face_count()).collect(),
            UvElement::Island => self.items.iter().filter_map(|&i| t.islands.get(i as usize)).flat_map(|i| i.faces.iter().copied()).collect(),
            _ => {
                let vs = self.verts(t);
                let cand: BTreeSet<u32> = vs.iter().flat_map(|&u| t.faces_of_vertex(u).iter().copied()).collect();
                cand.into_iter().filter(|&f| t.faces[f as usize].iter().all(|u| vs.contains(u))).collect()
            }
        }
    }
    /// Faces touched (any corner selected).
    pub fn touched_faces(&self, t: &UvTopology) -> BTreeSet<u32> {
        match self.kind {
            UvElement::Face | UvElement::Island => self.face_set(t),
            _ => self.verts(t).iter().flat_map(|&u| t.faces_of_vertex(u).iter().copied()).collect(),
        }
    }
    /// Islands touched.
    pub fn islands_touched(&self, t: &UvTopology) -> BTreeSet<u32> {
        match self.kind {
            UvElement::Island => self.items.iter().copied().filter(|&i| (i as usize) < t.island_count()).collect(),
            _ => self.touched_faces(t).iter().map(|&f| t.island_of_face[f as usize]).collect(),
        }
    }
    /// The same selection at another granularity (vertices -> edges / faces = fully covered;
    /// anything -> island = touched islands).
    pub fn convert(&self, t: &UvTopology, kind: UvElement) -> UvSelection {
        if kind == self.kind {
            return self.clone();
        }
        let items: BTreeSet<u32> = match kind {
            UvElement::Vertex => self.verts(t),
            UvElement::Face => self.face_set(t),
            UvElement::Island => self.islands_touched(t),
            UvElement::Edge => {
                let vs = self.verts(t);
                (0..t.edge_count() as u32).filter(|&e| t.edges[e as usize].iter().all(|u| vs.contains(u))).collect()
            }
        };
        UvSelection { kind, items }
    }
}

/// Sticky selection (Blender): what else a picked UV vertex drags along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sticky {
    /// Only the picked UV vertex.
    Disabled,
    /// UV vertices at the same 3D vertex AND the same UV - which is exactly one UV vertex here
    /// (UV vertices are defined that way), so this equals `Disabled`.
    #[default]
    SharedLocation,
    /// Every UV vertex of the same 3D (logical) vertex, wherever it lies in UV.
    SharedVertex,
}

impl UvSelection {
    /// The selection widened by a sticky mode (vertex / edge selections; faces and islands are
    /// returned unchanged).
    pub fn sticky(&self, t: &UvTopology, mode: Sticky) -> UvSelection {
        if mode != Sticky::SharedVertex || matches!(self.kind, UvElement::Face | UvElement::Island) {
            return self.clone();
        }
        let ls: BTreeSet<u32> = self.verts(t).iter().map(|&u| t.logical[u as usize]).collect();
        let vs: BTreeSet<u32> = (0..t.vertex_count() as u32).filter(|&u| ls.contains(&t.logical[u as usize])).collect();
        match self.kind {
            UvElement::Vertex => UvSelection { kind: UvElement::Vertex, items: vs },
            _ => UvSelection { kind: UvElement::Edge, items: (0..t.edge_count() as u32).filter(|&e| t.edges[e as usize].iter().all(|u| vs.contains(u))).collect() },
        }
    }
}

/// Synced selection, 3D -> UV: the UV elements of the 3D sub-selection `sel` (logical ids of
/// `t.topo`). Vertices -> every UV vertex of those logical vertices; edges -> every UV edge on
/// those logical edges; faces -> the same faces.
pub fn uv_from_3d(t: &UvTopology, sel: &SubSelection) -> UvSelection {
    match sel.kind {
        ElementKind::Vertex => UvSelection::vertices((0..t.vertex_count() as u32).filter(|&u| sel.items.contains(&t.logical[u as usize]))),
        ElementKind::Edge => UvSelection::new(UvElement::Edge, (0..t.edge_count() as u32).filter(|&e| sel.items.contains(&t.edge_logical[e as usize]))),
        ElementKind::Face => UvSelection::faces(sel.items.iter().copied().filter(|&f| (f as usize) < t.face_count())),
    }
}

/// Synced selection, UV -> 3D: the logical elements of `sel` at granularity `kind`.
pub fn uv_to_3d(t: &UvTopology, sel: &UvSelection, kind: ElementKind) -> SubSelection {
    match kind {
        ElementKind::Vertex => SubSelection { kind, items: sel.verts(t).iter().map(|&u| t.logical[u as usize]).collect() },
        ElementKind::Edge => {
            let items = match sel.kind {
                UvElement::Edge => sel.items.iter().filter_map(|&e| t.edge_logical.get(e as usize).copied()).collect(),
                _ => {
                    let fs = sel.face_set(t);
                    let vs: BTreeSet<u32> = sel.verts(t).iter().map(|&u| t.logical[u as usize]).collect();
                    let mut out: BTreeSet<u32> = fs.iter().flat_map(|&f| t.topo.face_edges[f as usize]).filter(|&e| e != NO_EDGE).collect();
                    if sel.kind == UvElement::Vertex {
                        out.extend((0..t.topo.edge_count() as u32).filter(|&e| t.topo.edges[e as usize].iter().all(|l| vs.contains(l))));
                    }
                    out
                }
            };
            SubSelection { kind, items }
        }
        ElementKind::Face => SubSelection { kind, items: sel.face_set(t) },
    }
}
