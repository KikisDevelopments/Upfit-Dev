//! The UV editor (app side of the UV core, `upfit_mesh::uv`).
//!
//! * WHERE: a pane type of the four-view split (pick "UV" in a pane's view menu, Alt+V; the
//!   side-by-side layout = 3D view left, UV right is what Surface ▸ Mapping ▸ Edit UV opens,
//!   which is how ZModeler's UV mapper is used) and its own dock tab "UV editor" (bottom dock,
//!   can be dragged out / maximised). Both draw [`canvas`] with their own 2D view.
//! * WHAT: the UVs of the edited part(s) on one channel, over the texture that channel's
//!   samplers read (picker limited to those textures, plus a checker and a plain background),
//!   the 0..1 square, a pixel grid when zoomed in, U / V + pixel read-out under the cursor.
//!   V grows DOWNWARDS on screen: GTA / DirectX textures have V = 0 at the top row, so the
//!   layout sits on the texture exactly as the game samples it.
//! * SELECTION: UV vertex / edge / face / island (1-4 while the pointer is over the UV view),
//!   click / Shift / Ctrl / rectangle, linked, grow / shrink, invert, overlapping, flipped, by
//!   stretch, pinned. **Sync** ON (default, like Blender): the UV selection IS the 3D
//!   sub-selection (both directions, through the core's `uv_from_3d` / `uv_to_3d`); OFF: the UV
//!   view shows only the 3D-selected faces' UVs and keeps its own selection, with the sticky
//!   rule Shared location (the core's UV vertex) or Shared vertex (every UV of the 3D vertex).
//! * MATERIAL: one material at a time, over the texture that material samples on
//!   the shown channel (`uv_mats.rs`: the 3D view's own rule, checked face by face by the
//!   oracle). "All materials" is an explicit mode with a colour per material and a legend.
//!   Outside 0..1 the texture repeats, dimmed, as the 3D view wraps it.
//! * TOOLS run on the core API, one undo step each (`uv_tools.rs`).
//! * Every UV algorithm (topology, islands, stretch, overlaps, edits) is the core's; this module
//!   only draws, picks and maps selections.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use upfit_mesh::uv::{self as core, FaceStretch, Overlap, UvElement, UvMotion, UvPivot, UvSelection, UvTopology, UvTransform};

use crate::app::State;
use crate::keys;
use crate::selection::{Combine, NodeId, SelectMode};
use crate::theme::{self, ACCENT, BG_DARK, TEXT, TEXT_DIM, TEXT_FAINT};

