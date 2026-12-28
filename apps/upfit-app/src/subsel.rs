//! Sub-object selection levels in the viewport: vertex, edge, polygon, element.
//!
//! * **Logical vertices.** z3d meshes split a vertex wherever UVs or normals differ (seams). The
//!   user sees ONE vertex there, so every pick / rectangle / count works on logical vertices
//!   (raw vertices welded by position, [`Topo`]) and the stored selection always holds every raw
//!   copy, so a move keeps seams closed. The weld rule comes from the core
//!   (`crate::mesh_api::logical_vertices`) so the app and the operations agree.
//! * **Picking** uses the render scene (display-space positions, the same buffers the viewport
//!   draws): a ray hit for the surface under the cursor, then the nearest vertex / edge of that
//!   face in screen space. "Select through" off (default for vertex / edge rectangles: ignore
//!   back faces) drops elements whose normal faces away from the camera; on = everything in the
//!   rectangle, also the far side.
//! * **Drawing.** Faces (polygon, element) and edges go through the GPU overlay
//!   (`rebuild_selection_overlay`); vertex dots, the hover highlight and the hovered vertex's
//!   normal are painted with egui on top.
//! * **Speed.** Topology is built per node on first use and cached until the next document edit;
//!   per-frame work is projection of the nodes involved only. Timings land in `SubSelUi::timing`
//!   (`dump` prints them) so frame cost can be measured on the sample car.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use glam::{Mat4, Vec3, Vec4Swizzles};

use crate::app::State;
use crate::selection::{Combine, EdgeMap, FaceMap, NodeId, SelectMode, VertMap};

/// Logical topology of one node's mesh: the core's [`upfit_mesh::Topology`] (logical vertices
/// across seams, edges, faces) plus the raw-index maps the viewport needs.
pub struct Topo {
    /// raw vertex -> logical id
    pub logical: Vec<u32>,
    /// logical id -> raw vertices
    pub members: Vec<Vec<u32>>,
    /// logical edges (a < b, logical ids)
    pub edges: Vec<(u32, u32)>,
    /// logical edge -> raw pairs (a < b)
    pub edge_raw: Vec<Vec<(u32, u32)>>,
    /// raw pair (a < b) -> logical edge
    pub raw_edge: HashMap<(u32, u32), u32>,
    /// logical vertex -> faces
    pub vert_faces: Vec<Vec<u32>>,
    /// logical edge -> faces
    #[allow(dead_code)]
    pub edge_faces: Vec<Vec<u32>>,
    /// the core's topology (operations take `SubSelection`s in its ids)
    pub core: upfit_mesh::Topology,
}

impl Topo {
    /// `groups` = the node's split groups (`upfit_mesh::build::node_groups`): pieces separated by
    /// split / duplicate / mirror stay separate logical vertices, as in the core's operations.
    pub fn build(m: &upfit_scene::Mesh, groups: Option<&[u32]>) -> Topo {
        let core = upfit_mesh::Topology::with_groups(m, upfit_mesh::LOGICAL_EPS, groups);
        let n = core.vertex_count();
        let logical = core.vert_of.clone();
        let members: Vec<Vec<u32>> = (0..n as u32).map(|l| core.members(l).to_vec()).collect();
        let edges: Vec<(u32, u32)> = core.edges.iter().map(|e| (e[0], e[1])).collect();
        let mut edge_raw: Vec<Vec<(u32, u32)>> = vec![Vec::new(); edges.len()];
        let mut raw_edge = HashMap::new();
        for (f, t) in m.indices.chunks_exact(3).enumerate() {
            let Some(fe) = core.face_edges.get(f) else { continue };
            for k in 0..3 {
                let e = fe[k];
                if e == upfit_mesh::topo::NO_EDGE {
                    continue;
                }
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let rp = (a.min(b), a.max(b));
                if raw_edge.insert(rp, e).is_none() {
                    edge_raw[e as usize].push(rp);
                }
            }
        }
        let vert_faces = (0..n as u32).map(|l| core.faces_of_vertex(l).to_vec()).collect();
        let edge_faces = (0..edges.len() as u32).map(|e| core.faces_of_edge(e).to_vec()).collect();
        Topo { logical, members, edges, edge_raw, raw_edge, vert_faces, edge_faces, core }
    }

    /// Every raw copy of the logical vertex that `raw` belongs to.
    pub fn copies(&self, raw: u32) -> &[u32] {
        self.logical.get(raw as usize).and_then(|&l| self.members.get(l as usize)).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Faces reachable from `seed` through shared logical vertices.
    pub fn element(&self, m: &upfit_scene::Mesh, seed: impl IntoIterator<Item = u32>) -> BTreeSet<u32> {
        let mut out: BTreeSet<u32> = BTreeSet::new();
        let mut stack: Vec<u32> = seed.into_iter().collect();
        out.extend(stack.iter().copied());
        while let Some(f) = stack.pop() {
            for &i in &m.indices[f as usize * 3..f as usize * 3 + 3] {
                let l = self.logical[i as usize] as usize;
                for &g in &self.vert_faces[l] {
                    if out.insert(g) {
                        stack.push(g);
                    }
                }
            }
        }
        out
    }
}

/// What is under the cursor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hover {
    /// node, raw vertex (any copy)
    Vertex(NodeId, u32),
    /// node, logical edge
    Edge(NodeId, u32),
    Face(NodeId, u32),
}

/// Topology results from the background builder: (generation, node, topology).
type TopoJob = std::sync::mpsc::Receiver<(u64, NodeId, Arc<Topo>)>;

