//! A view in a window of its own, to put on a second monitor.
//!
//! * One view at a time. Its content (view, camera, shading, grid) lives in the extra pane [`WINDOW`], which the split,
//!   the floating views and the files never name, so everything that arranges panes 0..7 works as before.
//! * With several views on screen the view leaves the split and its neighbour takes the space. A single large view
//!   cannot leave a hole: the main window goes on showing it and the window starts with the same picture.
//! * Closing the window, or the command again, brings the view back to where it was.
//! * The window is an egui "immediate viewport": it is drawn inside the frame of the main window, by the same renderer
//!   into the image of its own pane.
//! * Commands act on the view of the window the pointer was in last. Keys pressed in this window go to the main window
//!   ([`Keys`], [`deliver`]), where all shortcuts are read.
//! * `view_settings.json` keeps the window and its place. Workspaces do not: they hold the view where it came from.

use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use eframe::egui::{self, Event, Pos2, Vec2, ViewportCommand, ViewportId};
use serde::{Deserialize, Serialize};

use crate::app::State;
use crate::views::{self, Shading, ViewKind, Views};
use crate::viewtree::{checked_floats, Float, ViewTree, MAX_PANES};

/// The pane of the window.
pub const WINDOW: usize = MAX_PANES;

pub const COMMAND: &str = "view.window";

pub fn id() -> ViewportId {
    ViewportId::from_hash_of("upfit_view_window")
}

// ------------------------------------------------------------------------------ where the view goes

/// What the main window shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arranged {
    pub quad: bool,
    pub tree: ViewTree,
    #[serde(default)]
    pub floats: Vec<Float>,
}

impl Arranged {
    pub fn of(v: &Views) -> Arranged {
        Arranged { quad: v.quad, tree: v.tree.clone(), floats: v.floats.clone() }
    }

    fn panes(&self) -> Vec<usize> {
        self.tree.panes().into_iter().chain(self.floats.iter().map(|f| f.pane)).collect()
    }

    fn checked(self) -> Option<Arranged> {
        let tree = self.tree.checked()?;
        Some(Arranged { quad: self.quad, floats: checked_floats(&self.floats, &tree), tree })
    }

    /// Pane `i` leaves. The rest, and the pane to work in when that was `active`.
    fn without(&self, i: usize, active: usize) -> (Arranged, usize) {
        let floating = self.floats.iter().any(|f| f.pane == i);
        if !self.quad || (!floating && self.tree.panes().len() < 2) {
            return (self.clone(), active);
        }
        let mut a = self.clone();
        if floating {
            a.floats.retain(|f| f.pane != i);
        } else if let Some(t) = a.tree.clone().without(i) {
            a.tree = t;
        }
        let left = a.panes();
        let front = if left.contains(&active) { active } else { a.tree.panes()[0] };
        if left.len() == 1 {
            // as when a view is closed: the ordinary one-view layout
            (a.quad, a.tree) = (false, ViewTree::cross([0.5, 0.5]));
        }
        (a, front)
    }
}

/// Where the view came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub pane: usize,
    /// the main window before the view left, and right after
    pub home: Arranged,
    pub left: Arranged,
}

impl Origin {
    /// The main window with the view in it again, and the pane that takes it. `front` = the pane worked in there.
    pub fn back(&self, now: &Arranged, front: usize) -> (Arranged, usize) {
        let same = now.tree == self.left.tree && now.floats == self.left.floats;
        // two views became one large one, and the user opened four since: those stay
        let opened = now.quad && !self.left.quad && self.home.quad;
        if *now == self.left {
            return (self.home.clone(), self.pane);
        }
        if same && !opened {
            return (Arranged { quad: now.quad, ..self.home.clone() }, self.pane);
        }
        if !now.quad && !self.home.quad {
            return (now.clone(), front);
        }
        // arranged anew: beside the view worked in
        let used = now.panes();
        let free = std::iter::once(self.pane).chain(0..MAX_PANES).find(|i| !used.contains(i));
        let Some(slot) = free else { return (now.clone(), front) };
        let mut a = now.clone();
        let docked = a.tree.panes();
        a.tree.split(if docked.contains(&front) { front } else { docked[0] }, slot, true);
        (a, slot)
    }

    fn checked(self) -> Option<Origin> {
        Some(Origin { pane: Some(self.pane).filter(|p| *p < MAX_PANES)?, home: self.home.checked()?, left: self.left.checked()? })
    }
}

