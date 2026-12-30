//! Orthographic views and the ZModeler-style four-view split.
//!
//! * Each of the four PANES has its own camera, view (Front / Back / Left / Right / Top /
//!   Bottom / User orthographic, or Perspective), shading (wire / solid / textured) and grid
//!   toggle. Default arrangement = ZModeler's: Front, Left / Top, Perspective.
//! * Layout: the split (four panes) or ONE pane filling the viewport. "Maximise" a pane =
//!   switch to the one-pane layout showing it; "restore" = back to the split. Every pane keeps
//!   its camera through both.
//! * The ACTIVE pane (outlined) is the one under the mouse, or the last one used; it receives
//!   the keyboard shortcuts, Frame all / Frame selected and the camera keys. Between frames
//!   `State::cam` / `viewport_rect` / `grid` / `textures_on` hold the ACTIVE pane's values, so
//!   every existing tool keeps working unchanged; while the viewport draws, [`load`] swaps the
//!   pane being drawn into those fields.
//! * Fixed orthographic views do not orbit (it is not known what ZModeler does when you
//!   drag-rotate in a Front view, so the drag is refused with a status hint; the free
//!   orthographic "User" view and Perspective orbit as before; P toggles a pane between
//!   perspective and orthographic like ZModeler's P).
//! * Axis convention: the viewport shows the document's display space (Y up, the car's front
//!   towards -Z, X to the car's right; `scene.rs` mirrors ZModeler's X when flattening). Front
//!   looks from the front of the car (-Z) towards +Z, Left from the car's left (-X) towards
//!   +X, Top from above. Each ortho pane prints which world axes run across and up.

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::app::State;
use crate::icons::Labels;
use crate::keys;
use crate::camera::Camera;
use crate::theme::{self, ACCENT, BG, BG_DARK, BORDER, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::view_window::WINDOW;
use crate::viewtree::{Divider, Float, ViewTree, MAX_PANES};

/// The panes of the main window and the one of the view's own window.
pub const PANES: usize = MAX_PANES + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    Perspective,
    User,
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    /// The 2D UV editor (ZModeler's UV mapper as a view).
    Uv,
}

impl ViewKind {
    pub const ALL: [ViewKind; 9] = [ViewKind::Front, ViewKind::Back, ViewKind::Left, ViewKind::Right, ViewKind::Top, ViewKind::Bottom, ViewKind::User, ViewKind::Perspective, ViewKind::Uv];