/// Viewport sub-selection state (owned by `State::sub`).
pub struct SubSelUi {
    topo: HashMap<NodeId, Arc<Topo>>,
    /// background topology builders (after load / edits), the latest job generation, and per
    /// node the oldest generation whose result is still valid
    jobs: Vec<TopoJob>,
    gen: u64,
    base_gen: u64,
    node_gen: HashMap<NodeId, u64>,
    /// document layout signature the cache belongs to
    sig: u64,
    /// Select through: rectangles also take back-facing elements (default on = the
    /// behaviour of polygon rectangles; the toolbar shows the toggle).
    pub through: bool,
    pub hover: Option<Hover>,
    hover_at: Option<Pos2>,
    /// (what, ms) of the most recent picks / rectangle selects / topology builds
    pub timing: Vec<(String, f64)>,
    /// cached counts for the status bar: (logical vertices, logical edges, faces)
    pub counts: (usize, usize, usize),
    /// counts used raw ids for a node whose topology was not built yet
    counts_pending: bool,
    /// bumped on every selection change (gizmo weight cache key)
    pub sel_gen: u64,
    /// per-node layout signatures at the last full build
    node_sigs: Vec<u64>,
    /// node names at the same moment (prefix check when the node list changes) and
    /// how many node-list changes were remapped instead of rebuilt
    node_names: Vec<String>,
    pub remaps: usize,
    /// GPU vertex dots (key of what they cover, count, description for dump)
    pub dots_key: u64,
    pub dots_n: usize,
    pub dots_info: String,
}

impl Default for SubSelUi {
    fn default() -> Self {
        SubSelUi { topo: HashMap::new(), jobs: Vec::new(), gen: 0, base_gen: 0, node_gen: HashMap::new(), sig: 0, through: true, hover: None, hover_at: None, timing: Vec::new(), counts: (0, 0, 0), counts_pending: false, sel_gen: 0, node_sigs: Vec::new(), node_names: Vec::new(), remaps: 0, dots_key: 0, dots_n: 0, dots_info: String::new() }
    }
}

impl SubSelUi {
    fn time(&mut self, what: &str, t: Instant) {
        self.timing.push((what.to_string(), t.elapsed().as_secs_f64() * 1000.0));
        if self.timing.len() > 4096 {
            self.timing.drain(..2048);
        }
    }
}

/// Topology of a node (cached until the next document edit).
pub fn topo(st: &mut State, node: NodeId) -> Option<Arc<Topo>> {
    if let Some(t) = st.sub.topo.get(&node) {
        return Some(t.clone());
    }
    let t0 = Instant::now();
    let doc = st.scene.as_ref()?.doc.as_ref()?;
    let m = crate::selection::node_mesh(doc, node)?;
    let g = upfit_mesh::build::node_groups(doc, node, m);
    let t = Arc::new(Topo::build(m, Some(&g)));
    st.sub.topo.insert(node, t.clone());
    // a background result for this node that is still in flight is now redundant (same data)
    st.sub.time("topology", t0);
    Some(t)
}

/// Cached topology only (per-frame paths: never build on the UI thread).
pub fn topo_cached(st: &State, node: NodeId) -> Option<Arc<Topo>> {
    st.sub.topo.get(&node).cloned()
}

/// Forget all cached topology and rebuild it on a worker thread (after a load or a structural
/// edit): the first pick / rectangle then finds it ready instead of building it on the UI
/// thread (the sample car's bodyshell takes ~30 ms).
pub fn invalidate(st: &mut State) {
    st.sub.topo.clear();
    st.sub.hover = None;
    st.sub.base_gen = st.sub.gen + 1;
    st.sub.node_gen.clear();
    let nodes: Vec<NodeId> = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| (0..d.nodes.len()).filter(|&n| d.nodes[n].mesh.is_some()).collect()).unwrap_or_default();
    prebuild(st, nodes);
    st.sub.sig = doc_sig(st);
    st.sub.node_sigs = node_sigs(st);
    st.sub.node_names = node_names(st);
}

/// Per node: (vertices, triangles, sub-mesh layout) of its mesh.
fn node_sigs(st: &State) -> Vec<u64> {
    use std::hash::{Hash, Hasher};
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return Vec::new() };
    (0..d.nodes.len())
        .map(|n| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            if let Some(m) = crate::selection::node_mesh(d, n) {
                (m.positions.len(), m.indices.len()).hash(&mut h);
                for s in &m.submeshes {
                    (s.start, s.count, s.material).hash(&mut h);
                }
            }
            h.finish()
        })
        .collect()
}

/// Forget the topology of `nodes` only (their geometry changed) and rebuild it in the background.
pub fn invalidate_nodes(st: &mut State, nodes: &[NodeId]) {
    for n in nodes {
        st.sub.topo.remove(n);
        st.sub.node_gen.insert(*n, st.sub.gen + 1);
    }
    st.sub.hover = None;
    prebuild(st, nodes.to_vec());
}

fn doc_sig(st: &State) -> u64 {
    st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| crate::selection_ui::layout_signature(d) ^ (d.nodes.len() as u64).rotate_left(17)).unwrap_or(0)
}