// ------------------------------------------------------------------------------ state

#[derive(Default)]
pub struct Own {
    /// the view is in its window
    pub origin: Option<Origin>,
    /// the window is being drawn right now
    pub drawing: bool,
    /// pane of the main window that was active before the one of this window
    pub main: usize,
    /// left, top (frame) and width, height (content) on the desktop, in pixels
    at: Option<[i32; 4]>,
    maximised: bool,
    /// what the window was made with; the same in every frame, or it would jump back
    made: Option<Made>,
    /// frames left to correct the place
    settle: u8,
    /// frame of the main window it was drawn in last
    frame: u64,
    /// its own button asked for the way back
    asked: bool,
    /// it came back with the program, so the main window keeps the focus
    restored: bool,
}

#[derive(Clone)]
struct Made {
    pos: Option<Pos2>,
    size: Vec2,
    maximised: bool,
    /// place to check against, pixels
    want: Option<[i32; 4]>,
}

/// Its part of `view_settings.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Saved {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    pub view: String,
    pub shading: String,
    pub grid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[i32; 4]>,
    pub maximised: bool,
}

/// `None` for who never used it: the file stays as it was.
pub fn saved(v: &Views) -> Option<Saved> {
    let (o, p) = (&v.own, &v.panes[WINDOW]);
    (o.origin.is_some() || o.at.is_some()).then(|| Saved { origin: o.origin.clone(), view: p.kind.key().into(), shading: p.shading.key().into(), grid: p.grid, at: o.at, maximised: o.maximised })
}

pub fn restore(v: &mut Views, s: Option<Saved>) {
    let Some(s) = s else { return };
    v.own.at = s.at.filter(|r| r[2] >= 100 && r[3] >= 100 && r.iter().all(|n| n.abs() < 100_000));
    v.own.maximised = s.maximised;
    v.own.origin = s.origin.and_then(Origin::checked);
    v.own.restored = v.own.origin.is_some();
    v.own.main = v.active;
    let p = &mut v.panes[WINDOW];
    views::set_kind(p, ViewKind::parse(&s.view).filter(|k| k.is_3d()).unwrap_or(ViewKind::Perspective));
    p.shading = Shading::parse(&s.shading).unwrap_or(Shading::Textured);
    p.grid = s.grid;
}

/// The arrangement with the view back in its place, its active pane, and the pane that then holds the window's view:
/// what a workspace keeps.
pub fn docked(v: &Views) -> (Arranged, usize, Option<usize>) {
    let now = Arranged::of(v);
    match &v.own.origin {
        Some(o) => {
            let (a, i) = o.back(&now, v.main_active());
            (a, i, Some(i))
        }
        None => (now, v.active, None),
    }
}

impl Views {
    /// The active pane of the main window.
    pub fn main_active(&self) -> usize {
        if self.active == WINDOW { self.own.main } else { self.active }
    }
    pub fn own_window(&self) -> bool {
        self.own.origin.is_some()
    }
}

/// The pane to work in inside the window being drawn, and whether it is the active one (only that one gets input).
pub fn here(st: &State) -> (usize, bool) {
    let v = &st.views;
    let i = if v.own.drawing { WINDOW } else { v.main_active() };
    (i, v.active == i)
}

// ------------------------------------------------------------------------------ out and back

/// The command: out, or back when it is out.
pub fn toggle(st: &mut State) {
    if st.views.own_window() {
        bring_back(st);
    } else {
        move_out(st, st.views.active);
    }
}

fn move_out(st: &mut State, i: usize) {
    if !st.views.panes[i].kind.is_3d() {
        st.status = "The UV Mapper stays in the main window. Point at a 3D view first.".into();
        return;
    }
    crate::modal::cancel(st);
    views::store(st);
    views::remember_views(st);
    let home = Arranged::of(&st.views);
    let (left, front) = home.without(i, st.views.active);
    views::copy_view(st, i, WINDOW);
    st.views.panes[WINDOW].needs_frame = st.scene.is_none();
    if left == home {
        // nothing moves in the main window
        st.views.panes[i].keep = None;
    }
    set(st, left.clone(), front);
    let o = &mut st.views.own;
    o.origin = Some(Origin { pane: i, home, left });
    (o.made, o.restored, o.asked) = (None, false, false);
    st.status = "The view is in a window of its own. Close that window to bring the view back.".into();
    views::save(st);
}