// ------------------------------------------------------------------------------ state

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sticky {
    /// The core's UV vertex: same 3D vertex AND same UV (Blender's default "shared location").
    #[default]
    Location,
    /// Every UV of the 3D vertex (also across seams).
    Vertex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bg {
    /// Index into the render scene's textures.
    Texture(usize),
    Checker,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StretchView {
    #[default]
    Off,
    Angle,
    Area,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum UvTool {
    #[default]
    Select,
    Move,
    Rotate,
    Scale,
}

impl UvTool {
    pub fn label(self) -> &'static str {
        match self {
            UvTool::Select => "Select",
            UvTool::Move => "Move",
            UvTool::Rotate => "Rotate",
            UvTool::Scale => "Scale",
        }
    }
}

pub fn mode_label(m: UvElement) -> &'static str {
    match m {
        UvElement::Vertex => "Vertex",
        UvElement::Edge => "Edge",
        UvElement::Face => "Face",
        UvElement::Island => "Island",
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Overlays {
    pub islands: bool,
    pub seams: bool,
    pub pins: bool,
    pub stretch: StretchView,
    pub overlap: bool,
    pub flipped: bool,
    pub other_lods: bool,
    /// repeat the texture outside the 0..1 square (dimmed), as the 3D view wraps it
    pub repeat: bool,
    /// the checker texture on the edited part in the 3D views
    pub checker_3d: bool,
}

impl Default for Overlays {
    fn default() -> Self {
        Overlays { islands: true, seams: true, pins: true, stretch: StretchView::Off, overlap: false, flipped: false, other_lods: false, repeat: true, checker_3d: false }
    }
}

/// 2D view of one UV canvas: `center` = UV at the canvas centre, `zoom` = pixels per UV unit.
#[derive(Clone, Copy, Debug)]
pub struct View2D {
    pub center: [f32; 2],
    pub zoom: f32,
    pub fitted: bool,
}

/// Tiled floors and carpets reach thousands of UV units: "frame all" has to show them.
const MIN_ZOOM: f32 = 0.02;

impl Default for View2D {
    fn default() -> Self {
        View2D { center: [0.5, 0.5], zoom: 400.0, fitted: false }
    }
}

impl View2D {
    pub fn to_screen(&self, r: Rect, uv: [f32; 2]) -> Pos2 {
        let c = r.center();
        Pos2::new(c.x + (uv[0] - self.center[0]) * self.zoom, c.y + (uv[1] - self.center[1]) * self.zoom)
    }
    pub fn to_uv(&self, r: Rect, p: Pos2) -> [f32; 2] {
        let c = r.center();
        [self.center[0] + (p.x - c.x) / self.zoom, self.center[1] + (p.y - c.y) / self.zoom]
    }
    /// Zoom by `factor` keeping the UV under `at` in place.
    pub fn zoom_at(&mut self, r: Rect, at: Pos2, factor: f32) {
        let before = self.to_uv(r, at);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, 400_000.0);
        let after = self.to_uv(r, at);
        self.center[0] += before[0] - after[0];
        self.center[1] += before[1] - after[1];
    }
    /// Fit the UV box (min, max) into `r` with a small margin.
    pub fn frame(&mut self, r: Rect, lo: [f32; 2], hi: [f32; 2]) {
        let w = (hi[0] - lo[0]).max(1e-4);
        let h = (hi[1] - lo[1]).max(1e-4);
        self.zoom = ((r.width() - 24.0).max(40.0) / w).min((r.height() - 24.0).max(40.0) / h).clamp(MIN_ZOOM, 400_000.0);
        self.center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
        self.fitted = true;
    }
}

/// UV data of one part on one channel (cached until the next document change).
pub struct NodeUv {
    pub node: NodeId,
    pub topo: UvTopology,
    pub build_ms: f64,
    stretch: OnceLock<Vec<FaceStretch>>,
    overlaps: OnceLock<(Vec<Overlap>, f64)>,
    flipped: OnceLock<BTreeSet<u32>>,
}

impl NodeUv {
    pub fn stretch(&self) -> &[FaceStretch] {
        self.stretch.get_or_init(|| core::face_stretch(&self.topo))
    }
    pub fn overlaps(&self) -> &[Overlap] {
        &self
            .overlaps
            .get_or_init(|| {
                let t = Instant::now();
                let o = core::overlaps(&self.topo);
                (o, t.elapsed().as_secs_f64() * 1000.0)
            })
            .0
    }
    pub fn overlap_ms(&self) -> f64 {
        self.overlaps.get().map(|o| o.1).unwrap_or(0.0)
    }
    /// Islands taking part in an overlap (with another island or with themselves).
    /// `shown`: only between islands with a shown face (two materials may use the same spot of
    /// their own textures).
    pub fn overlap_islands(&self, shown: Option<&BTreeSet<u32>>) -> BTreeSet<u32> {
        self.overlaps_shown(shown).iter().flat_map(|o| [o.a, o.b]).collect()
    }
    pub fn overlaps_shown(&self, shown: Option<&BTreeSet<u32>>) -> Vec<Overlap> {
        let isl = shown_islands(self, shown);
        self.overlaps().iter().filter(|o| isl.as_ref().is_none_or(|i| i.contains(&o.a) && i.contains(&o.b))).cloned().collect()
    }
    pub fn flipped(&self) -> &BTreeSet<u32> {
        self.flipped.get_or_init(|| core::flipped_faces(&self.topo).into_iter().collect())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handle {
    Free,
    U,
    V,
    Ring,
}

/// A gizmo / free drag in progress.
pub struct Drag {
    pub tool: UvTool,
    pub handle: Handle,
    pub start: [f32; 2],
    pub pivot: [f32; 2],
    pub motion: Option<UvMotion>,
    pub sels: BTreeMap<NodeId, UvSelection>,
    pub preview: HashMap<NodeId, Vec<[f32; 2]>>,
    pub canvas: usize,
}

pub struct UvUi {
    pub channel: u8,
    pub sync: bool,
    pub mode: UvElement,
    pub sticky: Sticky,
    /// the selection of the UV view when Sync is off
    pub own: BTreeMap<NodeId, UvSelection>,
    /// parts shown (kept when the 3D selection empties, so clicking empty UV space does not
    /// make the parts disappear)
    pub parts: Vec<NodeId>,
    /// the object selection the parts came from (a change replaces the parts)
    parts_src: Vec<NodeId>,
    /// the material shown (in "all materials" mode: the one the background is of)
    pub mat: Option<usize>,
    pub all_materials: bool,
    /// `mat` was chosen by the editor, not by a click or in the list: another part starts anew
    mat_auto: bool,
    /// `--uv mat=NAME`, resolved once the parts are known
    pub mat_wish: Option<String>,
    /// (parts, material, all) of the last frame: a change frames the layout again
    shown_key: Option<(Vec<NodeId>, Option<usize>, bool)>,
    /// channel picked by hand per material, the one asked for by `--uv-channel`, and
    /// the (parts, material) the channel was settled for
    pub channel_pick: HashMap<usize, u8>,
    channel_all: Option<u8>,
    channel_key: Option<(Vec<NodeId>, Option<usize>)>,
    /// (material, channel) the background was chosen for
    bg_key: Option<(Option<usize>, u8)>,
    /// why the background is not a picture
    pub bg_note: Option<String>,
    /// last seen 3D face selection / material pick, to follow a click in the 3D view
    seen_faces: u64,
    seen_material: Option<usize>,
    /// face last clicked in the 3D view: its island is outlined while its material is shown
    pub clicked: Option<(NodeId, u32)>,
    /// faces per (node, material); faces -> material per node (cleared with the topology)
    mat_faces: HashMap<(NodeId, usize), Arc<BTreeSet<u32>>>,
    face_mats: HashMap<NodeId, Arc<Vec<usize>>>,
    pub thumbs: HashMap<usize, Option<egui::TextureHandle>>,
    /// views: [pane, dock tab]
    pub views: [View2D; 2],
    /// canvas rects of the last frame: [pane, dock tab]
    pub canvas: [Rect; 2],
    /// canvases drawn this frame / shown last frame (a hidden dock tab keeps a stale rect)
    pub drawn: [bool; 2],
    pub shown: [bool; 2],
    pub bg: Option<Bg>,
    pub bg_bright: f32,
    pub bg_opacity: f32,
    pub ov: Overlays,
    pub tool: UvTool,
    pub lock: [bool; 2],
    /// snap moves to the texture's pixels (else a 1/`grid_div` grid when `grid_snap`)
    pub pixel_snap: bool,
    pub grid_snap: bool,
    pub grid_div: u32,
    /// stretch value above which "select by stretch" picks a face (angle 0..1)
    pub stretch_limit: f32,
    pub drag: Option<Drag>,
    rubber: Option<(Pos2, Combine, usize)>,
    pub hover: Option<(NodeId, UvElement, u32)>,
    pub cursor_uv: Option<[f32; 2]>,
    cache: HashMap<NodeId, Arc<NodeUv>>,
    cache_key: (u64, u8),
    pub errors: HashMap<NodeId, String>,
    /// document revision (bumped by `after_doc_change`)
    pub rev: u64,
    /// sync-mode selection derived from the 3D selection: (key, selection)
    sync_cache: Option<(u64, BTreeMap<NodeId, UvSelection>)>,
    /// frame request: (selected only?)
    pub frame_req: Option<bool>,
    /// a canvas could not apply the frame request this frame (no bounds yet)
    pub frame_wait: bool,
    /// "frame all" fits the part's UVs only (not the 0..1 square too); `--uv frame=part`
    pub frame_part_only: bool,
    pub single_bar_bottom: f32,
    /// textures for the background (decoded once per texture), the checker
    pub tex: HashMap<usize, Result<(egui::TextureHandle, [u32; 2]), String>>,
    pub checker_tex: Option<egui::TextureHandle>,
    /// timings (ms): canvas paint, picks, topology builds
    pub paint_ms: Vec<f64>,
    pub pick_ms: Vec<f64>,
    pub last_shapes: usize,
    pub log: Vec<String>,
    /// the checker is applied to these draws (renderer state mirror)
    pub checker_applied: Vec<NodeId>,
    pub tools: crate::uv_tools::ToolsUi,
    /// the other LODs' UV triangles (core `lod_uvs`), keyed by (rev, channel, parts)
    lod_cache: Option<((u64, u8, Vec<NodeId>), Arc<Vec<core::LodUvs>>)>,
    /// stretch ranges for the legend, keyed by (rev, channel, parts, shown-face hash)
    stretch_cache: Option<((u64, u8, Vec<NodeId>, u64), core::StretchRange)>,
}

impl Default for UvUi {
    fn default() -> Self {
        UvUi {
            channel: 0,
            sync: true,
            mode: UvElement::Island,
            sticky: Sticky::Location,
            own: BTreeMap::new(),
            parts: Vec::new(),
            parts_src: Vec::new(),
            mat: None,
            all_materials: false,
            mat_auto: true,
            mat_wish: None,
            shown_key: None,
            channel_pick: HashMap::new(),
            channel_all: None,
            channel_key: None,
            bg_key: None,
            bg_note: None,
            seen_faces: 0,
            seen_material: None,
            clicked: None,
            mat_faces: HashMap::new(),
            face_mats: HashMap::new(),
            thumbs: HashMap::new(),
            views: [View2D::default(); 2],
            canvas: [Rect::NOTHING; 2],
            drawn: [false; 2],
            shown: [false; 2],
            bg: None,
            bg_bright: 0.85,
            bg_opacity: 1.0,
            ov: Overlays::default(),
            tool: UvTool::Select,
            lock: [false; 2],
            pixel_snap: false,
            grid_snap: false,
            grid_div: 64,
            stretch_limit: 0.15,
            drag: None,
            rubber: None,
            hover: None,
            cursor_uv: None,
            cache: HashMap::new(),
            cache_key: (u64::MAX, 0),
            errors: HashMap::new(),
            rev: 0,
            sync_cache: None,
            frame_req: None,
            frame_wait: false,
            frame_part_only: false,
            single_bar_bottom: 0.0,
            tex: HashMap::new(),
            checker_tex: None,
            paint_ms: Vec::new(),
            pick_ms: Vec::new(),
            last_shapes: 0,
            log: Vec::new(),
            checker_applied: Vec::new(),
            tools: Default::default(),
            lod_cache: None,
            stretch_cache: None,
        }
    }
}

fn push_ms(v: &mut Vec<f64>, ms: f64) {
    v.push(ms);
    if v.len() > 2048 {
        v.drain(..1024);
    }
}

// ------------------------------------------------------------------------------ data

pub fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// The parts the UV editor shows: mesh nodes of the 3D selection (selected objects and their
/// visible mesh descendants), or the nodes carrying a face / vertex / edge selection when that
/// was made on another part. Whichever changed last wins: the parts are never the sum of what
/// was selected before and now. Kept when the selection empties.
pub fn parts(st: &mut State) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::new();
    let mut subs: Vec<NodeId> = Vec::new();
    if let (Some(s), Some(d)) = (st.scene.as_ref(), doc(st)) {
        let has_mesh = |n: NodeId| d.nodes.get(n).is_some_and(|x| x.mesh.is_some()) && d.nodes[n].mesh.and_then(|m| d.meshes.get(m)).is_some_and(|m| !m.indices.is_empty());
        let sub: Vec<NodeId> = st.selection.faces.keys().chain(st.selection.verts.keys()).chain(st.selection.edges.keys()).copied().collect();
        for n in sub {
            if has_mesh(n) && !subs.contains(&n) {
                subs.push(n);
            }
        }
        // a plain click in the tree moves `selected` only: older `selection.nodes` are stale then
        let roots: Vec<NodeId> = match st.selected {
            Some(p) if !st.selection.nodes.contains(&p) => vec![p],
            _ => st.selection.nodes.clone(),
        };
        for r in roots {
            if r >= s.nodes.len() {
                continue;
            }
            for n in s.subtree(r) {
                let shown = st.vis.get(n).copied().unwrap_or(true);
                if shown && has_mesh(n) && !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out.sort_unstable();
    subs.sort_unstable();
    // keep the last parts while they still exist
    let n = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    st.uv.parts.retain(|&p| p < n);
    if !out.is_empty() && out != st.uv.parts_src {
        st.uv.parts_src = out.clone();
        st.uv.parts = out;
    } else if subs.iter().any(|n| !st.uv.parts.contains(n)) {
        st.uv.parts = subs;
    } else if st.uv.parts.is_empty() {
        st.uv.parts = out;
    }
    follow(st);
    st.uv.parts.clone()
}

fn faces_key(st: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    st.selection.faces.hash(&mut h);
    h.finish()
}

/// Settle which material is shown and which background goes with it. The material
/// follows a click in the 3D view (its face's material) and the Materials tab; another part
/// starts on its livery paint, else on the material with the most faces.
fn follow(st: &mut State) {
    let key = faces_key(st);
    let picked = (st.sel_material != st.uv.seen_material).then_some(st.sel_material).flatten();
    st.uv.seen_material = st.sel_material;
    let faces_changed = key != st.uv.seen_faces;
    st.uv.seen_faces = key;
    let Some(s) = st.scene.as_ref() else { return };
    let mats = crate::uv_mats::part_materials(s, &st.uv.parts);
    let has = |m: usize| mats.iter().any(|x| x.material == m);
    let other_part = st.uv.shown_key.as_ref().is_some_and(|k| k.0 != st.uv.parts);
    let mut mat = st.uv.mat.filter(|&m| has(m) && !(st.uv.mat_auto && other_part));
    let kept = mat;
    if let Some(m) = picked.filter(|&m| has(m)) {
        mat = Some(m);
    }
    if faces_changed {
        mat = crate::uv_mats::dominant_material(s, &st.selection.faces, &st.uv.parts).or(mat);
    }
    if !mats.is_empty() {
        if let Some(w) = st.uv.mat_wish.take() {
            mat = mats.iter().find(|m| m.name.eq_ignore_ascii_case(&w)).map(|m| m.material).or(mat);
        }
    }
    if mat != kept {
        st.uv.mat_auto = false;
    }
    if mat.is_none() {
        mat = crate::uv_mats::default_material(s, &st.uv.parts);
        st.uv.mat_auto = true;
    }
    st.uv.mat = mat;
    if mats.len() < 2 {
        st.uv.all_materials = false;
    }
    // a paint material opens on its livery channel, the others on the first one; a
    // channel picked by hand stays with its material
    let ck = Some((st.uv.parts.clone(), st.uv.mat));
    if let (Some(m), true) = (st.uv.mat, st.uv.channel_key != ck) {
        let c = st.uv.channel_pick.get(&m).copied().or(st.uv.channel_all).unwrap_or_else(|| crate::uv_mats::default_channel(s, m, &st.uv.parts));
        if c != st.uv.channel {
            st.uv.channel = c;
            st.uv.own.clear();
        }
        st.uv.channel_key = ck;
    }
    let shown = Some((st.uv.parts.clone(), st.uv.mat.filter(|_| !st.uv.all_materials), st.uv.all_materials));
    if st.uv.shown_key != shown {
        if st.uv.shown_key.is_some() && !st.uv.parts.is_empty() {
            st.uv.frame_req = Some(false);
        }
        st.uv.shown_key = shown;
        st.uv.sync_cache = None;
        st.uv.hover = None;
    }
    let bk = (st.uv.mat, st.uv.channel);
    if st.uv.bg_key != Some(bk) && st.uv.mat.is_some() {
        // a checker / plain background the user chose stays; a texture belongs to its material
        let first = st.uv.bg_key.is_none();
        let chosen = st.uv.bg_note.is_none() && matches!(st.uv.bg, Some(Bg::Checker | Bg::Plain));
        if !(chosen || first && st.uv.bg.is_some()) {
            st.uv.bg = None;
        }
        st.uv.bg_key = Some(bk);
    }
    if let (None, Some(m), Some(s)) = (st.uv.bg, st.uv.mat, st.scene.as_ref()) {
        let b = crate::uv_mats::default_background(s, m, st.uv.channel);
        st.uv.bg = Some(b.bg);
        st.uv.bg_note = b.note;
    }
}

/// A click in the 3D view hit `face` of `node`: show its material (also when the material was
/// changed in the UV view since the last click on it) and outline its island. A click beside
/// the car takes the outline away.
pub fn clicked_3d(st: &mut State, hit: Option<(NodeId, usize, u32)>) {
    st.uv.clicked = hit.map(|(n, _, f)| (n, f));
    if let Some((_, m, _)) = hit {
        // `follow` drops it again when the shown part does not use it
        st.uv.mat = Some(m);
        st.uv.mat_auto = false;
    }
}

/// Shown faces of the island of the face clicked in 3D (`None`: no click, or on another part
/// or a hidden material).
fn clicked_island(st: &mut State, node: NodeId) -> Option<BTreeSet<u32>> {
    let (_, f) = st.uv.clicked.filter(|c| c.0 == node)?;
    let nu = node_uv(st, node)?;
    let shown = shown_faces(st, node);
    let ok = |f: &u32| shown.as_ref().is_none_or(|s| s.contains(f));
    let i = *nu.topo.island_of_face.get(f as usize)?;
    ok(&f).then(|| nu.topo.islands[i as usize].faces.iter().copied().filter(ok).collect())
}

/// Show one material (`None` = all of them).
pub fn show_material(st: &mut State, m: Option<usize>) {
    st.uv.all_materials = m.is_none();
    if m.is_some() {
        st.uv.mat = m;
        st.uv.mat_auto = false;
    }
    follow(st);
}

/// Pick a channel by hand: it stays with the shown material.
pub fn set_channel(st: &mut State, c: u8) {
    if let Some(m) = st.uv.mat {
        st.uv.channel_pick.insert(m, c);
    }
    if st.uv.channel != c {
        st.uv.channel = c;
        st.uv.own.clear();
        frame_request(st, false);
    }
}

/// Pick a background sheet; one of another channel brings its channel along.
pub fn set_sheet(st: &mut State, x: &crate::uv_mats::Sheet) {
    set_channel(st, x.channel);
    // the choice belongs to this material and channel (`follow` keeps it then)
    st.uv.bg_key = Some((st.uv.mat, x.channel));
    set_background(st, Bg::Texture(x.texture));
}

/// Pick a background by hand.
pub fn set_background(st: &mut State, b: Bg) {
    st.uv.bg = Some(b);
    st.uv.bg_note = None;
}

/// Material of each face of `node` (cached until the next document change).
pub fn face_mats(st: &mut State, node: NodeId) -> Arc<Vec<usize>> {
    check_cache(st);
    if let Some(v) = st.uv.face_mats.get(&node) {
        return v.clone();
    }
    let v = Arc::new(st.scene.as_ref().map(|s| crate::uv_mats::face_materials(s, node)).unwrap_or_default());
    st.uv.face_mats.insert(node, v.clone());
    v
}

fn check_cache(st: &mut State) {
    let key = (st.uv.rev, st.uv.channel);
    if st.uv.cache_key != key {
        st.uv.cache.clear();
        st.uv.errors.clear();
        st.uv.mat_faces.clear();
        st.uv.face_mats.clear();
        st.uv.sync_cache = None;
        st.uv.cache_key = key;
    }
}

/// UV data of `node` on the current channel (built on first use after a change).
pub fn node_uv(st: &mut State, node: NodeId) -> Option<Arc<NodeUv>> {
    check_cache(st);
    if let Some(c) = st.uv.cache.get(&node) {
        return Some(c.clone());
    }
    if st.uv.errors.contains_key(&node) {
        return None;
    }
    let t0 = Instant::now();
    let d = doc(st)?;
    match UvTopology::build(d, node, st.uv.channel) {
        Ok(topo) => {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            let nu = Arc::new(NodeUv { node, topo, build_ms: ms, stretch: OnceLock::new(), overlaps: OnceLock::new(), flipped: OnceLock::new() });
            st.uv.cache.insert(node, nu.clone());
            st.uv.log.push(format!("uv topology {} ch{}: {} uv verts, {} faces, {} islands in {ms:.1} ms", node_name(st, node), st.uv.channel, nu.topo.vertex_count(), nu.topo.face_count(), nu.topo.island_count()));
            Some(nu)
        }
        Err(e) => {
            st.uv.errors.insert(node, e.to_string());
            None
        }
    }
}

pub fn node_name(st: &State, n: NodeId) -> String {
    st.scene.as_ref().and_then(|s| s.nodes.get(n)).map(|x| x.name.clone()).unwrap_or_else(|| format!("#{n}"))
}

/// Faces of `node` of the shown material (`None` = every face: "all materials", or the part
/// has only this one). Edits never touch the UVs of other faces.
pub fn material_faces(st: &mut State, node: NodeId) -> Option<Arc<BTreeSet<u32>>> {
    let m = st.uv.mat.filter(|_| !st.uv.all_materials)?;
    check_cache(st);
    if let Some(f) = st.uv.mat_faces.get(&(node, m)) {
        return Some(f.clone());
    }
    let f = Arc::new(st.scene.as_ref().map(|s| crate::uv_mats::faces_of(s, node, m)).unwrap_or_default());
    st.uv.mat_faces.insert((node, m), f.clone());
    Some(f)
}

/// Faces of `node` shown in the UV view: the shown material's, and with Sync off only those of
/// them selected in 3D (Blender: with Sync off only the selected faces' UVs are shown).
pub fn shown_faces(st: &mut State, node: NodeId) -> Option<Arc<BTreeSet<u32>>> {
    let mat = material_faces(st, node);
    if st.uv.sync || !st.selection.mode.uses_faces() {
        return mat;
    }
    match st.selection.faces.get(&node).filter(|f| !f.is_empty()) {
        Some(sel) => Some(Arc::new(match &mat {
            Some(m) => sel.intersection(m).copied().collect(),
            None => sel.clone(),
        })),
        None => mat,
    }
}

/// Islands with a shown face (`None` = all of them).
pub fn shown_islands(nu: &NodeUv, shown: Option<&BTreeSet<u32>>) -> Option<BTreeSet<u32>> {
    shown.map(|s| s.iter().filter_map(|&f| nu.topo.island_of_face.get(f as usize)).copied().collect())
}

/// `s` without elements that touch no shown face.
fn only_shown(nu: &NodeUv, s: UvSelection, shown: Option<&BTreeSet<u32>>) -> UvSelection {
    let Some(sh) = shown else { return s };
    let t = &nu.topo;
    let items = match s.kind {
        UvElement::Face => s.items.intersection(sh).copied().collect(),
        UvElement::Vertex => s.items.into_iter().filter(|&u| t.faces_of_vertex(u).iter().any(|f| sh.contains(f))).collect(),
        UvElement::Edge => s.items.into_iter().filter(|&e| t.faces_of_edge(e).iter().any(|f| sh.contains(f))).collect(),
        UvElement::Island => {
            let i = shown_islands(nu, shown).unwrap_or_default();
            s.items.intersection(&i).copied().collect()
        }
    };
    UvSelection { kind: s.kind, items }
}

/// Hash of the 3D selection (sync cache key).
fn sel_key(st: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (st.selection.mode as u8).hash(&mut h);
    st.selection.verts.hash(&mut h);
    st.selection.edges.hash(&mut h);
    st.selection.faces.hash(&mut h);
    st.uv.rev.hash(&mut h);
    st.uv.channel.hash(&mut h);
    (st.uv.mat, st.uv.all_materials).hash(&mut h);
    h.finish()
}

/// The 3D sub-selection of `node` as the core's logical [`upfit_mesh::SubSelection`].
fn sub3d(st: &mut State, node: NodeId) -> Option<upfit_mesh::SubSelection> {
    let t = crate::subsel::topo(st, node)?;
    let mode = st.selection.mode;
    let s = match mode {
        SelectMode::Object => return None,
        _ => crate::mesh_api::sub_selection(&st.selection, node, &t),
    };
    Some(s)
}

/// The current UV selection per part (Sync on: derived from the 3D selection; off: own).
pub fn selection(st: &mut State) -> BTreeMap<NodeId, UvSelection> {
    if !st.uv.sync {
        let parts = st.uv.parts.clone();
        return st.uv.own.iter().filter(|(n, s)| parts.contains(n) && !s.is_empty()).map(|(n, s)| (*n, s.clone())).collect();
    }
    let key = sel_key(st);
    if let Some((k, s)) = &st.uv.sync_cache {
        if *k == key {
            return s.clone();
        }
    }
    let mut out = BTreeMap::new();
    for n in st.uv.parts.clone() {
        let Some(nu) = node_uv(st, n) else { continue };
        let Some(sub) = sub3d(st, n) else { continue };
        if sub.items.is_empty() {
            continue;
        }
        let shown = material_faces(st, n);
        let s = only_shown(&nu, core::uv_from_3d(&nu.topo, &sub), shown.as_deref());
        if !s.is_empty() {
            out.insert(n, s);
        }
    }
    st.uv.sync_cache = Some((key, out.clone()));
    out
}

/// Write a UV selection back: Sync on = into the 3D selection (level from the UV mode);
/// off = the UV view's own selection.
pub fn set_selection(st: &mut State, sel: BTreeMap<NodeId, UvSelection>) {
    if !st.uv.sync {
        st.uv.own = sel;
        return;
    }
    // the 3D level that matches the UV mode
    let level = match st.uv.mode {
        UvElement::Vertex => SelectMode::Vertex,
        UvElement::Edge => SelectMode::Edge,
        UvElement::Face | UvElement::Island => SelectMode::Polygon,
    };
    let kind = match level {
        SelectMode::Vertex => upfit_mesh::ElementKind::Vertex,
        SelectMode::Edge => upfit_mesh::ElementKind::Edge,
        _ => upfit_mesh::ElementKind::Face,
    };
    if st.selection.mode != level {
        st.selection.mode = level;
    }
    for n in st.uv.parts.clone() {
        st.selection.verts.remove(&n);
        st.selection.edges.remove(&n);
        st.selection.faces.remove(&n);
    }
    for (n, s) in sel {
        let Some(nu) = node_uv(st, n) else { continue };
        let Some(t) = crate::subsel::topo(st, n) else { continue };
        let mut sub = core::uv_to_3d(&nu.topo, &s, kind);
        if let (upfit_mesh::ElementKind::Face, Some(m)) = (kind, material_faces(st, n)) {
            // an island can run on into faces of a hidden material: they stay out
            sub.items.retain(|f| m.contains(f));
        }
        match kind {
            upfit_mesh::ElementKind::Vertex => {
                let raw: BTreeSet<u32> = sub.items.iter().filter_map(|&l| t.members.get(l as usize)).flatten().copied().collect();
                if !raw.is_empty() {
                    st.selection.verts.insert(n, raw);
                }
            }
            upfit_mesh::ElementKind::Edge => {
                let raw: BTreeSet<(u32, u32)> = sub.items.iter().filter_map(|&e| t.edge_raw.get(e as usize)).flatten().copied().collect();
                if !raw.is_empty() {
                    st.selection.edges.insert(n, raw);
                }
            }
            upfit_mesh::ElementKind::Face => {
                if !sub.items.is_empty() {
                    st.selection.faces.insert(n, sub.items);
                }
            }
        }
    }
    // keep the part selected as an object too (the tree / properties follow it)
    st.uv.sync_cache = None;
    st.selection_changed();
    // this selection came from the UV view: it does not switch the material
    st.uv.clicked = None;
    st.uv.seen_faces = faces_key(st);
    crate::subsel::recount(st);
    st.viewport_dirty = true;
}

// ------------------------------------------------------------------------------ requests

/// Frame all (`sel` = false) or the selection in the UV views next frame.
pub fn frame_request(st: &mut State, sel: bool) {
    st.uv.frame_req = Some(sel);
}

/// Surface ▸ Mapping ▸ Edit UV (Modify panel / tree menu): show the part's UVs beside the 3D
/// view (side-by-side layout, UV pane right) on `channel`.
pub fn open_for(st: &mut State, node: Option<NodeId>, channel: Option<u8>) {
    if let Some(n) = node {
        if !st.selection.nodes.contains(&n) && !st.selection.faces.contains_key(&n) {
            st.selection.nodes = vec![n];
            st.select(Some(n), true);
        }
    }
    if let Some(c) = channel {
        st.uv.channel_pick.clear();
        st.uv.channel_all = Some(c);
        st.uv.channel_key = None;
        st.uv.channel = c;
    }
    let p = crate::views::PAIR;
    if st.views.panes[p[1]].kind != crate::views::ViewKind::Uv {
        crate::views::set_view(st, p[1], crate::views::ViewKind::Uv);
    }
    if st.views.panes[p[0]].kind == crate::views::ViewKind::Uv {
        crate::views::set_view(st, p[0], crate::views::ViewKind::Perspective);
    }
    st.views.quad = true;
    if !st.views.is_pair() {
        st.views.tree = crate::views::pair_tree();
    }
    crate::views::activate(st, p[1]);
    for pane in st.views.panes.iter_mut() {
        pane.dirty = true;
    }
    st.uv.frame_req = Some(false);
    let _ = parts(st);
    // the 3D pane looks at the part from its outer side (from the car's centre out
    // through the part, a little from above) and frames it in its own rectangle; before, the
    // camera kept its rear-quarter angle and the body hid the bonnet
    if let (Some(&n), Some(s)) = (st.uv.parts.first(), st.scene.as_ref()) {
        if let Some((mn, mx)) = s.subtree_bounds(n, &st.vis) {
            let out = ((mn + mx) * 0.5 - (s.min + s.max) * 0.5).normalize_or_zero();
            let dir = (if out.length() < 0.5 { glam::Vec3::new(0.0, 0.5, -1.0) } else { out } + glam::Vec3::Y * 0.45).normalize();
            let i = p[0];
            crate::views::store(st);
            let cam = &mut st.views.panes[i].cam;
            cam.pitch = dir.y.clamp(-1.0, 1.0).asin().clamp(-0.4, 1.3);
            if dir.x.abs() + dir.z.abs() > 1e-4 {
                cam.yaw = dir.x.atan2(dir.z);
            }
            if st.views.loaded == i {
                st.cam = st.views.panes[i].cam;
            }
            st.views.panes[i].needs_frame = false;
            st.views.frame_sel_views = true;
        }
    }
    st.status = format!("Edit UV: {} on channel {} (side by side; the view menu of any pane offers UV)", st.uv.parts.iter().map(|&n| node_name(st, n)).collect::<Vec<_>>().join(", "), st.uv.channel + 1);
}

pub fn on_doc_change(st: &mut State) {
    st.uv.rev = st.uv.rev.wrapping_add(1);
    st.uv.drag = None;
    // face ids can change with the document
    st.uv.clicked = None;
}

/// After a file load: drop everything.
pub fn on_scene_loaded(st: &mut State) {
    st.uv.cache.clear();
    st.uv.own.clear();
    st.uv.parts.clear();
    st.uv.tex.clear();
    st.uv.thumbs.clear();
    st.uv.bg = None;
    st.uv.bg_key = None;
    st.uv.bg_note = None;
    st.uv.clicked = None;
    st.uv.mat = None;
    st.uv.all_materials = false;
    st.uv.shown_key = None;
    st.uv.channel_pick.clear();
    st.uv.channel_key = None;
    st.uv.parts_src.clear();
    st.uv.rev = st.uv.rev.wrapping_add(1);
}

// ------------------------------------------------------------------------------ textures

/// The background menu for the shown material.
pub fn sheets(st: &State) -> Vec<crate::uv_mats::Sheet> {
    let (Some(s), Some(m)) = (st.scene.as_ref(), st.uv.mat) else { return vec![] };
    crate::uv_mats::sheets(s, m, st.uv.channel)
}

/// Textures the shown material reads on the current channel, in menu order.
pub fn channel_textures(st: &State) -> Vec<(usize, String)> {
    let (Some(s), Some(m)) = (st.scene.as_ref(), st.uv.mat) else { return vec![] };
    crate::uv_mats::candidates(s, m, st.uv.channel).into_iter().filter_map(|c| c.texture.map(|t| (t, format!("{} ({})", s.textures[t].name, c.role.label())))).collect()
}

/// Pixels (width, height, RGBA8) of a document texture for the background, at most 2048 px a
/// side.
pub fn decode_background(t: &upfit_scene::Texture) -> Result<(u32, u32, Vec<u8>), String> {
    let dds = t.dds.as_ref().ok_or_else(|| format!("{}: no pixel data ({})", t.name, t.format))?;
    let p = match crate::textures::prepare(dds, false) {
        Ok(p) => p,
        // 16 bits per colour (ZModeler keeps png liveries like that)
        Err(e) => return crate::meta_panel::decode_rgba8(dds, 2048).ok_or_else(|| format!("{}: {e}", t.name)),
    };
    let (mut w, mut h, mut lvl) = (p.width, p.height, 0usize);
    while (w > 2048 || h > 2048) && lvl + 1 < p.mips.len() {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        lvl += 1;
    }
    let px = &p.mips[lvl];
    let n = (w * h) as usize;
    if px.len() < n * 4 {
        return Err(format!("{}: {:?} cannot be shown", t.name, p.format));
    }
    let mut rgba = px[..n * 4].to_vec();
    use eframe::wgpu::TextureFormat as F;
    match p.format {
        F::Bgra8Unorm | F::Bgra8UnormSrgb => {
            for c in rgba.chunks_exact_mut(4) {
                c.swap(0, 2);
            }
        }
        F::Rgba8Unorm | F::Rgba8UnormSrgb => {}
        f => return Err(format!("{}: {f:?} cannot be shown", t.name)),
    }
    Ok((w, h, rgba))
}

/// Small picture of texture `ti` for the material list (one new one per frame at most).
pub fn thumb(st: &mut State, ctx: &egui::Context, ti: usize, budget: &mut usize) -> Option<egui::TextureId> {
    if let Some(t) = st.uv.thumbs.get(&ti) {
        return t.as_ref().map(|h| h.id());
    }
    if *budget == 0 {
        ctx.request_repaint();
        return None;
    }
    *budget -= 1;
    let small = |t: &upfit_scene::Texture| t.dds.as_ref().and_then(|d| crate::meta_panel::decode_wide(d, 96));
    let img = doc(st).and_then(|d| d.textures.get(ti)).and_then(|t| small(t).or_else(|| decode_background(t).ok()));
    let h = img.map(|(w, h, px)| {
        let (w, h, n) = (w as usize, h as usize, 48usize);
        let mut out = Vec::with_capacity(n * n * 4);
        for k in 0..n * n {
            let o = ((k / n * h / n) * w + (k % n) * w / n) * 4;
            out.extend_from_slice(&[px[o], px[o + 1], px[o + 2], 255]);
        }
        ctx.load_texture(format!("uv_thumb_{ti}"), egui::ColorImage::from_rgba_unmultiplied([n, n], &out), egui::TextureOptions::LINEAR)
    });
    st.uv.thumbs.insert(ti, h.clone());
    h.map(|h| h.id())
}

/// Decode texture `ti` for the background (once; largest mip <= 2048 px).
pub fn bg_texture(st: &mut State, ctx: &egui::Context, ti: usize) -> Option<(egui::TextureId, [u32; 2])> {
    if !st.uv.tex.contains_key(&ti) {
        let t0 = Instant::now();
        let r = (|| -> Result<(egui::TextureHandle, [u32; 2]), String> {
            let d = doc(st).ok_or("no document")?;
            let t = d.textures.get(ti).ok_or("no texture")?;
            let (w, h, px) = decode_background(t)?;
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
            let h = ctx.load_texture(format!("uv_bg_{ti}"), img, egui::TextureOptions { magnification: egui::TextureFilter::Nearest, minification: egui::TextureFilter::Linear, wrap_mode: egui::TextureWrapMode::Repeat, ..Default::default() });
            Ok((h, [t.width, t.height]))
        })();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        st.uv.log.push(format!("background texture {ti}: {} in {ms:.1} ms", if r.is_ok() { "decoded" } else { "failed" }));
        st.uv.tex.insert(ti, r);
    }
    match st.uv.tex.get(&ti) {
        Some(Ok((h, s))) => Some((h.id(), *s)),
        _ => None,
    }
}

/// Size of the current background texture (pixel snap / read-out), else the largest texture
/// the channel reads, else 1024.
pub fn texture_size(st: &State) -> [u32; 2] {
    if let Some(Bg::Texture(ti)) = st.uv.bg {
        if let Some(t) = doc(st).and_then(|d| d.textures.get(ti)) {
            return [t.width.max(1), t.height.max(1)];
        }
    }
    channel_textures(st).first().and_then(|(ti, _)| doc(st).and_then(|d| d.textures.get(*ti))).map(|t| [t.width.max(1), t.height.max(1)]).unwrap_or([1024, 1024])
}

/// RGBA8 checker (16 x 16 cells, a hue per 4 x 4 block, a dark tick in each cell's corner so
/// rotations and mirrors show).
pub fn checker_rgba(n: usize) -> Vec<u8> {
    let mut px = vec![0u8; n * n * 4];
    let cell = (n / 16).max(1);
    for y in 0..n {
        for x in 0..n {
            let (cx, cy) = (x / cell, y / cell);
            let odd = (cx + cy) % 2 == 1;
            let block = (cx / 4 + (cy / 4) * 4) as f32 / 16.0;
            let (mut r, mut g, mut b) = hsv(block, if odd { 0.55 } else { 0.25 }, if odd { 0.85 } else { 0.98 });
            if x % cell < cell / 6 && y % cell < cell / 3 {
                (r, g, b) = (30, 30, 30);
            }
            let i = (y * n + x) * 4;
            px[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    px
}

pub fn checker_image(n: usize) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([n, n], &checker_rgba(n))
}

fn hsv(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    let (r, g, b) = match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    ((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

fn checker(st: &mut State, ctx: &egui::Context) -> egui::TextureId {
    if st.uv.checker_tex.is_none() {
        st.uv.checker_tex = Some(ctx.load_texture("uv_checker", checker_image(512), egui::TextureOptions::NEAREST));
    }
    st.uv.checker_tex.as_ref().unwrap().id()
}

// ------------------------------------------------------------------------------ geometry helpers

/// UV of every UV vertex of `node` as drawn now (drag preview or the topology).
fn uvs_of<'a>(st: &'a State, nu: &'a NodeUv) -> &'a [[f32; 2]] {
    if let Some(d) = &st.uv.drag {
        if let Some(p) = d.preview.get(&nu.node) {
            return p;
        }
    }
    &nu.topo.uv
}

/// UV bounds of the shown faces (or of the selection).
fn bounds(st: &mut State, sel_only: bool) -> Option<([f32; 2], [f32; 2])> {
    let sel = if sel_only { Some(selection(st)) } else { None };
    let mut lo = [f32::MAX; 2];
    let mut hi = [f32::MIN; 2];
    for n in st.uv.parts.clone() {
        let Some(nu) = node_uv(st, n) else { continue };
        let verts: Vec<u32> = match &sel {
            Some(s) => match s.get(&n) {
                Some(x) => x.verts(&nu.topo).into_iter().collect(),
                None => continue,
            },
            None => match shown_faces(st, n) {
                Some(f) => f.iter().flat_map(|&f| nu.topo.faces[f as usize]).collect(),
                None => (0..nu.topo.vertex_count() as u32).collect(),
            },
        };
        if let Some((a, b)) = nu.topo.bounds(verts) {
            for k in 0..2 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
    }
    (lo[0] <= hi[0]).then_some((lo, hi))
}

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

fn in_tri(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
    let s = |p1: Pos2, p2: Pos2, p3: Pos2| (p1.x - p3.x) * (p2.y - p3.y) - (p2.x - p3.x) * (p1.y - p3.y);
    let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

/// Element under `pos` in canvas `ci` at the current UV mode.
pub fn pick(st: &mut State, ci: usize, pos: Pos2) -> Option<(NodeId, UvElement, u32)> {
    let t0 = Instant::now();
    let r = st.uv.canvas[ci];
    let v = st.uv.views[ci];
    let mode = st.uv.mode;
    let mut best: Option<(f32, NodeId, u32)> = None;
    for n in st.uv.parts.clone() {
        let Some(nu) = node_uv(st, n) else { continue };
        let shown = shown_faces(st, n);
        let t = &nu.topo;
        let uv = &t.uv;
        let face_ok = |f: u32| shown.as_ref().is_none_or(|s| s.contains(&f));
        match mode {
            UvElement::Vertex => {
                for (u, p) in uv.iter().enumerate() {
                    let q = v.to_screen(r, *p);
                    let d = (q - pos).length();
                    if d < 9.0 && best.is_none_or(|b| d < b.0) && (shown.is_none() || t.faces_of_vertex(u as u32).iter().any(|&f| face_ok(f))) {
                        best = Some((d, n, u as u32));
                    }
                }
            }
            UvElement::Edge => {
                for (e, [a, b]) in t.edges.iter().enumerate() {
                    let (pa, pb) = (v.to_screen(r, uv[*a as usize]), v.to_screen(r, uv[*b as usize]));
                    let d = seg_dist(pos, pa, pb);
                    if d < 7.0 && best.is_none_or(|x| d < x.0) && (shown.is_none() || t.faces_of_edge(e as u32).iter().any(|&f| face_ok(f))) {
                        best = Some((d, n, e as u32));
                    }
                }
            }
            UvElement::Face | UvElement::Island => {
                let p = v.to_uv(r, pos);
                for (f, c) in t.faces.iter().enumerate() {
                    if !face_ok(f as u32) {
                        continue;
                    }
                    let [a, b, cc] = c.map(|u| uv[u as usize]);
                    let lo = [a[0].min(b[0]).min(cc[0]), a[1].min(b[1]).min(cc[1])];
                    let hi = [a[0].max(b[0]).max(cc[0]), a[1].max(b[1]).max(cc[1])];
                    if p[0] < lo[0] || p[0] > hi[0] || p[1] < lo[1] || p[1] > hi[1] {
                        continue;
                    }
                    let q = |x: [f32; 2]| Pos2::new(x[0], x[1]);
                    if in_tri(Pos2::new(p[0], p[1]), q(a), q(b), q(cc)) {
                        let id = if mode == UvElement::Island { t.island_of_face[f] } else { f as u32 };
                        best = Some((0.0, n, id));
                    }
                }
            }
        }
    }
    push_ms(&mut st.uv.pick_ms, t0.elapsed().as_secs_f64() * 1000.0);
    best.map(|(_, n, id)| (n, mode, id))
}

/// Sticky rule (Sync off, vertex mode): Shared vertex adds every UV vertex of the same 3D vertex.
fn sticky(st: &State, nu: &NodeUv, items: BTreeSet<u32>) -> BTreeSet<u32> {
    if st.uv.sync || st.uv.sticky == Sticky::Location || st.uv.mode != UvElement::Vertex {
        return items;
    }
    let logical: BTreeSet<u32> = items.iter().map(|&u| nu.topo.logical[u as usize]).collect();
    (0..nu.topo.vertex_count() as u32).filter(|&u| logical.contains(&nu.topo.logical[u as usize])).collect()
}

fn combine(cur: &mut BTreeMap<NodeId, UvSelection>, n: NodeId, kind: UvElement, items: BTreeSet<u32>, how: Combine, nu: &NodeUv) {
    if how == Combine::Replace {
        cur.clear();
    }
    let e = cur.entry(n).or_insert_with(|| UvSelection::new(kind, []));
    if e.kind != kind {
        *e = e.convert(&nu.topo, kind);
    }
    match how {
        Combine::Replace | Combine::Add => e.items.extend(items),
        Combine::Remove => e.items.retain(|x| !items.contains(x)),
    }
    if e.items.is_empty() {
        cur.remove(&n);
    }
}

/// Current selection converted to the current mode.
pub fn selection_in_mode(st: &mut State) -> BTreeMap<NodeId, UvSelection> {
    let mode = st.uv.mode;
    let sel = selection(st);
    let mut out = BTreeMap::new();
    for (n, s) in sel {
        let Some(nu) = node_uv(st, n) else { continue };
        let c = s.convert(&nu.topo, mode);
        if !c.is_empty() {
            out.insert(n, c);
        }
    }
    out
}

pub fn click_select(st: &mut State, ci: usize, pos: Pos2, how: Combine) {
    let hit = pick(st, ci, pos);
    let mut cur = selection_in_mode(st);
    match hit {
        Some((n, kind, id)) => {
            let Some(nu) = node_uv(st, n) else { return };
            let items = sticky(st, &nu, BTreeSet::from([id]));
            combine(&mut cur, n, kind, items, how, &nu);
        }
        None if how == Combine::Replace => cur.clear(),
        None => return,
    }
    set_selection(st, cur);
}

pub fn rect_select(st: &mut State, ci: usize, a: Pos2, b: Pos2, how: Combine) {
    region_select(st, ci, &crate::lasso::Region::Rect(Rect::from_two_pos(a, b)), how)
}

/// Rectangle / circle / lasso select in UV canvas `ci` (screen-space region).
pub fn region_select(st: &mut State, ci: usize, reg: &crate::lasso::Region, how: Combine) {
    let t0 = Instant::now();
    let r = st.uv.canvas[ci];
    let v = st.uv.views[ci];
    let inside = |p: [f32; 2]| reg.contains(v.to_screen(r, p));
    let mode = st.uv.mode;
    let mut cur = selection_in_mode(st);
    if how == Combine::Replace {
        cur.clear();
    }
    for n in st.uv.parts.clone() {
        let Some(nu) = node_uv(st, n) else { continue };
        let shown = shown_faces(st, n);
        let t = &nu.topo;
        let face_ok = |f: u32| shown.as_ref().is_none_or(|s| s.contains(&f));
        let cen = |f: usize| {
            let [a, b, c] = t.faces[f].map(|u| t.uv[u as usize]);
            [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0]
        };
        let items: BTreeSet<u32> = match mode {
            UvElement::Vertex => (0..t.vertex_count() as u32).filter(|&u| inside(t.uv[u as usize]) && (shown.is_none() || t.faces_of_vertex(u).iter().any(|&f| face_ok(f)))).collect(),
            UvElement::Edge => (0..t.edge_count() as u32).filter(|&e| t.edges[e as usize].iter().all(|&u| inside(t.uv[u as usize])) && (shown.is_none() || t.faces_of_edge(e).iter().any(|&f| face_ok(f)))).collect(),
            UvElement::Face => (0..t.face_count()).filter(|&f| face_ok(f as u32) && inside(cen(f))).map(|f| f as u32).collect(),
            UvElement::Island => (0..t.face_count()).filter(|&f| face_ok(f as u32) && inside(cen(f))).map(|f| t.island_of_face[f]).collect(),
        };
        if items.is_empty() {
            continue;
        }
        let items = sticky(st, &nu, items);
        let how2 = if how == Combine::Replace { Combine::Add } else { how };
        combine(&mut cur, n, mode, items, how2, &nu);
    }
    push_ms(&mut st.uv.pick_ms, t0.elapsed().as_secs_f64() * 1000.0);
    set_selection(st, cur);
}

// ------------------------------------------------------------------------------ selection ops

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelOp {
    All,
    None,
    Invert,
    Linked,
    Grow,
    Shrink,
    Overlapping,
    Flipped,
    Stretched,
    Pinned,
}

impl SelOp {
    pub fn label(self) -> &'static str {
        match self {
            SelOp::All => "All",
            SelOp::None => "None",
            SelOp::Invert => "Invert",
            SelOp::Linked => "Linked (island)",
            SelOp::Grow => "Grow",
            SelOp::Shrink => "Shrink",
            SelOp::Overlapping => "Overlapping",
            SelOp::Flipped => "Flipped",
            SelOp::Stretched => "By stretch",
            SelOp::Pinned => "Pinned",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            SelOp::All => "all",
            SelOp::None => "none",
            SelOp::Invert => "invert",
            SelOp::Linked => "linked",
            SelOp::Grow => "grow",
            SelOp::Shrink => "shrink",
            SelOp::Overlapping => "overlap",
            SelOp::Flipped => "flipped",
            SelOp::Stretched => "stretch",
            SelOp::Pinned => "pinned",
        }
    }
    pub const ALL: [SelOp; 10] = [SelOp::All, SelOp::None, SelOp::Invert, SelOp::Linked, SelOp::Grow, SelOp::Shrink, SelOp::Overlapping, SelOp::Flipped, SelOp::Stretched, SelOp::Pinned];
}

pub fn sel_op(st: &mut State, op: SelOp) {
    let t0 = Instant::now();
    let mode = st.uv.mode;
    let cur = selection_in_mode(st);
    let mut out: BTreeMap<NodeId, UvSelection> = BTreeMap::new();
    let limit = st.uv.stretch_limit;
    for n in st.uv.parts.clone() {
        let Some(nu) = node_uv(st, n) else { continue };
        let t = &nu.topo;
        let shown = shown_faces(st, n);
        let all_faces: BTreeSet<u32> = match &shown {
            Some(s) => (**s).clone(),
            None => (0..t.face_count() as u32).collect(),
        };
        let s = cur.get(&n).cloned().unwrap_or_else(|| UvSelection::new(mode, []));
        // faces-based result, converted to the mode at the end
        let faces: BTreeSet<u32> = match op {
            SelOp::All => all_faces.clone(),
            SelOp::None => BTreeSet::new(),
            SelOp::Invert => {
                if mode == UvElement::Vertex || mode == UvElement::Edge {
                    let all = UvSelection::faces(all_faces.iter().copied()).convert(t, mode);
                    let items: BTreeSet<u32> = all.items.difference(&s.items).copied().collect();
                    if !items.is_empty() {
                        out.insert(n, UvSelection::new(mode, items));
                    }
                    continue;
                }
                let fs = s.face_set(t);
                all_faces.difference(&fs).copied().collect()
            }
            SelOp::Linked => s.islands_touched(t).iter().flat_map(|&i| t.islands[i as usize].faces.iter().copied()).filter(|f| all_faces.contains(f)).collect(),
            SelOp::Grow => {
                let vs = s.verts(t);
                vs.iter().flat_map(|&u| t.faces_of_vertex(u).iter().copied()).filter(|f| all_faces.contains(f)).collect()
            }
            SelOp::Shrink => {
                let fs = s.face_set(t);
                // drop faces on the selection's border: a corner shared with an unselected face,
                // or a side on an island border (so a whole island shrinks too)
                fs.iter()
                    .copied()
                    .filter(|&f| {
                        t.faces[f as usize].iter().all(|&u| t.faces_of_vertex(u).iter().all(|g| fs.contains(g)))
                            && t.face_edges[f as usize].iter().all(|&e| e == upfit_mesh::topo::NO_EDGE || !t.is_boundary(e))
                    })
                    .collect()
            }
            SelOp::Overlapping => {
                let isl = nu.overlap_islands(shown.as_deref());
                isl.iter().flat_map(|&i| t.islands[i as usize].faces.iter().copied()).filter(|f| all_faces.contains(f)).collect()
            }
            SelOp::Flipped => nu.flipped().iter().copied().filter(|f| all_faces.contains(f)).collect(),
            SelOp::Stretched => nu.stretch().iter().enumerate().filter(|(f, x)| all_faces.contains(&(*f as u32)) && x.angle > limit).map(|(f, _)| f as u32).collect(),
            SelOp::Pinned => {
                let pins: BTreeSet<u32> = (0..t.vertex_count() as u32).filter(|&u| t.pinned[u as usize]).collect();
                if !pins.is_empty() {
                    out.insert(n, UvSelection::vertices(pins).convert(t, if mode == UvElement::Vertex { UvElement::Vertex } else { mode }));
                }
                continue;
            }
        };
        if faces.is_empty() {
            continue;
        }
        let fsel = UvSelection::faces(faces);
        let conv = if mode == UvElement::Vertex || mode == UvElement::Edge { fsel.convert(t, mode) } else { fsel.convert(t, mode) };
        if !conv.is_empty() {
            out.insert(n, conv);
        }
    }
    let count: usize = out.values().map(|s| s.items.len()).sum();
    set_selection(st, out);
    push_ms(&mut st.uv.pick_ms, t0.elapsed().as_secs_f64() * 1000.0);
    st.status = format!("UV select {}: {count} {}(s)", op.label(), mode_label(mode).to_lowercase());
}

// ------------------------------------------------------------------------------ keyboard

/// UV editor keys while the pointer is over a UV canvas (or a UV pane is the active view):
/// 1-4 select mode, Q/W/E/R tool, X/Y lock U/V, A all, Alt+A none, Ctrl+I invert, L / Ctrl+L
/// linked, Ctrl+= / Ctrl+- grow / shrink, P / Alt+P pin / unpin, Home frame all, F frame
/// selected, Esc cancels a drag. Call before the 3D views' keyboard handlers.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || st.scene.is_none() {
        return;
    }
    let hover = ctx.input(|i| i.pointer.hover_pos());
    let over = hover.is_some_and(|p| (0..2).any(|k| st.uv.shown[k] && st.uv.canvas[k].contains(p)));
    let pane_active = st.views.panes[st.views.active].kind == crate::views::ViewKind::Uv && crate::views::visible(st).contains(&st.views.active);
    if !over && !pane_active {
        return;
    }
    let mut mode = None;
    let mut tool = None;
    let mut ops: Vec<SelOp> = Vec::new();
    let (mut lock_u, mut lock_v, mut home, mut fsel, mut esc, mut pin, mut unpin) = (false, false, false, false, false, false, false);
    ctx.input_mut(|i| {
        for (k, m) in [("uv.vertex", UvElement::Vertex), ("uv.edge", UvElement::Edge), ("uv.face", UvElement::Face), ("uv.island", UvElement::Island)] {
            if keys::take(i, k) {
                mode = Some(m);
            }
        }
        for (k, t) in [("uv.select", UvTool::Select), ("uv.move", UvTool::Move), ("uv.rotate", UvTool::Rotate), ("uv.scale", UvTool::Scale)] {
            if keys::take(i, k) {
                tool = Some(t);
            }
        }
        lock_u = keys::take(i, "uv.lock_u");
        lock_v = keys::take(i, "uv.lock_v");
        if keys::take(i, "uv.all") {
            ops.push(SelOp::All);
        }
        if keys::take(i, "uv.none") {
            ops.push(SelOp::None);
        }
        if keys::take(i, "uv.invert") {
            ops.push(SelOp::Invert);
        }
        if keys::take(i, "uv.linked") {
            ops.push(SelOp::Linked);
        }
        if keys::take(i, "uv.grow") {
            ops.push(SelOp::Grow);
        }
        if keys::take(i, "uv.shrink") {
            ops.push(SelOp::Shrink);
        }
        pin = keys::take(i, "uv.pin");
        unpin = keys::take(i, "uv.unpin");
        home = keys::take(i, "uv.frame");
        fsel = keys::take(i, "uv.frame_sel");
        esc = st.uv.drag.is_some() && keys::take(i, "cancel");
    });
    if let Some(m) = mode {
        st.uv.mode = m;
        st.status = format!("UV select mode: {}", mode_label(m));
    }
    if let Some(t) = tool {
        st.uv.tool = t;
        st.status = format!("UV tool: {}", t.label());
    }
    if lock_u {
        // X: move along U only (toggle)
        st.uv.lock = [false, !st.uv.lock[1]];
        st.status = if st.uv.lock[1] { "UV axis lock: U only (X)".into() } else { "UV axis lock off".into() };
    }
    if lock_v {
        // Y: move along V only (toggle)
        st.uv.lock = [!st.uv.lock[0], false];
        st.status = if st.uv.lock[0] { "UV axis lock: V only (Y)".into() } else { "UV axis lock off".into() };
    }
    for op in ops {
        sel_op(st, op);
    }
    if pin {
        crate::uv_tools::request(st, crate::uv_tools::Tool::Pin);
    }
    if unpin {
        crate::uv_tools::request(st, crate::uv_tools::Tool::Unpin);
    }
    if home {
        frame_request(st, false);
    }
    if fsel {
        frame_request(st, true);
    }
    if esc {
        st.uv.drag = None;
        st.status = "UV drag cancelled".into();
    }
}

/// Lock state: `lock[0]` = V locked (moves along U only)... stored as "axis allowed" pairs:
/// [U allowed?, V allowed?] derived here.
fn allowed(st: &State) -> [bool; 2] {
    // lock[1] = "U only" (X pressed), lock[0] = "V only" (Y pressed)
    if st.uv.lock[1] {
        [true, false]
    } else if st.uv.lock[0] {
        [false, true]
    } else {
        [true, true]
    }
}

// ------------------------------------------------------------------------------ gizmo / drag

/// Pivot of the selection (centre of its UV bounds) over every part.
#[allow(dead_code)]
pub fn sel_pivot(st: &mut State) -> Option<[f32; 2]> {
    bounds(st, true).map(|(a, b)| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5])
}

const G_LEN: f32 = 64.0;
const G_RING: f32 = 52.0;

fn gizmo_hit(st: &State, center: Pos2, p: Pos2) -> Option<Handle> {
    match st.uv.tool {
        UvTool::Select => None,
        UvTool::Rotate => {
            let d = (p - center).length();
            ((d - G_RING).abs() < 7.0).then_some(Handle::Ring).or_else(|| (d < 9.0).then_some(Handle::Free))
        }
        _ => {
            if (p - center).length() < 9.0 {
                return Some(Handle::Free);
            }
            if seg_dist(p, center, center + Vec2::new(G_LEN, 0.0)) < 6.0 {
                return Some(Handle::U);
            }
            if seg_dist(p, center, center + Vec2::new(0.0, G_LEN)) < 6.0 {
                return Some(Handle::V);
            }
            None
        }
    }
}

fn motion_for(st: &State, d: &Drag, cur: [f32; 2], ctrl: bool) -> Option<UvMotion> {
    let allow = match d.handle {
        Handle::U => [true, false],
        Handle::V => [false, true],
        _ => allowed(st),
    };
    match d.tool {
        UvTool::Move | UvTool::Select => {
            let mut dl = [cur[0] - d.start[0], cur[1] - d.start[1]];
            for k in 0..2 {
                if !allow[k] {
                    dl[k] = 0.0;
                }
            }
            if st.uv.pixel_snap || ctrl {
                let ts = texture_size(st);
                dl = core::snap_value(dl, [1.0 / ts[0] as f32, 1.0 / ts[1] as f32]);
            } else if st.uv.grid_snap {
                let g = 1.0 / st.uv.grid_div.max(1) as f32;
                dl = core::snap_value(dl, [g, g]);
            }
            Some(UvMotion::Translate(dl))
        }
        UvTool::Rotate => {
            let a0 = (d.start[1] - d.pivot[1]).atan2(d.start[0] - d.pivot[0]);
            let a1 = (cur[1] - d.pivot[1]).atan2(cur[0] - d.pivot[0]);
            let mut a = a1 - a0;
            if ctrl || st.uv.grid_snap {
                let step = 15f32.to_radians();
                a = (a / step).round() * step;
            }
            Some(UvMotion::Rotate(a))
        }
        UvTool::Scale => {
            let r0 = [d.start[0] - d.pivot[0], d.start[1] - d.pivot[1]];
            let r1 = [cur[0] - d.pivot[0], cur[1] - d.pivot[1]];
            let len = |v: [f32; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
            let s = if d.handle == Handle::Free { len(r1) / len(r0).max(1e-6) } else { 1.0 };
            let mut f = [s, s];
            if d.handle == Handle::U {
                f = [r1[0] / if r0[0].abs() < 1e-6 { 1e-6 } else { r0[0] }, 1.0];
            } else if d.handle == Handle::V {
                f = [1.0, r1[1] / if r0[1].abs() < 1e-6 { 1e-6 } else { r0[1] }];
            } else {
                for k in 0..2 {
                    if !allow[k] {
                        f[k] = 1.0;
                    }
                }
            }
            if ctrl || st.uv.grid_snap {
                f = f.map(|x| (x * 20.0).round() / 20.0);
            }
            Some(UvMotion::Scale(f))
        }
    }
}

fn start_drag(st: &mut State, ci: usize, handle: Handle, at: [f32; 2], sels: BTreeMap<NodeId, UvSelection>) {
    let pivot = match bounds_of(st, &sels) {
        Some((a, b)) => [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5],
        None => return,
    };
    let tool = if st.uv.tool == UvTool::Select { UvTool::Move } else { st.uv.tool };
    st.uv.drag = Some(Drag { tool, handle, start: at, pivot, motion: None, sels, preview: HashMap::new(), canvas: ci });
}

fn bounds_of(st: &mut State, sels: &BTreeMap<NodeId, UvSelection>) -> Option<([f32; 2], [f32; 2])> {
    let mut lo = [f32::MAX; 2];
    let mut hi = [f32::MIN; 2];
    for (&n, s) in sels {
        let Some(nu) = node_uv(st, n) else { continue };
        if let Some((a, b)) = nu.topo.bounds(s.verts(&nu.topo)) {
            for k in 0..2 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
    }
    (lo[0] <= hi[0]).then_some((lo, hi))
}

fn update_drag(st: &mut State, cur: [f32; 2], ctrl: bool) {
    let t0 = Instant::now();
    let Some(d) = st.uv.drag.as_ref() else { return };
    let Some(m) = motion_for(st, d, cur, ctrl) else { return };
    let pivot = d.pivot;
    let sels = d.sels.clone();
    let mut prev = HashMap::new();
    for (n, s) in &sels {
        let Some(nu) = node_uv(st, *n) else { continue };
        prev.insert(*n, core::preview_transform(&nu.topo, s, &UvTransform { motion: m, pivot: UvPivot::Point(pivot) }));
    }
    if let Some(d) = st.uv.drag.as_mut() {
        d.motion = Some(m);
        d.preview = prev;
    }
    push_ms(&mut st.uv.pick_ms, t0.elapsed().as_secs_f64() * 1000.0);
}

fn finish_drag(st: &mut State) {
    let Some(d) = st.uv.drag.take() else { return };
    let Some(m) = d.motion else { return };
    let ident = match m {
        UvMotion::Translate(t) => t == [0.0, 0.0],
        UvMotion::Rotate(a) => a == 0.0,
        UvMotion::Scale(s) => s == [1.0, 1.0],
    };
    if ident {
        return;
    }
    let t = UvTransform { motion: m, pivot: UvPivot::Point(d.pivot) };
    let label = match m {
        UvMotion::Translate(v) => format!("Move UVs ({:+.4}, {:+.4})", v[0], v[1]),
        UvMotion::Rotate(a) => format!("Rotate UVs {:.1}°", a.to_degrees()),
        UvMotion::Scale(s) => format!("Scale UVs ({:.3}, {:.3})", s[0], s[1]),
    };
    crate::uv_tools::run_per_node(st, &label, &d.sels, |doc, n, ch, s| core::transform(doc, n, ch, s, &t));
}

// ------------------------------------------------------------------------------ input

fn canvas_input(st: &mut State, ui: &mut egui::Ui, ci: usize, resp: &egui::Response) {
    let r = st.uv.canvas[ci];
    let (hover, mods, scroll, prim_down) = ui.input(|i| (i.pointer.hover_pos(), i.modifiers, i.smooth_scroll_delta.y, i.pointer.primary_down()));
    st.uv.cursor_uv = hover.filter(|p| r.contains(*p)).map(|p| st.uv.views[ci].to_uv(r, p));
    // zoom to the cursor
    if resp.hovered() && scroll != 0.0 {
        if let Some(p) = hover {
            let f = (scroll * 0.0025).exp();
            st.uv.views[ci].zoom_at(r, p, f);
        }
    }
    // pan: right / middle drag
    let (sec, mid) = ui.input(|i| (i.pointer.secondary_down(), i.pointer.middle_down()));
    if resp.dragged() && (sec || mid) {
        let d = resp.drag_delta();
        let z = st.uv.views[ci].zoom;
        st.uv.views[ci].center[0] -= d.x / z;
        st.uv.views[ci].center[1] -= d.y / z;
        return;
    }
    // an armed tool (Selected mode off) applies to the element under the click
    if resp.clicked() && st.uv.tools.armed.is_some() {
        if let Some(p) = resp.interact_pointer_pos() {
            crate::uv_tools::armed_click(st, ci, p);
        }
        return;
    }
    if resp.secondary_clicked() && st.uv.tools.armed.is_some() {
        st.uv.tools.armed = None;
        st.status = "UV tool disarmed (right-click)".into();
        return;
    }
    // circle / lasso selection (stroke in progress, polyline clicks)
    if crate::lasso::input(st, ui, resp, crate::lasso::Surface::Uv(ci), false) {
        return;
    }
    // drag start
    if resp.drag_started_by(egui::PointerButton::Primary) {
        // the press point (the pointer has already moved past egui's drag threshold)
        let p = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).unwrap_or(r.center());
        let at = st.uv.views[ci].to_uv(r, p);
        let how = Combine::from_modifiers(mods.shift, mods.command);
        let mut handled = false;
        if st.uv.tool != UvTool::Select && !mods.shift && !mods.command {
            let sel = selection_in_mode(st);
            let piv = bounds_of(st, &sel).map(|(a, b)| st.uv.views[ci].to_screen(r, [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]));
            let handle = piv.and_then(|c| gizmo_hit(st, c, p));
            if st.selmode.on {
                // Selected mode ON: a drag anywhere transforms the whole selection
                if !sel.is_empty() {
                    start_drag(st, ci, handle.unwrap_or(Handle::Free), at, sel);
                    handled = true;
                }
            } else if let Some(h) = handle.filter(|_| !sel.is_empty()) {
                start_drag(st, ci, h, at, sel);
                handled = true;
            } else if let Some((n, kind, id)) = pick(st, ci, p) {
                // Selected mode OFF (ZModeler): the drag acts on the element under the cursor
                let mut one = BTreeMap::new();
                one.insert(n, UvSelection::new(kind, [id]));
                start_drag(st, ci, Handle::Free, at, one);
                handled = true;
            }
        }
        if !handled {
            // the selection shape decides: rectangle, brush stroke or lasso
            if st.lasso.shape == crate::lasso::Shape::Rect {
                st.uv.rubber = Some((p, how, ci));
            } else {
                crate::lasso::begin(st, p, crate::lasso::Surface::Uv(ci), how);
            }
        }
    }
    if let Some(d) = st.uv.drag.as_ref() {
        if d.canvas == ci {
            if prim_down {
                if let Some(p) = hover {
                    let cur = st.uv.views[ci].to_uv(r, p);
                    update_drag(st, cur, mods.command);
                }
            } else {
                finish_drag(st);
            }
        }
    }
    if let Some((a, how, c)) = st.uv.rubber {
        if c == ci && !prim_down {
            st.uv.rubber = None;
            if let Some(b) = hover.or(resp.interact_pointer_pos()) {
                if (b - a).length() > 3.0 {
                    rect_select(st, ci, a, b, how);
                }
            }
        }
    }
    if resp.clicked() && st.uv.drag.is_none() {
        if let Some(p) = resp.interact_pointer_pos() {
            click_select(st, ci, p, Combine::from_modifiers(mods.shift, mods.command));
        }
    }
    if resp.double_clicked() {
        sel_op(st, SelOp::Linked);
    }
    // hover element
    st.uv.hover = if resp.hovered() && st.uv.drag.is_none() && !prim_down { hover.and_then(|p| pick(st, ci, p)) } else { None };
}

// ------------------------------------------------------------------------------ painting

fn line(mesh: &mut egui::Mesh, a: Pos2, b: Pos2, w: f32, c: Color32) {
    let d = b - a;
    let l = d.length();
    if l < 1e-3 {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / l * (w * 0.5);
    let i = mesh.vertices.len() as u32;
    for p in [a + n, a - n, b - n, b + n] {
        mesh.colored_vertex(p, c);
    }
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
}

fn tri(mesh: &mut egui::Mesh, a: Pos2, b: Pos2, c: Pos2, col: Color32) {
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(a, col);
    mesh.colored_vertex(b, col);
    mesh.colored_vertex(c, col);
    mesh.add_triangle(i, i + 1, i + 2);
}

fn heat(t: f32) -> Color32 {
    // 0 = blue (no distortion) .. 0.5 = green/yellow .. 1 = red
    let t = t.clamp(0.0, 1.0);
    let (r, g, b) = if t < 0.5 { let k = t * 2.0; (0.0, k, 1.0 - k) } else { let k = (t - 0.5) * 2.0; (k, 1.0 - k * 0.6, 0.0) };
    Color32::from_rgba_unmultiplied((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, 150)
}

#[allow(non_snake_case)]

fn SEL() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0xFF, 0x9F, 0x2E))

}
#[allow(non_snake_case)]
fn SEAM() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xFF, 0x45, 0x45))
}
#[allow(non_snake_case)]
fn PIN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xFF, 0x3B, 0x6B))
}

/// Draw the UV canvas `ci` in `r` and handle its input.
pub fn canvas(st: &mut State, ui: &mut egui::Ui, ci: usize, r: Rect) {
    if !r.is_positive() {
        return;
    }
    let t0 = Instant::now();
    st.uv.canvas[ci] = r;
    st.uv.drawn[ci] = true;
    let _ = parts(st);
    let resp = ui.interact(r, egui::Id::unique(("upfit_uv_canvas", ci)), Sense::click_and_drag());
    crate::ui_script::probe(if ci == 0 { "uv_canvas" } else { "uv_tab_canvas" }, r);
    // frame on first show / on request
    if let Some(sel) = st.uv.frame_req {
        let b = if sel { bounds(st, true).or_else(|| bounds(st, false)) } else { bounds(st, false) };
        // nothing to frame yet (topology not built / part not resolved): keep the request
        st.uv.frame_wait |= b.is_none() && !st.uv.parts.is_empty();
        let part_only = st.uv.frame_part_only;
        let (lo, hi) = b.map(|(a, b)| ([a[0].min(0.0), a[1].min(0.0)], [b[0].max(1.0), b[1].max(1.0)])).map(|x| if sel || part_only { b.unwrap() } else { x }).unwrap_or(([0.0, 0.0], [1.0, 1.0]));
        st.uv.views[ci].frame(r, lo, hi);
    } else if !st.uv.views[ci].fitted {
        st.uv.views[ci].frame(r, [0.0, 0.0], [1.0, 1.0]);
    }
    canvas_input(st, ui, ci, &resp);
    let v = st.uv.views[ci];
    let painter = ui.painter_at(r);
    painter.rect_filled(r, CornerRadius::ZERO, crate::theme::fit(Color32::from_rgb(0x1B, 0x1C, 0x1F)));
    // ---- background in the 0..1 square
    let sq = Rect::from_min_max(v.to_screen(r, [0.0, 0.0]), v.to_screen(r, [1.0, 1.0]));
    let tint = {
        let b = (st.uv.bg_bright * 255.0) as u8;
        // a flat colour (the paint's 4 x 4 white) is no picture: dimmed, so the UV lines stand out
        let flat = matches!((st.uv.bg, st.scene.as_ref()), (Some(Bg::Texture(t)), Some(s)) if crate::uv_mats::is_flat(s, t));
        Color32::from_rgba_unmultiplied(b, b, b, (st.uv.bg_opacity * 255.0) as u8).gamma_multiply(if flat { 0.3 } else { 1.0 })
    };
    let ctx = ui.ctx().clone();
    // an AO bake result of these parts is shown behind their UVs until Keep / Discard
    let baked = crate::bake_ui::uv_backdrop(st, &ctx);
    match if baked.is_some() { None } else { st.uv.bg } {
        _ if baked.is_some() => {
            painter.image(baked.unwrap(), sq, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
        }
        Some(Bg::Texture(ti)) => match bg_texture(st, &ctx, ti) {
            Some((id, _)) => {
                if st.uv.ov.repeat {
                    // the neighbouring tiles, dimmed: the 3D view wraps the texture there
                    let (a, b) = (v.to_uv(r, r.min), v.to_uv(r, r.max));
                    painter.image(id, r, Rect::from_min_max(Pos2::new(a[0], a[1]), Pos2::new(b[0], b[1])), tint.gamma_multiply(0.3));
                    painter.rect_filled(sq, CornerRadius::ZERO, crate::theme::fit(Color32::from_rgb(0x1B, 0x1C, 0x1F)));
                }
                painter.image(id, sq, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
            }
            None => {
                let msg = match st.uv.tex.get(&ti) {
                    Some(Err(e)) => e.clone(),
                    _ => "texture not available".into(),
                };
                painter.rect_filled(sq, CornerRadius::ZERO, crate::theme::fit(Color32::from_rgb(0x26, 0x27, 0x2B)));
                painter.text(sq.center(), Align2::CENTER_CENTER, msg, FontId::proportional(crate::theme::pt(12.0)), TEXT_DIM());
            }
        },
        Some(Bg::Checker) => {
            let id = checker(st, &ctx);
            painter.image(id, sq, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
        }
        _ => {
            painter.rect_filled(sq, CornerRadius::ZERO, crate::theme::fit(Color32::from_rgb(0x2A, 0x2B, 0x30)));
        }
    }
    // ---- grid: pixel grid when a texel is >= 8 px, else tenths
    let ts = texture_size(st);
    let mut grid = egui::Mesh::default();
    let px = v.zoom / ts[0].max(1) as f32;
    let vis_lo = v.to_uv(r, r.min);
    let vis_hi = v.to_uv(r, r.max);
    let (step_u, step_v, col) = if px >= 8.0 {
        (1.0 / ts[0] as f32, 1.0 / ts[1] as f32, crate::theme::over(22))
    } else {
        // tenths; whole tiles, tens, ... when zoomed out (lines stay 8 px apart or more)
        let mut step = 0.1;
        while step * v.zoom < 8.0 {
            step *= 10.0;
        }
        (step, step, crate::theme::over(14))
    };
    let mut k = (vis_lo[0] / step_u).floor() as i64;
    let mut guard = 0;
    while (k as f32) * step_u <= vis_hi[0] && guard < 600 {
        let x = v.to_screen(r, [k as f32 * step_u, 0.0]).x;
        line(&mut grid, Pos2::new(x, r.top()), Pos2::new(x, r.bottom()), 1.0, col);
        k += 1;
        guard += 1;
    }
    let mut k = (vis_lo[1] / step_v).floor() as i64;
    guard = 0;
    while (k as f32) * step_v <= vis_hi[1] && guard < 600 {
        let y = v.to_screen(r, [0.0, k as f32 * step_v]).y;
        line(&mut grid, Pos2::new(r.left(), y), Pos2::new(r.right(), y), 1.0, col);
        k += 1;
        guard += 1;
    }
    painter.add(Shape::mesh(grid));
    painter.rect_stroke(sq, CornerRadius::ZERO, Stroke::new(1.5, crate::theme::over(120)), egui::StrokeKind::Outside);
    if sq.width() < 24.0 {
        // zoomed far out: the texture square is a dot, say where it is
        painter.rect_stroke(sq.expand(3.0), CornerRadius::ZERO, Stroke::new(1.5, crate::theme::FOCUS()), egui::StrokeKind::Outside);
        painter.text(sq.right_center() + Vec2::new(7.0, 0.0), Align2::LEFT_CENTER, "0..1", FontId::proportional(crate::theme::pt(11.0)), ACCENT());
    }
    // ---- the parts' UVs
    let sel = selection(st);
    let parts = st.uv.parts.clone();
    let mut fill = egui::Mesh::default();
    let mut lines = egui::Mesh::default();
    let mut dots = egui::Mesh::default();
    let mode = st.uv.mode;
    let ov = st.uv.ov;
    let mut n_edges = 0usize;
    // "all materials": one colour per material, listed in the legend
    let listed = st.scene.as_ref().map(|s| crate::uv_mats::part_materials(s, &parts)).unwrap_or_default();
    let tints: HashMap<usize, Color32> = listed.iter().enumerate().map(|(k, m)| (m.material, material_tint(k))).collect();
    // other LODs, faint (the core's `lod_uvs`; one colour per level, cached per
    // document revision / channel)
    let mut lod_note = String::new();
    if ov.other_lods {
        let lods = lod_overlay(st, &parts);
        let cols = [Color32::from_rgba_unmultiplied(120, 200, 255, 70), Color32::from_rgba_unmultiplied(120, 255, 160, 60), Color32::from_rgba_unmultiplied(255, 220, 120, 60), Color32::from_rgba_unmultiplied(255, 150, 220, 60)];
        let mut names = vec![];
        for l in lods.iter() {
            let c = cols[(l.level as usize).saturating_sub(1).min(3)];
            for t in &l.triangles {
                let [a, b, cc] = t.map(|p| v.to_screen(r, p));
                line(&mut lines, a, b, 1.0, c);
                line(&mut lines, b, cc, 1.0, c);
                line(&mut lines, cc, a, 1.0, c);
            }
            names.push(if l.has_channel { format!("L{} {} tris", l.level, l.triangles.len()) } else { format!("L{} has no channel {}", l.level, st.uv.channel + 1) });
        }
        lod_note = if names.is_empty() { "Other LODs: none for this part".into() } else { format!("Other LODs (faint): {}", names.join(" · ")) };
    }
    for &n in &parts {
        let Some(nu) = node_uv(st, n) else { continue };
        let t = &nu.topo;
        let shown = shown_faces(st, n);
        let clicked = clicked_island(st, n).unwrap_or_default();
        let fm = st.uv.all_materials.then(|| face_mats(st, n));
        let uv = uvs_of(st, &nu);
        let face_ok = |f: u32| shown.as_ref().is_none_or(|s| s.contains(&f));
        let s = sel.get(&n);
        // islands of the selected faces (a face clicked in the 3D view lights its island up)
        let sel_islands: BTreeSet<u32> = s.map(|s| s.islands_touched(t)).unwrap_or_default();
        let sel_faces: BTreeSet<u32> = s.map(|s| if s.kind == UvElement::Face || s.kind == UvElement::Island { s.face_set(t) } else { BTreeSet::new() }).unwrap_or_default();
        let sel_verts: BTreeSet<u32> = s.map(|s| s.verts(t)).unwrap_or_default();
        let sel_edges: BTreeSet<u32> = s.filter(|s| s.kind == UvElement::Edge).map(|s| s.items.clone()).unwrap_or_default();
        let overlap: BTreeSet<u32> = if ov.overlap { nu.overlap_islands(shown.as_deref()) } else { BTreeSet::new() };
        let flipped = if ov.flipped { Some(nu.flipped()) } else { None };
        let stretch = if ov.stretch != StretchView::Off { Some(nu.stretch()) } else { None };
        let hover_faces: BTreeSet<u32> = match st.uv.hover {
            Some((hn, UvElement::Face, f)) if hn == n => BTreeSet::from([f]),
            Some((hn, UvElement::Island, i)) if hn == n => t.islands.get(i as usize).map(|x| x.faces.iter().copied().collect()).unwrap_or_default(),
            _ => BTreeSet::new(),
        };
        for (f, c) in t.faces.iter().enumerate() {
            let fu = f as u32;
            if !face_ok(fu) {
                continue;
            }
            let [a, b, cc] = c.map(|u| v.to_screen(r, uv[u as usize]));
            if let Some(sx) = stretch {
                let x = sx[f];
                let k = match ov.stretch {
                    StretchView::Angle => (x.angle * 4.0).min(1.0),
                    _ => {
                        if x.area <= 0.0 {
                            1.0
                        } else {
                            (x.area.ln().abs() / 4f32.ln()).min(1.0)
                        }
                    }
                };
                tri(&mut fill, a, b, cc, heat(k));
            }
            if overlap.contains(&t.island_of_face[f]) {
                tri(&mut fill, a, b, cc, Color32::from_rgba_unmultiplied(255, 40, 40, 90));
            }
            if flipped.is_some_and(|fl| fl.contains(&fu)) {
                tri(&mut fill, a, b, cc, Color32::from_rgba_unmultiplied(190, 70, 255, 90));
            }
            if clicked.contains(&fu) {
                tri(&mut fill, a, b, cc, SEL().gamma_multiply(0.25));
            }
            if sel_faces.contains(&fu) {
                tri(&mut fill, a, b, cc, Color32::from_rgba_unmultiplied(255, 159, 46, 70));
            } else if sel_islands.contains(&t.island_of_face[f]) {
                tri(&mut fill, a, b, cc, Color32::from_rgba_unmultiplied(255, 159, 46, 24));
            } else if let Some(m) = fm.as_ref().and_then(|m| m.get(f)) {
                tri(&mut fill, a, b, cc, tints.get(m).copied().unwrap_or(Color32::GRAY).gamma_multiply(0.22));
            } else if hover_faces.contains(&fu) {
                tri(&mut fill, a, b, cc, crate::theme::over(40));
            }
        }
        // edges
        for (e, [a, b]) in t.edges.iter().enumerate() {
            let eu = e as u32;
            if shown.is_some() && !t.faces_of_edge(eu).iter().any(|&f| face_ok(f)) {
                continue;
            }
            n_edges += 1;
            let (pa, pb) = (v.to_screen(r, uv[*a as usize]), v.to_screen(r, uv[*b as usize]));
            let marked = ov.seams && t.marked_seams.contains(&t.edge_logical[e]);
            let border = t.is_boundary(eu);
            let selected = sel_edges.contains(&eu) || (mode != UvElement::Vertex && sel_faces.is_empty() && sel_verts.contains(a) && sel_verts.contains(b) && s.is_some_and(|s| s.kind == UvElement::Vertex));
            let edge_in_sel_face = !sel_faces.is_empty() && t.faces_of_edge(eu).iter().any(|f| sel_faces.contains(f));
            let (w, c) = if selected || (mode == UvElement::Vertex && sel_verts.contains(a) && sel_verts.contains(b)) {
                (2.0, SEL())
            } else if marked {
                (2.2, SEAM())
            } else if !clicked.is_empty() && t.faces_of_edge(eu).iter().filter(|f| clicked.contains(f)).count() == 1 {
                // outline of the island clicked in the 3D view
                (2.6, SEL())
            } else if edge_in_sel_face {
                (1.3, crate::theme::fit(Color32::from_rgb(0xFF, 0xC8, 0x80)))
            } else if let Some(m) = fm.as_ref().and_then(|m| m.get(t.faces_of_edge(eu).iter().copied().find(|&f| face_ok(f))? as usize)) {
                let c = tints.get(m).copied().unwrap_or(Color32::GRAY);
                if border && ov.islands { (1.6, c) } else { (1.0, c.gamma_multiply(0.5)) }
            } else if border && ov.islands {
                (1.6, crate::theme::over(235))
            } else {
                (1.0, Color32::from_rgba_unmultiplied(220, 225, 235, 120))
            };
            line(&mut lines, pa, pb, w, c);
        }
        if let Some((hn, UvElement::Edge, e)) = st.uv.hover {
            if hn == n {
                if let Some([a, b]) = t.edges.get(e as usize) {
                    line(&mut lines, v.to_screen(r, uv[*a as usize]), v.to_screen(r, uv[*b as usize]), 3.0, crate::theme::over(160));
                }
            }
        }
        // vertices (vertex mode), selection dots, pins
        let dot = |m: &mut egui::Mesh, p: Pos2, s: f32, c: Color32| {
            let rr = Rect::from_center_size(p, Vec2::splat(s));
            let i = m.vertices.len() as u32;
            for q in [rr.left_top(), rr.right_top(), rr.right_bottom(), rr.left_bottom()] {
                m.colored_vertex(q, c);
            }
            m.add_triangle(i, i + 1, i + 2);
            m.add_triangle(i, i + 2, i + 3);
        };
        if mode == UvElement::Vertex {
            for (u, p) in uv.iter().enumerate() {
                if shown.is_some() && !t.faces_of_vertex(u as u32).iter().any(|&f| face_ok(f)) {
                    continue;
                }
                let q = v.to_screen(r, *p);
                if !r.expand(4.0).contains(q) {
                    continue;
                }
                if sel_verts.contains(&(u as u32)) {
                    dot(&mut dots, q, 5.0, SEL());
                } else {
                    dot(&mut dots, q, 3.0, Color32::from_rgba_unmultiplied(230, 230, 240, 200));
                }
            }
        }
        if let Some((hn, UvElement::Vertex, u)) = st.uv.hover {
            if hn == n {
                if let Some(p) = uv.get(u as usize) {
                    dot(&mut dots, v.to_screen(r, *p), 8.0, crate::theme::over(200));
                }
            }
        }
        if ov.pins {
            for (u, p) in uv.iter().enumerate() {
                if t.pinned[u] {
                    let q = v.to_screen(r, *p);
                    dot(&mut dots, q, 7.0, PIN());
                    dot(&mut dots, q, 3.0, crate::theme::STRONG());
                }
            }
        }
    }
    let shapes = fill.vertices.len() + lines.vertices.len() + dots.vertices.len();
    st.uv.last_shapes = shapes;
    painter.add(Shape::mesh(fill));
    painter.add(Shape::mesh(lines));
    painter.add(Shape::mesh(dots));
    // ---- island probes (scripts click / drag islands by number), gizmo
    register_island_probes(st, ci, r);
    paint_gizmo(st, &painter, ci, r);
    // rubber band
    if let Some((a, _, c)) = st.uv.rubber {
        if c == ci {
            if let Some(b) = ui.input(|i| i.pointer.hover_pos()) {
                let rr = Rect::from_two_pos(a, b);
                painter.rect_filled(rr, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(76, 141, 255, 30));
                painter.rect_stroke(rr, CornerRadius::ZERO, Stroke::new(1.0, crate::theme::FOCUS()), egui::StrokeKind::Inside);
            }
        }
    }
    // brush ring / lasso in progress
    let hov = ui.input(|i| i.pointer.hover_pos());
    crate::lasso::paint(st, &painter, crate::lasso::Surface::Uv(ci), r, hov);
    // ---- read-out (bottom) + messages
    readout(st, &painter, r, n_edges);
    // stretch legend with the part's real numbers, other-LOD note (top-right)
    let mut legend_bottom = r.top() + 8.0;
    if ov.stretch != StretchView::Off {
        legend_bottom = stretch_legend(st, &painter, r, ov.stretch);
    }
    if st.uv.all_materials {
        material_legend(st, &painter, r, &listed, hov);
    }
    background_note(st, ui, ci, r);
    if !lod_note.is_empty() {
        let g = painter.layout(lod_note, FontId::proportional(crate::theme::pt(11.0)), TEXT(), (r.width() - 24.0).max(60.0));
        let at = Pos2::new(r.right() - 10.0 - g.size().x, legend_bottom + 4.0);
        painter.rect_filled(Rect::from_min_size(at - Vec2::new(4.0, 2.0), g.size() + Vec2::new(8.0, 4.0)), crate::theme::rad(3), crate::theme::float_bg(210));
        painter.galley(at, g, TEXT());
    }
    if parts.is_empty() {
        painter.text(r.center(), Align2::CENTER_CENTER, "Select a part (tree or 3D view) to see its UVs", FontId::proportional(crate::theme::pt(14.0)), TEXT_FAINT());
    } else {
        let errs: Vec<String> = parts.iter().filter_map(|n| st.uv.errors.get(n).map(|e| format!("{}: {e}", node_name(st, *n)))).collect();
        if !errs.is_empty() {
            let g = painter.layout(errs.join("\n"), FontId::proportional(crate::theme::pt(12.0)), crate::theme::fit(Color32::from_rgb(0xFF, 0x8B, 0x8B)), r.width() - 40.0);
            let at = Pos2::new(r.left() + 12.0, r.top() + 12.0);
            painter.rect_filled(Rect::from_min_size(at - Vec2::splat(4.0), g.size() + Vec2::splat(8.0)), crate::theme::rad(4), crate::theme::float_bg(220));
            painter.galley(at, g, TEXT());
        }
    }
    push_ms(&mut st.uv.paint_ms, t0.elapsed().as_secs_f64() * 1000.0);
}

/// Colour of the k-th material in the "all materials" view.
pub fn material_tint(k: usize) -> Color32 {
    let (r, g, b) = hsv((k as f32 * 0.381_966 + 0.55).fract(), if k % 2 == 0 { 0.55 } else { 0.85 }, 1.0);
    crate::theme::fit(Color32::from_rgb(r, g, b))
}

/// Top-left list of the materials in the "all materials" view; says whose texture is behind.
/// Hidden while the pointer is on it, so the islands behind it can be seen and clicked.
fn material_legend(st: &State, painter: &egui::Painter, r: Rect, mats: &[crate::uv_mats::PartMaterial], pointer: Option<Pos2>) {
    let font = FontId::proportional(crate::theme::pt(11.0));
    let max = (((r.height() - 70.0) / 15.0) as usize).clamp(1, 30);
    let w = (r.width() * 0.6).min(300.0);
    let mut rows: Vec<(Option<Color32>, String)> = mats.iter().enumerate().take(max).map(|(k, m)| (Some(material_tint(k)), format!("{} · {} faces{}", m.name, m.faces, if Some(m.material) == st.uv.mat { "  ◀ background" } else { "" }))).collect();
    if mats.len() > max {
        rows.push((None, format!("+ {} more", mats.len() - max)));
    }
    let bx = Rect::from_min_size(r.min + Vec2::splat(8.0), Vec2::new(w, rows.len() as f32 * 15.0 + 8.0));
    if pointer.is_some_and(|p| bx.contains(p)) {
        return;
    }
    painter.rect_filled(bx, crate::theme::rad(4), crate::theme::float_bg(215));
    let p = painter.with_clip_rect(bx.intersect(painter.clip_rect()));
    for (i, (c, txt)) in rows.into_iter().enumerate() {
        let at = bx.min + Vec2::new(6.0, 4.0 + i as f32 * 15.0);
        if let Some(c) = c {
            p.rect_filled(Rect::from_min_size(at + Vec2::new(0.0, 3.0), Vec2::splat(9.0)), crate::theme::rad(2), c);
        }
        p.text(at + Vec2::new(14.0, 0.0), Align2::LEFT_TOP, txt, font.clone(), TEXT());
    }
}

/// Above the read-out: why the background is not a picture, with a button to the channel that
/// has one (the livery of a paint material).
fn background_note(st: &mut State, ui: &mut egui::Ui, ci: usize, r: Rect) {
    let (Some(note), Some(m)) = (st.uv.bg_note.clone(), st.uv.mat) else { return };
    let other = st.scene.as_ref().and_then(|s| crate::uv_mats::picture_elsewhere(s, m, st.uv.channel));
    let w = (r.width() - 24.0).max(80.0);
    let g = ui.painter().layout(note, FontId::proportional(crate::theme::pt(11.0)), TEXT(), w);
    let btn = other.is_some() as u8 as f32 * 24.0;
    let at = Pos2::new(r.left() + 8.0, r.bottom() - 48.0 - g.size().y - btn);
    let bx = Rect::from_min_size(at - Vec2::new(4.0, 3.0), Vec2::new(if btn > 0.0 { w } else { g.size().x } + 8.0, g.size().y + btn + 6.0));
    ui.painter().rect_filled(bx, crate::theme::rad(3), crate::theme::float_bg(225));
    ui.painter().galley(at, g.clone(), TEXT());
    if let Some(c) = other {
        let txt = format!("Show channel {}: {} ({})", c.channel + 1, c.name.unwrap_or_default(), c.role.label());
        let b = ui.put(Rect::from_min_size(at + Vec2::new(0.0, g.size().y + 3.0), Vec2::new(w, 20.0)), egui::Button::new(egui::RichText::new(txt).size(crate::theme::pt(11.0))).truncate());
        crate::ui_script::probe(if ci == 0 { "uv_other_channel" } else { "uvtab_other_channel" }, b.rect);
        if b.clicked() {
            set_channel(st, c.channel);
        }
    }
}

fn register_island_probes(st: &mut State, ci: usize, r: Rect) {
    if !crate::ui_script::running() && st.args.ui_script.is_empty() {
        return;
    }
    let v = st.uv.views[ci];
    let pre = if ci == 0 { "uv_island" } else { "uv_tab_island" };
    let parts = st.uv.parts.clone();
    let mut k = 0usize;
    for n in parts {
        let Some(nu) = node_uv(st, n) else { continue };
        let shown = shown_faces(st, n);
        let isl_ok = shown_islands(&nu, shown.as_deref());
        let t = &nu.topo;
        let uv = uvs_of(st, &nu);
        // islands by size (largest first): probe = centroid of the island's largest face
        let mut order: Vec<(f32, u32, u32)> = t
            .islands
            .iter()
            .enumerate()
            .filter(|(i, _)| isl_ok.as_ref().is_none_or(|s| s.contains(&(*i as u32))))
            .map(|(i, isl)| {
                let (mut area, mut best, mut bf) = (0.0f32, -1.0f32, isl.faces[0]);
                for &f in isl.faces.iter().filter(|f| shown.as_ref().is_none_or(|s| s.contains(f))) {
                    let a = t.face_area_uv(f).abs();
                    area += a;
                    if a > best {
                        best = a;
                        bf = f;
                    }
                }
                (area, i as u32, bf)
            })
            .collect();
        order.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, _, f) in order.into_iter().take(64) {
            let [a, b, c] = t.faces[f as usize].map(|u| uv[u as usize]);
            let p = v.to_screen(r, [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0]);
            crate::ui_script::probe(&format!("{pre}_{k}"), Rect::from_center_size(p, Vec2::splat(2.0)));
            // a corner of that face (Target weld / vertex clicks in scripts)
            crate::ui_script::probe(&format!("{pre}_{k}_corner"), Rect::from_center_size(v.to_screen(r, a), Vec2::splat(2.0)));
            k += 1;
        }
    }
}

fn paint_gizmo(st: &mut State, painter: &egui::Painter, ci: usize, r: Rect) {
    if st.uv.tool == UvTool::Select {
        return;
    }
    let (pivot_uv, live) = match &st.uv.drag {
        Some(d) if d.canvas == ci => {
            let p = match d.motion {
                Some(UvMotion::Translate(t)) => [d.pivot[0] + t[0], d.pivot[1] + t[1]],
                _ => d.pivot,
            };
            (Some(p), true)
        }
        _ => {
            let sel = selection_in_mode(st);
            (bounds_of(st, &sel).map(|(a, b)| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]), false)
        }
    };
    let Some(pu) = pivot_uv else { return };
    let c = st.uv.views[ci].to_screen(r, pu);
    let pre = if ci == 0 { "uv_gizmo" } else { "uv_tab_gizmo" };
    crate::ui_script::probe(&format!("{pre}_free"), Rect::from_center_size(c, Vec2::splat(6.0)));
    let red = crate::theme::fit(Color32::from_rgb(0xE8, 0x4A, 0x4A));
    let green = crate::theme::fit(Color32::from_rgb(0x5C, 0xD0, 0x5C));
    let active = st.uv.drag.as_ref().map(|d| d.handle);
    let allow = allowed(st);
    match st.uv.tool {
        UvTool::Rotate => {
            painter.circle_stroke(c, G_RING, Stroke::new(if active == Some(Handle::Ring) { 3.0 } else { 2.0 }, crate::theme::fit(Color32::from_rgb(0x4C, 0x8D, 0xFF))));
            crate::ui_script::probe(&format!("{pre}_ring"), Rect::from_center_size(c + Vec2::new(G_RING, 0.0), Vec2::splat(6.0)));
            if let Some(UvMotion::Rotate(a)) = st.uv.drag.as_ref().and_then(|d| d.motion) {
                painter.text(c + Vec2::new(0.0, -G_RING - 12.0), Align2::CENTER_BOTTOM, format!("{:.1}°", a.to_degrees()), FontId::proportional(crate::theme::pt(12.0)), crate::theme::STRONG());
            }
        }
        UvTool::Move | UvTool::Scale => {
            let tip_u = c + Vec2::new(G_LEN, 0.0);
            let tip_v = c + Vec2::new(0.0, G_LEN);
            let wu = if active == Some(Handle::U) { 3.5 } else { 2.2 };
            let wv = if active == Some(Handle::V) { 3.5 } else { 2.2 };
            painter.line_segment([c, tip_u], Stroke::new(wu, if allow[0] { red } else { red.gamma_multiply(0.3) }));
            painter.line_segment([c, tip_v], Stroke::new(wv, if allow[1] { green } else { green.gamma_multiply(0.3) }));
            if st.uv.tool == UvTool::Move {
                painter.add(Shape::convex_polygon(vec![tip_u + Vec2::new(10.0, 0.0), tip_u + Vec2::new(0.0, -5.0), tip_u + Vec2::new(0.0, 5.0)], red, Stroke::NONE));
                painter.add(Shape::convex_polygon(vec![tip_v + Vec2::new(0.0, 10.0), tip_v + Vec2::new(-5.0, 0.0), tip_v + Vec2::new(5.0, 0.0)], green, Stroke::NONE));
            } else {
                painter.rect_filled(Rect::from_center_size(tip_u, Vec2::splat(9.0)), CornerRadius::ZERO, red);
                painter.rect_filled(Rect::from_center_size(tip_v, Vec2::splat(9.0)), CornerRadius::ZERO, green);
            }
            painter.text(tip_u + Vec2::new(12.0, 0.0), Align2::LEFT_CENTER, "U", FontId::new(crate::theme::pt(11.0), theme::bold()), red);
            painter.text(tip_v + Vec2::new(0.0, 12.0), Align2::CENTER_TOP, "V", FontId::new(crate::theme::pt(11.0), theme::bold()), green);
            crate::ui_script::probe(&format!("{pre}_u"), Rect::from_center_size(c + Vec2::new(G_LEN * 0.7, 0.0), Vec2::splat(6.0)));
            crate::ui_script::probe(&format!("{pre}_v"), Rect::from_center_size(c + Vec2::new(0.0, G_LEN * 0.7), Vec2::splat(6.0)));
            if live {
                if let Some(m) = st.uv.drag.as_ref().and_then(|d| d.motion) {
                    let ts = texture_size(st);
                    let txt = match m {
                        UvMotion::Translate(t) => format!("ΔU {:+.4}  ΔV {:+.4}  ({:+.1}, {:+.1} px)", t[0], t[1], t[0] * ts[0] as f32, t[1] * ts[1] as f32),
                        UvMotion::Scale(s) => format!("× {:.3}, {:.3}", s[0], s[1]),
                        UvMotion::Rotate(a) => format!("{:.1}°", a.to_degrees()),
                    };
                    painter.text(c + Vec2::new(14.0, -14.0), Align2::LEFT_BOTTOM, txt, FontId::proportional(crate::theme::pt(12.0)), crate::theme::STRONG());
                }
            }
        }
        UvTool::Select => {}
    }
    painter.rect_filled(Rect::from_center_size(c, Vec2::splat(9.0)), crate::theme::rad(2), if active == Some(Handle::Free) { crate::theme::STRONG() } else { crate::theme::fit(Color32::from_rgb(0xFF, 0xD0, 0x40)) });
}

fn readout(st: &mut State, painter: &egui::Painter, r: Rect, n_edges: usize) {
    let ts = texture_size(st);
    // which channel this is, always
    let mut s = format!("Channel {}  ·  ", st.uv.channel + 1);
    if let Some(c) = st.uv.cursor_uv {
        s += &format!("U {:.4}  V {:.4}   px {:.0}, {:.0} of {}×{}", c[0], c[1], (c[0] * ts[0] as f32).floor(), (c[1] * ts[1] as f32).floor(), ts[0], ts[1]);
    } else {
        s += &format!("{} {}×{}", match st.uv.bg {
            Some(Bg::Texture(t)) => st.scene.as_ref().and_then(|s| s.textures.get(t)).map(|t| t.name.clone()).unwrap_or_default(),
            Some(Bg::Checker) => "checker".into(),
            _ => "plain".into(),
        }, ts[0], ts[1]);
    }
    let sel = selection(st);
    let mut islands = 0usize;
    let mut faces = 0usize;
    let (mut total_isl, mut outside) = (0usize, 0usize);
    for n in st.uv.parts.clone() {
        let Some(nu) = node_uv(st, n) else { continue };
        let shown = shown_faces(st, n);
        let (a, b) = crate::uv_mats::island_counts(&nu.topo, shown.as_deref());
        total_isl += a;
        outside += b;
        if let Some(x) = sel.get(&n) {
            islands += x.islands_touched(&nu.topo).len();
            faces += x.face_set(&nu.topo).len();
        }
    }
    s += &format!("   ·   {} islands{}, {} faces / {} islands selected   ·   zoom {:.0}%", total_isl, if outside > 0 { format!(" ({outside} outside 0..1)") } else { String::new() }, faces, islands, st.uv.views[0].zoom / 4.0);
    let _ = n_edges;
    let g = painter.layout(s, FontId::proportional(crate::theme::pt(11.0)), TEXT(), (r.width() - 24.0).max(80.0));
    let at = Pos2::new(r.left() + 8.0, r.bottom() - 8.0 - g.size().y);
    painter.rect_filled(Rect::from_min_size(at - Vec2::new(4.0, 2.0), g.size() + Vec2::new(8.0, 4.0)), crate::theme::rad(3), crate::theme::float_bg(210));
    painter.galley(at, g, TEXT());
}

/// The other LOD meshes of the parts with their UVs on the current channel (the
/// core's `lod_uvs`; cached per document revision and channel).
fn lod_overlay(st: &mut State, parts: &[NodeId]) -> Arc<Vec<core::LodUvs>> {
    let key = (st.uv.rev, st.uv.channel, parts.to_vec());
    if let Some((k, v)) = &st.uv.lod_cache {
        if *k == key {
            return v.clone();
        }
    }
    let mut out = Vec::new();
    let mut errs = Vec::new();
    if let Some(d) = doc(st) {
        for &n in parts {
            match core::lod_uvs(d, n, st.uv.channel) {
                Ok(v) => out.extend(v.into_iter().filter(|l| !parts.contains(&l.node))),
                Err(e) => errs.push(format!("other LODs of {n}: {e}")),
            }
        }
    }
    st.uv.log.extend(errs);
    let v = Arc::new(out);
    st.uv.lod_cache = Some((key, v.clone()));
    v
}

/// The stretch ranges (core `stretch_range`) of the faces shown for the parts.
pub fn stretch_numbers(st: &mut State) -> Option<core::StretchRange> {
    use std::hash::{Hash, Hasher};
    let parts = st.uv.parts.clone();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for &n in &parts {
        shown_faces(st, n).hash(&mut h);
    }
    let key = (st.uv.rev, st.uv.channel, parts.clone(), h.finish());
    if let Some((k, v)) = &st.uv.stretch_cache {
        if *k == key {
            return Some(*v);
        }
    }
    // one range over every shown face of every part (face ids are per part: merge the values)
    let mut all: Vec<FaceStretch> = Vec::new();
    for &n in &parts {
        let Some(nu) = node_uv(st, n) else { continue };
        let shown = shown_faces(st, n);
        let sx = nu.stretch();
        all.extend(sx.iter().enumerate().filter(|(f, _)| shown.as_ref().is_none_or(|s| s.contains(&(*f as u32)))).map(|(_, x)| *x));
    }
    if all.is_empty() {
        return None;
    }
    let r = core::stretch_range(&all, 0..all.len() as u32);
    st.uv.stretch_cache = Some((key, r));
    Some(r)
}

/// Legend of the stretch heat map at the canvas' top-right with the part's real
/// numbers (median / 95 % / max). Returns its bottom edge.
fn stretch_legend(st: &mut State, painter: &egui::Painter, r: Rect, view: StretchView) -> f32 {
    let Some(sr) = stretch_numbers(st) else { return r.top() + 8.0 };
    let w = 250.0f32.min(r.width() - 20.0);
    if w < 120.0 {
        return r.top() + 8.0;
    }
    let bx = Rect::from_min_size(Pos2::new(r.right() - 10.0 - w, r.top() + 8.0), Vec2::new(w, 62.0));
    painter.rect_filled(bx, crate::theme::rad(4), crate::theme::float_bg(225));
    let (title, lo, hi, p) = match view {
        StretchView::Angle => ("Angle stretch (0 = shape kept)", "0".to_string(), "0.25+".to_string(), sr.angle),
        _ => ("Area stretch (1× = even texel density)", "1× even".to_string(), "4× / ¼×".to_string(), sr.area),
    };
    painter.text(bx.left_top() + Vec2::new(8.0, 5.0), Align2::LEFT_TOP, title, FontId::proportional(crate::theme::pt(11.0)), TEXT());
    let bar = Rect::from_min_size(bx.left_top() + Vec2::new(8.0, 22.0), Vec2::new(w - 16.0, 8.0));
    let mut m = egui::Mesh::default();
    let n = 24;
    for k in 0..n {
        let (a, b) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
        let c = heat((a + b) * 0.5).to_opaque();
        let q = Rect::from_min_max(Pos2::new(bar.left() + a * bar.width(), bar.top()), Pos2::new(bar.left() + b * bar.width(), bar.bottom()));
        let i = m.vertices.len() as u32;
        for pt in [q.left_top(), q.right_top(), q.right_bottom(), q.left_bottom()] {
            m.colored_vertex(pt, c);
        }
        m.add_triangle(i, i + 1, i + 2);
        m.add_triangle(i, i + 2, i + 3);
    }
    painter.add(Shape::mesh(m));
    // where the part's median and 95th percentile fall on the colour scale
    let pos = |x: f32| -> f32 {
        match view {
            StretchView::Angle => (x * 4.0).clamp(0.0, 1.0),
            _ => {
                if x <= 0.0 {
                    1.0
                } else {
                    (x.ln().abs() / 4f32.ln()).min(1.0)
                }
            }
        }
    };
    for (x, c) in [(p.median, crate::theme::STRONG()), (p.p95, crate::theme::fit(Color32::from_rgb(0xFF, 0xD0, 0x40)))] {
        let px = bar.left() + pos(x) * bar.width();
        painter.line_segment([Pos2::new(px, bar.top() - 3.0), Pos2::new(px, bar.bottom() + 3.0)], Stroke::new(2.0, c));
    }
    let f = FontId::proportional(crate::theme::pt(10.5));
    painter.text(Pos2::new(bar.left(), bar.bottom() + 3.0), Align2::LEFT_TOP, lo, f.clone(), TEXT_DIM());
    painter.text(Pos2::new(bar.right(), bar.bottom() + 3.0), Align2::RIGHT_TOP, hi, f.clone(), TEXT_DIM());
    let nums = match view {
        StretchView::Angle => format!("median {:.3} · 95% {:.3} · max {:.3}", p.median, p.p95, p.max),
        _ => format!("median {:.2}× · 95% {:.2}× · range {:.2}–{:.2}×", p.median, p.p95, p.min, p.max),
    };
    painter.text(Pos2::new(bar.left(), bar.bottom() + 17.0), Align2::LEFT_TOP, nums, f, TEXT());
    let _ = sr.faces;
    bx.bottom()
}

// ------------------------------------------------------------------------------ pane / tab

/// The UV pane of the split (`i` = pane index, `r` = its image rect).
pub fn pane_ui(st: &mut State, ui: &mut egui::Ui, r: Rect, single: bool) {
    let mut top = r.top();
    if single {
        // the maximised pane: the editing toolbars + the view bar overlay its top
        top = top.max(st.uv.single_bar_bottom + 4.0);
    }
    let area = Rect::from_min_max(Pos2::new(r.left(), top), r.max);
    ui.painter().rect_filled(r, CornerRadius::ZERO, BG_DARK());
    let bar_h = crate::uv_tools::toolbar(st, ui, area, 0);
    let c = Rect::from_min_max(Pos2::new(area.left(), area.top() + bar_h), area.max);
    canvas(st, ui, 0, c);
}

/// The dock tab "UV editor".
pub fn tab_ui(st: &mut State, ui: &mut egui::Ui) {
    let area = ui.available_rect_before_wrap();
    let _ = ui.allocate_rect(area, Sense::hover());
    if st.scene.is_none() {
        ui.painter().text(area.center(), Align2::CENTER_CENTER, "Open a model or project to edit UVs", FontId::proportional(crate::theme::pt(13.0)), TEXT_FAINT());
        return;
    }
    let bar_h = crate::uv_tools::toolbar(st, ui, area, 1);
    let c = Rect::from_min_max(Pos2::new(area.left(), area.top() + bar_h), area.max);
    canvas(st, ui, 1, c);
}

/// Script target: fractions of a UV canvas (`which` 0 = pane, 1 = tab).
pub fn canvas_point(st: &State, which: usize, fx: f32, fy: f32) -> Option<Pos2> {
    let r = st.uv.canvas.get(which).copied()?;
    r.is_positive().then(|| Pos2::new(r.left() + fx * r.width(), r.top() + fy * r.height()))
}

// ------------------------------------------------------------------------------ 3D overlay

/// Marked seams of the edited parts, drawn red in a 3D pane (front-facing edges brighter);
/// shown while a UV editor (pane or tab) is on screen.
pub fn viewport_overlay(st: &mut State, ui: &egui::Ui, rect: Rect) {
    let uv_shown = st.uv.shown.iter().chain(st.uv.drawn.iter()).any(|x| *x);
    if !uv_shown || !st.uv.ov.seams || st.uv.parts.is_empty() {
        return;
    }
    let proj = crate::subsel::Proj::new(st);
    let painter = ui.painter_at(rect);
    let mut mesh = egui::Mesh::default();
    for n in st.uv.parts.clone() {
        let Some(nu) = node_uv(st, n) else { continue };
        if nu.topo.marked_seams.is_empty() {
            continue;
        }
        let Some(s) = st.scene.as_ref() else { return };
        let Some(base) = s.vbase.get(n).copied().flatten() else { continue };
        let t = &nu.topo.topo;
        for &le in &nu.topo.marked_seams {
            let Some(e) = t.edges.get(le as usize) else { continue };
            let ends: Vec<(glam::Vec3, glam::Vec3)> = e.iter().filter_map(|&l| t.members(l).first()).filter_map(|&r| s.vertices.get(base as usize + r as usize)).map(|v| (glam::Vec3::from(v.pos), glam::Vec3::from(v.nrm))).collect();
            if ends.len() != 2 {
                continue;
            }
            let (Some(a), Some(b)) = (proj.screen(ends[0].0), proj.screen(ends[1].0)) else { continue };
            let front = proj.facing(ends[0].0, ends[0].1) || proj.facing(ends[1].0, ends[1].1);
            line(&mut mesh, a, b, if front { 2.5 } else { 1.2 }, if front { SEAM() } else { SEAM().gamma_multiply(0.35) });
        }
    }
    painter.add(Shape::mesh(mesh));
}

// ------------------------------------------------------------------------------ dump

/// `--uv-channel`, `--uv OPTS`, `--edit-uv`, `--uv-tab` (scripted runs / screenshots).
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let a = st.args.clone();
    let mut log = Vec::new();
    if let Some(c) = a.uv_channel {
        st.uv.channel = c;
        st.uv.channel_all = Some(c);
        st.uv.channel_key = None;
    }
    if let Some(o) = &a.uv {
        for item in o.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (k, v) = item.split_once('=').unwrap_or((item, ""));
            match (k, v) {
                ("sync", v) => st.uv.sync = v != "off",
                ("mode", v) => {
                    st.uv.mode = match v {
                        "vertex" => UvElement::Vertex,
                        "edge" => UvElement::Edge,
                        "face" => UvElement::Face,
                        _ => UvElement::Island,
                    }
                }
                ("tool", v) => {
                    st.uv.tool = match v {
                        "move" => UvTool::Move,
                        "rotate" => UvTool::Rotate,
                        "scale" => UvTool::Scale,
                        _ => UvTool::Select,
                    }
                }
                ("mat", "all") => st.uv.all_materials = true,
                ("mat", v) => st.uv.mat_wish = Some(v.to_string()),
                ("repeat", v) => st.uv.ov.repeat = v != "off",
                ("bg", "checker") => st.uv.bg = Some(Bg::Checker),
                ("bg", "plain") => st.uv.bg = Some(Bg::Plain),
                ("bg", n) => {
                    if let Ok(i) = n.parse() {
                        st.uv.bg = Some(Bg::Texture(i));
                    }
                }
                ("stretch", "area") => st.uv.ov.stretch = StretchView::Area,
                ("stretch", _) => st.uv.ov.stretch = StretchView::Angle,
                ("overlap", _) => st.uv.ov.overlap = true,
                ("checker3d", _) => st.uv.ov.checker_3d = true,
                ("other-lods", _) => st.uv.ov.other_lods = true,
                ("sticky", "vertex") => st.uv.sticky = Sticky::Vertex,
                ("bright", v) => st.uv.bg_bright = v.parse().unwrap_or(0.85),
                ("frame", "part") => st.uv.frame_part_only = true,
                ("flipped", _) => st.uv.ov.flipped = true,
                ("pixel-snap", _) => st.uv.pixel_snap = true,
                _ => log.push(format!("--uv: unknown option {item:?}")),
            }
        }
    }
    if a.edit_uv {
        let node = parts(st).first().copied();
        open_for(st, node, None);
        log.push(format!("Edit UV: {}", st.status));
    }
    if a.uv_tab {
        let _ = parts(st);
        st.props_tab_request = Some(crate::app::Tab::Uv);
        st.uv.frame_req = Some(false);
    }
    log
}

pub fn hashes(st: &State) -> (u64, u64, usize) {
    use std::hash::{Hash, Hasher};
    let mut hc = std::collections::hash_map::DefaultHasher::new();
    let mut ho = std::collections::hash_map::DefaultHasher::new();
    let mut nv = 0usize;
    if let Some(d) = doc(st) {
        for &n in &st.uv.parts {
            let Some(m) = d.nodes.get(n).and_then(|x| x.mesh).and_then(|m| d.meshes.get(m)) else { continue };
            nv += m.positions.len();
            for (c, ch) in m.uvs.iter().enumerate() {
                let h = if c == st.uv.channel as usize { &mut hc } else { &mut ho };
                for x in ch {
                    x.map(f32::to_bits).hash(h);
                }
            }
            for p in &m.positions {
                p.map(f32::to_bits).hash(&mut ho);
            }
            if let Some(ns) = &m.normals {
                for x in ns {
                    x.map(f32::to_bits).hash(&mut ho);
                }
            }
            m.indices.hash(&mut ho);
            for c in &m.colors {
                c.hash(&mut ho);
            }
        }
    }
    (hc.finish(), ho.finish(), nv)
}

/// What the editor shows (material, background, islands per material) and the
/// oracle: faces whose spot on the canvas is not the texel the 3D view samples.
fn view_dump(st: &mut State) -> String {
    let parts = st.uv.parts.clone();
    let name = |st: &State, m: usize| st.scene.as_ref().and_then(|s| s.materials.get(m)).map(|m| m.name.clone()).unwrap_or_default();
    let bg = match st.uv.bg {
        Some(Bg::Texture(t)) => st.scene.as_ref().and_then(|s| s.textures.get(t)).map(|t| t.name.clone()).unwrap_or_default(),
        b => format!("{b:?}").to_lowercase().replace("some(", "").replace(')', ""),
    };
    let ci = usize::from(!st.uv.shown[0] && !st.uv.drawn[0] && (st.uv.shown[1] || st.uv.drawn[1]));
    let (v, r) = (st.uv.views[ci], st.uv.canvas[ci]);
    let (mut faces, mut islands, mut outside, mut checked, mut bad) = (0, 0, 0, 0, 0);
    // UVs of the faces NOT shown, per corner: an edit must leave this hash alone
    let mut hidden = std::collections::hash_map::DefaultHasher::new();
    for &n in &parts {
        let Some(nu) = node_uv(st, n) else { continue };
        let shown = shown_faces(st, n);
        let (a, b) = crate::uv_mats::island_counts(&nu.topo, shown.as_deref());
        for (_, c) in nu.topo.faces.iter().enumerate().filter(|(f, _)| shown.as_ref().is_some_and(|s| !s.contains(&(*f as u32)))) {
            std::hash::Hash::hash(&c.map(|u| nu.topo.uv[u as usize].map(f32::to_bits)), &mut hidden);
        }
        faces += shown.as_ref().map_or(nu.topo.face_count(), |s| s.len());
        islands += a;
        outside += b;
        if let (Some(s), Some(b), true) = (st.scene.as_ref(), st.uv.bg, r.is_positive()) {
            let (n, k) = crate::uv_mats::oracle(s, n, &nu.topo, shown.as_deref(), b, st.uv.ov.repeat, &v, r);
            checked += n;
            bad += k;
        }
    }
    let clicked: usize = parts.iter().map(|&n| clicked_island(st, n).map_or(0, |f| f.len())).sum();
    let mats = st.scene.as_ref().map(|s| crate::uv_mats::part_materials(s, &parts)).unwrap_or_default();
    // the 3D view samples channel 1 only
    let oracle = if st.uv.channel == 0 { format!("{checked} faces, {bad} disagree") } else { "not sampled by the 3D view".into() };
    let mat = st.uv.mat.map(|m| name(st, m)).unwrap_or("-".into());
    format!("shows <{}> of {} materials, {faces} faces, {islands} islands ({outside} outside) | background <{bg}> of <{mat}> note {:?} | oracle {oracle} | clicked island {clicked} faces | hidden uvs {:016x}", if st.uv.all_materials { "all".into() } else { mat.clone() }, mats.len(), st.uv.bg_note.clone().unwrap_or_default(), std::hash::Hasher::finish(&hidden))
}

pub fn dump(st: &mut State) -> String {
    let sel = selection(st);
    let parts = st.uv.parts.clone();
    let mut per = Vec::new();
    let mut overlaps_txt = String::new();
    for &n in &parts {
        let Some(nu) = node_uv(st, n) else {
            per.push(format!("{}: {}", node_name(st, n), st.uv.errors.get(&n).cloned().unwrap_or_default()));
            continue;
        };
        let t = &nu.topo;
        let s = sel.get(&n);
        let (sv, sf, si) = s.map(|s| (s.verts(t).len(), s.face_set(t).len(), s.islands_touched(t).len())).unwrap_or((0, 0, 0));
        let pins = t.pinned.iter().filter(|p| **p).count();
        per.push(format!(
            "{} ch{}: {} uv verts / {} faces / {} islands / {} pins / {} marked seams / build {:.1} ms; sel {} verts {} faces {} islands",
            node_name(st, n),
            t.channel,
            t.vertex_count(),
            t.face_count(),
            t.island_count(),
            pins,
            t.marked_seams.len(),
            nu.build_ms,
            sv,
            sf,
            si
        ));
        if st.uv.ov.overlap || st.uv.tools.check_overlaps {
            let shown = shown_faces(st, n);
            let o = nu.overlaps_shown(shown.as_deref());
            let between = o.iter().filter(|x| x.a != x.b).count();
            overlaps_txt += &format!("{}: {} overlapping island pairs between islands + {} islands folded onto themselves ({} face pairs, {:.1} ms) ", node_name(st, n), between, o.len() - between, o.iter().map(|x| x.face_pairs as u64).sum::<u64>(), nu.overlap_ms());
        }
    }
    let (hc, ho, nv) = hashes(st);
    let view = view_dump(st);
    // UV bounds of the selected faces (unwrap-in-place proof) and the stretch range
    let sel_box = {
        let s = selection_in_mode(st);
        bounds_of(st, &s).map(|(a, b)| format!("({:.4}, {:.4})-({:.4}, {:.4})", a[0], a[1], b[0], b[1])).unwrap_or_else(|| "-".into())
    };
    let sr = stretch_numbers(st).map(|r| format!("angle median {:.3} p95 {:.3} max {:.3}; area median {:.2} p95 {:.2} range {:.2}-{:.2} ({} faces)", r.angle.median, r.angle.p95, r.angle.max, r.area.median, r.area.p95, r.area.min, r.area.max, r.faces)).unwrap_or_else(|| "-".into());
    let lods = if st.uv.ov.other_lods { lod_overlay(st, &parts).iter().map(|l| format!("L{} {} tris", l.level, l.triangles.len())).collect::<Vec<_>>().join(", ") } else { "off".into() };
    let max = |v: &[f64]| v.iter().rev().take(300).copied().fold(0.0, f64::max);
    let avg = |v: &[f64]| {
        let w: Vec<f64> = v.iter().rev().take(300).copied().collect();
        w.iter().sum::<f64>() / w.len().max(1) as f64
    };
    format!(
        "uv: channel {} sync {} mode {} sticky {:?} tool {} SEL {} | parts [{}] | {view} | channel hash {hc:016x} other hash {ho:016x} ({nv} render verts) | {} | sel uv box {sel_box} | stretch {sr} | other LODs {lods} | view zoom {:.0} centre ({:.3}, {:.3}) | paint avg {:.2} max {:.2} ms, pick max {:.2} ms, mesh verts {} | overlaps: {} | armed {:?} | last {}",
        st.uv.channel,
        st.uv.sync,
        mode_label(st.uv.mode),
        st.uv.sticky,
        st.uv.tool.label(),
        st.selmode.on,
        parts.iter().map(|&n| node_name(st, n)).collect::<Vec<_>>().join(", "),
        per.join(" ; "),
        st.uv.views[0].zoom,
        st.uv.views[0].center[0],
        st.uv.views[0].center[1],
        avg(&st.uv.paint_ms),
        max(&st.uv.paint_ms),
        max(&st.uv.pick_ms),
        st.uv.last_shapes,
        if overlaps_txt.is_empty() { "-".into() } else { overlaps_txt },
        st.uv.tools.armed.map(|t| t.label()),
        st.uv.tools.last.clone(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_round_trip_and_zoom_to_cursor() {
        let r = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(800.0, 600.0));
        let mut v = View2D { center: [0.3, 0.7], zoom: 500.0, fitted: true };
        let p = Pos2::new(321.0, 456.0);
        let uv = v.to_uv(r, p);
        let q = v.to_screen(r, uv);
        assert!((q - p).length() < 1e-3);
        // V grows downwards on screen (DirectX texture rows)
        assert!(v.to_screen(r, [0.3, 0.8]).y > v.to_screen(r, [0.3, 0.7]).y);
        v.zoom_at(r, p, 2.0);
        let after = v.to_uv(r, p);
        assert!((after[0] - uv[0]).abs() < 1e-5 && (after[1] - uv[1]).abs() < 1e-5);
        v.frame(r, [0.0, 0.0], [1.0, 1.0]);
        let a = v.to_screen(r, [0.0, 0.0]);
        let b = v.to_screen(r, [1.0, 1.0]);
        assert!(r.contains(a) && r.contains(b));
    }

    #[test]
    fn point_in_triangle_and_segment_distance() {
        let (a, b, c) = (Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(0.0, 10.0));
        assert!(in_tri(Pos2::new(2.0, 2.0), a, b, c));
        assert!(!in_tri(Pos2::new(8.0, 8.0), a, b, c));
        assert!((seg_dist(Pos2::new(5.0, 3.0), a, b) - 3.0).abs() < 1e-5);
    }

    #[test]
    fn checker_has_two_tones_per_block() {
        let px = checker_rgba(64);
        let at = |x: usize, y: usize| &px[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
        assert_ne!(at(2, 3), at(6, 3));
    }
}
