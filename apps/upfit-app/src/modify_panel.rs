//! Modify panel: buttons for every mesh operation of the core on the
//! current sub-selection, numeric transform entry, normals display, and the feedback chips
//! (stale generated LODs, touched collision). Also the viewport's third toolbar row (gizmo
//! mode / orientation / axis locks / pivot / snapping / soft selection).
//!
//! WHERE: a dock tab under the Scene tree in the LEFT column. ZModeler 3 keeps its Modify
//! commands in the left command panel; the right tab bar is full at 1920x1080 (8 tabs) and the
//! bottom dock holds Upfit-only tools; under the Scene tree the user sees the tree (detach adds
//! a node there) and the operations at the same time, and the viewport keeps its width.
//!
//! Every operation is ONE undo step (journaled in an open project); each button is disabled
//! with a reason when the selection does not fit and shows a one-line hint on hover.

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, RichText, Vec2};
use glam::Vec3;
use upfit_mesh::{ElementKind, SubSelection};
use upfit_scene::edit::SceneEdit;

use crate::app::State;
use crate::mesh_gizmo::{GMode, Orient};
use crate::selection::{NodeId, SelectMode};
use crate::theme::{ACCENT, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Delete,
    Detach,
    Attach,
    Duplicate,
    Extrude,
    Weld,
    TargetWeld,
    Split,
    Flip,
    Recalc,
    Hard,
    Soft,
    Mirror,
    Collapse,
    /// ZModeler's Modify ▸ Break / Connect, and the patch tools
    Break,
    Connect,
    FillHole,
    Bridge,
}