/// After any document change: drop the cache when the face / node layout changed (per-polygon
/// material assign re-orders triangles, LOD generate adds nodes).
pub fn on_doc_change(st: &mut State) {
    let sig = doc_sig(st);
    if sig == st.sub.sig {
        return;
    }
    // same node list: rebuild only the nodes whose layout changed (an extrude on one part must
    // not copy all 462 meshes of the car on the UI thread: that cost ~33 ms)
    let new = node_sigs(st);
    let names = node_names(st);
    if new.len() == st.sub.node_sigs.len() {
        let changed: Vec<NodeId> = (0..new.len()).filter(|&n| new[n] != st.sub.node_sigs[n]).collect();
        st.sub.sig = sig;
        st.sub.node_sigs = new;
        st.sub.node_names = names;
        if !changed.is_empty() {
            invalidate_nodes(st, &changed);
        }
        return;
    }
    // nodes were added / removed (copy, detach, attach, their undo). Carry the cached
    // topology over through the core's node map (`EditChanges::node_map`) or, when
    // the edit did not supply one (undo / redo), through an unchanged name prefix; rebuild only
    // the nodes that are new or whose layout changed (a door copy cost ~48 ms here before).
    if let Some(map) = node_map(st, &names) {
        let t0 = Instant::now();
        let old_sigs = std::mem::take(&mut st.sub.node_sigs);
        let mut back: Vec<Option<usize>> = vec![None; new.len()];
        for (o, m) in map.iter().enumerate() {
            if let Some(n) = m.filter(|n| *n < new.len()) {
                back[n] = Some(o);
            }
        }
        let topo = std::mem::take(&mut st.sub.topo);
        st.sub.topo = topo.into_iter().filter_map(|(o, t)| map.get(o).copied().flatten().filter(|n| back[*n].is_some_and(|b| old_sigs.get(b) == new.get(*n))).map(|n| (n, t))).collect();
        let ng = std::mem::take(&mut st.sub.node_gen);
        st.sub.node_gen = ng.into_iter().filter_map(|(o, g)| map.get(o).copied().flatten().map(|n| (n, g))).collect();
        st.sub.hover = None;
        let changed: Vec<NodeId> = (0..new.len()).filter(|&n| back[n].and_then(|o| old_sigs.get(o)) != Some(&new[n])).collect();
        st.sub.sig = sig;
        st.sub.node_sigs = new;
        st.sub.node_names = names;
        st.sub.remaps += 1;
        if !changed.is_empty() {
            invalidate_nodes(st, &changed);
        }
        st.sub.time("topology remap (node list changed)", t0);
        return;
    }
    invalidate(st);
}

/// Node names (the prefix check of `node_map`).
fn node_names(st: &State) -> Vec<String> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.nodes.iter().map(|n| n.name.clone()).collect()).unwrap_or_default()
}

/// Old -> new node index for the change just applied: the core's map when the edit carried
/// one, else identity on the longest common prefix when every surviving node keeps its name
/// (appended / truncated node list). None = unknown (full rebuild). Jobs in flight carry old
/// node ids, so a pending build also forces the full path.
fn node_map(st: &mut State, names: &[String]) -> Option<Vec<Option<usize>>> {
    let core = st.last_changes.take().filter(|c| c.1 == st.sub.node_names.len() && c.2 == names.len()).map(|c| c.0);
    if !st.sub.jobs.is_empty() || st.sub.node_names.len() != st.sub.node_sigs.len() {
        return None;
    }
    if let Some(m) = core {
        return Some(m);
    }
    let old = &st.sub.node_names;
    let k = old.len().min(names.len());
    if old[..k] != names[..k] {
        return None;
    }
    Some((0..old.len()).map(|o| (o < k).then_some(o)).collect())
}

/// Build topology of `nodes` on a worker (meshes are copied: positions, indices, sub-meshes).
fn prebuild(st: &mut State, nodes: Vec<NodeId>) {
    let t0 = Instant::now();
    prebuild_inner(st, nodes);
    st.sub.time("topology restart (UI copy)", t0);
}

fn prebuild_inner(st: &mut State, nodes: Vec<NodeId>) {
    st.sub.gen += 1;
    let gen = st.sub.gen;
    let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let work: Vec<(NodeId, upfit_scene::Mesh, Vec<u32>)> = nodes
        .into_iter()
        .filter_map(|n| {
            let m = crate::selection::node_mesh(doc, n)?;
            let g = upfit_mesh::build::node_groups(doc, n, m);
            Some((n, upfit_scene::Mesh { positions: m.positions.clone(), indices: m.indices.clone(), submeshes: m.submeshes.clone(), ..Default::default() }, g))
        })
        .collect();
    if work.is_empty() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("upfit-topology".into()).spawn(move || {
        // biggest first: those are the ones a user would wait for
        let mut work = work;
        work.sort_by_key(|(_, m, _)| std::cmp::Reverse(m.indices.len()));
        for (n, m, g) in work {
            if tx.send((gen, n, Arc::new(Topo::build(&m, Some(&g))))).is_err() {
                return;
            }
        }
    });
    st.sub.jobs.push(rx);
}

/// Every frame: take finished background topology.
pub fn poll(st: &mut State) {
    if st.sub.jobs.is_empty() {
        return;
    }
    let mut got = Vec::new();
    st.sub.jobs.retain(|rx| loop {
        match rx.try_recv() {
            Ok(x) => got.push(x),
            Err(std::sync::mpsc::TryRecvError::Empty) => break true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
        }
    });
    let any = !got.is_empty();
    for (g, n, t) in got {
        let valid_from = st.sub.node_gen.get(&n).copied().unwrap_or(st.sub.base_gen);
        if g >= valid_from {
            st.sub.topo.entry(n).or_insert(t);
        }
    }
    if any && st.sub.counts_pending {
        recount(st);
    }
}

/// True while background topology is still being built (scripted runs wait for it).
pub fn busy(st: &State) -> bool {
    !st.sub.jobs.is_empty()
}

/// Nodes the sub-object levels work on: the objects selected at Object level (and their mesh
/// children), like ZModeler's "switch this object to vertex level"; nothing selected = every
/// visible mesh. Polygon level works on all visible meshes. Returned as
/// a visibility mask for picking.
pub fn edit_mask(st: &State) -> Vec<bool> {
    // disabled nodes are never picked
    let mut mask = crate::disable::pick_mask(st);
    let roots: Vec<NodeId> = st.selection.nodes.iter().chain(st.selected.iter()).copied().collect();
    if roots.is_empty() || st.selection.mode == SelectMode::Polygon {
        return mask;
    }
    let Some(s) = st.scene.as_ref() else { return mask };
    let mut keep = vec![false; mask.len()];
    for r in roots {
        if r < s.nodes.len() {
            for i in s.subtree(r) {
                keep[i] = true;
            }
        }
    }
    for (m, k) in mask.iter_mut().zip(keep) {
        *m &= k;
    }
    mask
}