pub fn bring_back(st: &mut State) {
    let Some(o) = st.views.own.origin.take() else { return };
    crate::modal::cancel(st);
    views::store(st);
    // the part of the car it shows stays the same in the new size
    st.views.own.drawing = true;
    views::remember_views(st);
    st.views.own.drawing = false;
    let now = Arranged::of(&st.views);
    let (a, into) = o.back(&now, st.views.main_active());
    if a != now {
        let (own, active) = (st.views.panes[WINDOW].keep.take(), st.views.active);
        st.views.active = st.views.main_active();
        views::remember_views(st);
        st.views.active = active;
        st.views.panes[WINDOW].keep = own;
    }
    views::copy_view(st, WINDOW, into);
    set(st, a, into);
    st.views.own.made = None;
    st.status = "The view is back in the main window".into();
    views::save(st);
}

/// Arrange the main window and work in pane `i`; the panes hold their cameras already.
fn set(st: &mut State, a: Arranged, i: usize) {
    let v = &mut st.views;
    (v.quad, v.tree, v.floats) = (a.quad, a.tree, a.floats);
    (v.active, v.loaded, v.own.main) = (i, i, i);
    let p = &v.panes[i];
    (st.cam, st.grid, st.textures_on) = (p.cam, p.grid, p.shading == Shading::Textured);
    st.views.panes.iter_mut().for_each(|p| p.dirty = true);
}

/// A workspace was chosen: it arranges all views anew, and the window closes.
pub fn forget(st: &mut State) {
    let o = &mut st.views.own;
    (o.origin, o.made) = (None, None);
}

/// "Maximise" for the view in the window.
pub fn maximise(st: &State) {
    if let Some(c) = st.modify_ctx() {
        c.send_viewport_cmd_to(id(), ViewportCommand::Maximized(!st.views.own.maximised));
    }
}

/// For the button in the window itself: after its frame.
pub fn ask_back(st: &mut State) {
    st.views.own.asked = true;
}

pub fn label(st: &State) -> &'static str {
    if st.views.own_window() { "Bring the view back" } else { "Move the view to its own window" }
}

pub fn menu_item(st: &mut State, ui: &mut egui::Ui, probe: &str) {
    let r = crate::menu::add(ui, true, COMMAND, label(st), |b| b.shortcut_text(crate::keys::label(COMMAND)));
    crate::ui_script::probe(probe, r.rect);
    if crate::icons::tip(r, COMMAND, None).clicked() {
        ui.close();
        toggle(st);
    }
}

// ------------------------------------------------------------------------------ the window

/// Before the keys of a frame are read: with the pointer in the main window its view is the active one again.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    if st.views.active == WINDOW && (!st.views.own_window() || ctx.input(|i| i.pointer.hover_pos().is_some())) {
        views::activate(st, st.views.main_active());
    }
}

/// The pointer in the window of the active view.
pub fn pointer(st: &State, ctx: &egui::Context) -> Option<Pos2> {
    let from = if st.views.active == WINDOW && !ctx.embed_viewports() { id() } else { ctx.viewport_id() };
    ctx.input_for(from, |i| i.pointer.hover_pos())
}

/// After the main window's own content, in every frame of the editor.
pub fn show(st: &mut State, ctx: &egui::Context) {
    if !st.views.own_window() {
        return;
    }
    let now = ctx.cumulative_frame_nr();
    let o = &mut st.views.own;
    if now > o.frame + 1 {
        // the start screen was in between: the window went with the editor and comes back where it was
        o.made = None;
    }
    o.frame = now;
    let ppp = ctx.pixels_per_point();
    let m = o.made.get_or_insert_with(|| {
        o.settle = 4;
        Made::new(o.at, o.maximised, ppp)
    });
    static ICON: LazyLock<Arc<egui::IconData>> = LazyLock::new(|| Arc::new(crate::brand::window_icon(crate::brand::Art::Mark)));
    let mut b = egui::ViewportBuilder::default()
        .with_title(format!("Upfit: {} view", st.views.panes[WINDOW].kind.label()))
        .with_icon(ICON.clone())
        .with_inner_size(m.size)
        .with_min_inner_size([360.0, 240.0])
        .with_active(!o.restored);
    if let Some(p) = m.pos {
        b = b.with_position(p);
    }
    if m.maximised {
        b = b.with_maximized(true);
    }
    let mut close = false;
    ctx.show_viewport_immediate(id(), b, |ui, class| {
        st.views.own.drawing = true;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(crate::theme::BG_DARK())).show(ui, |ui| crate::app::viewport_ui(st, ui));
        st.views.own.drawing = false;
        let c = ui.ctx();
        if class == egui::ViewportClass::Immediate {
            close = c.input(|i| i.viewport().close_requested());
            follow(&mut st.views.own, c);
            let keep = c.egui_wants_keyboard_input() || egui::Popup::is_any_open(c);
            mail().keep_keys = keep;
        }
    });
    if close || std::mem::take(&mut st.views.own.asked) {
        bring_back(st);
        ctx.request_repaint();
    }
    if !mail().to_main.is_empty() {
        ctx.request_repaint();
    }
}