    pub fn label(self) -> &'static str {
        match self {
            ViewKind::Perspective => "Perspective",
            ViewKind::User => "User",
            ViewKind::Front => "Front",
            ViewKind::Back => "Back",
            ViewKind::Left => "Left",
            ViewKind::Right => "Right",
            ViewKind::Top => "Top",
            ViewKind::Bottom => "Bottom",
            ViewKind::Uv => "UV Mapper",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            ViewKind::Perspective => "persp",
            ViewKind::User => "user",
            ViewKind::Front => "front",
            ViewKind::Back => "back",
            ViewKind::Left => "left",
            ViewKind::Right => "right",
            ViewKind::Top => "top",
            ViewKind::Bottom => "bottom",
            ViewKind::Uv => "uv",
        }
    }
    pub fn parse(s: &str) -> Option<ViewKind> {
        let s = s.trim().to_ascii_lowercase();
        let s = match s.as_str() {
            "perspective" | "3d" | "p" => "persp",
            x => x,
        };
        ViewKind::ALL.into_iter().find(|k| k.key() == s)
    }
    /// The action that shows this view.
    pub fn action(self) -> &'static str {
        match self {
            ViewKind::Perspective => "view.persp",
            ViewKind::User => "view.user",
            ViewKind::Front => "view.front",
            ViewKind::Back => "view.back",
            ViewKind::Left => "view.left",
            ViewKind::Right => "view.right",
            ViewKind::Top => "view.top",
            ViewKind::Bottom => "view.bottom",
            ViewKind::Uv => "view.uv",
        }
    }
    pub fn ortho(self) -> bool {
        self != ViewKind::Perspective
    }
    /// A 3D view (every kind but the UV editor).
    pub fn is_3d(self) -> bool {
        self != ViewKind::Uv
    }
    /// (forward, screen up) of the fixed orthographic views in display space.
    pub fn basis(self) -> Option<(Vec3, Vec3)> {
        match self {
            ViewKind::Front => Some((Vec3::Z, Vec3::Y)),
            ViewKind::Back => Some((-Vec3::Z, Vec3::Y)),
            ViewKind::Left => Some((Vec3::X, Vec3::Y)),
            ViewKind::Right => Some((-Vec3::X, Vec3::Y)),
            ViewKind::Top => Some((-Vec3::Y, -Vec3::Z)),
            ViewKind::Bottom => Some((Vec3::Y, -Vec3::Z)),
            ViewKind::User | ViewKind::Perspective | ViewKind::Uv => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shading {
    Wire,
    Solid,
    Textured,
}

impl Shading {
    pub const ALL: [Shading; 3] = [Shading::Wire, Shading::Solid, Shading::Textured];
    pub fn label(self) -> &'static str {
        match self {
            Shading::Wire => "Wire",
            Shading::Solid => "Solid",
            Shading::Textured => "Tex",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Shading::Wire => "wire",
            Shading::Solid => "solid",
            Shading::Textured => "textured",
        }
    }
    pub fn parse(s: &str) -> Option<Shading> {
        match s.trim().to_ascii_lowercase().as_str() {
            "wire" | "wireframe" | "w" => Some(Shading::Wire),
            "solid" | "s" => Some(Shading::Solid),
            "textured" | "tex" | "t" => Some(Shading::Textured),
            _ => None,
        }
    }
}

pub struct Pane {
    pub kind: ViewKind,
    pub cam: Camera,
    pub shading: Shading,
    pub grid: bool,
    /// header (split layout only) and image rects of the last frame
    pub header: Rect,
    pub rect: Rect,
    /// frame the scene the next time this pane is drawn (after a load)
    pub needs_frame: bool,
    /// camera changed: redraw this pane only
    pub dirty: bool,
    pub renders: u64,
    pub last_ms: f64,
    /// world box (display space) this pane showed before a layout change; re-fitted
    /// into the pane's new rectangle on the next layout pass
    pub keep: Option<(Vec3, Vec3)>,
    /// (pane size, camera dist, target) right after an automatic Frame all; when the
    /// pane's size changes and the camera is still exactly that, the frame is redone (the
    /// toolbars wrapping on a narrow window shrink the panes one frame after the load)
    /// And the parts of the pane its bars cover (left, top, right, bottom): they are
    /// measured one frame after a load, so a car opened as if there were none.
    pub auto: Option<(Vec2, f32, Vec3, [f32; 4])>,
}

impl Pane {
    fn new(kind: ViewKind, shading: Shading) -> Pane {
        let mut p = Pane { kind, cam: Camera::default(), shading, grid: true, header: Rect::NOTHING, rect: Rect::NOTHING, needs_frame: true, dirty: true, renders: 0, last_ms: 0.0, keep: None, auto: None };
        set_kind(&mut p, kind);
        p
    }
}

/// Saved in `<config dir>/view_settings.json`.
#[derive(Serialize, Deserialize, Default)]
struct ViewSettings {
    quad: bool,
    #[serde(default)]
    pair: bool,
    views: Vec<String>,
    shading: Vec<String>,
    grid: Vec<bool>,
    split: [f32; 2],
    /// files of older builds have only the four fields above
    #[serde(default)]
    tree: Option<ViewTree>,
    #[serde(default)]
    floats: Vec<Float>,
    active: usize,
    /// the view in a window of its own; the fields above are what the main window shows
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<crate::view_window::Saved>,
}

/// The arrangement of a file: its tree, or what `pair` and `split` of an older build mean.
pub fn tree_from(tree: Option<ViewTree>, pair: bool, split: [f32; 2]) -> ViewTree {
    let old = if pair { ViewTree::row(split[0], PAIR[0], PAIR[1]) } else { ViewTree::cross(split) };
    tree.and_then(ViewTree::checked).or(old.checked()).unwrap_or(ViewTree::cross([0.5, 0.5]))
}

/// The divider positions an older build reads (the outermost split).
fn old_split(t: &ViewTree) -> [f32; 2] {
    match t {
        ViewTree::Cross { at, .. } => *at,
        ViewTree::Row { at, .. } => [*at, 0.5],
        ViewTree::Col { at, .. } => [0.5, *at],
        ViewTree::Pane(_) => [0.5, 0.5],
    }
}

pub struct Views {
    /// always [`PANES`] of them; the tree says which are shown, the last is the one of the second window
    pub panes: Vec<Pane>,
    /// the split is shown (false = the active pane fills the viewport)
    pub quad: bool,
    /// how the split is arranged (was: four panes, or two side by side)
    pub tree: ViewTree,
    /// views floating over the split (hidden while one view is maximised)
    pub floats: Vec<Float>,
    pub active: usize,
    /// pane whose camera is in `State::cam` right now
    pub loaded: usize,
    /// pane holding the pointer while a button is down
    pub captured: Option<usize>,
    /// "Frame all / selected in all views" requests
    pub frame_all_views: bool,
    pub frame_sel_views: bool,
    /// room kept free above the split. Nothing needs it since round 190: the strip has a place of its own
    pub toolbar_h: f32,
    /// round 190: what the tool strip shows, and whether its "more" panel is open
    pub strip: crate::strip::Plan,
    pub strip_more: bool,
    save_to: Option<std::path::PathBuf>,
    pub log: Vec<String>,
    /// one-shot status hint already shown for a refused orbit drag
    orbit_hint: bool,
    /// CPU ms spent rendering panes since the bench last read it
    pub frame_render_ms: f64,
    /// pane under the pointer last frame (hover activates on entering a pane)
    last_over: Option<usize>,
    /// the pane showed a perspective view before its fixed one
    from_persp: [bool; PANES],
    /// this frame's click is a plain select, no tool waited for it
    pub click_free: bool,
    /// the view in a window of its own
    pub own: crate::view_window::Own,
}

/// The two panes side by side (the 3D view left, the UV editor right).
pub fn pair_tree() -> ViewTree {
    ViewTree::row(0.5, PAIR[0], PAIR[1])
}

impl Views {
    /// Exactly the two panes of [`PAIR`] side by side.
    pub fn is_pair(&self) -> bool {
        self.tree.panes() == PAIR
    }
    /// The first pane that is not on screen (for a split or a floating view).
    pub fn free_pane(&self) -> Option<usize> {
        let used = self.shown();
        (0..MAX_PANES).find(|i| !used.contains(i))
    }
    /// Panes of the split, then the floating ones.
    pub fn shown(&self) -> Vec<usize> {
        let mut v = self.tree.panes();
        v.extend(self.floats.iter().map(|f| f.pane));
        v
    }
    pub fn is_float(&self, i: usize) -> bool {
        self.quad && self.floats.iter().any(|f| f.pane == i)
    }
}

impl Default for Views {
    fn default() -> Self {
        let mut panes = vec![Pane::new(ViewKind::Front, Shading::Wire), Pane::new(ViewKind::Left, Shading::Wire), Pane::new(ViewKind::Top, Shading::Wire)];
        panes.resize_with(PANES, || Pane::new(ViewKind::Perspective, Shading::Textured));
        Views {
            panes,
            quad: false,
            tree: ViewTree::cross([0.5, 0.5]),
            floats: vec![],
            active: 3,
            loaded: 3,
            captured: None,
            frame_all_views: false,
            frame_sel_views: false,
            toolbar_h: 0.0,
            strip: Default::default(),
            strip_more: false,
            save_to: None,
            log: Vec::new(),
            orbit_hint: false,
            frame_render_ms: 0.0,
            last_over: None,
            from_persp: [false; PANES],
            click_free: false,
            own: Default::default(),
        }
    }
}

/// Switch a pane's view; the camera keeps its target and zoom (same scale at the target).
pub fn set_kind(p: &mut Pane, kind: ViewKind) {
    let fwd = p.cam.forward();
    if kind == ViewKind::Uv {
        // the UV editor has its own 2D view; the 3D camera waits for the way back
        p.kind = kind;
        p.dirty = true;
        return;
    }
    p.kind = kind;
    p.cam.ortho = kind.ortho();
    p.cam.basis = kind.basis();
    if kind == ViewKind::User || kind == ViewKind::Perspective {
        // keep looking the same way (yaw / pitch from the previous direction)
        let to_eye = -fwd;
        p.cam.pitch = to_eye.y.clamp(-1.0, 1.0).asin().clamp(-1.55, 1.55);
        if to_eye.x.abs() + to_eye.z.abs() > 1e-4 {
            p.cam.yaw = to_eye.x.atan2(to_eye.z);
        }
    }
    p.dirty = true;
}

// ------------------------------------------------------------------------------ settings

fn settings_path() -> std::path::PathBuf {
    upfit_export::game::config_dir().join("view_settings.json")
}

/// The view arrangement of a workspace, and back.
pub fn to_layout(st: &mut State) -> crate::layout::ViewsLayout {
    store(st);
    as_kept(st)
}

/// The same from the views alone, before anything was drawn.
pub fn as_kept(st: &State) -> crate::layout::ViewsLayout {
    let v = &st.views;
    // a workspace has the view of the second window in its place
    let (a, active, into) = crate::view_window::docked(v);
    let panes: Vec<&Pane> = (0..MAX_PANES).map(|i| &v.panes[if into == Some(i) { WINDOW } else { i }]).collect();
    crate::layout::ViewsLayout {
        quad: a.quad,
        pair: a.tree.panes() == PAIR,
        views: panes.iter().map(|p| p.kind.key().to_string()).collect(),
        shading: panes.iter().map(|p| p.shading.key().to_string()).collect(),
        grid: panes.iter().map(|p| p.grid).collect(),
        split: old_split(&a.tree),
        tree: Some(a.tree),
        floats: a.floats,
        active,
    }
}

pub fn from_layout(st: &mut State, l: &crate::layout::ViewsLayout) {
    store(st);
    crate::view_window::forget(st);
    for (i, p) in st.views.panes.iter_mut().enumerate().take(MAX_PANES) {
        if let Some(k) = l.views.get(i).and_then(|x| ViewKind::parse(x)).filter(|k| *k != p.kind) {
            set_kind(p, k);
            p.needs_frame = true;
        }
        if let Some(s) = l.shading.get(i).and_then(|x| Shading::parse(x)) {
            p.shading = s;
        }
        p.grid = l.grid.get(i).copied().unwrap_or(true);
        p.dirty = true;
        p.keep = None;
    }
    st.views.quad = l.quad;
    st.views.tree = tree_from(l.tree.clone(), l.pair, l.split);
    st.views.floats = crate::viewtree::checked_floats(&l.floats, &st.views.tree);
    let shown = st.views.shown();
    st.views.active = if shown.contains(&l.active) { l.active } else { shown[0] };
    st.views.last_over = None;
    if !st.ws.layout.view_rows {
        st.views.toolbar_h = 0.0;
    }
    let i = st.views.active;
    st.views.loaded = i;
    st.cam = st.views.panes[i].cam;
    st.grid = st.views.panes[i].grid;
    st.textures_on = st.views.panes[i].shading == Shading::Textured;
    // every view shows the whole car in its new size
    st.views.frame_all_views = st.scene.is_some();
    save(st);
}

/// Load the saved views once at start-up (scripted runs only with `UPFIT_CONFIG_DIR`).
pub fn init(st: &mut State) {
    let scripted = st.args.window_shot.is_some() || st.args.screenshot.is_some() || !st.args.ui_script.is_empty() || st.args.bench.is_some();
    let own_dir = std::env::var_os("UPFIT_CONFIG_DIR").is_some();
    if !scripted || own_dir {
        let path = settings_path();
        if let Some(s) = crate::settings_file::read(&path, "Your view settings", settings_of(st)) {
            let v = &mut st.views;
            v.quad = s.quad;
            for (i, p) in v.panes.iter_mut().enumerate().take(MAX_PANES) {
                if let Some(k) = s.views.get(i).and_then(|x| ViewKind::parse(x)) {
                    set_kind(p, k);
                }
                if let Some(sh) = s.shading.get(i).and_then(|x| Shading::parse(x)) {
                    p.shading = sh;
                }
                if let Some(g) = s.grid.get(i) {
                    p.grid = *g;
                }
            }
            v.tree = tree_from(s.tree, s.pair, s.split);
            v.floats = crate::viewtree::checked_floats(&s.floats, &v.tree);
            v.active = s.active.min(MAX_PANES - 1);
            crate::view_window::restore(v, s.window);
            v.log.push(format!("loaded view settings from {}", path.display()));
        }
        st.views.save_to = Some(path);
    }
}

/// `--layout / --views / --shading / --active-view / --maximise`, after the workspace is set.
pub fn apply_args(st: &mut State) {
    let a = st.args.clone();
    if let Some(l) = a.layout.as_deref() {
        let l = l.to_ascii_lowercase();
        st.views.quad = matches!(l.as_str(), "quad" | "4" | "split" | "four" | "pair" | "2" | "side" | "uv");
        if matches!(l.as_str(), "pair" | "2" | "side" | "uv") {
            st.views.tree = pair_tree();
        } else if st.views.quad {
            st.views.tree = ViewTree::cross([0.5, 0.5]);
        }
        if l == "uv" {
            // the 3D view left, the UV editor right
            set_kind(&mut st.views.panes[PAIR[1]], ViewKind::Uv);
            st.views.active = PAIR[1];
        }
    }
    if let Some(vs) = a.views.as_deref() {
        for (i, k) in vs.split(',').enumerate().take(4) {
            match ViewKind::parse(k) {
                Some(k) => set_kind(&mut st.views.panes[i], k),
                None => st.views.log.push(format!("--views: unknown view {k:?}")),
            }
        }
    }
    if let Some(ss) = a.shading.as_deref() {
        for (i, s) in ss.split(',').enumerate().take(4) {
            if let Some(s) = Shading::parse(s) {
                st.views.panes[i].shading = s;
            }
        }
    }
    if let Some(av) = a.active_view.as_deref() {
        let idx = av.trim().parse::<usize>().ok().filter(|i| *i < MAX_PANES).or_else(|| ViewKind::parse(av).and_then(|k| st.views.panes.iter().position(|p| p.kind == k)));
        match idx {
            Some(i) => st.views.active = i,
            None => st.views.log.push(format!("--active-view: no pane {av:?}")),
        }
    }
    if a.maximise {
        st.views.quad = false;
    }
    // the active pane's camera / grid / shading live in State between frames
    let i = st.views.active;
    st.views.loaded = i;
    st.cam = st.views.panes[i].cam;
    st.grid = st.views.panes[i].grid;
    if a.no_textures && st.views.panes[i].shading == Shading::Textured {
        st.views.panes[i].shading = Shading::Solid;
    }
    st.textures_on = st.views.panes[i].shading == Shading::Textured;
}

pub fn save(st: &mut State) {
    store(st);
    let Some(p) = st.views.save_to.clone() else { return };
    let s = settings_of(st);
    let msg = match crate::settings_file::write(&p, &s) {
        Ok(()) => format!("saved view settings to {}", p.display()),
        Err(e) => format!("could not save {}: {e}", p.display()),
    };
    st.views.log.push(msg);
}

fn settings_of(st: &State) -> ViewSettings {
    let v = &st.views;
    let panes = &v.panes[..MAX_PANES];
    ViewSettings {
        quad: v.quad,
        pair: v.is_pair(),
        views: panes.iter().map(|p| p.kind.key().to_string()).collect(),
        shading: panes.iter().map(|p| p.shading.key().to_string()).collect(),
        grid: panes.iter().map(|p| p.grid).collect(),
        split: old_split(&v.tree),
        tree: Some(v.tree.clone()),
        floats: v.floats.clone(),
        active: v.main_active(),
        window: crate::view_window::saved(v),
    }
}

// ------------------------------------------------------------------------------ pane swap

/// Write the State's camera fields back into the loaded pane.
pub fn store(st: &mut State) {
    let i = st.views.loaded;
    let p = &mut st.views.panes[i];
    p.cam = st.cam;
    p.grid = st.grid;
    if p.shading != Shading::Wire {
        p.shading = if st.textures_on { Shading::Textured } else { Shading::Solid };
    }
}

/// Make pane `i` the one whose camera / rect / grid / shading `State` holds.
pub fn load(st: &mut State, i: usize) {
    if st.views.loaded != i {
        store(st);
        st.views.loaded = i;
        let p = &st.views.panes[i];
        st.cam = p.cam;
        st.grid = p.grid;
        st.textures_on = p.shading == Shading::Textured;
    }
    let r = st.views.panes[i].rect;
    if r.is_positive() {
        st.viewport_rect = r;
    }
}

/// Make pane `i` active (its camera stays in State between frames).
pub fn activate(st: &mut State, i: usize) {
    if st.views.active != i {
        if i == WINDOW {
            st.views.own.main = st.views.active;
        }
        st.views.active = i;
        load(st, i);
    }
}

/// Wireframe shading of the loaded pane.
pub fn wire_loaded(st: &State) -> bool {
    st.views.panes[st.views.loaded].shading == Shading::Wire
}

/// The panes of the window being drawn: the main one, or the view's own.
pub fn visible(st: &State) -> Vec<usize> {
    if st.views.own.drawing { vec![WINDOW] } else { main_visible(st) }
}

pub fn main_visible(st: &State) -> Vec<usize> {
    if st.views.quad {
        st.views.shown()
    } else {
        vec![st.views.main_active()]
    }
}

/// The two panes of the side-by-side layout (left, right): the Perspective pane
/// and the top-right pane (the UV editor after Edit UV).
pub const PAIR: [usize; 2] = [3, 1];

/// Every pane frames the scene the next time it is drawn (a file was opened).
pub fn on_scene_loaded(st: &mut State) {
    let (c, r) = st.scene.as_ref().map(|s| ((s.min + s.max) * 0.5, ((s.max - s.min).length() * 0.5).max(1e-4))).unwrap_or((Vec3::ZERO, 1.0));
    for p in st.views.panes.iter_mut() {
        let kind = p.kind;
        p.cam = Camera::default();
        set_kind(p, kind);
        p.cam.center = c;
        p.cam.radius = r;
        p.needs_frame = true;
        p.auto = None;
    }
    let i = st.views.loaded;
    st.cam = st.views.panes[i].cam;
}

// ------------------------------------------------------------------------------ layout

pub const HEADER_H: f32 = 22.0;
const GAP: f32 = 4.0;

/// The area of the split: `area` below a toolbar strip.
fn split_area(area: Rect, toolbar_h: f32) -> Rect {
    let top = (area.top() + toolbar_h).min(area.bottom() - 80.0);
    Rect::from_min_max(Pos2::new(area.left(), top), area.max)
}

/// Pane rects (header, image) for a viewport `area`: the split below a toolbar strip, or
/// the single pane filling `area` (its header bar is an overlay at the TOP, below
/// the toolbar rows, like the split's headers). Panes the tree does not show get no rect.
pub fn layout(area: Rect, quad: bool, tree: &ViewTree, toolbar_h: f32) -> [(Rect, Rect); MAX_PANES] {
    if !quad {
        return [(Rect::NOTHING, area); MAX_PANES];
    }
    let mut out = [(Rect::NOTHING, Rect::NOTHING); MAX_PANES];
    for (i, c) in tree.arrange(split_area(area, toolbar_h), GAP).0 {
        if c.is_positive() && i < MAX_PANES {
            let y = c.top() + HEADER_H;
            out[i] = (Rect::from_min_max(c.min, Pos2::new(c.right(), y)), Rect::from_min_max(Pos2::new(c.left(), y), c.max));
        }
    }
    out
}

/// Lay out the panes for this frame, handle the splitters, decide which pane gets the pointer
/// (the one it is over, or the one a drag started in) and make it active.
pub fn begin(st: &mut State, ui: &mut egui::Ui, area: Rect) {
    if st.views.own.drawing {
        return begin_window(st, ui, area);
    }
    let mut rects = layout(area, st.views.quad, &st.views.tree, st.views.toolbar_h);
    if st.views.quad {
        for f in &st.views.floats {
            let c = f.rect(split_area(area, st.views.toolbar_h));
            let y = c.top() + HEADER_H;
            rects[f.pane] = (Rect::from_min_max(c.min, Pos2::new(c.right(), y)), Rect::from_min_max(Pos2::new(c.left(), y), c.max));
        }
    }
    for (p, (h, r)) in st.views.panes.iter_mut().zip(rects) {
        if p.rect != r {
            p.dirty = true;
        }
        p.header = h;
        p.rect = r;
    }
    show_kept(st);
    if st.views.quad {
        splitters(st, ui, area);
    }
    let (hover, any_down) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.any_down()));
    let over = hover.and_then(|h| visible(st).into_iter().rev().find(|&i| st.views.panes[i].rect.contains(h) || (st.views.quad && st.views.panes[i].header.contains(h))));
    if !any_down {
        st.views.captured = None;
    } else if st.views.captured.is_none() {
        st.views.captured = over;
    }
    // modal pickers / popups own the pointer: keep the active pane while a menu is open. The
    // pane under the pointer becomes active when the pointer ENTERS it (or a button goes down
    // in it), so Tab / Shift+Tab can still pick another pane while the mouse rests
    let popup = egui::Popup::is_any_open(ui.ctx());
    let entered = over.filter(|o| Some(*o) != st.views.last_over);
    if !popup {
        st.views.last_over = over;
        if let Some(i) = st.views.captured.or(entered) {
            activate(st, i);
        }
    }
    if st.views.active != WINDOW && !visible(st).contains(&st.views.active) {
        let i = visible(st)[0];
        activate(st, i);
    }
    load(st, st.views.active);
}