/// Visible mesh nodes inside the edit mask.
fn edit_nodes(st: &State) -> Vec<NodeId> {
    let mask = edit_mask(st);
    st.visible_mesh_nodes().into_iter().filter(|&n| mask.get(n).copied().unwrap_or(false)).collect()
}

/// Screen projection of display-space points.
#[derive(Clone, Copy)]
pub struct Proj {
    pub vp: Mat4,
    pub rect: Rect,
    pub eye: Vec3,
    /// orthographic view direction (None = perspective)
    pub ortho_fwd: Option<Vec3>,
}

impl Proj {
    pub fn new(st: &State) -> Proj {
        let r = st.viewport_rect;
        let aspect = r.width() / r.height().max(1.0);
        Proj { vp: st.cam.proj(aspect) * st.cam.view(), rect: r, eye: st.cam.eye(), ortho_fwd: st.cam.ortho.then(|| st.cam.forward()) }
    }
    pub fn screen(&self, p: Vec3) -> Option<Pos2> {
        let c = self.vp * p.extend(1.0);
        if c.w <= 1e-6 {
            return None;
        }
        let n = c.xyz() / c.w;
        Some(Pos2::new(self.rect.left() + (n.x * 0.5 + 0.5) * self.rect.width(), self.rect.top() + (0.5 - n.y * 0.5) * self.rect.height()))
    }
    /// Camera-to-point depth (clip w).
    pub fn depth(&self, p: Vec3) -> f32 {
        match self.ortho_fwd {
            Some(f) => (p - self.eye).dot(f),
            None => (self.vp * p.extend(1.0)).w,
        }
    }
    /// Normal faces the camera (zero normals count as facing).
    pub fn facing(&self, p: Vec3, n: Vec3) -> bool {
        n == Vec3::ZERO
            || match self.ortho_fwd {
                Some(f) => n.dot(-f) > 0.0,
                None => n.dot(self.eye - p) > 0.0,
            }
    }
}

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

const PICK_RADIUS: f32 = 12.0;

/// Hit test at a screen position for the current level.
pub fn hit(st: &mut State, pos: Pos2) -> Option<Hover> {
    let t0 = Instant::now();
    let mode = st.selection.mode;
    let r = st.viewport_rect;
    let pr = Proj::new(st);
    let (face_hit, through) = {
        let s = st.scene.as_ref()?;
        s.doc.as_ref()?;
        let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
        let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
        let (o, d) = st.cam.ray(nx, ny, r.width() / r.height().max(1.0));
        let mask = edit_mask(st);
        (s.pick_face(o, d, &mask).map(|(di, f, _)| (s.draws[di].node, f)), st.sub.through)
    };
    let out = match mode {
        SelectMode::Object => None,
        SelectMode::Polygon | SelectMode::Element => face_hit.map(|(n, f)| Hover::Face(n, f)),
        SelectMode::Vertex => {
            let near = face_hit.and_then(|(n, f)| nearest_vertex_of_face(st, &pr, n, f, pos).map(|v| (n, v.0, v.1)));
            match near {
                Some((n, v, d)) if d <= PICK_RADIUS * 2.0 => Some(Hover::Vertex(n, v)),
                _ => scan_vertex(st, &pr, pos, through).or(near.map(|(n, v, _)| Hover::Vertex(n, v))),
            }
        }
        SelectMode::Edge => face_hit.and_then(|(n, f)| {
            let t = topo(st, n)?;
            let s = st.scene.as_ref()?;
            let m = crate::selection::node_mesh(s.doc.as_ref()?, n)?;
            let base = s.vbase.get(n).copied().flatten()? as usize;
            let tri = &m.indices[f as usize * 3..f as usize * 3 + 3];
            let mut best: Option<(f32, u32)> = None;
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                let (Some(pa), Some(pb)) = (pr.screen(s.vertices[base + a as usize].pos.into()), pr.screen(s.vertices[base + b as usize].pos.into())) else { continue };
                let Some(&e) = t.raw_edge.get(&(a.min(b), a.max(b))) else { continue };
                let d = seg_dist(pos, pa, pb);
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, e));
                }
            }
            best.map(|(_, e)| Hover::Edge(n, e))
        }),
    };
    st.sub.time(&format!("pick {}", mode.label().to_lowercase()), t0);
    out
}

/// Nearest corner / 1-ring vertex of face `f` to `pos` (raw vertex, screen distance).
fn nearest_vertex_of_face(st: &mut State, pr: &Proj, n: NodeId, f: u32, pos: Pos2) -> Option<(u32, f32)> {
    let t = topo(st, n)?;
    let s = st.scene.as_ref()?;
    let m = crate::selection::node_mesh(s.doc.as_ref()?, n)?;
    let base = s.vbase.get(n).copied().flatten()? as usize;
    let mut cand: BTreeSet<u32> = BTreeSet::new();
    for &i in &m.indices[f as usize * 3..f as usize * 3 + 3] {
        cand.insert(i);
        for &g in &t.vert_faces[t.logical[i as usize] as usize] {
            cand.extend(m.indices[g as usize * 3..g as usize * 3 + 3].iter().copied());
        }
    }
    let mut best: Option<(u32, f32)> = None;
    for v in cand {
        let Some(p) = pr.screen(s.vertices[base + v as usize].pos.into()) else { continue };
        let d = p.distance(pos);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((v, d));
        }
    }
    best
}