impl Made {
    fn new(at: Option<[i32; 4]>, maximised: bool, ppp: f32) -> Made {
        let size = at.map_or(Vec2::new(960.0, 640.0), |r| Vec2::new(r[2] as f32, r[3] as f32) / ppp);
        let want = at.filter(|r| on_a_screen(*r));
        // a monitor that is gone: Windows picks the place
        Made { pos: want.map(|r| Pos2::new(r[0] as f32, r[1] as f32) / ppp), size, maximised: maximised && want.is_some(), want }
    }
}

/// Remember where the window is. Right after it was made, a monitor with another scale can have shifted it: put it right.
fn follow(o: &mut Own, ctx: &egui::Context) {
    let (outer, inner, ppp, max, min) = ctx.input(|i| {
        let v = i.viewport();
        (v.outer_rect, v.inner_rect, i.pixels_per_point(), v.maximized.unwrap_or(false), v.minimized.unwrap_or(false))
    });
    let (Some(outer), Some(inner)) = (outer, inner) else { return };
    if min {
        return;
    }
    let at = [outer.left(), outer.top(), inner.width(), inner.height()].map(|v| (v * ppp).round() as i32);
    if o.settle > 0 {
        o.settle -= 1;
        if let Some(want) = o.made.as_ref().and_then(|m| m.want).filter(|w| !max && w.iter().zip(at).any(|(a, b)| (a - b).abs() > 1)) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(want[0] as f32, want[1] as f32) / ppp));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(want[2] as f32, want[3] as f32) / ppp));
        }
        return;
    }
    o.maximised = max;
    if !max {
        o.at = Some(at);
    }
}

/// Is enough of the title bar on a monitor to take hold of the window?
#[cfg(windows)]
fn on_a_screen(at: [i32; 4]) -> bool {
    #[repr(C)]
    struct Area {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn MonitorFromRect(area: *const Area, or: u32) -> isize;
    }
    let bar = Area { left: at[0] + 60, top: at[1] + 8, right: at[0] + at[2] - 60, bottom: at[1] + 24 };
    // SAFETY: a documented call that only reads the four numbers; 0 = "tell when there is none"
    unsafe { MonitorFromRect(&bar, 0) != 0 }
}
#[cfg(not(windows))]
fn on_a_screen(_: [i32; 4]) -> bool {
    false
}

// ------------------------------------------------------------------------------ keys, scripts

/// Between the input of the two windows.
#[derive(Default)]
struct Mail {
    /// keys pressed in the view's window, for the next frame of the main window
    to_main: Vec<Event>,
    files: Vec<egui::DroppedFileHandle>,
    /// a number is being typed or a menu is open there: it needs the keys itself
    keep_keys: bool,
    focused: bool,
    /// scripted run: the real mouse and keyboard are kept away, `script` takes their place
    scripted: bool,
    script: Vec<Event>,
    route: bool,
    close: bool,
}

static MAIL: LazyLock<Mutex<Mail>> = LazyLock::new(Default::default);

fn mail() -> std::sync::MutexGuard<'static, Mail> {
    MAIL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sees the input of the view's window before egui does.
pub struct Keys;

impl egui::Plugin for Keys {
    fn debug_name(&self) -> &'static str {
        "upfit_view_window"
    }
    fn input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        if raw.viewport_id == id() {
            sort(&mut mail(), raw);
        }
    }
}