/// The same for the view in its own window. The pointer in it makes it the active one.
fn begin_window(st: &mut State, ui: &egui::Ui, area: Rect) {
    let p = &mut st.views.panes[WINDOW];
    let y = area.top() + HEADER_H;
    let r = Rect::from_min_max(Pos2::new(area.left(), y), area.max);
    p.dirty |= p.rect != r;
    (p.header, p.rect) = (Rect::from_min_max(area.min, Pos2::new(area.right(), y)), r);
    show_kept(st);
    if ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| area.contains(h)) && !egui::Popup::is_any_open(ui.ctx()) {
        activate(st, WINDOW);
    }
    load(st, st.views.active);
}

/// After maximise / restore, show the same world area in the new pane size.
fn show_kept(st: &mut State) {
    for i in visible(st) {
        let Some((mn, mx)) = st.views.panes[i].keep else { continue };
        let r = st.views.panes[i].rect;
        if !r.is_positive() || !st.views.panes[i].kind.is_3d() {
            continue;
        }
        st.views.panes[i].keep = None;
        let insets = safe_insets(st, i);
        let cam = if st.views.loaded == i { &mut st.cam } else { &mut st.views.panes[i].cam };
        cam.frame_in(mn, mx, [r.width(), r.height()], insets, 1.0);
        st.views.panes[i].dirty = true;
    }
}

fn splitters(st: &mut State, ui: &mut egui::Ui, area: Rect) {
    let divs: Vec<Divider> = st.views.tree.arrange(split_area(area, st.views.toolbar_h), GAP).1;
    let (mut changed, mut stopped) = (false, false);
    for d in divs {
        let (l, v) = (d.line, d.vertical);
        ui.painter().rect_filled(l, CornerRadius::ZERO, BG_DARK());
        let grab = l.expand2(if v { Vec2::new(GAP * 0.5, 0.0) } else { Vec2::new(0.0, GAP * 0.5) });
        // scripts grab a divider at a quarter of its length, clear of the crossing one
        let at = if v { Pos2::new(l.center().x, l.top() + l.height() * 0.25) } else { Pos2::new(l.left() + l.width() * 0.25, l.center().y) };
        let hit = Rect::from_center_size(at, if v { Vec2::new(GAP * 2.0, 40.0) } else { Vec2::new(40.0, GAP * 2.0) });
        let n = if v { "splitter_v" } else { "splitter_h" };
        crate::ui_script::probe(&if d.node == 0 { n.to_string() } else { format!("{n}_{}", d.node) }, hit);
        let r = ui.interact(grab, egui::Id::unique(("upfit_split", d.node, v)), Sense::drag());
        let r = r.on_hover_cursor(if v { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
        if r.dragged() {
            let by = if v { r.drag_delta().x / d.area.width().max(1.0) } else { r.drag_delta().y / d.area.height().max(1.0) };
            st.views.tree.drag(d.node, v, by);
            changed = true;
        }
        stopped |= r.drag_stopped();
    }
    if changed {
        for p in st.views.panes.iter_mut() {
            p.dirty = true;
        }
    }
    if stopped {
        save(st);
    }
}

/// "Split top-level" of the ZModeler preset's View > Layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TopSplit {
    /// four panes cross
    Cross,
    /// one above the other
    Horizontal,
    /// side by side
    Vertical,
}

/// Arrange the views anew. The active view stays; the others follow in their old order.
pub fn split_top(st: &mut State, how: TopSplit) {
    store(st);
    remember_views(st);
    let act = st.views.active;
    let mut order = st.views.tree.panes();
    // a floating view keeps floating
    order.extend((0..MAX_PANES).filter(|i| !order.contains(i) && !st.views.floats.iter().any(|f| f.pane == *i)).collect::<Vec<_>>());
    let act = if order.contains(&act) { act } else { order[0] };
    st.views.tree = match how {
        TopSplit::Cross => {
            let mut four: Vec<usize> = order.iter().copied().take(4).collect();
            if !four.contains(&act) {
                four[3] = act;
            }
            // the classic places when it is the classic four
            if (0..4).all(|i| four.contains(&i)) {
                four = vec![0, 1, 2, 3];
            }
            ViewTree::cross_of([0.5, 0.5], [four[0], four[1], four[2], four[3]])
        }
        two => {
            let other = order.iter().copied().find(|i| *i != act).unwrap_or(0);
            if two == TopSplit::Vertical { ViewTree::row(0.5, other, act) } else { ViewTree::col(0.5, other, act) }
        }
    };
    st.views.quad = true;
    st.status = match how {
        TopSplit::Cross => "Four views",
        TopSplit::Horizontal => "Two views, one above the other",
        TopSplit::Vertical => "Two views side by side",
    }
    .into();
    st.views.panes.iter_mut().for_each(|p| p.dirty = true);
    save(st);
}

/// Split one pane in two; the new one shows the same thing until another view is picked.
pub fn split_pane(st: &mut State, i: usize, side_by_side: bool) {
    let i = if i == WINDOW { st.views.main_active() } else { i };
    if st.views.is_float(i) {
        st.status = "Split: a floating view cannot be split; split one of the docked views".into();
        return;
    }
    let Some(new) = st.views.free_pane().filter(|_| !st.views.quad || st.views.shown().len() < MAX_PANES) else {
        st.status = format!("Split: {MAX_PANES} views are the most that can be open");
        return;
    };
    store(st);
    remember_views(st);
    if !st.views.quad {
        // one large view: it becomes two
        st.views.tree = ViewTree::Pane(i);
        st.views.floats.retain(|f| f.pane != i);
        st.views.quad = true;
    }
    let new = if new == i { st.views.free_pane().unwrap_or(new) } else { new };
    st.views.tree.split(i, new, side_by_side);
    copy_view(st, i, new);
    st.status = format!("{} view split {}", st.views.panes[i].kind.label(), if side_by_side { "side by side" } else { "one above the other" });
    save(st);
}

/// A view of its own over the others. It is drawn inside the main window; `view_window`
/// has the one that gets a window of the system.
pub fn float_view(st: &mut State, i: usize) {
    let i = if i == WINDOW { st.views.main_active() } else { i };
    let Some(new) = st.views.free_pane().filter(|_| !st.views.quad || st.views.shown().len() < MAX_PANES) else {
        st.status = format!("Floating view: {MAX_PANES} views are the most that can be open");
        return;
    };
    store(st);
    if !st.views.quad {
        remember_views(st);
        st.views.tree = ViewTree::Pane(i);
        st.views.floats.retain(|f| f.pane != i);
        st.views.quad = true;
    }
    let new = if new == i { st.views.free_pane().unwrap_or(new) } else { new };
    let mut f = Float::new(new);
    // the next one does not cover the last one
    let n = st.views.floats.len() as f32;
    f.at[0] += 0.04 * n;
    f.at[1] += 0.05 * n;
    st.views.floats.push(f.fit());
    copy_view(st, i, new);
    // it shows the whole car, whatever the copied view was zoomed to
    (st.views.panes[new].keep, st.views.panes[new].needs_frame) = (None, true);
    st.views.panes[new].cam = Camera::default();
    let kind = st.views.panes[new].kind;
    set_kind(&mut st.views.panes[new], kind);
    activate(st, new);
    st.status = "Floating view: drag its header to move it, its corner to resize it".into();
    save(st);
}

/// Pane `new` shows what pane `i` shows.
pub fn copy_view(st: &mut State, i: usize, new: usize) {
    let (kind, shading, grid, cam, keep) = {
        let p = &st.views.panes[i];
        (p.kind, p.shading, p.grid, p.cam, (p.keep, p.auto))
    };
    let p = &mut st.views.panes[new];
    // two UV editors of one part make no sense: the new pane is a 3D view then
    set_kind(p, if kind.is_3d() { kind } else { ViewKind::Perspective });
    (p.shading, p.grid) = (shading, grid);
    if kind.is_3d() {
        (p.cam, (p.keep, p.auto), p.needs_frame) = (cam, keep, false);
    } else {
        p.needs_frame = true;
    }
    st.views.panes.iter_mut().for_each(|p| p.dirty = true);
}

/// Close a pane of the split; its neighbour takes the space.
pub fn close_pane(st: &mut State, i: usize) {
    if i == WINDOW {
        return crate::view_window::ask_back(st);
    }
    if st.views.is_float(i) {
        store(st);
        st.views.floats.retain(|f| f.pane != i);
        if st.views.active == i {
            activate(st, st.views.tree.panes()[0]);
        }
        st.status = "Floating view closed".into();
        one_left(st);
        save(st);
        return;
    }
    if !st.views.quad || st.views.tree.panes().len() < 2 {
        return;
    }
    store(st);
    remember_views(st);
    let t = std::mem::replace(&mut st.views.tree, ViewTree::Pane(i));
    st.views.tree = t.without(i).unwrap_or(ViewTree::Pane(i));
    let shown = st.views.tree.panes();
    if !shown.contains(&st.views.active) {
        activate(st, shown[0]);
    }
    one_left(st);
    st.views.panes.iter_mut().for_each(|p| p.dirty = true);
    st.status = "View closed".into();
    save(st);
}

/// One view left: the ordinary one-view layout, whose button brings the four back.
fn one_left(st: &mut State) {
    if st.views.shown().len() == 1 {
        st.views.quad = false;
        st.views.tree = ViewTree::cross([0.5, 0.5]);
    }
}

// ------------------------------------------------------------------------------ floating views

fn float_id(i: usize) -> egui::Id {
    egui::Id::unique(("upfit_float_view", i))
}

fn float_layer(i: usize) -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, float_id(i))
}