/// Screen scan over all visible mesh vertices within the pick radius (nearest, then closer to
/// the camera). `through` off skips back-facing vertices.
fn scan_vertex(st: &mut State, pr: &Proj, pos: Pos2, through: bool) -> Option<Hover> {
    let nodes = edit_nodes(st);
    let s = st.scene.as_ref()?;
    let doc = s.doc.as_ref()?;
    let mut best: Option<(f32, f32, NodeId, u32)> = None;
    for n in nodes {
        let (Some(base), Some(m)) = (s.vbase[n], crate::selection::node_mesh(doc, n)) else { continue };
        for k in 0..m.positions.len() {
            let v = &s.vertices[base as usize + k];
            let p = Vec3::from(v.pos);
            let Some(sp) = pr.screen(p) else { continue };
            let d = sp.distance(pos);
            if d > PICK_RADIUS || (!through && !pr.facing(p, v.nrm.into())) {
                continue;
            }
            let z = pr.depth(p);
            if best.is_none_or(|(bd, bz, _, _)| d < bd - 0.5 || ((d - bd).abs() <= 0.5 && z < bz)) {
                best = Some((d, z, n, k as u32));
            }
        }
    }
    best.map(|(_, _, n, v)| Hover::Vertex(n, v))
}

/// Click at `pos` with `how` on the current sub-object level.
pub fn click(st: &mut State, pos: Pos2, how: Combine) {
    let h = hit(st, pos);
    match (st.selection.mode, h) {
        (_, None) => {
            if how == Combine::Replace {
                st.selection.clear_level();
            }
        }
        (SelectMode::Vertex, Some(Hover::Vertex(n, v))) => {
            let Some(t) = topo(st, n) else { return };
            st.selection.combine_node_verts(n, t.copies(v).iter().copied(), how);
        }
        (SelectMode::Edge, Some(Hover::Edge(n, e))) => {
            let Some(t) = topo(st, n) else { return };
            let mut m = EdgeMap::new();
            m.insert(n, t.edge_raw[e as usize].iter().copied().collect());
            st.selection.combine_edges(m, how);
        }
        (SelectMode::Polygon, Some(Hover::Face(n, f))) => st.selection.combine_node_faces(n, [f], how),
        (SelectMode::Element, Some(Hover::Face(n, f))) => {
            let Some(t) = topo(st, n) else { return };
            let Some(m) = st.scene.as_ref().and_then(|s| s.doc.as_ref()).and_then(|d| crate::selection::node_mesh(d, n)) else { return };
            let fs = t.element(m, [f]);
            st.selection.combine_node_faces(n, fs, how);
        }
        _ => {}
    }
    st.selection_changed();
}

/// Rectangle select for vertex / edge / element levels (polygon keeps `State::rect_select`).
/// Rectangle selection of sub-elements ([`region`] with a rectangle).
#[allow(dead_code)]
pub fn rect(st: &mut State, r: Rect, how: Combine) {
    region(st, &crate::lasso::Region::Rect(r), how)
}

/// Rectangle / circle / lasso selection of vertices / edges / elements (the region
/// is tested on the projected vertex positions; same rules as the rectangle).
pub fn region(st: &mut State, reg: &crate::lasso::Region, how: Combine) {
    let t0 = Instant::now();
    let mode = st.selection.mode;
    let pr = Proj::new(st);
    let through = st.sub.through;
    let nodes = edit_nodes(st);
    // raw vertices inside the rectangle per node (front-facing unless through)
    let mut inside: Vec<(NodeId, Vec<bool>)> = Vec::new();
    {
        let Some(s) = st.scene.as_ref() else { return };
        let Some(doc) = s.doc.as_ref() else { return };
        for &n in &nodes {
            let (Some(base), Some(m)) = (s.vbase[n], crate::selection::node_mesh(doc, n)) else { continue };
            let mut any = false;
            let flags: Vec<bool> = (0..m.positions.len())
                .map(|k| {
                    let v = &s.vertices[base as usize + k];
                    let p = Vec3::from(v.pos);
                    let ok = pr.screen(p).is_some_and(|q| reg.contains(q)) && (through || pr.facing(p, v.nrm.into()));
                    any |= ok;
                    ok
                })
                .collect();
            if any {
                inside.push((n, flags));
            }
        }
        // "Through" off also skips vertices hidden behind other geometry (a ray from
        // the eye hits something clearly closer): the bonnet's inner panel faces up as well,
        // so the back-face test alone let a rectangle grab vertices under the skin
        if !through {
            let cand: usize = inside.iter().map(|(_, f)| f.iter().filter(|x| **x).count()).sum();
            if cand <= 20_000 {
                for (n, flags) in inside.iter_mut() {
                    let Some(base) = s.vbase[*n] else { continue };
                    for (k, f) in flags.iter_mut().enumerate() {
                        if !*f {
                            continue;
                        }
                        let p = Vec3::from(s.vertices[base as usize + k].pos);
                        let to = p - pr.eye;
                        let dist = to.length();
                        if dist < 1e-6 {
                            continue;
                        }
                        let dir = to / dist;
                        if let Some((_, _, t)) = s.pick_tri(pr.eye, dir, &st.vis) {
                            if t < dist - (0.0015 * dist).max(0.002) {
                                *f = false;
                            }
                        }
                    }
                }
                inside.retain(|(_, f)| f.iter().any(|x| *x));
            }
        }
    }
    let mut verts = VertMap::new();
    let mut edges = EdgeMap::new();
    let mut faces = FaceMap::new();
    for (n, flags) in inside {
        let Some(t) = topo(st, n) else { continue };
        let Some(m) = st.scene.as_ref().and_then(|s| s.doc.as_ref()).and_then(|d| crate::selection::node_mesh(d, n)) else { continue };
        // a logical vertex is in when any copy is in
        let lin: Vec<bool> = t.members.iter().map(|mm| mm.iter().any(|&v| flags[v as usize])).collect();
        match mode {
            SelectMode::Vertex => {
                let set: BTreeSet<u32> = t.members.iter().enumerate().filter(|(l, _)| lin[*l]).flat_map(|(_, mm)| mm.iter().copied()).collect();
                verts.insert(n, set);
            }
            SelectMode::Edge => {
                let set: BTreeSet<(u32, u32)> = t.edges.iter().enumerate().filter(|(_, (a, b))| lin[*a as usize] && lin[*b as usize]).flat_map(|(e, _)| t.edge_raw[e].iter().copied()).collect();
                if !set.is_empty() {
                    edges.insert(n, set);
                }
            }
            SelectMode::Element => {
                // faces with all corners inside seed their elements
                let seed: Vec<u32> = m.indices.chunks_exact(3).enumerate().filter(|(_, tri)| tri.iter().all(|&i| lin[t.logical[i as usize] as usize])).map(|(f, _)| f as u32).collect();
                if !seed.is_empty() {
                    faces.insert(n, t.element(m, seed));
                }
            }
            _ => {}
        }
    }
    match mode {
        SelectMode::Vertex => st.selection.combine_verts(verts, how),
        SelectMode::Edge => st.selection.combine_edges(edges, how),
        SelectMode::Element => st.selection.combine_faces(faces, how),
        _ => {}
    }
    st.sub.time(&format!("rect {}", mode.label().to_lowercase()), t0);
    st.selection_changed();
    st.status = format!("{}: {}", reg.label(), status_text(st));
}