#[cfg_attr(not(test), allow(dead_code))]
impl Op {
    pub const ALL: [Op; 18] = [Op::Delete, Op::Detach, Op::Attach, Op::Duplicate, Op::Extrude, Op::Weld, Op::TargetWeld, Op::Split, Op::Collapse, Op::Flip, Op::Recalc, Op::Hard, Op::Soft, Op::Mirror, Op::Break, Op::Connect, Op::FillHole, Op::Bridge];
    pub fn label(self) -> &'static str {
        match self {
            Op::Delete => "Delete",
            Op::Detach => "Detach",
            Op::Attach => "Attach…",
            Op::Duplicate => "Duplicate",
            Op::Extrude => "Extrude",
            Op::Weld => "Weld",
            Op::TargetWeld => "Target weld…",
            Op::Split => "Split",
            Op::Flip => "Flip normals",
            Op::Recalc => "Recalculate normals",
            Op::Hard => "Hard edge",
            Op::Soft => "Soft edge",
            Op::Mirror => "Mirror",
            Op::Collapse => "Collapse",
            Op::Break => "Break",
            Op::Connect => "Connect",
            Op::FillHole => "Fill hole",
            Op::Bridge => "Bridge",
        }
    }
    /// `ui_script` probe / CLI name.
    pub fn id(self) -> &'static str {
        match self {
            Op::Delete => "delete",
            Op::Detach => "detach",
            Op::Attach => "attach",
            Op::Duplicate => "duplicate",
            Op::Extrude => "extrude",
            Op::Weld => "weld",
            Op::TargetWeld => "target_weld",
            Op::Split => "split",
            Op::Flip => "flip",
            Op::Recalc => "recalc",
            Op::Hard => "hard",
            Op::Soft => "soft",
            Op::Mirror => "mirror",
            Op::Collapse => "collapse",
            Op::Break => "break",
            Op::Connect => "connect",
            Op::FillHole => "fill_hole",
            Op::Bridge => "bridge",
        }
    }
    pub fn parse(s: &str) -> Option<Op> {
        Op::ALL.into_iter().find(|o| o.id() == s.trim().to_ascii_lowercase().replace('-', "_"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickFor {
    Attach,
    TargetWeld,
}

/// Modify panel state (owned by `State::modify`).
pub struct ModifyUi {
    pub extrude_dist: f32,
    pub weld_tol: f32,
    pub recalc_angle: f32,
    /// mirror plane = the object's local axis plane: 0 X, 1 Y, 2 Z
    pub mirror_axis: usize,
    /// where the mirror plane sits (object axes / world / pivot helper)
    pub mirror_base: MirrorBase,
    pub mirror_copy: bool,
    pub mirror_weld: bool,
    pub detach_copy: bool,
    pub show_normals: bool,
    pub normal_len: f32,
    /// next viewport click picks the attach source / the target-weld vertex
    pub pick: Option<PickFor>,
    /// last extrude, re-done when the distance is dragged: (undo depth after it, node, faces before)
    live_extrude: Option<(usize, NodeId, BTreeSet<u32>)>,
    pub log: Vec<String>,
    /// normals overlay cost (ms)
    pub normals_ms: Vec<f64>,
    /// `--frame-node`: frame this node once the viewport has its size
    pub frame_node: Option<usize>,
    /// operation computing on the worker
    job: Option<Job>,
    ctx: Option<egui::Context>,
    /// collapsed Modify groups (ids; remembered in `<config dir>/modify_groups.json`)
    pub closed: std::collections::BTreeSet<String>,
    /// the quick filter at the top of the panel
    pub filter: String,
    groups_loaded: bool,
    any_match: bool,
    groups_save: Option<std::path::PathBuf>,
}

impl Default for ModifyUi {
    fn default() -> Self {
        ModifyUi {
            extrude_dist: 0.05,
            weld_tol: 0.001,
            recalc_angle: 45.0,
            mirror_axis: 0,
            mirror_base: MirrorBase::Object,
            mirror_copy: true,
            mirror_weld: true,
            detach_copy: false,
            show_normals: false,
            normal_len: 0.05,
            pick: None,
            live_extrude: None,
            log: Vec::new(),
            normals_ms: Vec::new(),
            frame_node: None,
            job: None,
            ctx: None,
            closed: Default::default(),
            filter: String::new(),
            groups_loaded: false,
            any_match: false,
            groups_save: None,
        }
    }
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// The node(s) an operation works on: the sub-selection's nodes, else the object selection.
fn target_nodes(st: &State) -> Vec<NodeId> {
    let mut v = if st.selection.mode.is_sub() { crate::mesh_api::selected_nodes(&st.selection) } else { vec![] };
    if v.is_empty() {
        let Some(d) = doc(st) else { return v };
        let picked: BTreeSet<NodeId> = st.selection.nodes.iter().chain(st.selected.iter()).copied().collect();
        for n in picked {
            if d.nodes.get(n).is_some_and(|x| x.mesh.is_some()) {
                v.push(n);
            } else if let Some(m) = l0_mesh_child(d, n) {
                // a part's dummy (e.g. "bonnet") stands for its L0 mesh, as in the scene tree
                v.push(m);
            }
        }
        v.sort_unstable();
        v.dedup();
    }
    v
}

/// The nodes a patch / select helper works on (same rule as the operations).
pub fn op_nodes(st: &State) -> Vec<NodeId> {
    target_nodes(st)
}

/// The L0 mesh directly under a dummy node (`bonnet` -> `bonnet_L0`), when there is exactly one.
fn l0_mesh_child(d: &upfit_scene::Scene, n: NodeId) -> Option<NodeId> {
    let kids: Vec<NodeId> = d.nodes.get(n)?.children.iter().copied().filter(|&c| d.nodes[c].mesh.is_some() && d.nodes[c].name.to_ascii_lowercase().ends_with("_l0")).collect();
    (kids.len() == 1).then(|| kids[0])
}

/// Operations that a button ARMS while Selected mode is off (the next click applies
/// them to the element under the cursor). Attach / Target weld are pick tools of their own.
pub fn armable(op: Op) -> bool {
    // Connect / Bridge need two picks (a selection), not one click
    !matches!(op, Op::Attach | Op::TargetWeld | Op::Connect | Op::Bridge)
}

/// Why `op` cannot be armed at the current level (SEL off: no selection needed, only a level
/// that has the right kind of element under the cursor).
fn arm_reason(st: &State, op: Op) -> Option<String> {
    let mode = st.selection.mode;
    let faces = mode.uses_faces();
    match op {
        Op::Duplicate | Op::Extrude | Op::Flip | Op::Mirror | Op::Detach => (!faces).then(|| "Works on faces: switch to Polygon or Element".into()),
        Op::Hard | Op::Soft => (mode != SelectMode::Edge).then(|| "Works on edges: switch to Edge".into()),
        Op::Delete | Op::Split | Op::Collapse | Op::Weld => (!mode.is_sub()).then(|| "Switch to Vertex, Edge, Polygon or Element".into()),
        Op::Break => (mode != SelectMode::Vertex).then(|| "Works on vertices: switch to Vertex".into()),
        Op::FillHole => (!matches!(mode, SelectMode::Vertex | SelectMode::Edge)).then(|| "Click a vertex or edge on the hole's border: switch to Vertex or Edge. Object level with Selected mode ON fills every hole".into()),
        Op::Recalc => None,
        Op::Attach | Op::TargetWeld | Op::Connect | Op::Bridge => None,
    }
}

/// Why `op` cannot run on the current selection (None = it can).
pub fn disabled_reason(st: &mut State, op: Op) -> Option<String> {
    if st.modify.job.is_some() {
        return Some("another operation is still running".into());
    }
    if doc(st).is_none() {
        return Some("Open a .z3d or a project (GLB files are read-only)".into());
    }
    if !st.selmode.on && armable(op) {
        return arm_reason(st, op);
    }
    selection_reason(st, op)
}

/// Why `op` cannot run on the current SELECTION (Selected mode on, the Delete key, CLI).
pub fn selection_reason(st: &mut State, op: Op) -> Option<String> {
    if st.modify.job.is_some() {
        return Some("another operation is still running".into());
    }
    let mode = st.selection.mode;
    let nodes = target_nodes(st);
    let (v, e, f) = st.sub.counts;
    let faces_level = mode.uses_faces();
    let any_sub = match mode {
        SelectMode::Vertex => v > 0,
        SelectMode::Edge => e > 0,
        SelectMode::Polygon | SelectMode::Element => f > 0,
        SelectMode::Object => false,
    };
    let need_faces = || if !faces_level { Some("Works on faces: switch to Polygon or Element and select faces".to_string()) } else if f == 0 { Some("Select faces first".into()) } else { None };
    match op {
        Op::Delete | Op::Split | Op::Collapse => (!any_sub).then(|| "Select vertices, edges or faces first (Vertex, Edge, Polygon or Element level)".into()),
        Op::Duplicate | Op::Extrude | Op::Flip | Op::Mirror => need_faces(),
        Op::Detach => need_faces().or_else(|| (nodes.len() > 1).then(|| format!("The selection spans {} objects: detach works on one object", nodes.len()))),
        Op::Weld => {
            if !mode.is_sub() || !any_sub {
                Some("Select at least two vertices (Vertex level) first".into())
            } else {
                // cached count (recomputing it walked the whole selection every frame)
                let lv = st.sub.counts.0;
                (lv < 2).then(|| "Select at least two vertices".into())
            }
        }
        Op::TargetWeld => (mode != SelectMode::Vertex || v != 1).then(|| "Select exactly one vertex (Vertex level), then click the vertex to weld it onto".into()),
        Op::Hard | Op::Soft => (mode != SelectMode::Edge || e == 0).then(|| "Select edges (Edge level) first".into()),
        Op::Recalc => nodes.is_empty().then(|| "Select faces or an object first".into()),
        Op::Attach => (nodes.len() != 1).then(|| if nodes.is_empty() { "Select the object to attach INTO first (any level)".into() } else { format!("The selection spans {} objects: keep one", nodes.len()) }),
        Op::Break => (mode != SelectMode::Vertex || v == 0).then(|| "Select vertices (Vertex level) first".into()),
        Op::Connect => (mode != SelectMode::Vertex || v != 2 || nodes.len() != 1).then(|| "Select exactly two vertices of one object (Vertex level) that are corners of the same polygon".into()),
        Op::FillHole => {
            if mode == SelectMode::Object {
                nodes.is_empty().then(|| "Select an object (every hole is filled) or the border vertices / edges of one hole".into())
            } else {
                (!any_sub).then(|| "Select a vertex or edge on the hole's border (or the object at Object level)".into())
            }
        }
        Op::Bridge => (mode != SelectMode::Edge || e < 2 || nodes.len() != 1).then(|| "Select edges of two open borders of one object (Edge level; one edge of each border is enough)".into()),
    }
}


/// A Modify button: with Selected mode OFF it arms the operation (the next click applies it to
/// the element under the cursor); with SEL ON it runs on the selection at once.
pub fn run(st: &mut State, op: Op) -> bool {
    if let Some(r) = disabled_reason(st, op) {
        st.status = format!("{}: {r}", op.label());
        st.modify.log.push(st.status.clone());
        return false;
    }
    if !st.selmode.on && armable(op) {
        if st.selmode.armed == Some(op) {
            crate::selected_mode::disarm(st, "button clicked again");
        } else {
            crate::selected_mode::arm(st, op);
            st.modify.log.push(st.status.clone());
        }
        return false;
    }
    run_selection(st, op)
}

/// Run an operation on the current selection (one undo step, computed on a worker).
pub fn run_selection(st: &mut State, op: Op) -> bool {
    if let Some(r) = selection_reason(st, op) {
        st.status = format!("{}: {r}", op.label());
        st.modify.log.push(st.status.clone());
        return false;
    }
    match op {
        Op::Attach | Op::TargetWeld => {
            st.modify.pick = Some(if op == Op::Attach { PickFor::Attach } else { PickFor::TargetWeld });
            st.status = format!("{}: click the {} in the viewport (Esc cancels)", op.label(), if op == Op::Attach { "object to merge in" } else { "vertex to weld onto" });
            return false;
        }
        _ => {}
    }
    if st.modify.job.is_some() {
        st.status = format!("{}: another operation is still running", op.label());
        return false;
    }
    let nodes = target_nodes(st);
    // sub-selections in the core's ids (topology is normally prebuilt; built here otherwise)
    let mut work: Vec<(NodeId, SubSelection)> = Vec::new();
    for &n in &nodes {
        let Some(t) = crate::subsel::topo(st, n) else { continue };
        let sub = if st.selection.mode.is_sub() { crate::mesh_api::sub_selection(&st.selection, n, &t) } else { SubSelection::new(ElementKind::Face) };
        work.push((n, sub));
        if op == Op::Detach {
            break; // structural: one object
        }
    }
    run_on(st, op, work)
}

/// Run `op` on explicit (node, sub-selection) pairs: the selection (`run_selection`) or the
/// element under the cursor (Selected mode off, `selected_mode::armed_click`). One undo step.
pub fn run_on(st: &mut State, op: Op, work: Vec<(NodeId, SubSelection)>) -> bool {
    let cursor = std::mem::take(&mut st.selmode.cursor_run);
    if st.modify.job.is_some() {
        st.status = format!("{}: another operation is still running", op.label());
        return false;
    }
    if work.is_empty() {
        st.status = format!("{}: nothing to work on", op.label());
        return false;
    }
    let nodes: Vec<NodeId> = work.iter().map(|w| w.0).collect();
    // Break feedback (which vertices, how many copies) measured before the edit
    let brk = (op == Op::Break).then(|| crate::patch_ui::break_preview(st, &work));
    let pivot_doc = crate::pivot_helper::doc_point(st);
    let m = &st.modify;
    let params = Params { dist: m.extrude_dist, tol: m.weld_tol, angle: m.recalc_angle, axis: m.mirror_axis, base: m.mirror_base, pivot: pivot_doc, copy: m.mirror_copy, weld: m.mirror_weld, keep: m.detach_copy };
    let before_faces = if op == Op::Extrude { work.first().filter(|w| w.1.kind == ElementKind::Face).map(|w| (w.0, w.1.items.clone())) } else { None };
    // the core works on a copy of the document without its textures (meshes, nodes,
    // materials, props) on a worker thread, so a 100-200 ms operation never freezes the UI
    let t_copy = std::time::Instant::now();
    let Some(d) = doc(st) else { return false };
    let copy = d.clone_without_textures();
    let copy_ms = t_copy.elapsed().as_secs_f64() * 1000.0;
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = st.modify.ctx.clone();
    let _ = std::thread::Builder::new().name("upfit-mesh-op".into()).spawn(move || {
        let t = std::time::Instant::now();
        let r = compute(&copy, op, &work, params);
        let _ = tx.send((r, t.elapsed().as_secs_f64() * 1000.0));
        if let Some(c) = ctx {
            c.request_repaint();
        }
    });
    st.modify.job = Some(Job { op, rx, nodes, before_faces, copy_ms, started: std::time::Instant::now(), cursor, brk });
    st.status = format!("{}: working…", op.label());
    false
}

#[derive(Clone, Copy)]
struct Params {
    dist: f32,
    tol: f32,
    angle: f32,
    axis: usize,
    base: MirrorBase,
    /// pivot helper in document world space
    pivot: glam::Vec3,
    copy: bool,
    weld: bool,
    keep: bool,
}

/// Where the mirror plane sits (ZModeler's Mirror "Base to pivot").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MirrorBase {
    /// through the object's own origin, in its local axes
    #[default]
    Object,
    /// through the world origin, world axes (the car's centre line for X)
    World,
    /// through the pivot helper, world axes
    Pivot,
}

impl MirrorBase {
    pub fn label(self) -> &'static str {
        match self {
            MirrorBase::Object => "Object axes",
            MirrorBase::World => "World",
            MirrorBase::Pivot => "Pivot helper",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            MirrorBase::Object => "object",
            MirrorBase::World => "world",
            MirrorBase::Pivot => "pivot",
        }
    }
}

/// What a finished operation hands back: the edits, faces to select afterwards, a new node.
type OpResult = Result<(Vec<SceneEdit>, Vec<(NodeId, BTreeSet<u32>)>, Option<usize>), String>;

/// A running operation (owned by `ModifyUi::job`).
pub struct Job {
    op: Op,
    rx: std::sync::mpsc::Receiver<(OpResult, f64)>,
    nodes: Vec<NodeId>,
    before_faces: Option<(NodeId, BTreeSet<u32>)>,
    copy_ms: f64,
    started: std::time::Instant,
    /// applied to the element under the cursor (Selected mode off): the selection
    /// is left alone (only ids the edit made invalid are dropped)
    cursor: bool,
    /// Break: (vertices, copies, display positions)
    brk: Option<(usize, usize, Vec<glam::Vec3>)>,
}

/// The core calls of one operation (worker thread; `d` is the document copy).
fn compute(d: &upfit_scene::Scene, op: Op, work: &[(NodeId, SubSelection)], p: Params) -> OpResult {
    use upfit_mesh as um;
    let mut edits = Vec::new();
    let mut faces_after = Vec::new();
    let mut new_node = None;
    for (n, sub) in work {
        let n = *n;
        let r: Result<Option<SceneEdit>, um::MeshError> = match op {
            Op::Delete => um::delete(d, n, sub, um::DeleteOptions::default()),
            Op::Detach => um::detach_with_outcome(d, n, sub, &um::DetachOptions { name: None, keep_original: p.keep }).map(|o| {
                o.map(|o| {
                    new_node = o.new_node;
                    o.edit
                })
            }),
            Op::Duplicate | Op::Extrude => {
                let o = if op == Op::Duplicate { um::duplicate_with_outcome(d, n, sub) } else { um::extrude_with_outcome(d, n, sub, um::ExtrudeOptions { distance: p.dist, direction: um::ExtrudeDirection::RegionNormal }) };
                o.map(|o| {
                    o.map(|o| {
                        faces_after.push((n, o.faces_after));
                        o.edit
                    })
                })
            }
            Op::Weld => um::weld(d, n, sub, um::WeldOptions { tolerance: p.tol }),
            Op::Split => um::split(d, n, sub),
            Op::Flip => um::flip(d, n, sub),
            Op::Recalc => um::recalc_normals(d, n, sub, um::RecalcOptions { angle_deg: p.angle, ..Default::default() }),
            Op::Hard | Op::Soft => um::set_edge_hardness(d, n, sub, op == Op::Hard),
            Op::Mirror => {
                let axis = [um::MirrorAxis::X, um::MirrorAxis::Y, um::MirrorAxis::Z][p.axis.min(2)];
                let base = match p.base {
                    MirrorBase::Object => um::PlaneBase::NodeOrigin,
                    MirrorBase::World => um::PlaneBase::World,
                    MirrorBase::Pivot => um::PlaneBase::WorldAt(p.pivot),
                };
                um::mirror(d, n, sub, um::MirrorOptions { plane: um::Plane::across(d, n, axis, base), copy: p.copy, weld_seam: p.weld.then_some(p.tol) })
            }
            Op::Collapse => um::collapse(d, n, sub),
            Op::Attach | Op::TargetWeld => Ok(None),
            // patch tools on the core; ids are the core's logical ones
            Op::Break | Op::Connect | Op::FillHole | Op::Bridge => {
                let (_, m) = um::node_mesh(d, n).map_err(|e| e.to_string())?;
                let t = um::Topology::for_node(d, n, m);
                match op {
                    Op::Break => um::patch::break_vertices(d, n, &sub.vertex_set(&t)),
                    Op::Connect => {
                        let v: Vec<u32> = sub.vertex_set(&t).into_iter().collect();
                        if v.len() != 2 {
                            return Err(format!("Connect needs exactly two vertices ({} selected)", v.len()));
                        }
                        um::patch::connect_vertices(d, n, v[0], v[1]).map(|o| {
                            o.map(|o| {
                                faces_after.push((n, o.faces_after));
                                o.edit
                            })
                        })
                    }
                    Op::FillHole => {
                        // the selection's edges; a vertex selection passes the edges around it;
                        // nothing selected (Object level) = every open edge of the object
                        let edges: BTreeSet<u32> = match sub.kind {
                            ElementKind::Edge => sub.items.clone(),
                            ElementKind::Vertex => sub.items.iter().flat_map(|&v| t.edges_of_vertex(v).iter().copied()).collect(),
                            ElementKind::Face if !sub.items.is_empty() => sub.edge_set(&t, um::FaceRule::Partial),
                            _ => um::find::open_edges(&t),
                        };
                        um::patch::fill_hole(d, n, &edges, &um::patch::FillOptions::default()).map(|o| {
                            o.map(|o| {
                                faces_after.push((n, o.outcome.faces_after.clone()));
                                o.outcome.edit
                            })
                        })
                    }
                    _ => {
                        // Bridge: the selected edges fall into two connected border groups
                        let groups = edge_groups(&t, &sub.items);
                        if groups.len() != 2 {
                            return Err(format!("Bridge needs edges of exactly two open borders; the selection touches {}", groups.len()));
                        }
                        um::patch::bridge_loops(d, n, &groups[0], &groups[1], &um::patch::BridgeOptions::default()).map(|o| {
                            o.map(|o| {
                                faces_after.push((n, o.faces_after));
                                o.edit
                            })
                        })
                    }
                }
            }
        };
        match r {
            Ok(Some(e)) => edits.push(e),
            Ok(None) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok((edits, faces_after, new_node))
}

/// Connected groups of `edges` (sharing a vertex), for Bridge.
fn edge_groups(t: &upfit_mesh::Topology, edges: &BTreeSet<u32>) -> Vec<BTreeSet<u32>> {
    let mut left: BTreeSet<u32> = edges.clone();
    let mut out = Vec::new();
    while let Some(&seed) = left.iter().next() {
        left.remove(&seed);
        let mut g = BTreeSet::from([seed]);
        let mut stack = vec![seed];
        while let Some(e) = stack.pop() {
            for v in t.edges[e as usize] {
                for &o in t.edges_of_vertex(v) {
                    if left.remove(&o) {
                        g.insert(o);
                        stack.push(o);
                    }
                }
            }
        }
        out.push(g);
    }
    out
}

/// True while an operation computes on the worker.
pub fn busy(st: &State) -> bool {
    st.modify.job.is_some()
}

/// Every frame: apply a finished operation as ONE undo step.
/// At start: `State::modify_ctx` works before the editor drew its first frame.
pub fn set_ctx(st: &mut State, ctx: &egui::Context) {
    st.modify.ctx = Some(ctx.clone());
}

pub fn poll(st: &mut State, ctx: &egui::Context) {
    if st.modify.ctx.is_none() {
        st.modify.ctx = Some(ctx.clone());
    }
    let Some(job) = st.modify.job.as_ref() else { return };
    let (r, core_ms) = match job.rx.try_recv() {
        Ok(x) => x,
        Err(std::sync::mpsc::TryRecvError::Empty) => {
            ctx.request_repaint();
            return;
        }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => (Err("the operation thread stopped".to_string()), 0.0),
    };
    let job = st.modify.job.take().unwrap();
    let op = job.op;
    let (mut edits, faces_after, new_node) = match r {
        Ok(x) => x,
        Err(e) => {
            st.status = format!("{}: {e}", op.label());
            st.modify.log.push(st.status.clone());
            return;
        }
    };
    let n_edits = edits.len();
    let edit = match n_edits {
        0 => {
            st.status = format!("{}: nothing to change", op.label());
            st.modify.log.push(st.status.clone());
            return;
        }
        1 => edits.pop().unwrap(),
        _ => SceneEdit::Batch { label: format!("{} ({n_edits} objects)", op.label()), edits },
    };
    let nodes = job.nodes;
    let label = edit.label();
    let counts_before = counts(st, &nodes);
    // the core's face-renumbering map keeps the rest of the edited part's face
    // selection when an armed tool was applied under the cursor (Selected mode off)
    let face_keep: Vec<(NodeId, BTreeSet<u32>)> = if job.cursor { nodes.iter().filter_map(|n| st.selection.faces.get(n).map(|f| (*n, f.clone()))).collect() } else { Vec::new() };
    let changes = if job.cursor { doc(st).map(|d| edit.changes(d)) } else { None };
    let t_apply = std::time::Instant::now();
    if !st.apply_edit(edit, None) {
        st.modify.log.push(format!("{}: refused ({})", op.label(), st.status));
        return;
    }
    if job.cursor && op != Op::Detach {
        let mut kept = 0usize;
        for n in &nodes {
            st.selection.verts.remove(n);
            st.selection.edges.remove(n);
            let old = face_keep.iter().find(|(m, _)| m == n).map(|x| x.1.clone());
            let mesh = doc(st).and_then(|d| d.nodes.get(*n)).and_then(|x| x.mesh);
            let fm = changes.as_ref().zip(mesh).and_then(|(c, m)| c.face_map(m).cloned());
            match (old, fm) {
                (Some(old), Some(fm)) => {
                    let new = fm.remap(old.iter().copied());
                    kept += new.len();
                    if new.is_empty() {
                        st.selection.faces.remove(n);
                    } else {
                        st.selection.faces.insert(*n, new);
                    }
                }
                // no renumbering reported: ids are unchanged
                (Some(old), None) => {
                    kept += old.len();
                    st.selection.faces.insert(*n, old);
                }
                (None, _) => {}
            }
        }
        st.modify.log.push(format!("{}: under the cursor; face selection kept through the core's face map: {kept} face(s)", op.label()));
        st.selection_changed();
    } else {
        after_op(st, op, &nodes, faces_after, new_node);
    }
    let counts_after = counts(st, &nodes);
    if op == Op::Extrude && !job.cursor {
        if let Some((n, f)) = job.before_faces {
            st.modify.live_extrude = Some((st.history.undo_depth(), n, f));
        }
    }
    let col = if st.mesh_fb.col_touched.is_empty() { String::new() } else { format!(" · collision touched: {}", st.mesh_fb.col_touched.join(", ")) };
    st.status = format!("{label}: one undo step · vertices {} -> {}, faces {} -> {}{col}", counts_before.0, counts_after.0, counts_before.1, counts_after.1);
    if let (Op::Break, Some((nv, copies, pts))) = (op, job.brk) {
        // Break moves nothing on screen: say what happened and mark the vertices
        let label = if copies == 0 { format!("Break: {nv} vertex(es) already had one face each - nothing to split") } else { format!("Break: {nv} vertex(es) split, {copies} new cop{} (one per face)", if copies == 1 { "y" } else { "ies" }) };
        st.status = format!("{label} · one undo step · render vertices {} -> {}", counts_before.0, counts_after.0);
        st.patch.flash = Some((std::time::Instant::now(), pts, label));
    }
    st.modify.log.push(st.status.clone());
    st.modify.log.push(format!(
        "{}: document copy {:.1} ms (UI), core {core_ms:.1} ms (worker), apply + viewport refresh {:.1} ms (UI), click to result {:.0} ms",
        op.label(),
        job.copy_ms,
        t_apply.elapsed().as_secs_f64() * 1000.0,
        job.started.elapsed().as_secs_f64() * 1000.0
    ));
}

/// (render vertices, faces) of `nodes` (before / after counts in the status line; straight
/// from the document so no topology is built on the UI thread just for the message).
fn counts(st: &mut State, nodes: &[NodeId]) -> (usize, usize) {
    let Some(d) = doc(st) else { return (0, 0) };
    nodes.iter().filter_map(|&n| crate::selection::node_mesh(d, n)).fold((0, 0), |(v, f), m| (v + m.positions.len(), f + m.indices.len() / 3))
}

/// Selection after an operation: the new faces of duplicate / extrude, the new object of a
/// detach (selected in the scene tree), otherwise the old selection where ids still fit.
fn after_op(st: &mut State, op: Op, nodes: &[NodeId], faces_after: Vec<(NodeId, BTreeSet<u32>)>, new_node: Option<usize>) {
    match op {
        Op::Duplicate | Op::Extrude => {
            st.selection.faces.clear();
            for (n, fs) in faces_after {
                if !fs.is_empty() {
                    st.selection.faces.insert(n, fs);
                }
            }
        }
        Op::Detach => {
            st.selection.faces.clear();
            if let Some(nn) = new_node {
                // show what was detached: the new object, selected at Object level and in the tree
                st.selection.mode = SelectMode::Object;
                st.selection.nodes = vec![nn];
                st.select(Some(nn), true);
                let name = doc(st).and_then(|d| d.nodes.get(nn)).map(|x| x.name.clone()).unwrap_or_default();
                st.modify.log.push(format!("detach: new node {nn} {name:?} (selected, Object level)"));
            }
        }
        Op::Flip | Op::Recalc | Op::Hard | Op::Soft => {}
        _ => {
            for n in nodes {
                st.selection.verts.remove(n);
                st.selection.edges.remove(n);
                st.selection.faces.remove(n);
            }
        }
    }
    if !matches!(op, Op::Flip) {
        // raw vertex ids may have changed: vertex / edge selections of the edited nodes go
        for n in nodes {
            if !matches!(op, Op::Recalc | Op::Hard | Op::Soft) || st.selection.mode != SelectMode::Edge {
                st.selection.verts.remove(n);
            }
            if !matches!(op, Op::Hard | Op::Soft) {
                st.selection.edges.remove(n);
            }
        }
    }
    st.selection_changed();
}

/// Viewport click while an Attach / Target-weld pick is armed. Returns true when consumed.
pub fn pick_click(st: &mut State, pos: egui::Pos2) -> bool {
    let Some(p) = st.modify.pick.take() else { return false };
    match p {
        PickFor::Attach => {
            let r = st.viewport_rect;
            let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
            let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
            let (o, d) = st.cam.ray(nx, ny, r.width() / r.height().max(1.0));
            let other = st.scene.as_ref().and_then(|s| s.pick_face(o, d, &st.vis).map(|(di, _, _)| s.draws[di].node));
            let nodes = target_nodes(st);
            let (Some(other), Some(&into)) = (other, nodes.first()) else {
                st.status = "Attach: no object under the cursor".into();
                return true;
            };
            if other == into {
                st.status = "Attach: that is the same object; click another one".into();
                return true;
            }
            let r = doc(st).map(|d| upfit_mesh::attach(d, into, other));
            match r {
                Some(Ok(Some(e))) => {
                    let label = e.label();
                    if st.apply_edit(e, None) {
                        st.selection.clear();
                        st.select(Some(into.min(st.scene.as_ref().map(|s| s.nodes.len()).unwrap_or(1) - 1)), true);
                        st.selection_changed();
                        st.status = format!("{label}: one undo step");
                    }
                }
                Some(Ok(None)) => st.status = "Attach: nothing to change".into(),
                Some(Err(e)) => st.status = format!("Attach: {e}"),
                None => {}
            }
        }
        PickFor::TargetWeld => {
            let Some(crate::subsel::Hover::Vertex(n, v)) = ({
                let m = st.selection.mode;
                st.selection.mode = SelectMode::Vertex;
                let h = crate::subsel::hit(st, pos);
                st.selection.mode = m;
                h
            }) else {
                st.status = "Target weld: no vertex under the cursor".into();
                return true;
            };
            let from = st.selection.verts.iter().next().map(|(&nn, vs)| (nn, vs.iter().next().copied()));
            let Some((fnode, Some(fv))) = from else { return true };
            if fnode != n {
                st.status = "Target weld: both vertices must be on the same object".into();
                return true;
            }
            let Some(t) = crate::subsel::topo(st, n) else { return true };
            let (a, b) = (t.logical[fv as usize], t.logical[v as usize]);
            if a == b {
                st.status = "Target weld: click a different vertex".into();
                return true;
            }
            match doc(st).map(|d| upfit_mesh::weld_target(d, n, a, b)) {
                Some(Ok(Some(e))) => {
                    let label = e.label();
                    if st.apply_edit(e, None) {
                        st.selection.verts.clear();
                        st.selection_changed();
                        st.status = format!("{label}: one undo step");
                    }
                }
                Some(Ok(None)) => st.status = "Target weld: nothing to change".into(),
                Some(Err(e)) => st.status = format!("Target weld: {e}"),
                None => {}
            }
        }
    }
    st.modify.log.push(st.status.clone());
    true
}

/// Re-run the last extrude with a new distance (distance dragged right after extruding):
/// undo it and extrude again from the same faces, so it stays ONE undo step.
fn live_extrude(st: &mut State) {
    let Some((depth, n, faces)) = st.modify.live_extrude.clone() else { return };
    if st.history.undo_depth() != depth || !st.history.undo_label().is_some_and(|l| l.to_lowercase().contains("extrude")) {
        st.modify.live_extrude = None;
        return;
    }
    st.undo();
    st.selection.mode = SelectMode::Polygon;
    st.selection.faces.clear();
    st.selection.faces.insert(n, faces);
    st.selection_changed();
    run_selection(st, Op::Extrude);
}

// ----------------------------------------------------------------------------------- panel

fn head(ui: &mut egui::Ui, t: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(t).size(10.5).strong().color(TEXT_FAINT()));
    ui.add_space(2.0);
}

/// One operation button: enabled or greyed with the reason on hover; probe `op_<id>`.
fn op_button(st: &mut State, ui: &mut egui::Ui, op: Op, width: f32) -> bool {
    let reason = disabled_reason(st, op);
    let armed = st.selmode.armed == Some(op) || st.modify.pick.is_some_and(|p| (p == PickFor::Attach && op == Op::Attach) || (p == PickFor::TargetWeld && op == Op::TargetWeld));
    let mut b = egui::Button::new(RichText::new(op.label()).size(12.0).color(if armed { crate::theme::STRONG() } else { TEXT() }));
    if armed {
        b = b.fill(ACCENT());
    }
    let r = ui.add_enabled(reason.is_none(), b.min_size(Vec2::new(width, 22.0)));
    crate::ui_script::probe(&format!("op_{}", op.id()), r.rect);
    let r = crate::icons::tip(r, op_action(op), reason.as_deref());
    if r.clicked() {
        return run(st, op);
    }
    false
}

/// The action of an operation: its key and tool tip text are the same everywhere.
pub fn op_action(op: Op) -> &'static str {
    match op {
        Op::Delete => "edit.delete",
        Op::Detach => "mesh.detach",
        Op::Attach => "mesh.attach",
        Op::Duplicate => "mesh.duplicate",
        Op::Extrude => "mesh.extrude",
        Op::Weld => "mesh.weld",
        Op::TargetWeld => "mesh.target_weld",
        Op::Split => "mesh.split",
        Op::Flip => "mesh.flip",
        Op::Recalc => "mesh.recalc",
        Op::Hard => "mesh.hard",
        Op::Soft => "mesh.soft",
        Op::Mirror => "mesh.mirror",
        Op::Collapse => "mesh.collapse",
        Op::Break => "mesh.break",
        Op::Connect => "mesh.connect",
        Op::FillHole => "mesh.fill",
        Op::Bridge => "mesh.bridge",
    }
}

/// The egui context (set on the first frame), for worker threads that request repaints.
pub fn ctx_of(st: &State) -> Option<egui::Context> {
    st.modify.ctx.clone()
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        panel_body(st, ui);
        // a scripted click on a control below the fold scrolls it into view first
        crate::ui_script::scroll_pending(ui);
    });
}