/// The layer of floating view `i`: an area above the split that takes the pointer, and the ui
/// its image and overlays are drawn with. Dragging the header moves it.
pub fn float_ui(st: &mut State, ui: &mut egui::Ui, area: Rect, i: usize) -> Option<egui::Ui> {
    if !st.views.is_float(i) {
        return None;
    }
    let (h, r) = (st.views.panes[i].header, st.views.panes[i].rect);
    let whole = Rect::from_min_max(h.min, r.max);
    egui::Area::new(float_id(i))
        .order(egui::Order::Middle)
        .fixed_pos(whole.min)
        .constrain(false)
        .fade_in(false)
        .show(ui.ctx(), |ui| {
            ui.allocate_rect(whole, Sense::hover());
            ui.painter().rect_filled(whole, CornerRadius::ZERO, BG_DARK());
        });
    let mut u = ui.new_child(egui::UiBuilder::new().layer_id(float_layer(i)).max_rect(whole).id_salt(("upfit_float_ui", i)));
    u.set_clip_rect(whole.expand(1.0).intersect(ui.clip_rect()));
    let drag = u.interact(h, float_id(i).with("move"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab);
    // a free spot of the header, for scripts
    crate::ui_script::probe(&format!("float_move_{i}"), Rect::from_center_size(Pos2::new(h.left() + h.width() * 0.68, h.center().y), Vec2::new(16.0, 16.0)));
    let d = drag.drag_delta();
    move_float(st, area, i, [d.x, d.y, 0.0, 0.0], drag.drag_stopped());
    Some(u)
}

/// The corner that resizes a floating view and its close button, above its image.
pub fn float_frame(st: &mut State, ui: &mut egui::Ui, area: Rect, i: usize) {
    let (h, r) = (st.views.panes[i].header, st.views.panes[i].rect);
    let grip = Rect::from_min_max(r.max - Vec2::splat(16.0), r.max);
    crate::ui_script::probe(&format!("float_size_{i}"), grip);
    let g = ui.interact(grip, float_id(i).with("size"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
    let c = if g.hovered() || g.dragged() { ACCENT() } else { TEXT_DIM() };
    for k in [4.0, 8.0, 12.0] {
        ui.painter().line_segment([Pos2::new(grip.right() - k, grip.bottom() - 2.0), Pos2::new(grip.right() - 2.0, grip.bottom() - k)], Stroke::new(1.0, c));
    }
    let d = g.drag_delta();
    move_float(st, area, i, [0.0, 0.0, d.x, d.y], g.drag_stopped());
    let x = Rect::from_center_size(Pos2::new(h.right() - 13.0, h.center().y), Vec2::new(20.0, 18.0));
    crate::ui_script::probe(&format!("float_close_{i}"), x);
    let b = ui.put(x, egui::Button::new(RichText::new("×").size(crate::theme::pt(13.0))));
    if crate::icons::tip(b, "view.close", None).clicked() {
        close_pane(st, i);
    }
}

fn move_float(st: &mut State, area: Rect, i: usize, by: [f32; 4], stopped: bool) {
    let a = split_area(area, st.views.toolbar_h).size().max(Vec2::splat(1.0));
    if by != [0.0; 4] {
        if let Some(f) = st.views.floats.iter_mut().find(|f| f.pane == i) {
            for k in 0..4 {
                f.at[k] += by[k] / if k % 2 == 0 { a.x } else { a.y };
            }
            // a resize stops at the edge instead of pushing the view away
            for k in 0..2 {
                if by[k + 2] != 0.0 {
                    f.at[k + 2] = f.at[k + 2].min(1.0 - f.at[k]);
                }
            }
            *f = f.fit();
        }
    }
    if stopped {
        save(st);
    }
}

// ------------------------------------------------------------------------------ actions

pub fn set_view(st: &mut State, i: usize, kind: ViewKind) {
    if i == WINDOW && !kind.is_3d() {
        st.status = "The UV Mapper stays in the main window".into();
        return;
    }
    store(st);
    if kind.basis().is_some() {
        if st.views.panes[i].kind.basis().is_none() {
            st.views.from_persp[i] = st.views.panes[i].kind == ViewKind::Perspective;
        }
    } else {
        st.views.from_persp[i] = false;
    }
    set_kind(&mut st.views.panes[i], kind);
    if st.views.loaded == i {
        st.cam = st.views.panes[i].cam;
    }
    st.status = format!("{} pane: {} view", pane_name(i), kind.label());
    save(st);
}

pub fn set_shading(st: &mut State, i: usize, s: Shading) {
    store(st);
    st.views.panes[i].shading = s;
    st.views.panes[i].dirty = true;
    if st.views.loaded == i {
        st.textures_on = s == Shading::Textured;
    }
    save(st);
}

pub fn toggle_grid(st: &mut State, i: usize) {
    store(st);
    st.views.panes[i].grid = !st.views.panes[i].grid;
    st.views.panes[i].dirty = true;
    if st.views.loaded == i {
        st.grid = st.views.panes[i].grid;
    }
    save(st);
}

/// Maximise pane `i` (one-pane layout) or restore the split when it is already maximised.
/// Every pane keeps showing what it showed (the free area's world rectangle is
/// re-fitted into the new pane size next frame), so a fitted car stays whole.
pub fn toggle_maximise(st: &mut State, i: usize) {
    if i == WINDOW {
        return crate::view_window::maximise(st);
    }
    store(st);
    remember_views(st);
    if st.views.quad {
        st.views.quad = false;
        activate(st, i);
        st.status = format!("{} view maximised ({} restores the four views)", st.views.panes[i].kind.label(), four_key());
    } else {
        st.views.quad = true;
        st.status = format!("Four views ({} maximises the active view)", four_key());
    }
    for p in st.views.panes.iter_mut() {
        p.dirty = true;
    }
    save(st);
}

fn four_key() -> String {
    let k = keys::label("view.maximise");
    if k.is_empty() { keys::label("view.quad") } else { k }
}

/// Points of pane `i`'s image covered by overlays: (left, top, right, bottom).
/// One pane (maximised): the editing toolbar rows and the view bar on top, the controls hint,
/// the stats block and the ortho read-outs at the bottom. Split / pair panes: their header
/// sits outside the image and the toolbar strip above the split, so nothing is reserved.
/// The strip's picker of the view: the icon of the view shown, its name in the tip and in the list.
pub fn strip_picker(st: &mut State, ui: &mut egui::Ui, i: usize, w: f32) {
    let kind = st.views.panes[i].kind;
    let r = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(3.0, 1.0);
            picker(st, ui, i, w - 6.0, "")
        })
        .inner;
    crate::icons::paint(ui.painter(), kind.action(), Pos2::new(r.left() + 12.0, r.center().y), 16.0, crate::theme::STRONG());
}

/// The strip's last group: what frames the model, and the way to several views.
pub fn strip_frames(st: &mut State, ui: &mut egui::Ui) {
    let i = st.views.main_active();
    if crate::strip::action(st, ui, "view.frame_all", "Frame all", false, &format!("fit_{i}")).clicked() {
        activate(st, i);
        fit_pane(st, i);
    }
    if crate::strip::action(st, ui, "view.frame_sel", "Frame selected", false, "frame_selected").clicked() {
        st.frame_sel_pending = true;
    }
    // the headers of a split have a "max" button of their own
    let back = if st.views.quad { "One view".to_string() } else { format!("{} views", st.views.tree.panes().len()) };
    let r = crate::strip::action(st, ui, "view.quad", &back, st.views.quad, "strip_views");
    if !st.views.quad {
        crate::ui_script::probe_in(ui, &format!("max_{i}"), r.rect);
        crate::ui_script::probe_in(ui, "layout_quad", r.rect);
    }
    if r.clicked() {
        toggle_maximise(st, i);
    }
}

pub fn safe_insets(st: &State, i: usize) -> [f32; 4] {
    let p = &st.views.panes[i];
    let ortho = p.kind.ortho() && p.kind.is_3d();
    if st.views.quad || i == WINDOW {
        // small split panes still carry the ruler / axis read-out along their bottom
        // (ortho) and the axis tripod in the corner: Fit keeps the model above them
        if !p.kind.is_3d() {
            return [0.0; 4];
        }
        let h = p.rect.height();
        let b: f32 = if ortho { 40.0 } else { 26.0 };
        return [4.0, 4.0, 4.0, b.min(h * 0.3)];
    }
    [0.0, if st.ws.layout.view_rows || st.ws.layout.header { 0.0 } else { st.views.toolbar_h + 30.0 }, 0.0, if ortho { 64.0 } else { 42.0 }]
}

/// The free part of pane `i` (its rect minus [`safe_insets`]).
pub fn free_rect(st: &State, i: usize) -> Rect {
    let r = st.views.panes[i].rect;
    let s = safe_insets(st, i);
    Rect::from_min_max(Pos2::new(r.left() + s[0], r.top() + s[1]), Pos2::new(r.right() - s[2], r.bottom() - s[3]))
}

/// Before a layout change, remember for every visible 3D pane the world rectangle
/// its free area shows (at the target's depth), so [`begin`] can show the same area again.
pub fn remember_views(st: &mut State) {
    for i in visible(st) {
        let p = &st.views.panes[i];
        let r = p.rect;
        if !r.is_positive() || !p.kind.is_3d() {
            continue;
        }
        let cam = if st.views.loaded == i { st.cam } else { p.cam };
        // a view that shows the whole car is framed anew in its new size (see `auto`);
        // fitting its old picture into every new shape made the car smaller with each split
        if p.auto.is_some_and(|(_, d, t, _)| d == cam.dist && t == cam.target) {
            continue;
        }
        let f = free_rect(st, i);
        let f = if f.is_positive() { f } else { r };
        let hh = cam.half_height();
        let hw = hh * r.width() / r.height().max(1.0);
        let nx = |x: f32| (x - r.left()) / r.width() * 2.0 - 1.0;
        let ny = |y: f32| 1.0 - (y - r.top()) / r.height() * 2.0;
        let (right, up) = cam.right_up();
        let c = cam.target + right * hw * (nx(f.left()) + nx(f.right())) * 0.5 + up * hh * (ny(f.top()) + ny(f.bottom())) * 0.5;
        let ex = right * hw * (nx(f.right()) - nx(f.left())) * 0.5;
        let ey = up * hh * (ny(f.top()) - ny(f.bottom())) * 0.5;
        let a = c - ex - ey;
        let b = c + ex + ey;
        st.views.panes[i].keep = Some((a.min(b), a.max(b)));
    }
}

/// Bounds of the visible draws (what Fit frames), display space.
pub fn scene_bounds(st: &State) -> Option<(Vec3, Vec3)> {
    let s = st.scene.as_ref()?;
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for d in &s.draws {
        if st.vis.get(d.node).copied().unwrap_or(true) {
            mn = mn.min(d.min);
            mx = mx.max(d.max);
        }
    }
    (mn.x <= mx.x).then_some((mn, mx))
}

/// Projected screen rectangle of a world box in pane `i` (all 8 corners).
pub fn projected_box(st: &State, i: usize, mn: Vec3, mx: Vec3) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    for k in 0..8 {
        let p = Vec3::new(if k & 1 == 0 { mn.x } else { mx.x }, if k & 2 == 0 { mn.y } else { mx.y }, if k & 4 == 0 { mn.z } else { mx.z });
        let q = project(st, i, p)?;
        out = Some(out.map_or(Rect::from_min_max(q, q), |r| r.union(Rect::from_min_max(q, q))));
    }
    out
}