/// Grow the edge selection along its edge loops (the core's `edge_loop`).
pub fn edge_loop(st: &mut State) {
    if st.selection.mode != SelectMode::Edge {
        return;
    }
    let nodes: Vec<NodeId> = st.selection.edges.keys().copied().collect();
    let mut out = EdgeMap::new();
    for n in nodes {
        let Some(t) = topo(st, n) else { continue };
        let sub = crate::mesh_api::sub_selection(&st.selection, n, &t);
        let lp = sub.edge_loop(&t.core);
        let set: BTreeSet<(u32, u32)> = lp.items.iter().filter_map(|&e| t.edge_raw.get(e as usize)).flat_map(|r| r.iter().copied()).collect();
        if !set.is_empty() {
            out.insert(n, set);
        }
    }
    let before = st.sub.counts.1;
    st.selection.combine_edges(out, Combine::Add);
    st.selection_changed();
    st.status = format!("Edge loop: {before} -> {} edges selected", st.sub.counts.1);
}

/// Recompute the cached status counts (logical vertices, logical edges, faces) of the selection.
/// Uses cached topology only (never builds it on the UI thread): a node whose topology is still
/// being built counts raw ids until it arrives (`poll` recounts).
pub fn recount(st: &mut State) {
    st.sub.sel_gen += 1;
    let mut lv = 0usize;
    let mut le = 0usize;
    let nodes: Vec<NodeId> = st.selection.verts.keys().chain(st.selection.edges.keys()).copied().collect::<BTreeSet<_>>().into_iter().collect();
    st.sub.counts_pending = false;
    for n in nodes {
        let Some(t) = st.sub.topo.get(&n).cloned() else {
            st.sub.counts_pending = true;
            lv += st.selection.verts.get(&n).map(|s| s.len()).unwrap_or(0);
            le += st.selection.edges.get(&n).map(|s| s.len()).unwrap_or(0);
            continue;
        };
        if let Some(vs) = st.selection.verts.get(&n) {
            lv += vs.iter().map(|&v| t.logical[v as usize]).collect::<BTreeSet<u32>>().len();
        }
        if let Some(es) = st.selection.edges.get(&n) {
            le += es.iter().filter_map(|p| t.raw_edge.get(p)).collect::<BTreeSet<_>>().len();
        }
    }
    st.sub.counts = (lv, le, st.selection.face_count());
}

/// "12 vertices selected" style text for the current level.
pub fn status_text(st: &State) -> String {
    let (v, e, f) = st.sub.counts;
    let pl = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    match st.selection.mode {
        SelectMode::Object => st.selection.summary(),
        SelectMode::Vertex => format!("Vertex · {} selected", pl(v, "vertex").replace("vertexs", "vertices")),
        SelectMode::Edge => format!("Edge · {} selected", pl(e, "edge")),
        SelectMode::Polygon | SelectMode::Element => format!("{} · {} selected", st.selection.mode.label(), pl(f, "face")),
    }
}

/// Hover tracking (call every frame from the viewport with its response).
pub fn update_hover(st: &mut State, resp: &egui::Response) {
    if !st.selection.mode.is_sub() || st.scene.as_ref().is_none_or(|s| s.doc.is_none()) {
        st.sub.hover = None;
        return;
    }
    let pos = resp.hover_pos();
    if pos == st.sub.hover_at && pos.is_some() {
        return;
    }
    st.sub.hover_at = pos;
    st.sub.hover = match pos {
        Some(p) if st.rect_start.is_none() && !crate::mesh_gizmo::dragging(st) => hit(st, p),
        _ => None,
    };
}