fn panel_body(st: &mut State, ui: &mut egui::Ui) {
    {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        if doc(st).is_none() {
            ui.label(RichText::new("Open a .z3d or a project to edit meshes.").color(TEXT_DIM()));
            return;
        }
        // feedback chips
        if let Some((n, names)) = st.mesh_fb.stale.clone() {
            ui.horizontal_wrapped(|ui| {
                chip(ui, &format!("STALE LODs: {n} generated LOD(s) no longer match L0"), ORANGE()).on_hover_text(names.join("\n"));
                let b = ui.add_enabled(st.lods.job.is_none(), egui::Button::new(RichText::new("Re-generate").size(11.5).color(crate::theme::STRONG())).fill(ORANGE().gamma_multiply(0.6)));
                crate::ui_script::probe("modify_regenerate", b.rect);
                if b.on_hover_text("Re-run auto-LOD for the changed parts (LODs tab)").clicked() {
                    let ctx = ui.ctx().clone();
                    crate::lod_panel::start_generate(st, &ctx);
                    st.props_tab_request = Some(crate::app::Tab::Lods);
                }
            });
        }
        if !st.mesh_fb.col_touched.is_empty() {
            ui.horizontal_wrapped(|ui| {
                chip(ui, &format!("COLLISION EDITED: {}", st.mesh_fb.col_touched.join(", ")), crate::theme::fit(Color32::from_rgb(0x3F, 0xB9, 0xA6))).on_hover_text("This operation changed a [COL] mesh: check its surfaces in the Collision tab before export");
            });
        }
        // selection summary
        let (v, e, f) = st.sub.counts;
        ui.label(RichText::new(format!("{} level · {v} vertices · {e} edges · {f} faces selected", st.selection.mode.label())).size(11.5).color(crate::theme::SELECT_EDGE()));
        // the selected part shares its shape (linked marker + count)
        crate::instance_ui::header_chip(st, ui);
        if let Some(op) = st.selmode.armed {
            ui.label(RichText::new(format!("{} ARMED: click the element under the cursor (right-click / Esc cancels)", op.label())).size(11.5).color(ACCENT()));
        }
        if let Some(p) = st.modify.pick {
            ui.label(RichText::new(match p {
                PickFor::Attach => "Click the object to merge in (Esc cancels)",
                PickFor::TargetWeld => "Click the vertex to weld onto (Esc cancels)",
            }).size(11.5).color(ACCENT()));
        }
        // every group collapsible (remembered) + a quick filter; order follows
        // ZModeler's ribbon tabs: Create, Modify, Surface, Select, Display
        filter_ui(st, ui);
        tab_head(st, ui, "CREATE");
        group(st, ui, "create", "CREATE  ·  primitives / polygon", "Create", "box cylinder cone sphere capsule plane poly polygon single fan strip add at origin primitive", |st, ui| {
            crate::create_ui::section(st, ui);
        });
        group(st, ui, "copy", "COPY  ·  objects", "Create", "copy mirrored convert duplicate object clone with children interaction move", |st, ui| {
            crate::copy_ui::section(st, ui);
        });
        // instances (shared shapes)
        group(st, ui, "instances", "INSTANCES  ·  linked copies", "Create", "instance instances linked shared shape make unique select all replace with an instance copy link", |st, ui| {
            crate::instance_ui::section(st, ui);
        });
        tab_head(st, ui, "MODIFY");
        group(st, ui, "geometry", "GEOMETRY", "Modify", "delete duplicate split collapse detach attach", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            ui.horizontal_wrapped(|ui| {
                for op in [Op::Delete, Op::Duplicate, Op::Split, Op::Collapse, Op::Detach, Op::Attach] {
                    op_button(st, ui, op, w);
                }
            });
            let r = ui.checkbox(&mut st.modify.detach_copy, RichText::new("Detach as copy (keep the faces here too)").size(11.5));
            crate::ui_script::probe("detach_copy", r.rect);
        });
        group(st, ui, "extrude", "EXTRUDE", "Modify", "extrude distance handle", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            let r = ui.checkbox(&mut st.gizmo.extrude_handle, RichText::new("drag handle on selected faces (cyan arrow)").size(11.0));
            crate::ui_script::probe("extrude_handle_toggle", r.rect);
            ui.horizontal(|ui| {
                op_button(st, ui, Op::Extrude, w);
                ui.label(RichText::new("distance").size(11.5).color(TEXT_DIM()));
                let r = ui.add(egui::DragValue::new(&mut st.modify.extrude_dist).speed(0.001).range(-2.0..=2.0).suffix(" m").max_decimals(4));
                crate::ui_script::probe("extrude_distance", r.rect);
                if r.on_hover_text("Drag right after an Extrude to change its distance live (still one undo step)").changed() {
                    live_extrude(st);
                }
            });
        });
        group(st, ui, "weld", "WELD", "Modify", "weld tolerance target weld merge vertices", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            ui.horizontal(|ui| {
                op_button(st, ui, Op::Weld, w);
                ui.label(RichText::new("tolerance").size(11.5).color(TEXT_DIM()));
                let r = ui.add(egui::DragValue::new(&mut st.modify.weld_tol).speed(0.0001).range(0.0..=1.0).suffix(" m").max_decimals(4));
                crate::ui_script::probe("weld_tolerance", r.rect);
            });
            ui.horizontal(|ui| {
                op_button(st, ui, Op::TargetWeld, w);
            });
        });
        group(st, ui, "patch", "PATCH  ·  Break / Connect / Fill / Bridge / Align", "Modify", "break connect fill hole bridge align vertices line plane object face", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            ui.horizontal_wrapped(|ui| {
                for op in [Op::Break, Op::Connect, Op::FillHole, Op::Bridge] {
                    op_button(st, ui, op, w);
                }
                crate::patch_ui::align_button(st, ui, w);
            });
        });
        group(st, ui, "mirror", "MIRROR", "Modify", "mirror axis plane copy weld seam pivot", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            ui.horizontal(|ui| {
                op_button(st, ui, Op::Mirror, w);
                for (k, a) in crate::axes::letters() {
                    let r = ui.selectable_label(st.modify.mirror_axis == k, a).on_hover_text(format!("mirror across the {a} plane (its normal is the {a} axis of the base below)"));
                    crate::ui_script::probe(&format!("mirror_axis_{}", a.to_lowercase()), r.rect);
                    if r.clicked() {
                        st.modify.mirror_axis = k;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("plane through").size(11.0).color(TEXT_DIM()));
                for b in [MirrorBase::Object, MirrorBase::World, MirrorBase::Pivot] {
                    let tip = match b {
                        MirrorBase::Object => "the object's own origin, in its local axes",
                        MirrorBase::World => "the world origin, world axes (X = the car's centre line)",
                        MirrorBase::Pivot => "the pivot helper, world axes (ZModeler: Base to pivot)",
                    };
                    let r = ui.selectable_label(st.modify.mirror_base == b, RichText::new(b.label()).size(11.0)).on_hover_text(tip);
                    crate::ui_script::probe(&format!("mirror_base_{}", b.id()), r.rect);
                    if r.clicked() {
                        st.modify.mirror_base = b;
                        if b == MirrorBase::Pivot {
                            st.pivot.shown = true;
                            st.viewport_dirty = true;
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                let r = ui.checkbox(&mut st.modify.mirror_copy, RichText::new("copy").size(11.5));
                crate::ui_script::probe("mirror_copy", r.rect);
                let r = ui.checkbox(&mut st.modify.mirror_weld, RichText::new("weld seam (weld tolerance)").size(11.5));
                crate::ui_script::probe("mirror_weld", r.rect);
            });
        });
        group(st, ui, "transform", "TRANSFORM (NUMERIC)", "Modify", "move rotate scale typed numeric transform position", |st, ui| {
            transform_ui(st, ui);
        });
        group(st, ui, "pivot", "PIVOT HELPER", "Modify", "pivot helper base place selection centre world origin", |st, ui| {
            crate::pivot_helper::panel_ui(st, ui);
        });
        group(st, ui, "sirens", "SIRENS  ·  number / face", "Modify", "siren number sirens rename facing compass front left right back turn pitch roll arrows", |st, ui| {
            crate::siren_number_ui::section(st, ui, "");
        });
        // mod kit builder entry point (only while the add-on is on)
        if crate::modkit_ui::on(st) {
            group(st, ui, "modkits", "MOD KITS  ·  make a mod part", "Modify", "mod kit modkit mod shop part option lightbar light bar pushbar push bar antenna spotlight partition carcols visiblemods", |st, ui| {
                crate::modkit_ui::modify_section(st, ui);
            });
        }
        // commands of scriptable add-ons, found by their own filter keywords
        for (id, name, keys, cmds) in crate::addon_tools::modify_groups(st) {
            group(st, ui, &format!("addon_{id}"), &format!("{}  ·  add-on", name.to_uppercase()), "Modify", &keys, |st, ui| {
                crate::addon_tools::modify_section(st, ui, &id, &cmds);
            });
        }
        tab_head(st, ui, "SURFACE");
        group(st, ui, "normals", "NORMALS", "Surface", "normals flip hard soft recalc recalculate smoothing angle show", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            ui.horizontal_wrapped(|ui| {
                op_button(st, ui, Op::Flip, w);
                op_button(st, ui, Op::Hard, w);
                op_button(st, ui, Op::Soft, w);
            });
            ui.horizontal(|ui| {
                op_button(st, ui, Op::Recalc, w * 1.5);
                ui.label(RichText::new("angle").size(11.5).color(TEXT_DIM()));
                ui.add(egui::DragValue::new(&mut st.modify.recalc_angle).speed(0.5).range(0.0..=180.0).suffix("°").max_decimals(0));
            });
            ui.horizontal(|ui| {
                let r = ui.checkbox(&mut st.modify.show_normals, RichText::new("Show normals").size(11.5));
                crate::ui_script::probe("show_normals", r.rect);
                if r.changed() {
                    st.viewport_dirty = true;
                }
                ui.add(egui::DragValue::new(&mut st.modify.normal_len).speed(0.002).range(0.002..=1.0).prefix("length ").suffix(" m").max_decimals(3));
            });
        });
        group(st, ui, "uv", "MAPPING  ·  UV", "Surface", "uv mapping edit uv unwrap project projection planar box cylinder sphere smart pack pin seam relax straighten weld stitch channel checker export", |st, ui| {
            crate::uv_tools::modify_section(st, ui);
        });
        // AO bake
        group(st, ui, "bake", "BAKE  ·  ambient occlusion", "Surface", "bake ao ambient occlusion shadow dirt darken corners render to texture vertex colour", |st, ui| {
            crate::bake_ui::modify_section(st, ui);
        });
        tab_head(st, ui, "SELECT");
        group(st, ui, "select", "SELECT  ·  open edges / non-manifold / smoothing", "Select", "select open edges non-manifold by smoothing degenerate find", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            crate::patch_ui::select_section(st, ui, w);
        });
        tab_head(st, ui, "DISPLAY");
        group(st, ui, "disable", "DISABLE", "Display", "disable enable all dim frozen pickable", |st, ui| {
            let w = ((ui.available_width() - 8.0) / 3.0).max(60.0);
            crate::patch_ui::display_section(st, ui, w);
        });
        group(st, ui, "local_axes", "LOCAL AXES", "Display", "local axes axis pivot orientation show move axis centre to object", |st, ui| {
            crate::local_axis::panel_ui(st, ui);
        });
        if !st.modify.filter.trim().is_empty() && !st.modify.any_match {
            ui.label(RichText::new(format!("No tool matches \"{}\"", st.modify.filter.trim())).size(11.5).color(TEXT_DIM()));
        }
        if !st.modify.log.is_empty() {
            head(ui, "LAST");
            for l in st.modify.log.iter().rev().take(3) {
                ui.add(egui::Label::new(RichText::new(l).size(10.5).color(TEXT_DIM())).wrap());
            }
        }
    }
}