/// A point of pane `i` where a click meets `node` (its faces of `material`): the ray a
/// click casts is tried on a grid over the part, and the hit with the most hits around it wins, so the
/// point is well inside the visible area. `None` = nothing of it can be clicked in this view.
pub fn part_point(st: &State, i: usize, node: &str, material: Option<&str>) -> Option<Pos2> {
    const N: usize = 40;
    let s = st.scene.as_ref()?;
    let wanted = |d: &crate::scene::Draw| s.nodes[d.node].name == node && material.is_none_or(|m| s.materials[d.material].name == m);
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for d in s.draws.iter().filter(|d| wanted(d)) {
        mn = mn.min(d.min);
        mx = mx.max(d.max);
    }
    if mn.x > mx.x {
        return None;
    }
    let r = st.views.panes[i].rect;
    let area = projected_box(st, i, mn, mx)?.intersect(free_rect(st, i));
    if !area.is_positive() {
        return None;
    }
    let cam = if st.views.loaded == i { st.cam } else { st.views.panes[i].cam };
    let mask = crate::disable::pick_mask(st);
    let at = |x: usize, y: usize| Pos2::new(area.left() + (x as f32 + 0.5) / N as f32 * area.width(), area.top() + (y as f32 + 0.5) / N as f32 * area.height());
    let hit: Vec<bool> = (0..N * N)
        .map(|k| {
            let p = at(k % N, k / N);
            let (o, d) = cam.ray((p.x - r.left()) / r.width() * 2.0 - 1.0, 1.0 - (p.y - r.top()) / r.height() * 2.0, r.width() / r.height().max(1.0));
            s.pick_face(o, d, &mask).is_some_and(|(di, ..)| wanted(&s.draws[di]))
        })
        .collect();
    let around = |k: usize| {
        let (x, y) = (k % N, k / N);
        (y.saturating_sub(3)..(y + 4).min(N)).flat_map(|b| (x.saturating_sub(3)..(x + 4).min(N)).map(move |a| b * N + a)).filter(|&j| hit[j]).count()
    };
    (0..N * N).filter(|&k| hit[k]).max_by_key(|&k| around(k)).map(|k| at(k % N, k / N))
}

/// For each visible 3D pane, the projected scene box against the pane's free area
/// ("inside" = the whole car is visible, nothing under the toolbars / read-outs).
pub fn fit_check(st: &State) -> String {
    let Some((mn, mx)) = scene_bounds(st) else { return "fit: -".into() };
    let mut parts = vec![];
    for i in visible(st) {
        if !st.views.panes[i].kind.is_3d() || !st.views.panes[i].rect.is_positive() {
            continue;
        }
        let f = free_rect(st, i);
        let Some(b) = projected_box(st, i, mn, mx) else { continue };
        let inside = f.expand(0.5).contains_rect(b);
        let fill = (b.width() / f.width()).max(b.height() / f.height());
        parts.push(format!(
            "{i}:{} box ({:.0},{:.0})-({:.0},{:.0}) free ({:.0},{:.0})-({:.0},{:.0}) inside {} fill {:.0}%",
            st.views.panes[i].kind.key(),
            b.left(),
            b.top(),
            b.right(),
            b.bottom(),
            f.left(),
            f.top(),
            f.right(),
            f.bottom(),
            if inside { "yes" } else { "NO" },
            fill * 100.0
        ));
    }
    format!("fit: {}", parts.join(" | "))
}

/// Perspective <-> orthographic for the active pane (ZModeler's P).
pub fn toggle_perspective(st: &mut State) {
    let i = st.views.active;
    let k = if st.views.panes[i].kind == ViewKind::Perspective { ViewKind::User } else { ViewKind::Perspective };
    set_view(st, i, k);
}

fn pane_name(i: usize) -> String {
    match i {
        WINDOW => "Own window".into(),
        0..=3 => ["Top-left", "Top-right", "Bottom-left", "Bottom-right"][i].into(),
        _ => format!("View {}", i + 1),
    }
}

/// A drag tried to orbit a fixed orthographic view: refuse with a hint (once per drag).
pub fn orbit_refused(st: &mut State) {
    if !st.views.orbit_hint {
        st.views.orbit_hint = true;
        let k = st.views.panes[st.views.active].kind.label();
        st.status = format!("{k} is a fixed orthographic view: it does not orbit. Pan = RMB / Shift+MMB, zoom = wheel. To orbit pick User or Perspective in the view menu (or press P).");
    }
}

/// As in Blender: an orbit drag in a fixed view turns it into a free one looking the same
/// way: back to perspective when the view came from there, else a free orthographic view.
pub fn leave_fixed(st: &mut State, i: usize) {
    let to = if st.views.from_persp[i] { ViewKind::Perspective } else { ViewKind::User };
    set_view(st, i, to);
}

pub fn orbit_drag_ended(st: &mut State) {
    st.views.orbit_hint = false;
}