/// Paint vertex dots, hover highlight, the hovered vertex's normal (egui, over the image).
pub fn viewport_overlay(st: &mut State, ui: &mut egui::Ui, rect: Rect) {
    let mode = st.selection.mode;
    if !mode.is_sub() {
        return;
    }
    let pr = Proj::new(st);
    let painter = ui.painter_at(rect);
    let hov = crate::theme::fit(Color32::from_rgb(0x7F, 0xE8, 0xFF));
    // vertex level: the dots are drawn on the GPU, depth-tested (`upload_dots`); a
    // change of the objects they cover (hover moved to another object) needs a re-render
    if mode == SelectMode::Vertex {
        let k = dots_key(st);
        if k != st.sub.dots_key {
            st.viewport_dirty = true;
        }
    }
    // edge level: selected edges as 2 px lines (the GPU overlay lines are 1 px wide)
    if mode == SelectMode::Edge {
        let Some(s) = st.scene.as_ref() else { return };
        let mut budget = 30_000usize;
        let col = crate::theme::SELECT_FACE();
        for (&n, es) in &st.selection.edges {
            if !st.vis.get(n).copied().unwrap_or(false) {
                continue;
            }
            let Some(base) = s.vbase.get(n).copied().flatten() else { continue };
            for &(a, b) in es {
                if budget == 0 {
                    break;
                }
                budget -= 1;
                let (pa, pb) = (Vec3::from(s.vertices[(base + a) as usize].pos), Vec3::from(s.vertices[(base + b) as usize].pos));
                if let (Some(qa), Some(qb)) = (pr.screen(pa), pr.screen(pb)) {
                    painter.line_segment([qa, qb], Stroke::new(2.0, col));
                }
            }
        }
    }
    // hover (with an armed operation the highlight is orange and names it)
    let Some(h) = st.sub.hover else { return };
    let armed = st.selmode.armed;
    let hov = if armed.is_some() { crate::theme::fit(Color32::from_rgb(0xFF, 0x9A, 0x3C)) } else { hov };
    if let (Some(op), Some(p)) = (armed, st.sub.hover_at) {
        tag(&painter, p + Vec2::new(14.0, 14.0), egui::Align2::LEFT_TOP, &format!("{} ▸ click", op.label().trim_end_matches('…')), hov);
    } else if !st.selmode.on && st.selmode.tool == crate::selected_mode::Tool::Transform {
        if let Some(p) = st.sub.hover_at {
            let verb = match st.gizmo.mode {
                crate::mesh_gizmo::GMode::Move => "drag = move this",
                crate::mesh_gizmo::GMode::Rotate => "drag = rotate this",
                crate::mesh_gizmo::GMode::Scale => "drag = scale this",
            };
            tag(&painter, p + Vec2::new(14.0, 14.0), egui::Align2::LEFT_TOP, verb, hov);
        }
    }
    let Some(s) = st.scene.as_ref() else { return };
    let Some(doc) = s.doc.as_ref() else { return };
    let node = match h {
        Hover::Vertex(n, _) | Hover::Edge(n, _) | Hover::Face(n, _) => n,
    };
    let (Some(base), Some(m)) = (s.vbase.get(node).copied().flatten(), crate::selection::node_mesh(doc, node)) else { return };
    let at = |i: u32| Vec3::from(s.vertices[base as usize + i as usize].pos);
    match h {
        Hover::Vertex(_, v) => {
            let p = at(v);
            if let Some(q) = pr.screen(p) {
                painter.circle_stroke(q, 6.0, Stroke::new(2.0, hov));
                // normal line (ZModeler shows the hovered vertex's normal in green)
                let nrm = Vec3::from(s.vertices[base as usize + v as usize].nrm).normalize_or_zero();
                let len = (s.max - s.min).length() * 0.02;
                if let Some(e) = pr.screen(p + nrm * len) {
                    painter.line_segment([q, e], Stroke::new(1.5, crate::theme::fit(Color32::from_rgb(0x4C, 0xE0, 0x6A))));
                }
            }
        }
        Hover::Edge(_, e) => {
            if let Some(t) = st.sub.topo.get(&node) {
                if let Some(&(a, b)) = t.edge_raw.get(e as usize).and_then(|r| r.first()) {
                    if let (Some(pa), Some(pb)) = (pr.screen(at(a)), pr.screen(at(b))) {
                        painter.line_segment([pa, pb], Stroke::new(3.0, hov));
                    }
                }
            }
        }
        Hover::Face(_, f) => {
            if (f as usize + 1) * 3 <= m.indices.len() {
                let tri = &m.indices[f as usize * 3..f as usize * 3 + 3];
                let pts: Vec<Pos2> = tri.iter().filter_map(|&i| pr.screen(at(i))).collect();
                if pts.len() == 3 {
                    painter.add(egui::Shape::convex_polygon(pts.clone(), Color32::from_rgba_unmultiplied(0x7F, 0xE8, 0xFF, 40), Stroke::new(1.5, hov)));
                }
            }
        }
    }
}

/// Objects whose vertices get dots at Vertex level: the EDITED objects only = the
/// visible meshes of the selected object (its subtree), plus nodes that carry selected
/// vertices; with no object selected, the nodes with selected vertices and the one under the
/// cursor. Batch 49 drew every vertex of those nodes without a depth test, so the bonnet's
/// inner panel and badge vertices showed through the skin as scattered red dots.
fn dot_nodes(st: &State) -> BTreeSet<NodeId> {
    let mut nodes: BTreeSet<NodeId> = st.selection.verts.keys().copied().collect();
    let picked = !st.selection.nodes.is_empty() || st.selected.is_some();
    if picked {
        nodes.extend(edit_nodes(st));
    } else if let Some(Hover::Vertex(n, _)) = st.sub.hover {
        nodes.insert(n);
    }
    nodes.retain(|&n| st.vis.get(n).copied().unwrap_or(false));
    nodes
}

fn dots_key(st: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if st.selection.mode == SelectMode::Vertex {
        dot_nodes(st).hash(&mut h);
        st.sub.sel_gen.hash(&mut h);
        st.sub.through.hash(&mut h);
    }
    h.finish()
}