fn sort(m: &mut Mail, raw: &mut egui::RawInput) {
    if m.scripted {
        raw.events = std::mem::take(&mut m.script);
        raw.focused = false;
        if std::mem::take(&mut m.close) {
            raw.viewports.entry(raw.viewport_id).or_default().events.push(egui::ViewportEvent::Close);
        }
    }
    crate::keys::side_buttons(raw);
    m.focused = raw.focused;
    m.files.append(&mut raw.dropped_files);
    if m.keep_keys {
        return;
    }
    raw.events.retain(|e| match e {
        Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) => {
            m.to_main.push(e.clone());
            false
        }
        // both: Shift + click in this window, Shift + key in the main one. A lost focus lets go of all keys
        Event::ModifiersChanged(_) | Event::WindowFocused(false) => {
            m.to_main.push(e.clone());
            true
        }
        _ => true,
    });
}

/// From `raw_input_hook`: the main window gets what was typed in the other one.
pub fn deliver(st: &State, raw: &mut egui::RawInput) {
    let mut m = mail();
    m.scripted = !st.args.ui_script.is_empty();
    if !st.views.own_window() {
        (m.focused, m.keep_keys) = (false, false);
    }
    // the main window has the focus by now: its keys must not be let go
    let main = raw.focused && !m.scripted;
    raw.events.extend(std::mem::take(&mut m.to_main).into_iter().filter(|e| !(main && matches!(e, Event::WindowFocused(false)))));
    raw.dropped_files.append(&mut m.files);
    raw.focused |= m.focused;
}

/// The events of a script step: to the window the script works in.
pub fn route(events: Vec<Event>, raw: &mut egui::RawInput) {
    let mut m = mail();
    if m.route { m.script.extend(events) } else { raw.events.extend(events) }
}

/// A `win:...` step of `--ui-script`.
#[derive(Clone, Debug, PartialEq)]
pub enum Scripted {
    /// `win:on` / `win:off`: the mouse and keys of the next steps go to the view's window / the main one
    Route(bool),
    /// `win:close` = the X of the view's window
    Close,
    /// `win:dump`
    Dump,
    /// `win:shot=PATH`: a picture of the view's window
    Shot(PathBuf),
    /// `win:place=X/Y/W/H`: as if the user had moved it, pixels
    Place([i32; 4]),
}

pub fn script(v: &str) -> Result<Scripted, String> {
    let (k, a) = v.trim().split_once('=').unwrap_or((v.trim(), ""));
    Ok(match k {
        "on" | "off" => Scripted::Route(k == "on"),
        "close" => Scripted::Close,
        "dump" => Scripted::Dump,
        "shot" if !a.is_empty() => Scripted::Shot(a.into()),
        "place" => {
            let n = a.split('/').map(|x| x.parse().map_err(|_| format!("win:{v}: bad number"))).collect::<Result<Vec<i32>, _>>()?;
            Scripted::Place(n.try_into().map_err(|_| format!("win:{v}: expected four numbers"))?)
        }
        _ => return Err(format!("win:{v}: unknown ui-script window step")),
    })
}

impl Scripted {
    /// Run it; the line for the log.
    pub fn run(&self, st: &State, raw: &mut egui::RawInput) -> String {
        match self {
            Scripted::Route(on) => {
                let mut m = mail();
                m.route = *on;
                // the pointer leaves the other window
                if *on { raw.events.push(Event::PointerGone) } else { m.script.push(Event::PointerGone) }
            }
            Scripted::Close => mail().close = true,
            Scripted::Dump => return dump(st),
            Scripted::Shot(p) => {
                let p = p.clone();
                let give = egui::ScreenshotCallback::new(move |img| {
                    let [w, h] = img.resolution();
                    let px: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    if let Err(e) = image::save_buffer(&p, &px, w as u32, h as u32, image::ColorType::Rgba8) {
                        log::error!("win:shot {}: {e}", p.display());
                    }
                });
                if let Some(c) = st.modify_ctx() {
                    c.send_viewport_cmd_to(id(), ViewportCommand::Screenshot(give));
                }
            }
            Scripted::Place(r) => {
                if let Some(c) = st.modify_ctx() {
                    let ppp = c.input_for(id(), |i| i.pixels_per_point());
                    c.send_viewport_cmd_to(id(), ViewportCommand::OuterPosition(Pos2::new(r[0] as f32, r[1] as f32) / ppp));
                    c.send_viewport_cmd_to(id(), ViewportCommand::InnerSize(Vec2::new(r[2] as f32, r[3] as f32) / ppp));
                }
            }
        }
        format!("win: {self:?}")
    }
}