/// View shortcuts (call before the other keyboard handlers: Alt+letter must not also reach
/// the plain-letter tool keys). Bindings:
/// Alt+F/K/L/R/T/B/U/P = Front/Back/Left/Right/Top/Bottom/User/Perspective for the active
/// pane, Alt+W = maximise / restore, Alt+1/2/3 = wire / solid / textured, G = grid of the
/// active pane, P = perspective <-> orthographic, Shift+F / Shift+Home = frame selected / all
/// in every view, Tab / Shift+Tab = next / previous active pane (split only).
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || st.scene.is_none() {
        return;
    }
    let i = st.views.active;
    let mut kind = None;
    let (mut maxi, mut shade, mut grid, mut persp, mut fs, mut fa) = (false, None, false, false, false, false);
    let mut cycle = 0usize;
    ctx.input_mut(|inp| {
        for k in ViewKind::ALL {
            if keys::take(inp, k.action()) {
                kind = Some(k);
            }
        }
        maxi = keys::take(inp, "view.maximise");
        for (key, s) in [("view.wire", Shading::Wire), ("view.solid", Shading::Solid), ("view.textured", Shading::Textured)] {
            if keys::take(inp, key) {
                shade = Some(s);
            }
        }
        // G / P belong to the UV editor's tools while it is the active pane
        let uv = st.views.panes[i].kind == ViewKind::Uv;
        grid = !uv && keys::take(inp, "view.grid");
        persp = !uv && keys::take(inp, "view.persp_toggle");
        fs = keys::take(inp, "view.frame_sel_views");
        fa = keys::take(inp, "view.frame_all_views");
        // ZModeler's F6 / Shift+F6 "switch active view" (F5-F7 are the axis-only locks here)
        if st.views.quad {
            if keys::take(inp, "view.next") {
                cycle = 1;
            } else if keys::take(inp, "view.prev") {
                cycle = 3;
            }
        }
    });
    if cycle != 0 {
        let vis = visible(st);
        let k = vis.iter().position(|&v| v == i).unwrap_or(0);
        let n = vis[(k + if cycle == 1 { 1 } else { vis.len() - 1 }) % vis.len()];
        activate(st, n);
        st.status = format!("Active view: {} ({} of {})", st.views.panes[n].kind.label(), vis.iter().position(|v| *v == n).unwrap_or(0) + 1, vis.len());
        return;
    }
    if let Some(k) = kind {
        set_view(st, i, k);
    }
    if maxi {
        toggle_maximise(st, i);
    }
    if let Some(s) = shade {
        set_shading(st, i, s);
    }
    if grid {
        toggle_grid(st, i);
    }
    if persp {
        toggle_perspective(st);
    }
    if fs {
        st.views.frame_sel_views = true;
    }
    if fa {
        st.views.frame_all_views = true;
    }
}

// ------------------------------------------------------------------------------ grid

/// Orthographic grid of a pane: minor spacing (a power of ten at least 8 px apart), the
/// view-plane axes, the plane origin (just behind the model), the grid square's (u, v) centre
/// and half size.
pub fn ortho_grid(cam: &Camera, rect: Rect, min: Vec3, max: Vec3) -> (f32, (Vec3, Vec3, Vec3), [f32; 2], f32) {
    let wpp = cam.world_per_px(0.0, rect.height());
    let s = grid_spacing(wpp);
    let (u, v) = cam.right_up();
    let f = cam.forward();
    let c = (min + max) * 0.5;
    let r = ((max - min).length() * 0.5).max(1e-3);
    let origin = f * (c.dot(f) + r * 1.02);
    let hh = cam.half_height();
    let hw = hh * rect.width() / rect.height().max(1.0);
    (s, (u, v, origin), [cam.target.dot(u), cam.target.dot(v)], hw.max(hh) * 1.6)
}

/// Smallest power of ten whose lines are at least 8 px apart.
pub fn grid_spacing(world_per_px: f32) -> f32 {
    10f32.powf((world_per_px.max(1e-7) * 8.0).log10().ceil())
}

/// "5 cm", "1 m", "0.5 mm"
pub fn fmt_len(m: f32) -> String {
    if m >= 1.0 {
        format!("{} m", trim(m))
    } else if m >= 0.01 {
        format!("{} cm", trim(m * 100.0))
    } else {
        format!("{} mm", trim(m * 1000.0))
    }
}

fn trim(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Longest 1-2-5 length that fits in `max_px` at `wpp`.
pub fn scale_bar(wpp: f32, max_px: f32) -> f32 {
    let mut best = grid_spacing(wpp) / 10.0;
    let mut e = best.log10().floor() as i32 - 1;
    for _ in 0..12 {
        for m in [1.0f32, 2.0, 5.0] {
            let l = m * 10f32.powi(e);
            if l / wpp <= max_px {
                best = best.max(l);
            }
        }
        e += 1;
    }
    best
}

// ------------------------------------------------------------------------------ painting

/// Pane header (split layout): view menu, shading, grid, frame, maximise.
pub fn header_ui(st: &mut State, ui: &mut egui::Ui, i: usize) {
    let h = st.views.panes[i].header;
    if !h.is_positive() {
        return;
    }
    let active = st.views.active == i;
    ui.painter().rect_filled(h, CornerRadius::ZERO, if active { if crate::theme::depth() { BG() } else { crate::theme::fit(Color32::from_rgb(0x1A, 0x22, 0x31)) } } else { BG_DARK() });
    let mut inner = h.shrink2(Vec2::new(4.0, 1.0));
    if st.views.is_float(i) {
        inner.max.x -= 26.0; // its close button
    }
    let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    cui.set_clip_rect(h);
    bar_contents(st, &mut cui, i, false);
}

/// The view controls: used by the split headers and by the one-pane layout's bar.
pub fn bar_contents(st: &mut State, ui: &mut egui::Ui, i: usize, single: bool) {
    if !bar_left(st, ui, i, single) {
        return;
    }
    let labels = Labels::parse(&st.ws.layout.labels);
    // right-aligned: fit + maximise
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if i == WINDOW {
            // this view has a window to maximise; the button is the way back
            let r = seg(ui, Labels::Text, false, "Bring back", crate::view_window::COMMAND);
            crate::ui_script::probe("window_back", r.rect);
            if crate::icons::tip(r, crate::view_window::COMMAND, None).clicked() {
                crate::view_window::ask_back(st);
            }
            fit_button(st, ui, i, labels);
            return;
        }
        let back = format!("{} views", st.views.tree.panes().len());
        // the way back to the split says how many views it brings
        let r = if single { seg(ui, if labels.icons() { Labels::Both } else { labels }, false, &back, "view.quad") } else { seg(ui, labels, false, "Max", "view.maximise") };
        crate::ui_script::probe(&format!("max_{i}"), r.rect);
        if single {
            crate::ui_script::probe("layout_quad", r.rect);
        }
        if crate::icons::tip(r, "view.maximise", None).clicked() {
            toggle_maximise(st, i);
        }
        fit_button(st, ui, i, labels);
    });
}

fn fit_button(st: &mut State, ui: &mut egui::Ui, i: usize, labels: Labels) {
    let r = seg(ui, labels, false, "Fit", "view.frame_all");
    crate::ui_script::probe(&format!("fit_{i}"), r.rect);
    if crate::icons::tip(r, "view.frame_all", None).clicked() {
        activate(st, i);
        fit_pane(st, i);
    }
}

/// The list of views of pane `i`, opened by a box that shows `text`.
fn picker(st: &mut State, ui: &mut egui::Ui, i: usize, width: f32, text: &str) -> Rect {
    let kind = st.views.panes[i].kind;
    let icons = Labels::parse(&st.ws.layout.labels).icons();
    let mut pick = None;
    let cb = egui::ComboBox::from_id_salt(("upfit_view_menu", i))
        .selected_text(RichText::new(text).size(crate::theme::pt(11.5)).strong().color(crate::theme::STRONG()))
        .width(width)
        .height(320.0)
        .show_ui(ui, |ui| {
            ui.set_min_width(150.0);
            for k in ViewKind::ALL.into_iter().filter(|k| i != WINDOW || k.is_3d()) {
                // name left, shortcut right-aligned (a proportional font: no padding by spaces)
                let r = ui
                    .horizontal(|ui| {
                        if icons {
                            crate::icons::show(ui, k.action(), 16.0, if k == kind { crate::theme::LINK() } else { TEXT() });
                        }
                        let r = ui.selectable_label(k == kind, RichText::new(k.label()).size(crate::theme::pt(11.5)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(keys::label(k.action())).size(crate::theme::pt(11.0)).color(TEXT_DIM())));
                        r
                    })
                    .inner;
                let r = crate::icons::tip(r, k.action(), None);
                crate::ui_script::probe(&format!("view_item_{i}_{}", k.key()), r.rect);
                if r.clicked() {
                    pick = Some(k);
                }
            }
        });
    crate::ui_script::probe_in(ui, &format!("view_menu_{i}"), cb.response.rect);
    if st.views.active == i && !st.views.quad {
        crate::ui_script::probe_in(ui, "view_menu", cb.response.rect);
    }
    let r = cb.response.rect;
    crate::icons::tip_text(cb.response, kind.label(), "Chooses what this pane shows.", None);
    if let Some(k) = pick {
        set_view(st, i, k);
        activate(st, i);
    }
    r
}

/// View menu, shading, grid and reference images. False when a narrow header folded them into a menu.
fn bar_left(st: &mut State, ui: &mut egui::Ui, i: usize, single: bool) -> bool {
    ui.spacing_mut().item_spacing.x = 3.0;
    ui.spacing_mut().button_padding = Vec2::new(5.0, 1.0);
    let kind = st.views.panes[i].kind;
    let labels = Labels::parse(&st.ws.layout.labels);
    // the picker always names the view; the icon stands before it
    if labels.icons() {
        crate::icons::show(ui, kind.action(), 16.0, crate::theme::STRONG());
    }
    picker(st, ui, i, if single { 96.0 } else { 84.0 }, kind.label());
    if !single && !st.views.is_float(i) && i != WINDOW {
        split_menu(st, ui, i);
    }
    // below ~330 px the header buttons no longer fit: fold them into a menu
    let room = match labels {
        Labels::Icons => 350.0,
        Labels::Both => 460.0,
        Labels::Text => 330.0,
    };
    let room = room + 90.0;
    let narrow = !single && st.views.panes[i].header.width() < room;
    let is_3d = st.views.panes[i].kind.is_3d();
    if narrow {
        // "…" (the "☰" glyph is not in the UI font)
        let r = ui.menu_button(RichText::new("…").size(crate::theme::pt(13.0)), |ui| {
            ui.set_min_width(170.0);
            // reference images
            if is_3d {
                let k = st.views.panes[i].kind;
                crate::refimage_ui::menu_items(st, ui, k);
                ui.separator();
            }
            if is_3d {
                let sh = st.views.panes[i].shading;
                for s in Shading::ALL {
                    let r = crate::menu::sel(ui, crate::view_menu::shade_id(s), sh == s, format!("{} shading", s.label()));
                    crate::ui_script::probe(&format!("shade_{i}_{}", s.key()), r.rect);
                    if r.clicked() {
                        set_shading(st, i, s);
                        activate(st, i);
                        ui.close();
                    }
                }
                let r = crate::menu::sel(ui, "view.grid", st.views.panes[i].grid, "Grid (G)");
                crate::ui_script::probe(&format!("grid_{i}"), r.rect);
                if r.clicked() {
                    toggle_grid(st, i);
                    ui.close();
                }
                ui.separator();
            }
            let r = crate::menu::btn(ui, "view.frame_all", "Fit (Home)");
            crate::ui_script::probe(&format!("fit_{i}"), r.rect);
            if r.clicked() {
                activate(st, i);
                fit_pane(st, i);
                ui.close();
            }
            if i == WINDOW {
                let r = crate::menu::btn(ui, crate::view_window::COMMAND, crate::view_window::label(st));
                crate::ui_script::probe("window_back", r.rect);
                if r.clicked() {
                    crate::view_window::ask_back(st);
                    ui.close();
                }
                return;
            }
            let r = crate::menu::btn(ui, "view.maximise", "Maximise (Alt+W)");
            crate::ui_script::probe(&format!("max_{i}"), r.rect);
            if r.clicked() {
                toggle_maximise(st, i);
                ui.close();
            }
        });
        crate::ui_script::probe(&format!("pane_menu_{i}"), r.response.rect);
        r.response.on_hover_text("View options (the pane is too narrow for the buttons)");
        return false;
    }
    if is_3d {
        let sh = st.views.panes[i].shading;
        for s in Shading::ALL {
            let id = match s {
                Shading::Wire => "view.wire",
                Shading::Solid => "view.solid",
                Shading::Textured => "view.textured",
            };
            let r = seg(ui, labels, sh == s, s.label(), id);
            crate::ui_script::probe(&format!("shade_{i}_{}", s.key()), r.rect);
            if crate::icons::tip(r, id, None).clicked() {
                set_shading(st, i, s);
                activate(st, i);
            }
        }
        let g = st.views.panes[i].grid;
        let r = seg(ui, labels, g, "Grid", "view.grid");
        crate::ui_script::probe(&format!("grid_{i}"), r.rect);
        if crate::icons::tip(r, "view.grid", None).clicked() {
            toggle_grid(st, i);
        }
        // reference images of this view
        crate::refimage_ui::header_menu(st, ui, i);
    }
    true
}