// ------------------------------------------------------------------------- groups

fn groups_path() -> std::path::PathBuf {
    upfit_export::game::config_dir().join("modify_groups.json")
}

/// Load the remembered collapsed groups once (scripted runs only with `UPFIT_CONFIG_DIR`, like
/// the view layout).
fn groups_init(st: &mut State) {
    if st.modify.groups_loaded {
        return;
    }
    st.modify.groups_loaded = true;
    let scripted = st.args.window_shot.is_some() || st.args.screenshot.is_some() || !st.args.ui_script.is_empty() || st.args.bench.is_some();
    if scripted && std::env::var_os("UPFIT_CONFIG_DIR").is_none() {
        return;
    }
    let p = groups_path();
    if let Some(v) = crate::settings_file::read(&p, "The closed groups of the Modify panel", Vec::<String>::new()) {
        st.modify.closed = v.into_iter().collect();
    }
    st.modify.groups_save = Some(p);
}

fn groups_save(st: &State) {
    if let Some(p) = &st.modify.groups_save {
        let v: Vec<&String> = st.modify.closed.iter().collect();
        if let Err(e) = crate::settings_file::write(p, &v) {
            log::warn!("closed groups not saved: {e}");
        }
    }
}

/// Every word of the filter appears in the group's title, ribbon tab or tool names.
pub fn group_matches(filter: &str, title: &str, tab: &str, keys: &str) -> bool {
    let hay = format!("{title} {tab} {keys}").to_lowercase();
    filter.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

/// The filter box at the top of the panel (probe `modify_filter`, clear button `modify_filter_clear`)
/// plus Collapse all / Expand all.
fn filter_ui(st: &mut State, ui: &mut egui::Ui) {
    groups_init(st);
    st.modify.any_match = false;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.modify.filter).hint_text("Find a tool… (e.g. weld, uv, mirror)").desired_width((ui.available_width() - 120.0).max(80.0)));
        crate::ui_script::probe("modify_filter", r.rect);
        let r = ui.add_enabled(!st.modify.filter.is_empty(), egui::Button::new(RichText::new("✕").size(11.0))).on_hover_text("Clear the filter");
        crate::ui_script::probe("modify_filter_clear", r.rect);
        if r.clicked() {
            st.modify.filter.clear();
        }
        let all_closed = GROUPS.iter().all(|g| st.modify.closed.contains(*g));
        let r = ui.add(egui::Button::new(RichText::new(if all_closed { "Expand all" } else { "Collapse all" }).size(11.0)));
        crate::ui_script::probe("modify_collapse_all", r.rect);
        if r.clicked() {
            if all_closed {
                st.modify.closed.clear();
            } else {
                st.modify.closed = GROUPS.iter().map(|g| g.to_string()).collect();
            }
            groups_save(st);
        }
    });
}