fn dump(st: &State) -> String {
    let (v, p) = (&st.views, &st.views.panes[WINDOW]);
    let c = if v.loaded == WINDOW { &st.cam } else { &p.cam };
    let main: Vec<String> = views::main_visible(st).iter().map(|&i| format!("{i}:{}", v.panes[i].kind.key())).collect();
    let mc = if v.loaded == v.main_active() { &st.cam } else { &v.panes[v.main_active()].cam };
    let cam = |c: &crate::camera::Camera| format!("yaw {:.3} pitch {:.3} dist {:.3} target ({:.3}, {:.3}, {:.3})", c.yaw, c.pitch, c.dist, c.target.x, c.target.y, c.target.z);
    format!(
        "window: open {} active {} | {}/{}/grid {} | rect {:.0}x{:.0} | cam {} | renders {} | at {:?} maximised {} | main active {} panes [{}] split {} cam {} | selected {:?} | status {:?}",
        v.own_window(), v.active == WINDOW, p.kind.key(), p.shading.key(), p.grid, p.rect.width(), p.rect.height(), cam(c), p.renders, v.own.at, v.own.maximised, v.main_active(), main.join(" "), v.tree.text(), cam(mc),
        st.scene.as_ref().zip(st.selected).map(|(s, n)| s.nodes[n].name.clone()), st.status
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    fn four() -> Arranged {
        Arranged { quad: true, tree: ViewTree::cross([0.4, 0.6]), floats: vec![] }
    }
    fn out(home: &Arranged, i: usize) -> (Origin, usize) {
        let (left, front) = home.without(i, i);
        (Origin { pane: i, home: home.clone(), left }, front)
    }

    #[test]
    fn a_view_leaves_the_split_and_returns_to_its_place() {
        for i in 0..4 {
            let (o, front) = out(&four(), i);
            assert_eq!(o.left.panes().len(), 3);
            assert!(!o.left.panes().contains(&i) && o.left.panes().contains(&front));
            assert_eq!(o.back(&o.left, front), (four(), i));
        }
    }

    #[test]
    fn a_single_view_stays_in_the_main_window_too() {
        let one = Arranged { quad: false, ..four() };
        let (o, front) = out(&one, 3);
        assert_eq!((&o.left, front), (&one, 3));
        assert_eq!(o.back(&one, 3), (one.clone(), 3));
        // four views opened meanwhile: they stay, and the view is one of them
        assert_eq!(o.back(&four(), 0), (four(), 3));
    }

    #[test]
    fn of_two_views_one_stays_large() {
        let two = Arranged { tree: ViewTree::row(0.3, 5, 3), ..four() };
        let (o, front) = out(&two, 3);
        assert_eq!((o.left.quad, front), (false, 5));
        assert_eq!(o.back(&o.left, 5), (two.clone(), 3));
        // the user went to four views: none of them is lost
        let now = Arranged { quad: true, ..o.left.clone() };
        let (a, i) = o.back(&now, 0);
        assert_eq!((a.panes().len(), a.panes().contains(&i)), (5, true));
    }

    #[test]
    fn a_floating_view_floats_again() {
        let f = Arranged { floats: vec![Float::new(6)], ..four() };
        let (o, front) = out(&f, 6);
        assert_eq!((o.left.clone(), front), (four(), 0));
        assert_eq!(o.back(&o.left, 2), (f, 6));
        // the only docked view under a floating one cannot leave a hole
        let f = Arranged { quad: true, tree: ViewTree::Pane(3), floats: vec![Float::new(4)] };
        assert_eq!(f.without(3, 3), (f.clone(), 3));
    }

    #[test]
    fn after_a_new_arrangement_no_view_is_lost() {
        let (o, _) = out(&four(), 1);
        // the divider moved, another view closed, everything split: always one view more, each once
        for tree in [ViewTree::col(0.5, 0, 3), ViewTree::Pane(2), ViewTree::cross([0.5, 0.5]), ViewTree::row(0.5, 1, 7)] {
            for quad in [true, false] {
                let now = Arranged { quad, tree: tree.clone(), floats: vec![] };
                let (a, i) = o.back(&now, now.tree.panes()[0]);
                assert_eq!(a.panes().len(), now.panes().len() + 1, "{now:?}");
                assert!(a.panes().contains(&i) && now.panes().iter().all(|p| *p != i && a.panes().contains(p)), "{now:?}");
                assert_eq!((a.clone().checked(), a.quad), (Some(a), quad));
            }
        }
        // every pane in use: the view takes the place of the one worked in
        let mut t = ViewTree::cross([0.5, 0.5]);
        (4..MAX_PANES).for_each(|n| assert!(t.split(n - 4, n, true)));
        let full = Arranged { quad: true, tree: t, floats: vec![] };
        assert_eq!(o.back(&full, 5), (full.clone(), 5));
    }

    #[test]
    fn settings_come_back_and_damaged_ones_open_nothing() {
        let mut v = Views::default();
        assert_eq!(saved(&v), None, "never used: nothing in the file");
        v.own.origin = Some(out(&four(), 2).0);
        v.own.at = Some([2000, 40, 1200, 800]);
        views::set_kind(&mut v.panes[WINDOW], ViewKind::Top);
        v.panes[WINDOW].shading = Shading::Wire;
        let s = saved(&v).unwrap();
        let text = serde_json::to_string(&s).unwrap();
        let mut w = Views::default();
        restore(&mut w, Some(serde_json::from_str(&text).unwrap()));
        assert_eq!(saved(&w), Some(s.clone()));
        assert!(w.own_window() && w.panes[WINDOW].cam.ortho);

        let mut bad = s.clone();
        bad.origin.as_mut().unwrap().home.tree = ViewTree::row(0.5, 1, 1);
        bad.at = Some([0, 0, 3, i32::MAX]);
        bad.view = "uv".into();
        let mut w = Views::default();
        restore(&mut w, Some(bad));
        assert!(!w.own_window() && w.own.at.is_none() && w.panes[WINDOW].kind == ViewKind::Perspective);
        let mut far = s;
        far.origin.as_mut().unwrap().pane = WINDOW;
        restore(&mut w, Some(far));
        assert!(!w.own_window());
    }

    #[test]
    fn a_workspace_keeps_the_view_in_its_old_place() {
        let mut v = Views::default();
        (v.quad, v.active) = (true, WINDOW);
        let (o, front) = out(&Arranged::of(&v), 1);
        (v.tree, v.own.main, v.own.origin) = (o.left.tree.clone(), front, Some(o));
        let (a, active, into) = docked(&v);
        assert_eq!((a.tree, active, into), (ViewTree::cross([0.5, 0.5]), 1, Some(1)));
    }

    #[test]
    fn keys_go_to_the_main_window_and_the_mouse_stays() {
        let key = Event::Key { key: Key::F, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let side = Event::PointerButton { pos: Pos2::ZERO, button: egui::PointerButton::Extra1, pressed: true, modifiers: Modifiers::NONE };
        let shift = Event::ModifiersChanged(Modifiers::SHIFT);
        let raw = || egui::RawInput { events: vec![shift.clone(), key.clone(), Event::PointerMoved(Pos2::ZERO), side.clone()], focused: true, ..Default::default() };
        let mut m = Mail::default();
        let mut r = raw();
        sort(&mut m, &mut r);
        assert_eq!(r.events, [shift.clone(), Event::PointerMoved(Pos2::ZERO)]);
        assert_eq!(m.to_main.len(), 3, "{:?}", m.to_main);
        assert!(m.to_main.contains(&key) && m.focused);
        // a number is typed there
        let mut m = Mail { keep_keys: true, ..Default::default() };
        let mut r = raw();
        sort(&mut m, &mut r);
        assert!(m.to_main.is_empty() && r.events.contains(&key));
        // a scripted run never sees the real mouse
        let mut m = Mail { scripted: true, script: vec![Event::PointerGone], ..Default::default() };
        let mut r = raw();
        sort(&mut m, &mut r);
        assert_eq!(r.events, [Event::PointerGone]);
    }

    #[cfg(windows)]
    #[test]
    fn a_place_on_a_missing_monitor_is_not_used() {
        assert!(!on_a_screen([-30000, -30000, 900, 600]));
        let m = Made::new(Some([-30000, 200, 900, 600]), true, 1.5);
        assert_eq!((m.pos, m.size, m.maximised), (None, Vec2::new(600.0, 400.0), false));
    }

    #[test]
    fn window_steps_parse() {
        assert_eq!(script("on"), Ok(Scripted::Route(true)));
        assert_eq!(script("place=10/-20/800/600"), Ok(Scripted::Place([10, -20, 800, 600])));
        assert_eq!(script("shot=C:/a b.png"), Ok(Scripted::Shot("C:/a b.png".into())));
        assert!(script("place=1/2").is_err() && script("shot").is_err() && script("jump").is_err());
    }
}