/// "Split" of a view header (next to the view's name, as in ZModeler).
fn split_menu(st: &mut State, ui: &mut egui::Ui, i: usize) {
    let r = ui.menu_button(RichText::new("Split").size(crate::theme::pt(11.0)), |ui| {
        ui.set_min_width(210.0);
        for id in ["view.split_right", "view.split_below", "view.close", "|", "view.float", crate::view_window::COMMAND, "|", "view.top_cross", "view.top_horizontal", "view.top_vertical"] {
            if id == "|" {
                ui.separator();
                continue;
            }
            let title = if id == crate::view_window::COMMAND { crate::view_window::label(st) } else { keys::action(id).map(|a| a.title).unwrap_or(id) };
            let r = crate::menu::add(ui, true, id, title, |b| b.shortcut_text(keys::label(id)));
            crate::ui_script::probe(&format!("split_{i}_{}", id.trim_start_matches("view.")), r.rect);
            if crate::icons::tip(r, id, None).clicked() {
                activate(st, i);
                crate::commands::run(st, id);
                ui.close();
            }
        }
    });
    crate::ui_script::probe(&format!("split_menu_{i}"), r.response.rect);
}

/// "Fit" of a pane: frame all (3D) or frame the UV layout.
fn fit_pane(st: &mut State, i: usize) {
    if st.views.panes[i].kind == ViewKind::Uv {
        crate::uv_editor::frame_request(st, false);
    } else {
        st.frame_all_pending = true;
    }
}

/// Text or icon button of a view header (`id` names its icon).
fn seg(ui: &mut egui::Ui, labels: Labels, on: bool, text: &str, id: &str) -> egui::Response {
    crate::icons::Button { id, text, labels, strip: true, on, enabled: true, height: 18.0, font: FontId::proportional(crate::theme::pt(11.0)), rest: crate::theme::over(8) }.show(ui)
}

/// One-pane layout: the view bar at the TOP-left of the viewport, just below the editing
/// toolbar rows (it used to sit at the bottom; the split's headers are on top too).
/// The image keeps its full size and framing. Returns the bar's bottom edge.
pub fn single_bar(st: &mut State, ui: &mut egui::Ui, rect: Rect) -> f32 {
    let i = st.views.active;
    let w: f32 = if Labels::parse(&st.ws.layout.labels) == Labels::Both { 560.0 } else { 440.0 };
    let w = w.min(rect.width() - 20.0);
    let top = (rect.top() + st.views.toolbar_h).min(rect.bottom() - 30.0);
    let bar = Rect::from_min_size(Pos2::new(rect.left() + 10.0, top), Vec2::new(w, 24.0));
    let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
    egui::Frame::new()
        .fill(crate::theme::float_bg(225))
        .stroke(Stroke::new(1.0, crate::theme::over(14)))
        .corner_radius(crate::theme::rad(6))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(&mut cui, |ui| {
            ui.set_width(w - 10.0);
            ui.horizontal(|ui| bar_contents(st, ui, i, true));
        });
    bar.bottom()
}

/// Active-pane outline (split layout).
pub fn outline(st: &State, ui: &egui::Ui) {
    if !st.views.quad && !st.views.own.drawing {
        return;
    }
    for i in visible(st) {
        let p = &st.views.panes[i];
        let r = Rect::from_min_max(p.header.min, p.rect.max);
        let (w, c) = if i == st.views.active { (1.5, ACCENT()) } else { (1.0, BORDER()) };
        let p = if st.views.is_float(i) { ui.painter().clone().with_layer_id(float_layer(i)) } else { ui.painter().clone() };
        p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(w, c), egui::StrokeKind::Inside);
    }
}

/// Bottom-left of each pane: a small tripod (world axes on screen), the ortho axis read-out
/// ("+X →  ↑ +Y") and the grid scale (spacing + a scale bar). Returns the right edge of what
/// it painted (the stats block keeps clear of it).
pub fn pane_overlay(st: &State, ui: &egui::Ui, i: usize, bottom_pad: f32) -> f32 {
    let p = &st.views.panes[i];
    let r = p.rect;
    if !r.is_positive() || r.height() < 60.0 {
        return f32::MIN;
    }
    let painter = ui.painter_at(r);
    let small = FontId::new(crate::theme::pt(10.5), egui::FontFamily::Proportional);
    let bold = FontId::new(crate::theme::pt(10.5), theme::bold());
    let o = Pos2::new(r.left() + 26.0, r.bottom() - 26.0 - bottom_pad);
    let (right, up) = st.cam.right_up();
    let f = st.cam.forward();
    let cols = crate::theme::axes();
    let axes = crate::axes::frame([Vec3::X, Vec3::Y, Vec3::Z]);
    painter.circle_filled(o, 20.0, crate::theme::float_bg(170));
    let mut order: Vec<usize> = (0..3).collect();
    order.sort_by(|a, b| axes[*b].dot(f).partial_cmp(&axes[*a].dot(f)).unwrap());
    for k in order {
        let a = axes[k];
        let d = Vec2::new(a.dot(right), -a.dot(up));
        if d.length() < 0.05 {
            // the depth axis of an ortho view: a ring (dot inside = it points at you), labelled
            // below-right so it never sits on the vertical axis' label
            painter.circle_stroke(o, 3.5, Stroke::new(1.5, cols[k]));
            if a.dot(f) < 0.0 {
                painter.circle_filled(o, 1.6, cols[k]);
            }
            painter.text(o + Vec2::new(5.0, 4.0), Align2::LEFT_TOP, ["X", "Y", "Z"][k], bold.clone(), cols[k]);
            continue;
        }
        let tip = o + d * 15.0;
        painter.line_segment([o, tip], Stroke::new(1.8, cols[k]));
        painter.text(tip + d.normalized() * 6.0, Align2::CENTER_CENTER, ["X", "Y", "Z"][k], bold.clone(), cols[k]);
    }
    if !st.cam.ortho {
        return o.x + 22.0;
    }
    // axis read-out: which world axes run across and up the screen
    let name = |v: Vec3| -> String {
        let v = crate::axes::show(v);
        let k = (0..3).max_by(|a, b| v[*a].abs().partial_cmp(&v[*b].abs()).unwrap()).unwrap_or(0);
        let sign = if v[k] >= 0.0 { "+" } else { "-" };
        if v[k].abs() > 0.999 {
            format!("{sign}{}", ["X", "Y", "Z"][k])
        } else {
            "oblique".into()
        }
    };
    let txt = format!("{} →   {} ↑", name(right), name(up));
    let mut y = r.bottom() - 10.0 - bottom_pad;
    let x = r.left() + 52.0;
    let g = painter.layout_no_wrap(txt, small.clone(), TEXT());
    let bg = Rect::from_min_size(Pos2::new(x - 3.0, y - g.size().y - 1.0), g.size() + Vec2::new(6.0, 2.0));
    let mut right_edge = bg.right();
    painter.rect_filled(bg, crate::theme::rad(3), crate::theme::float_bg(200));
    painter.galley(Pos2::new(x, y - g.size().y), g, TEXT());
    y -= 17.0;
    // grid scale: spacing + a 1-2-5 scale bar
    let wpp = st.cam.world_per_px(0.0, r.height());
    let s = grid_spacing(wpp);
    let bar = scale_bar(wpp, (r.width() * 0.25).clamp(40.0, 120.0));
    let px = bar / wpp;
    let label = if p.grid { format!("grid {} · major {}", fmt_len(s), fmt_len(s * 10.0)) } else { "grid off".into() };
    let g = painter.layout_no_wrap(format!("{}  |  {label}", fmt_len(bar)), small, TEXT_DIM());
    let w = px + 8.0 + g.size().x;
    let bg = Rect::from_min_size(Pos2::new(x - 3.0, y - 13.0), Vec2::new(w + 6.0, 15.0));
    right_edge = right_edge.max(bg.right());
    painter.rect_filled(bg, crate::theme::rad(3), crate::theme::float_bg(200));
    let by = y - 5.0;
    painter.line_segment([Pos2::new(x, by), Pos2::new(x + px, by)], Stroke::new(1.5, TEXT()));
    painter.line_segment([Pos2::new(x, by - 3.0), Pos2::new(x, by + 3.0)], Stroke::new(1.5, TEXT()));
    painter.line_segment([Pos2::new(x + px, by - 3.0), Pos2::new(x + px, by + 3.0)], Stroke::new(1.5, TEXT()));
    painter.galley(Pos2::new(x + px + 8.0, y - 13.0), g, TEXT_DIM());
    let _ = TEXT_FAINT();
    right_edge
}