/// Group ids in panel order.
pub const GROUPS: [&str; 18] = ["bake", "create", "copy", "instances", "geometry", "extrude", "weld", "patch", "mirror", "transform", "pivot", "sirens", "modkits", "normals", "uv", "select", "disable", "local_axes"];

/// Ribbon-tab caption (hidden while filtering).
fn tab_head(st: &State, ui: &mut egui::Ui, t: &str) {
    if !st.modify.filter.trim().is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(t).size(11.0).strong().color(crate::theme::ACCENT()));
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1.0, crate::theme::ACCENT().gamma_multiply(0.35)));
    });
}

/// One collapsible group: header (probe `group_<id>`) with its open state remembered; hidden when
/// the filter does not match it, forced open when it does.
fn group(st: &mut State, ui: &mut egui::Ui, id: &str, title: &str, tab: &str, keys: &str, body: impl FnOnce(&mut State, &mut egui::Ui)) {
    let f = st.modify.filter.trim().to_string();
    let filtering = !f.is_empty();
    if filtering && !group_matches(&f, title, tab, keys) {
        return;
    }
    st.modify.any_match = true;
    let open = filtering || !st.modify.closed.contains(id);
    ui.add_space(3.0);
    let txt = format!("{}  {title}", if open { "▾" } else { "▸" });
    let r = ui.add(egui::Button::new(RichText::new(txt).size(10.5).strong().color(if open { TEXT() } else { TEXT_DIM() })).frame(false).min_size(Vec2::new(ui.available_width(), 18.0)));
    crate::ui_script::probe(&format!("group_{id}"), r.rect);
    let r = if filtering { r.on_hover_text(format!("{tab} tab · matches the filter")) } else { r.on_hover_text(format!("{tab} tab · click to {}", if open { "collapse" } else { "expand" })) };
    if r.clicked() && !filtering {
        if open {
            st.modify.closed.insert(id.to_string());
        } else {
            st.modify.closed.remove(id);
        }
        groups_save(st);
    }
    if open {
        ui.indent(format!("grp_{id}"), |ui| body(st, ui));
    }
}