/// Upload the vertex dots before a viewport render (positions are read from the render
/// vertices, so a gizmo drag preview moves them too). Unselected = small neutral grey,
/// selected = larger orange; depth-tested unless "Through" is on.
pub fn upload_dots(st: &mut State) {
    let key = dots_key(st);
    st.sub.dots_key = key;
    if st.selection.mode != SelectMode::Vertex || st.scene.as_ref().is_none_or(|s| s.doc.is_none()) {
        if st.sub.dots_n > 0 {
            st.renderer.set_vertex_dots(&[], false);
            st.sub.dots_n = 0;
        }
        return;
    }
    let t0 = Instant::now();
    let nodes = dot_nodes(st);
    let mut out: Vec<crate::renderer::DotInstance> = Vec::new();
    let mut sel: Vec<crate::renderer::DotInstance> = Vec::new();
    let ctx_col = crate::renderer::dot_color(crate::theme::fit(Color32::from_rgb(0xC8, 0xCC, 0xD4)), 0.85);
    let sel_col = crate::renderer::dot_color(crate::theme::SELECT_FACE(), 1.0);
    {
        let Some(s) = st.scene.as_ref() else { return };
        let Some(doc) = s.doc.as_ref() else { return };
        let mut budget = 120_000usize;
        let mut sel_budget = 40_000usize;
        for &n in &nodes {
            let (Some(base), Some(m)) = (s.vbase.get(n).copied().flatten(), crate::selection::node_mesh(doc, n)) else { continue };
            let picked = st.selection.verts.get(&n);
            // one dot per logical vertex position (seam copies sit on the same spot)
            let t = st.sub.topo.get(&n);
            let mut seen: std::collections::HashSet<u32> = std::collections::HashSet::new();
            for k in 0..m.positions.len() {
                if let Some(t) = t {
                    if !seen.insert(t.logical[k]) {
                        continue;
                    }
                }
                let v = &s.vertices[base as usize + k];
                let is_sel = picked.is_some_and(|x| x.contains(&(k as u32)) || t.is_some_and(|t| t.copies(k as u32).iter().any(|c| x.contains(c))));
                if is_sel {
                    if sel_budget > 0 {
                        sel_budget -= 1;
                        sel.push(crate::renderer::DotInstance { pos: v.pos, size: 3.0, color: sel_col });
                    }
                } else if budget > 0 {
                    budget -= 1;
                    out.push(crate::renderer::DotInstance { pos: v.pos, size: 1.6, color: ctx_col });
                }
            }
        }
    }
    let n_ctx = out.len();
    out.extend(sel);
    st.sub.dots_n = out.len();
    st.sub.dots_info = format!("{} objects, {} unselected + {} selected dots, depth-tested {}", nodes.len(), n_ctx, out.len() - n_ctx, !st.sub.through);
    let through = st.sub.through;
    st.renderer.set_vertex_dots(&out, through);
    st.sub.time("dots upload", t0);
}

/// A small viewport label on a dark backing (readable over a white car body).
pub fn tag(painter: &egui::Painter, at: Pos2, align: egui::Align2, text: &str, col: Color32) {
    let g = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(crate::theme::pt(11.5)), col);
    let r = align.anchor_size(at, g.size());
    painter.rect_filled(r.expand2(Vec2::new(4.0, 2.0)), 3.0, crate::theme::float_bg(215));
    painter.galley(r.min, g, col);
}

/// Edge-level selection as flattened line-list indices (GPU overlay).
pub fn overlay_edges(st: &State, out: &mut Vec<u32>) {
    if st.selection.mode != SelectMode::Edge {
        return;
    }
    let Some(s) = st.scene.as_ref() else { return };
    for (&n, es) in &st.selection.edges {
        if !st.vis.get(n).copied().unwrap_or(false) {
            continue;
        }
        let Some(base) = s.vbase.get(n).copied().flatten() else { continue };
        for &(a, b) in es {
            out.extend([base + a, base + b]);
        }
    }
}

/// Raw vertices the current sub-selection moves (vertex: the selection; edge: endpoints;
/// polygon / element: face corners), all copies of each logical vertex.
pub fn moving_vertices(st: &mut State) -> VertMap {
    let mut out = VertMap::new();
    match st.selection.mode {
        SelectMode::Object => {}
        SelectMode::Vertex => out = st.selection.verts.clone(),
        SelectMode::Edge => {
            for (&n, es) in &st.selection.edges {
                out.entry(n).or_default().extend(es.iter().flat_map(|&(a, b)| [a, b]));
            }
        }
        SelectMode::Polygon | SelectMode::Element => {
            let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return out };
            for (&n, fs) in &st.selection.faces {
                let Some(m) = crate::selection::node_mesh(doc, n) else { continue };
                let e = out.entry(n).or_default();
                for &f in fs {
                    if (f as usize + 1) * 3 <= m.indices.len() {
                        e.extend(m.indices[f as usize * 3..f as usize * 3 + 3].iter().copied());
                    }
                }
            }
        }
    }
    // close seams: every copy of a touched logical vertex (cached topology only: a node whose
    // topology is still being built shows its raw selection for those few frames)
    let nodes: Vec<NodeId> = out.keys().copied().collect();
    for n in nodes {
        let Some(t) = topo_cached(st, n) else { continue };
        let e = out.get_mut(&n).unwrap();
        let extra: Vec<u32> = e.iter().flat_map(|&v| t.copies(v).iter().copied()).collect();
        e.extend(extra);
    }
    out.retain(|_, s| !s.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two quads sharing a seam (duplicated vertices 1/4 and 2/5) + an island.
    fn mesh() -> upfit_scene::Mesh {
        upfit_scene::Mesh {
            positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [1., 0., 0.], [1., 1., 0.], [2., 0., 0.], [2., 1., 0.], [5., 0., 0.], [6., 0., 0.], [5., 1., 0.]],
            indices: vec![0, 1, 2, 0, 2, 3, 4, 6, 7, 4, 7, 5, 8, 9, 10],
            ..Default::default()
        }
    }

    #[test]
    fn logical_vertices_edges_elements() {
        let m = mesh();
        let t = Topo::build(&m, None);
        assert_eq!(t.members.len(), 9, "11 raw vertices, two seam pairs welded");
        assert_eq!(t.copies(1), t.copies(4));
        assert_eq!(t.copies(1).len(), 2);
        // two quads: 5 + 4 logical edges (the seam edge counted once), the island 3
        let seam = t.raw_edge[&(1, 2)];
        assert_eq!(t.raw_edge[&(4, 5)], seam, "both raw copies of the seam edge are one logical edge");
        assert_eq!(t.edge_faces[seam as usize].len(), 2);
        assert_eq!(t.edges.len(), 9 + 3);
        assert_eq!(t.element(&m, [0]), BTreeSet::from([0, 1, 2, 3]));
        assert_eq!(t.element(&m, [4]), BTreeSet::from([4]));
    }
}