// ------------------------------------------------------------------------------ scripting

/// Screen point at fractions (fx, fy) of pane `name` (index 0..3 or a view key).
pub fn pane_point(st: &State, name: &str, fx: f32, fy: f32) -> Option<Pos2> {
    // `@uv:` = the UV pane's canvas, `@uvtab:` = the UV editor tab's canvas
    match name.trim() {
        "uv" => return crate::uv_editor::canvas_point(st, 0, fx, fy),
        "uvtab" => return crate::uv_editor::canvas_point(st, 1, fx, fy),
        _ => {}
    }
    let i = pane_index(st, name)?;
    let r = st.views.panes[i].rect;
    r.is_positive().then(|| Pos2::new(r.left() + fx * r.width(), r.top() + fy * r.height()))
}

pub fn pane_index(st: &State, name: &str) -> Option<usize> {
    let n = name.trim();
    if let Ok(i) = n.parse::<usize>() {
        return (i < MAX_PANES).then_some(i);
    }
    if n == "window" {
        return st.views.own_window().then_some(WINDOW);
    }
    let k = ViewKind::parse(n)?;
    let vis = visible(st);
    vis.iter().copied().find(|&i| st.views.panes[i].kind == k).or_else(|| (0..4).find(|&i| st.views.panes[i].kind == k))
}

/// Where the first selected vertex is drawn in pane `name` (screen point), for scripts that
/// hover / click "the same vertex" in another view.
pub fn sel_point(st: &State, name: &str) -> Option<Pos2> {
    let i = pane_index(st, name)?;
    let p = first_selected_vertex(st)?.2;
    project(st, i, p)
}

pub fn project(st: &State, i: usize, p: Vec3) -> Option<Pos2> {
    let pane = &st.views.panes[i];
    let cam = if st.views.loaded == i { st.cam } else { pane.cam };
    let r = pane.rect;
    let vp = cam.proj(r.width() / r.height().max(1.0)) * cam.view();
    let c = vp * p.extend(1.0);
    if c.w <= 1e-6 {
        return None;
    }
    let n = c.truncate() / c.w;
    Some(Pos2::new(r.left() + (n.x * 0.5 + 0.5) * r.width(), r.top() + (0.5 - n.y * 0.5) * r.height()))
}

/// (node, raw vertex, display position) of the first selected vertex.
pub fn first_selected_vertex(st: &State) -> Option<(usize, u32, Vec3)> {
    let s = st.scene.as_ref()?;
    let (&n, vs) = st.selection.verts.iter().find(|(_, v)| !v.is_empty())?;
    let &v = vs.iter().next()?;
    let base = s.vbase.get(n).copied().flatten()? as usize;
    Some((n, v, Vec3::from(s.vertices.get(base + v as usize)?.pos)))
}

/// Dump line: layout, active pane, per-pane view / shading / camera, selected-vertex
/// positions (display and document coordinates) and where the first one is drawn per pane.
pub fn dump(st: &State) -> String {
    let v = &st.views;
    let panes: Vec<String> = (0..4.max(visible(st).into_iter().max().unwrap_or(0) + 1))
        .map(|i| {
            let p = &v.panes[i];
            let c = if v.loaded == i { st.cam } else { p.cam };
            format!(
                "{i}:{}/{}/grid {}/target ({:.3}, {:.3}, {:.3}) dist {:.4}/{} renders/{:.2} ms/rect {:.0}x{:.0}",
                p.kind.key(),
                p.shading.key(),
                if p.grid { "on" } else { "off" },
                c.target.x,
                c.target.y,
                c.target.z,
                c.dist,
                p.renders,
                p.last_ms,
                p.rect.width(),
                p.rect.height()
            )
        })
        .collect();
    let mut sel = String::new();
    if let (Some(s), Some(doc)) = (st.scene.as_ref(), st.scene.as_ref().and_then(|s| s.doc.as_ref())) {
        let mut k = 0;
        let (mut sum, mut cnt) = (Vec3::ZERO, 0usize);
        let mut dsum = Vec3::ZERO;
        for (&n, vs) in &st.selection.verts {
            let Some(base) = s.vbase.get(n).copied().flatten() else { continue };
            let m = crate::selection::node_mesh(doc, n);
            for &vi in vs {
                let Some(dv) = s.vertices.get(base as usize + vi as usize) else { continue };
                let p = Vec3::from(dv.pos);
                let dp = m.and_then(|m| m.positions.get(vi as usize)).map(|q| Vec3::from(*q)).unwrap_or(Vec3::NAN);
                sum += p;
                dsum += dp;
                cnt += 1;
                if k < 2 {
                    sel += &format!("[{} v{vi} display ({:.5}, {:.5}, {:.5}) doc ({:.5}, {:.5}, {:.5})] ", s.nodes[n].name, p.x, p.y, p.z, dp.x, dp.y, dp.z);
                    k += 1;
                }
            }
        }
        if cnt > 0 {
            let c = sum / cnt as f32;
            let d = dsum / cnt as f32;
            sel += &format!("centre of {cnt} display ({:.5}, {:.5}, {:.5}) doc ({:.5}, {:.5}, {:.5})", c.x, c.y, c.z, d.x, d.y, d.z);
        }
    }
    let at: Vec<String> = match first_selected_vertex(st) {
        Some((_, _, p)) => (0..4).filter_map(|i| project(st, i, p).map(|q| format!("{i}:({:.0}, {:.0})", q.x, q.y))).collect(),
        None => vec![],
    };
    format!(
        "views: layout {} active {} ({}) | {} | sel verts {} | first selected vertex on screen {} | hover {:?} | {}",
        if v.quad { "quad" } else { "single" },
        v.active,
        v.panes[v.active].kind.label(),
        panes.join(" | "),
        if sel.is_empty() { "-".into() } else { sel },
        at.join(" "),
        st.sub.hover,
        fit_check(st)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_bases_are_orthonormal_and_named() {
        for k in ViewKind::ALL {
            assert_eq!(ViewKind::parse(k.key()), Some(k));
            if let Some((f, u)) = k.basis() {
                assert!((f.length() - 1.0).abs() < 1e-6 && (u.length() - 1.0).abs() < 1e-6 && f.dot(u).abs() < 1e-6, "{k:?}");
            }
        }
        assert_eq!(ViewKind::parse("Perspective"), Some(ViewKind::Perspective));
        assert_eq!(Shading::parse("tex"), Some(Shading::Textured));
    }

    #[test]
    fn front_view_plane_is_x_and_y() {
        let mut p = Pane::new(ViewKind::Front, Shading::Wire);
        p.cam.radius = 3.0;
        let (r, u) = p.cam.right_up();
        // Front looks along +Z: the drag plane holds X and Y, Z is the depth axis
        assert!(r.dot(Vec3::Z).abs() < 1e-6 && u.dot(Vec3::Z).abs() < 1e-6);
        set_kind(&mut p, ViewKind::Top);
        let (r, u) = p.cam.right_up();
        assert!((r - Vec3::X).length() < 1e-5 && (u + Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn switching_to_perspective_keeps_the_direction() {
        let mut p = Pane::new(ViewKind::Left, Shading::Wire);
        let f0 = p.cam.forward();
        set_kind(&mut p, ViewKind::Perspective);
        assert!((p.cam.forward() - f0).length() < 1e-4, "{:?} vs {f0:?}", p.cam.forward());
        assert!(!p.cam.ortho);
    }

    #[test]
    fn grid_spacing_and_scale_bar() {
        // the minor cell is the smallest power of ten that is at least 8 px wide
        assert!((grid_spacing(0.001) - 0.01).abs() < 1e-7);
        assert!((grid_spacing(0.0011) - 0.01).abs() < 1e-7);
        assert!((grid_spacing(0.0013) - 0.1).abs() < 1e-6);
        assert!((scale_bar(0.01, 120.0) - 1.0).abs() < 1e-6);
        assert!((scale_bar(0.004, 120.0) - 0.2).abs() < 1e-6);
        assert_eq!(fmt_len(0.05), "5 cm");
        assert_eq!(fmt_len(2.0), "2 m");
        assert_eq!(fmt_len(0.0005), "0.5 mm");
    }

    #[test]
    fn quad_layout_tiles_the_area() {
        let a = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(1000.0, 600.0));
        let l = layout(a, true, &ViewTree::cross([0.5, 0.5]), 100.0);
        assert!(l[0].0.top() >= 150.0 - 1e-3);
        assert!(l[0].1.right() < l[1].1.left() && l[0].1.bottom() < l[2].0.top());
        assert!((l[3].1.right() - 1100.0).abs() < 1e-3 && (l[3].1.bottom() - 650.0).abs() < 1e-3);
        let s = layout(a, false, &ViewTree::cross([0.5, 0.5]), 100.0);
        assert_eq!(s[2].1, a);
    }

    #[test]
    fn files_of_older_builds_keep_their_arrangement() {
        // they know `pair` and `split` only
        assert_eq!(tree_from(None, false, [0.3, 0.6]), ViewTree::cross([0.3, 0.6]));
        assert_eq!(tree_from(None, true, [0.3, 0.6]), ViewTree::row(0.3, 3, 1));
        // `split` missing in the file reads as zeros
        assert!(matches!(tree_from(None, false, [0.0, 0.0]), ViewTree::Cross { at, .. } if at[0] > 0.1));
        // a damaged tree falls back to them; a good one wins, and older builds still read its numbers
        assert_eq!(tree_from(Some(ViewTree::row(0.5, 1, 1)), true, [0.4, 0.5]), ViewTree::row(0.4, 3, 1));
        let t = ViewTree::col(0.7, 2, 5);
        assert_eq!(tree_from(Some(t.clone()), false, [0.5, 0.5]), t);
        assert_eq!(old_split(&t), [0.5, 0.7]);
    }

    #[test]
    fn pair_layout_is_side_by_side() {
        // Perspective (pane 3) left, pane 1 (the UV view after Edit UV) right
        let a = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(1000.0, 600.0));
        let l = layout(a, true, &pair_tree(), 100.0);
        let (left, right) = (l[PAIR[0]].0, l[PAIR[1]].0);
        assert!(left.is_positive() && right.is_positive());
        assert!(left.right() <= right.left() + 1e-3);
        assert!((left.height() - right.height()).abs() < 1e-3);
        assert!(left.top() >= 150.0 - 1e-3 && (right.right() - 1100.0).abs() < 1e-3);
        for i in 0..4 {
            if !PAIR.contains(&i) {
                assert!(!l[i].0.is_positive());
            }
        }
    }
}