/// Numeric entry for exact values (ZModeler users type numbers): applies to the current
/// sub-selection in the gizmo's orientation, about its pivot, with soft selection if on.
fn transform_ui(st: &mut State, ui: &mut egui::Ui) {
    for (mode, unit, speed) in [(GMode::Move, " m", 0.001f64), (GMode::Rotate, "°", 0.5), (GMode::Scale, "%", 0.5)] {
        ui.horizontal(|ui| {
            ui.add_sized([46.0, 18.0], egui::Label::new(RichText::new(mode.label()).size(11.5).color(TEXT())));
            for k in 0..3 {
                let r = ui.add(egui::DragValue::new(&mut st.gizmo.num[mode as usize][k]).speed(speed).prefix(["X ", "Y ", "Z "][k]).suffix(unit).max_decimals(4));
                crate::ui_script::probe(&format!("num_{}_{}", mode.label().to_lowercase(), ["x", "y", "z"][k]), r.rect);
            }
            let b = ui.add_enabled(st.selection.mode.is_sub(), egui::Button::new(RichText::new("Apply").size(11.5)));
            crate::ui_script::probe(&format!("num_{}_apply", mode.label().to_lowercase()), b.rect);
            if b.on_hover_text(format!("{} the selection by these values ({} axes, pivot {}) as one undo step", mode.label(), st.gizmo.orient.label(), if st.gizmo.pivot_point.is_some() { "picked point" } else { "selection centre" })).clicked() {
                crate::mesh_gizmo::apply_numeric(st, mode);
            }
        });
    }
    if ui.small_button("Reset values").clicked() {
        st.gizmo.num = [[0.0; 3], [0.0; 3], [100.0; 3]];
    }
}

/// A chip painted as ONE widget (pitfall: Frame+Label chips never wrap).
fn chip(ui: &mut egui::Ui, t: &str, c: Color32) -> egui::Response {
    let font = egui::FontId::new(11.0, crate::theme::bold());
    let g = ui.painter().layout(t.to_string(), font, crate::theme::STRONG(), ui.available_width().max(80.0) - 12.0);
    let (r, resp) = ui.allocate_exact_size(g.size() + Vec2::new(12.0, 6.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 4.0, c.gamma_multiply(0.75));
    ui.painter().galley(r.min + Vec2::new(6.0, 3.0), g, crate::theme::STRONG());
    resp
}

// --------------------------------------------------------------------- gizmo toolbar row

/// Third viewport toolbar row in sub-object levels: gizmo mode, orientation, axis locks, pivot,
/// snapping, soft selection.
pub fn gizmo_toolbar(st: &mut State, ui: &mut egui::Ui, rect: egui::Rect, top: f32) -> f32 {
    if !st.selection.mode.is_sub() || doc(st).is_none() {
        return 0.0;
    }
    // stacked under the measured bottom of the rows above (they wrap when narrow)
    let tb = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, top), egui::vec2(rect.width() - 20.0, 30.0));
    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(tb).layout(egui::Layout::left_to_right(egui::Align::Min)), |ui| {
        egui::Frame::new()
            .fill(crate::theme::float_bg(225))
            .stroke(egui::Stroke::new(1.0, crate::theme::over(14)))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                // wraps when Soft adds its options (no clipping at the viewport edge)
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let small = |t: &str| RichText::new(t).size(11.0);
                    // the viewport TOOL (what a plain drag does) + gizmo mode
                    let sel_tool = st.selmode.tool == crate::selected_mode::Tool::Select;
                    let r = ui.selectable_label(sel_tool, small("Select")).on_hover_text("Select tool (Q): click selects, drag draws a rectangle. The gizmo handles still move the selection.");
                    crate::ui_script::probe("tool_select", r.rect);
                    if r.clicked() {
                        st.selmode.tool = crate::selected_mode::Tool::Select;
                    }
                    for (m, key) in [(GMode::Move, "W"), (GMode::Rotate, "E"), (GMode::Scale, "R")] {
                        let on = st.gizmo.mode == m && !sel_tool;
                        let mut txt = small(m.label());
                        if st.gizmo.mode == m && sel_tool {
                            // the gizmo handles still show this mode
                            txt = txt.underline();
                        }
                        let r = ui.selectable_label(on, txt).on_hover_text(format!("{} tool ({key}): drag the {} (Selected mode on) or the element under the cursor (off); the gizmo shows {} handles", m.label(), "selection", m.label().to_lowercase()));
                        crate::ui_script::probe(&format!("gizmo_mode_{}", m.label().to_lowercase()), r.rect);
                        if r.clicked() {
                            st.gizmo.mode = m;
                            st.selmode.tool = crate::selected_mode::Tool::Transform;
                        }
                    }
                    ui.separator();
                    for o in [Orient::World, Orient::Local, Orient::Screen] {
                        let r = ui.selectable_label(st.gizmo.orient == o, small(o.label())).on_hover_text("gizmo axes: world / the object's own axes / the screen");
                        crate::ui_script::probe(&format!("orient_{}", o.label().to_lowercase()), r.rect);
                        if r.clicked() {
                            st.gizmo.orient = o;
                        }
                    }
                    ui.separator();
                    let cols = crate::theme::axes();
                    for k in 0..3 {
                        let on = st.gizmo.lock[k];
                        let t = RichText::new(["X", "Y", "Z"][k]).size(11.0).strong().color(if on { cols[k] } else { TEXT_FAINT() });
                        let r = ui.selectable_label(on, t).on_hover_text(format!("axis lock {} ({} toggles, F{} = only this axis, F8 cycles planes)", ["X", "Y", "Z"][k], ["X", "Y", "Z"][k], 5 + k));
                        crate::ui_script::probe(&format!("lock_{}", ["x", "y", "z"][k]), r.rect);
                        if r.clicked() {
                            st.gizmo.lock[k] = !on;
                            if !st.gizmo.lock.iter().any(|x| *x) {
                                st.gizmo.lock = [true; 3];
                            }
                        }
                    }
                    // ZModeler's H / V axis buttons = screen horizontal / vertical
                    // (Screen orientation with the X / Y screen axis free) - follow the view the
                    // drag starts in, so an ortho Front view's H is world X, its V world Y
                    for (k, name, tip) in [(0usize, "H", "screen-horizontal axis of the view you drag in (ZModeler H)"), (1, "V", "screen-vertical axis of the view you drag in (ZModeler V)")] {
                        let on = st.gizmo.orient == Orient::Screen && st.gizmo.lock[k];
                        let r = ui.selectable_label(on, RichText::new(name).size(11.0).strong()).on_hover_text(tip);
                        crate::ui_script::probe(&format!("lock_{}", name.to_ascii_lowercase()), r.rect);
                        if r.clicked() {
                            if st.gizmo.orient != Orient::Screen {
                                st.gizmo.orient = Orient::Screen;
                                st.gizmo.lock = [k == 0, k == 1, false];
                            } else {
                                st.gizmo.lock[k] = !on;
                                st.gizmo.lock[2] = false;
                                if !st.gizmo.lock[0] && !st.gizmo.lock[1] {
                                    st.gizmo.lock = [true, true, false];
                                }
                            }
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Pivot").size(10.0).color(TEXT_FAINT()));
                    let r = ui.selectable_label(st.gizmo.pivot_point.is_none() && !st.gizmo.pivot_helper, small("Centre")).on_hover_text("pivot = centre of the selection");
                    crate::ui_script::probe("pivot_centre", r.rect);
                    if r.clicked() {
                        st.gizmo.pivot_point = None;
                        st.gizmo.pivot_helper = false;
                    }
                    let r = ui.selectable_label(!st.gizmo.pivot_helper && (st.gizmo.picking_pivot || st.gizmo.pivot_point.is_some()), small("Pick")).on_hover_text("click, then click a vertex / surface point to put the pivot there");
                    crate::ui_script::probe("pivot_pick", r.rect);
                    if r.clicked() {
                        st.gizmo.picking_pivot = true;
                        st.gizmo.pivot_helper = false;
                        st.status = "Pick pivot: click a vertex or a surface point".into();
                    }
                    let r = ui.selectable_label(st.gizmo.pivot_helper, small("Helper")).on_hover_text("pivot = the pivot helper (yellow diamond; ZModeler's 'Base to pivot'). Move it in the Modify panel or drag it.");
                    crate::ui_script::probe("pivot_use_helper", r.rect);
                    if r.clicked() {
                        st.gizmo.pivot_helper = !st.gizmo.pivot_helper;
                        if st.gizmo.pivot_helper {
                            st.pivot.shown = true;
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Snap").size(10.5).color(TEXT_FAINT()));
                    let r = ui.selectable_label(st.gizmo.snap_grid, small("Grid")).on_hover_text(crate::keys::words(format!("move in {} m steps, scale in 10 % steps (Ctrl while dragging flips it)", st.gizmo.grid)));
                    crate::ui_script::probe("snap_grid", r.rect);
                    if r.clicked() {
                        st.gizmo.snap_grid = !st.gizmo.snap_grid;
                    }
                    ui.add(egui::DragValue::new(&mut st.gizmo.grid).speed(0.001).range(0.0001..=1.0).max_decimals(4));
                    let r = ui.selectable_label(st.gizmo.snap_angle, small("Angle")).on_hover_text(format!("rotate in {}° steps", st.gizmo.angle));
                    crate::ui_script::probe("snap_angle", r.rect);
                    if r.clicked() {
                        st.gizmo.snap_angle = !st.gizmo.snap_angle;
                    }
                    let r = ui.selectable_label(st.gizmo.snap_vertex, small("Vertex")).on_hover_text("move: the pivot lands on the vertex under the cursor");
                    crate::ui_script::probe("snap_vertex", r.rect);
                    if r.clicked() {
                        st.gizmo.snap_vertex = !st.gizmo.snap_vertex;
                    }
                    ui.separator();
                    let r = ui.selectable_label(st.gizmo.soft, small("Soft")).on_hover_text("soft selection (O): nearby vertices follow with a falloff; the gradient shows the weights");
                    crate::ui_script::probe("soft_toggle", r.rect);
                    if r.clicked() {
                        st.gizmo.soft = !st.gizmo.soft;
                    }
                    if st.gizmo.soft {
                        ui.add(egui::DragValue::new(&mut st.gizmo.radius).speed(0.005).range(0.001..=5.0).suffix(" m").max_decimals(2)).on_hover_text("soft radius");
                        egui::ComboBox::from_id_salt("soft_falloff").width(52.0).selected_text(small(&format!("{:?}", st.gizmo.falloff))).show_ui(ui, |ui| {
                            for f in [upfit_mesh::Falloff::Smooth, upfit_mesh::Falloff::Linear, upfit_mesh::Falloff::Sharp, upfit_mesh::Falloff::Root, upfit_mesh::Falloff::Constant] {
                                ui.selectable_value(&mut st.gizmo.falloff, f, format!("{f:?}"));
                            }
                        });
                        let surf = st.gizmo.metric == upfit_mesh::SoftMetric::Surface;
                        if ui.selectable_label(surf, small(if surf { "Surf" } else { "Dist" })).on_hover_text("distance measured along the mesh edges (stays on connected geometry) or straight through space").clicked() {
                            st.gizmo.metric = if surf { upfit_mesh::SoftMetric::Distance } else { upfit_mesh::SoftMetric::Surface };
                        }
                    }
                });
            });
    });
    shown.response.rect.bottom()
}

// -------------------------------------------------------------------- normals overlay

/// Vertex normals of the edited objects as short lines (cyan); faces whose winding disagrees
/// with their stored normals are outlined red (that is how a flip shows).
pub fn viewport_overlay(st: &mut State, ui: &mut egui::Ui, rect: egui::Rect) {
    frame_pending(st);
    if !st.modify.show_normals {
        return;
    }
    let t0 = std::time::Instant::now();
    let nodes = target_nodes(st);
    let pr = crate::subsel::Proj::new(st);
    let len = st.modify.normal_len;
    let Some(s) = st.scene.as_ref() else { return };
    let Some(d) = s.doc.as_ref() else { return };
    let painter = ui.painter_at(rect);
    let mut budget = 25_000usize;
    let cyan = crate::theme::fit(Color32::from_rgb(0x5C, 0xE1, 0xE6));
    let red = crate::theme::fit(Color32::from_rgb(0xFF, 0x40, 0x40));
    let mut flipped = 0usize;
    for n in nodes {
        if !st.vis.get(n).copied().unwrap_or(false) {
            continue;
        }
        let (Some(base), Some(m)) = (s.vbase.get(n).copied().flatten(), crate::selection::node_mesh(d, n)) else { continue };
        let base = base as usize;
        let det = glam::Mat3::from_mat4(s.nodes[n].world).determinant().signum();
        let mut drawn = vec![false; m.positions.len()];
        for t in m.indices.chunks_exact(3) {
            if budget == 0 {
                break;
            }
            let vs: Vec<&crate::scene::Vertex> = t.iter().map(|&i| &s.vertices[base + i as usize]).collect();
            let ps: Vec<Vec3> = vs.iter().map(|v| Vec3::from(v.pos)).collect();
            let geo = (ps[1] - ps[0]).cross(ps[2] - ps[0]) * det;
            let nsum: Vec3 = vs.iter().map(|v| Vec3::from(v.nrm)).sum();
            let c = (ps[0] + ps[1] + ps[2]) / 3.0;
            if !pr.facing(c, nsum) && !pr.facing(c, geo) {
                continue;
            }
            if geo.dot(nsum) < 0.0 {
                flipped += 1;
                let q: Vec<egui::Pos2> = ps.iter().filter_map(|p| pr.screen(*p)).collect();
                if q.len() == 3 {
                    for k in 0..3 {
                        painter.line_segment([q[k], q[(k + 1) % 3]], egui::Stroke::new(1.5, red));
                    }
                }
            }
            for (k, &i) in t.iter().enumerate() {
                if drawn[i as usize] {
                    continue;
                }
                drawn[i as usize] = true;
                budget = budget.saturating_sub(1);
                let p = ps[k];
                let nn = Vec3::from(vs[k].nrm).normalize_or_zero();
                if let (Some(a), Some(b)) = (pr.screen(p), pr.screen(p + nn * len)) {
                    painter.line_segment([a, b], egui::Stroke::new(1.0, cyan));
                }
            }
        }
    }
    if flipped > 0 {
        painter.text(rect.left_bottom() + Vec2::new(12.0, -44.0), egui::Align2::LEFT_BOTTOM, format!("{flipped} face(s) with winding against their normals (red)"), egui::FontId::proportional(12.0), red);
    }
    st.modify.normals_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
}

/// Delete key / Esc while picking (called from the global keyboard handler).
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    if st.modify.pick.is_some() && ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
        st.modify.pick = None;
        st.status = "Pick cancelled".into();
    }
    if st.gizmo.picking_pivot && ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
        st.gizmo.picking_pivot = false;
        st.status = "Pick pivot cancelled".into();
    }
    if st.selection.mode.is_sub() && ctx.input_mut(|i| crate::keys::take(i, "edit.delete")) {
        // the Delete key deletes the SELECTION in both modes (ZModeler: Del = Modify > Delete)
        run_selection(st, Op::Delete);
    }
}

/// CLI options (applied once after load). Returns log lines.
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let a = st.args.clone();
    let mut log = Vec::new();
    if let Some(t) = &a.select_through {
        st.sub.through = !matches!(t.to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no");
    }
    if let Some(name) = &a.frame_node {
        let hit = st.scene.as_ref().and_then(|s| {
            let l = name.to_lowercase();
            s.nodes.iter().position(|n| n.name == *name).or_else(|| s.nodes.iter().position(|n| n.name.to_lowercase().contains(&l)))
        });
        match hit {
            Some(n) => {
                st.modify.frame_node = Some(n);
                log.push(format!("--frame-node {name:?}: node {n}"));
            }
            None => log.push(format!("--frame-node: no node matching {name:?}")),
        }
    }
    if let Some(g) = &a.gizmo {
        st.gizmo.mode = match g.to_ascii_lowercase().as_str() {
            "rotate" => GMode::Rotate,
            "scale" => GMode::Scale,
            _ => GMode::Move,
        };
    }
    if let Some(o) = &a.gizmo_orient {
        st.gizmo.orient = match o.to_ascii_lowercase().as_str() {
            "local" => Orient::Local,
            "screen" => Orient::Screen,
            _ => Orient::World,
        };
    }
    if let Some(r) = a.soft {
        st.gizmo.soft = true;
        st.gizmo.radius = r;
    }
    st.modify.show_normals |= a.show_normals;
    for kv in &a.modify_set {
        let Some((k, v)) = kv.split_once('=') else {
            log.push(format!("--modify-set {kv}: expected key=value"));
            continue;
        };
        let f: Option<f32> = v.trim().parse().ok();
        match (k.trim(), f) {
            ("extrude", Some(x)) => st.modify.extrude_dist = x,
            ("weld", Some(x)) => st.modify.weld_tol = x,
            ("angle", Some(x)) => st.modify.recalc_angle = x,
            ("normal_len", Some(x)) => st.modify.normal_len = x,
            ("mirror", _) => st.modify.mirror_axis = match v.trim() {
                "y" | "Y" => 1,
                "z" | "Z" => 2,
                _ => 0,
            },
            ("mirror_base", _) => st.modify.mirror_base = match v.trim() {
                "world" => MirrorBase::World,
                "pivot" => MirrorBase::Pivot,
                _ => MirrorBase::Object,
            },
            _ => {
                log.push(format!("--modify-set {kv}: unknown key or bad number (extrude, weld, angle, normal_len, mirror)"));
                continue;
            }
        }
        log.push(format!("--modify-set {kv}: ok"));
    }
    st.selection_changed();
    log
}

/// Frame a node requested by `--frame-node` (after the load's frame-all).
fn frame_pending(st: &mut State) {
    let Some(n) = st.modify.frame_node.take() else { return };
    let b = st.scene.as_ref().and_then(|s| s.subtree_bounds(n, &st.vis));
    if let Some((lo, hi)) = b {
        let r = st.viewport_rect;
        st.cam.frame(lo, hi, r.width() / r.height().max(1.0));
        st.viewport_dirty = true;
    }
}

/// One line for `dump`.
pub fn dump(st: &State) -> String {
    format!("modify: pick {:?}; last {:?}", st.modify.pick, st.modify.log.last())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_ids_round_trip() {
        for op in Op::ALL {
            assert_eq!(Op::parse(op.id()), Some(op));
            assert!(!crate::keys::desc(op_action(op)).is_empty());
        }
        assert_eq!(Op::parse("target-weld"), Some(Op::TargetWeld));
    }
}
