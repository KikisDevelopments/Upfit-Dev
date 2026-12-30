//! Walk navigation in the views: keys and mouse in, camera, cursor and key hints out. The
//! movement itself is in `walk`.
//!
//! While walking, [`capture`] takes every key press, click, wheel step and mouse move out of the frame's input
//! before egui sees it. So no other handler needs to know of the mode, no text field can get the focus, and
//! Esc cannot also clear the selection.

use std::collections::HashSet;

use eframe::egui::{self, viewport::CursorGrab, Event, Key, Modifiers, PointerButton, Pos2, Rect, Stroke, TextStyle, Vec2, ViewportCommand};
use glam::Vec3;

use crate::app::State;
use crate::camera::Camera;
use crate::scene::Scene;
use crate::theme;
use crate::ui_script::{probe, shown};
use crate::views::{self, ViewKind};
use crate::walk::{Held, Hit, Settings, Walk, World};

/// The visible, pickable triangles of the open model, on a ground plane at its lowest point (the grid).
struct Model<'a> {
    scene: &'a Scene,
    mask: Vec<bool>,
}

impl World for Model<'_> {
    fn cast(&self, from: Vec3, dir: Vec3) -> Option<Hit> {
        let s = self.scene;
        // a ray exactly along an axis can divide 0 by 0 at the edge of a part's box
        let d = Vec3::from_array(dir.to_array().map(|v| if v.abs() < 1e-7 { 1e-7 } else { v }));
        let model = s.pick_tri(from, d, &self.mask).map(|(_, t, dist)| {
            let p = |k: usize| Vec3::from(s.vertices[s.indices[t as usize * 3 + k] as usize].pos);
            Hit { dist, normal: (p(1) - p(0)).cross(p(2) - p(0)).normalize_or_zero() }
        });
        // the ground counts as far as the grid is drawn, else a look at the horizon teleports there
        let dist = (s.min.y - from.y) / d.y;
        let at = from + d * dist - (s.min + s.max) * 0.5;
        let grid = (s.max - s.min).length() * 2.5;
        let ground = (dist.is_finite() && dist > 0.0 && at.x.abs() <= grid && at.z.abs() <= grid).then_some(Hit { dist, normal: Vec3::Y });
        match (model, ground) {
            (Some(m), Some(g)) => Some(if g.dist < m.dist { g } else { m }),
            (m, g) => m.or(g),
        }
    }
    fn floor(&self) -> f32 {
        self.scene.min.y
    }
}

fn model(st: &State) -> Option<Model<'_>> {
    st.scene.as_ref().map(|scene| Model { scene, mask: crate::disable::pick_mask(st) })
}

struct Run {
    walk: Walk,
    pane: usize,
    keys: HashSet<Key>,
    buttons: Vec<PointerButton>,
    mods: Modifiers,
    /// parts of a wheel step (trackpads)
    wheel: f32,
    mouse: Mouse,
    frames: u32,
    /// the frame that drew the view last
    painted: u64,
    /// windows and menus on screen at the start
    layers: HashSet<egui::LayerId>,
    grab: CursorGrab,
    /// where the held pointer was seen last, and how often it moved all the same
    at: Option<Pos2>,
    slips: u32,
}

impl Run {
    fn new(walk: Walk, pane: usize, mods: Modifiers, painted: u64) -> Run {
        Run { walk, pane, keys: HashSet::new(), buttons: vec![], mods, wheel: 0.0, mouse: Mouse::default(), frames: 0, painted, layers: HashSet::new(), grab: lock_mode(), at: None, slips: 0 }
    }
}

#[derive(Default)]
pub struct WalkUi {
    run: Option<Run>,
    /// speed and jump height as changed on the way, until Upfit closes (as in Blender)
    kept: Option<(f32, f32)>,
    /// keys and buttons still held after the end: they mean nothing until they are let go
    tail: HashSet<Key>,
    tail_buttons: Vec<PointerButton>,
    time: Option<f64>,
    /// for the test script: slowest step in ms, last cursor request, how the last walk ended
    slowest: f64,
    cursor: &'static str,
    ended: &'static str,
}

pub fn active(st: &State) -> bool {
    st.walk.run.is_some()
}

/// Why it cannot start now.
fn refused(st: &State, ctx: &egui::Context) -> Option<&'static str> {
    if st.scene.is_none() {
        return Some("open a model first");
    }
    if st.is_loading() {
        return Some("wait until the model is loaded");
    }
    if st.lighting.grid.focus {
        return Some("leave the large siren grid first");
    }
    if st.views.active == crate::view_window::WINDOW {
        return Some("point at a view in the main window first");
    }
    if ctx.input(|i| i.pointer.any_down()) {
        return Some("let go of the mouse button first");
    }
    let creating = st.create.stage != crate::create_ui::Stage::Idle || !st.create.poly.is_empty();
    (crate::modal::active(st) || creating || crate::modify_panel::busy(st)).then_some("finish or cancel the running tool first")
}

/// The command `view.walk`.
pub fn start(st: &mut State) {
    let Some(ctx) = st.modify_ctx() else { return };
    if active(st) {
        return;
    }
    if let Some(why) = refused(st, &ctx) {
        st.status = format!("Walk navigation: {why}");
        return;
    }
    if !st.views.panes[st.views.active].kind.is_3d() {
        let Some(i) = views::visible(st).into_iter().find(|&i| st.views.panes[i].kind.is_3d()) else {
            st.status = "Walk navigation: show a 3D view first".into();
            return;
        };
        views::activate(st, i);
    }
    views::store(st);
    let pane = st.views.active;
    let mut set = Settings::default();
    if let Some((speed, jump)) = st.walk.kept {
        (set.speed, set.jump_height) = (speed, jump);
    }
    let walk = Walk::begin(&st.cam, st.views.panes[pane].kind, set);
    ctx.memory_mut(|m| {
        if let Some(f) = m.focused() {
            m.surrender_focus(f);
        }
    });
    let run = Run::new(walk, pane, ctx.input(|i| i.modifiers), ctx.cumulative_frame_nr());
    st.props_tab_request = Some(crate::app::Tab::Viewport);
    cursor_take(st, &ctx, run.grab, st.views.panes[pane].rect.center());
    st.walk.time = None;
    st.walk.slowest = 0.0;
    st.walk.ended = "";
    put(st, pane, run.walk.camera(), ViewKind::Perspective);
    st.walk.run = Some(run);
    st.status = "Walk navigation".into();
    ctx.request_repaint();
}

/// Show a camera in a view. While walking a fixed view is a perspective one; nothing of that is saved.
fn put(st: &mut State, pane: usize, cam: Camera, kind: ViewKind) {
    let p = &mut st.views.panes[pane];
    p.kind = kind;
    p.cam = cam;
    p.dirty = true;
    if st.views.loaded == pane {
        st.cam = cam;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Keep(&'static str),
    Restore(&'static str),
}

fn finish(st: &mut State, ctx: &egui::Context, run: Run, end: End) {
    let (walk, pane) = (&run.walk, run.pane);
    st.walk.kept = Some((walk.set.speed, walk.set.jump_height));
    let (before, kind) = walk.cancel();
    st.walk.ended = match end {
        End::Keep(why) => {
            let cam = model(st).map_or(walk.camera(), |m| walk.confirm(&m));
            if kind != ViewKind::Perspective {
                // the change of view stays: as from the view menu, and saved like it
                put(st, pane, before, kind);
                views::set_view(st, pane, ViewKind::Perspective);
            }
            put(st, pane, cam, ViewKind::Perspective);
            st.status = "Walk navigation: view kept".into();
            why
        }
        End::Restore(why) => {
            put(st, pane, before, kind);
            st.status = "Walk navigation: back to the view before".into();
            why
        }
    };
    st.walk.tail = run.keys;
    st.walk.tail_buttons = run.buttons;
    cursor_release(st, ctx);
    ctx.request_repaint();
}

// ------------------------------------------------------------------------------ input

/// The key's place on the keyboard, so W A S D are the same four keys on every layout.
fn place(key: Key, physical: Option<Key>) -> Key {
    physical.unwrap_or(key)
}

fn held(keys: &HashSet<Key>, m: Modifiers) -> Held {
    let any = |k: &[Key]| k.iter().any(|k| keys.contains(k));
    Held {
        forward: any(&[Key::W, Key::ArrowUp]),
        back: any(&[Key::S, Key::ArrowDown]),
        left: any(&[Key::A, Key::ArrowLeft]),
        right: any(&[Key::D, Key::ArrowRight]),
        up: any(&[Key::E]),
        down: any(&[Key::Q]),
        local_up: any(&[Key::R]),
        local_down: any(&[Key::F]),
        fast: m.shift,
        slow: m.alt,
    }
}

/// Mouse counts. A streamed or remote desktop can send positions (0..65535 across the screen) where a mouse
/// sends steps, and the window library passes them on unchanged: two huge values in a row are positions.
#[derive(Default)]
struct Mouse {
    last: Option<Vec2>,
}

impl Mouse {
    const HUGE: f32 = 1000.0;
    /// about one count per pixel of a 1920 pixel wide screen
    const SCALE: f32 = 1920.0 / 65535.0;

    fn step(&mut self, d: Vec2) -> Vec2 {
        if d.x.abs().max(d.y.abs()) < Self::HUGE {
            self.last = None;
            return d;
        }
        self.last.replace(d).map_or(Vec2::ZERO, |l| (d - l) * Self::SCALE)
    }
}

/// From `raw_input_hook`, before anything else reads the input: while walking all of it belongs to the walk.
pub fn capture(st: &mut State, ctx: &egui::Context, raw: &mut egui::RawInput) {
    let Some(mut run) = st.walk.run.take() else {
        swallow_tail(&mut st.walk.tail, &mut st.walk.tail_buttons, &mut raw.events);
        return;
    };
    // a script counts frames, so its walk must not depend on how long one takes
    let now = raw.time.unwrap_or(0.0);
    let dt = if st.args.ui_script.is_empty() { st.walk.time.map_or(0.0, |t| now - t) as f32 } else { 1.0 / 60.0 };
    st.walk.time = Some(now);
    if run.frames == 0 && st.views.active != run.pane {
        // the menu entry just clicked lay over another view, which then took the pointer
        views::activate(st, run.pane);
    }
    let mut end = outside(st, ctx, raw, &mut run);
    let from = std::mem::take(&mut raw.events);
    if run.frames == 0 {
        // no tool tip and no highlight under the hidden pointer
        raw.events.push(Event::PointerGone);
    }
    run.frames += 1;
    let t = std::time::Instant::now();
    let world = model(st);
    raw.events.extend(from.into_iter().filter_map(|e| event(&mut run, world.as_ref(), e, &mut end)));
    if let (Some(w), None) = (&world, end) {
        run.walk.step(dt, &held(&run.keys, run.mods), w);
    }
    drop(world);
    st.walk.slowest = st.walk.slowest.max(t.elapsed().as_secs_f64() * 1000.0);
    match end {
        Some(end) => finish(st, ctx, run, end),
        None => {
            put(st, run.pane, run.walk.camera(), ViewKind::Perspective);
            hold_cursor(st, ctx, &mut run);
            st.walk.run = Some(run);
        }
    }
}

/// Reasons from outside the keyboard and mouse to stop.
fn outside(st: &State, ctx: &egui::Context, raw: &egui::RawInput, run: &mut Run) -> Option<End> {
    if st.scene.is_none() || st.is_loading() {
        return Some(End::Restore("another model"));
    }
    if raw.viewport().close_requested() {
        return Some(End::Keep("window closing"));
    }
    if !raw.focused || raw.events.contains(&Event::WindowFocused(false)) {
        return Some(End::Keep("focus lost"));
    }
    if !raw.dropped_files.is_empty() || !raw.hovered_files.is_empty() {
        return Some(End::Keep("a dropped file"));
    }
    let unseen = ctx.cumulative_frame_nr().saturating_sub(run.painted) > 4;
    if unseen || st.views.active != run.pane || st.launcher.screen != crate::launcher::Screen::Editor {
        return Some(End::Keep("view not on screen"));
    }
    // a dialog, menu or notice that was not there at the start needs the pointer
    let now = ctx.memory(|m| m.areas().visible_layer_ids());
    let mut windows = now.into_iter().filter(|l| matches!(l.order, egui::Order::Middle | egui::Order::Foreground));
    if run.frames < 6 {
        run.layers.extend(windows);
        return None;
    }
    windows.any(|l| !run.layers.contains(&l)).then_some(End::Keep("a window opened"))
}

/// One event. What comes back goes on to egui.
fn event(run: &mut Run, world: Option<&Model>, e: Event, end: &mut Option<End>) -> Option<Event> {
    let walk = &mut run.walk;
    match e {
        Event::Key { key, physical_key, pressed: false, .. } => {
            let k = place(key, physical_key);
            if run.keys.remove(&k) && k == Key::V {
                walk.end_jump();
            }
            // a release starts nothing, and egui may wait for one from before the walk
            Some(e)
        }
        Event::Key { key, physical_key, .. } => {
            let k = place(key, physical_key);
            let first = run.keys.insert(k);
            if end.is_some() {
                return None;
            }
            match k {
                Key::Escape if first => *end = Some(End::Restore("cancel")),
                Key::Enter if first => *end = Some(End::Keep("confirm")),
                Key::Tab | Key::G if first => walk.toggle_gravity(),
                Key::V if first => walk.jump(),
                Key::Space if first => {
                    world.map(|w| walk.teleport(w));
                }
                // these repeat while held; the numpad's come under the same names
                Key::Period => walk.change_jump(1.0),
                Key::Comma => walk.change_jump(-1.0),
                Key::Plus | Key::Equals => walk.change_speed(1.0, run.mods.alt),
                Key::Minus => walk.change_speed(-1.0, run.mods.alt),
                _ => {}
            }
            None
        }
        Event::ModifiersChanged(m) => {
            run.mods = m;
            Some(e)
        }
        Event::MouseMoved(d) => {
            let d = run.mouse.step(d);
            if end.is_none() {
                walk.look(d.x, d.y);
            }
            None
        }
        Event::PointerMoved(p) => {
            // a locked pointer stays where it is
            if run.at.replace(p).is_some_and(|q| q.distance(p) > 4.0) && run.frames > 10 {
                run.slips += 1;
            }
            None
        }
        Event::PointerButton { button, pressed: false, .. } => {
            let n = run.buttons.len();
            run.buttons.retain(|b| *b != button);
            (n == run.buttons.len()).then_some(e)
        }
        Event::PointerButton { button, .. } => {
            run.buttons.push(button);
            if end.is_none() {
                match button {
                    PointerButton::Primary => *end = Some(End::Keep("confirm")),
                    PointerButton::Secondary => *end = Some(End::Restore("cancel")),
                    PointerButton::Middle => {
                        world.map(|w| walk.teleport(w));
                    }
                    _ => {}
                }
            }
            None
        }
        Event::MouseWheel { unit, delta, .. } => {
            run.wheel += if unit == egui::MouseWheelUnit::Point { delta.y / 50.0 } else { delta.y };
            let steps = run.wheel.trunc();
            run.wheel -= steps;
            walk.change_speed(steps, run.mods.alt);
            None
        }
        Event::Text(_) | Event::Ime(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) | Event::Zoom(_) | Event::Rotate(_) | Event::Touch { .. } => None,
        // focus, screenshots and the like
        e => Some(e),
    }
}

/// After the end: the keys and buttons that were down belong to the walk until they are let go. (A held W
/// repeats, and would pick the Move tool.)
fn swallow_tail(keys: &mut HashSet<Key>, buttons: &mut Vec<PointerButton>, events: &mut Vec<Event>) {
    if keys.is_empty() && buttons.is_empty() {
        return;
    }
    if events.contains(&Event::WindowFocused(false)) {
        keys.clear();
        buttons.clear();
        return;
    }
    events.retain(|e| match e {
        Event::Key { key, physical_key, pressed: true, .. } => !keys.contains(&place(*key, *physical_key)),
        Event::Key { key, physical_key, .. } => {
            keys.remove(&place(*key, *physical_key));
            true
        }
        Event::Text(_) => keys.is_empty(),
        Event::PointerButton { button, pressed: false, .. } => {
            let n = buttons.len();
            buttons.retain(|b| b != button);
            n == buttons.len()
        }
        _ => true,
    });
}

// ------------------------------------------------------------------------------ the pointer

/// X11 cannot hold the pointer in place, only keep it in the window.
fn lock_mode() -> CursorGrab {
    if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_none() { CursorGrab::Confined } else { CursorGrab::Locked }
}

/// A scripted run leaves the real pointer alone, unless the test is about it.
fn real_cursor(st: &State) -> bool {
    st.args.ui_script.is_empty() || std::env::var_os("UPFIT_WALK_CURSOR").is_some()
}

fn cursor_take(st: &mut State, ctx: &egui::Context, grab: CursorGrab, at: Pos2) {
    st.walk.cursor = "taken";
    if real_cursor(st) {
        // into the view first: the next click must hit this window
        ctx.send_viewport_cmd(ViewportCommand::CursorPosition(at));
        ctx.send_viewport_cmd(ViewportCommand::CursorGrab(grab));
        ctx.send_viewport_cmd(ViewportCommand::CursorVisible(false));
    }
}

fn cursor_release(st: &mut State, ctx: &egui::Context) {
    st.walk.cursor = "free";
    if real_cursor(st) {
        ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::None));
        ctx.send_viewport_cmd(ViewportCommand::CursorVisible(true));
        os::unclip();
    }
}

/// The window library only logs that it could not lock the pointer. A pointer that moves about all the same is
/// kept in the window and put back into the middle of the view instead.
fn hold_cursor(st: &State, ctx: &egui::Context, run: &mut Run) {
    if !real_cursor(st) {
        return;
    }
    if run.grab == CursorGrab::Locked && run.slips > 20 {
        run.grab = CursorGrab::Confined;
        ctx.send_viewport_cmd(ViewportCommand::CursorGrab(run.grab));
    }
    if run.grab == CursorGrab::Confined {
        ctx.send_viewport_cmd(ViewportCommand::CursorPosition(st.views.panes[run.pane].rect.center()));
    }
}

#[cfg(windows)]
mod os {
    #[repr(C)]
    #[derive(Default)]
    struct Area {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Info {
        size: u32,
        flags: u32,
        cursor: isize,
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn ClipCursor(r: *const Area) -> i32;
        fn GetClipCursor(r: *mut Area) -> i32;
        fn GetCursorInfo(i: *mut Info) -> i32;
    }

    fn pinned() -> bool {
        let mut a = Area::default();
        // SAFETY: a valid pointer to a RECT
        unsafe { GetClipCursor(&mut a) != 0 && a.right - a.left <= 1 && a.bottom - a.top <= 1 }
    }

    /// The window library lets go of the pointer only while the window has the focus. Another program's own
    /// limits (they are never one pixel) stay.
    pub fn unclip() {
        if pinned() {
            // SAFETY: null = no limits
            unsafe { ClipCursor(std::ptr::null()) };
        }
    }

    pub fn dump() -> String {
        let mut i = Info { size: size_of::<Info>() as u32, flags: 0, cursor: 0, x: 0, y: 0 };
        // SAFETY: a valid CURSORINFO with its size set
        let ok = unsafe { GetCursorInfo(&mut i) } != 0;
        format!("pointer {} {}", if ok && i.flags & 1 != 0 { "visible" } else { "hidden" }, if pinned() { "pinned" } else { "loose" })
    }
}

#[cfg(not(windows))]
mod os {
    pub fn unclip() {}
    pub fn dump() -> String {
        "pointer unknown".into()
    }
}

// ------------------------------------------------------------------------------ on screen

/// The entry of a View menu.
pub fn menu_item(st: &mut State, ui: &mut egui::Ui) {
    const ID: &str = "view.walk";
    let why = st.scene.is_none().then_some("open a model first");
    let r = crate::menu::add(ui, why.is_none(), ID, "Walk navigation", |b| b.shortcut_text(crate::keys::label(ID)));
    probe("menu_walk", r.rect);
    if crate::icons::tip(r, ID, why).clicked() {
        ui.close();
        start(st);
    }
}

fn hint(w: &Walk) -> String {
    let slow = if cfg!(target_os = "macos") { "Option" } else { "Alt" };
    let (up, gravity) = if w.gravity { ("V jump", "on") } else { ("E / Q up / down", "off") };
    format!(
        "W A S D move  ·  {up}  ·  Shift fast  ·  {slow} slow  ·  Wheel speed {:.2} m/s  ·  Tab gravity {gravity}  ·  Space teleport  ·  Click / Enter keep  ·  Right click / Esc back",
        w.set.speed
    )
}

/// Crosshair and key hints, at the end of the views' frame.
pub fn paint(st: &mut State, ui: &egui::Ui) {
    let real = real_cursor(st);
    let Some(run) = &mut st.walk.run else { return };
    let ctx = ui.ctx();
    run.painted = ctx.cumulative_frame_nr();
    ctx.request_repaint();
    if real {
        // egui shows the pointer again whenever its shape changes
        ctx.set_cursor_icon(egui::CursorIcon::None);
    }
    let r = st.views.panes[run.pane].rect;
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("upfit_walk"))).with_clip_rect(r);
    let c = r.center();
    for (w, col) in [(3.0, theme::BG_DARK()), (1.0, theme::TEXT())] {
        for d in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
            p.line_segment([c + d * 5.0, c + d * 13.0], Stroke::new(w, col));
        }
    }
    let text = hint(&run.walk);
    let g = p.layout(text.clone(), TextStyle::Small.resolve(ui.style()), theme::TEXT(), (r.width() - 40.0).max(80.0));
    // above the view's own notes along its lower edge
    let b = Rect::from_center_size(Pos2::new(c.x, r.bottom() - 50.0 - g.size().y * 0.5), g.size() + Vec2::new(16.0, 8.0));
    p.rect_filled(b, 4.0, theme::float_bg(225));
    p.galley(b.min + Vec2::new(8.0, 4.0), g, theme::TEXT());
    probe("walk_hint", b);
    shown("walk hint", &text);
}

// ------------------------------------------------------------------------------ scripts

/// A parsed `walk:...` step of `--ui-script`: real input events, frame by frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Scripted {
    start: bool,
    pub frames: Vec<Vec<Event>>,
}

impl Scripted {
    /// `walk:start` runs the command; everything else is input.
    pub fn run(&self, st: &mut State) {
        if self.start {
            start(st);
        }
    }
}

/// `walk:start`, `walk:hold,W+D,60[,shift]` (frames of 1/60 s), `walk:look,DX,DY` (mouse counts), `walk:wheel,N`,
/// `walk:gravity`, `walk:jump` (V stays down until `walk:release,V`), `walk:teleport[,click]`,
/// `walk:confirm[,click]`, `walk:cancel[,click]`, `walk:tap,KEY`, `walk:repeat,KEY,N` (held down as the
/// keyboard repeats it), `walk:focuslost`.
pub fn script(v: &str) -> Result<Scripted, String> {
    let a: Vec<&str> = v.split(',').map(str::trim).collect();
    let arg = |i: usize| a.get(i).copied().unwrap_or("");
    let num = |i: usize| arg(i).parse::<f32>().map_err(|_| format!("walk:{v}: bad number"));
    let key = |n: &str| Key::from_name(n).ok_or(format!("walk:{v}: unknown key {n}"));
    let press = |key, pressed, modifiers| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    let none = Modifiers::NONE;
    let tap = |k: Key| vec![vec![press(k, true, none)], vec![press(k, false, none)], vec![]];
    // a click where there is a hidden pointer
    let press_with = |k: Key, button| {
        let b = |pressed| vec![Event::PointerButton { pos: Pos2::ZERO, button, pressed, modifiers: none }];
        if arg(1) == "click" { vec![b(true), b(false), vec![]] } else { tap(k) }
    };
    let frames = match arg(0) {
        "start" => vec![vec![]; 3],
        "hold" => {
            let m = match arg(3) {
                "shift" => Modifiers::SHIFT,
                "alt" => Modifiers::ALT,
                "" => none,
                x => return Err(format!("walk:{v}: unknown modifier {x}, expected shift or alt")),
            };
            let keys = arg(1).split('+').map(key).collect::<Result<Vec<_>, _>>()?;
            let mut f = vec![vec![]; num(2)?.max(1.0) as usize];
            f[0].push(Event::ModifiersChanged(m));
            f[0].extend(keys.iter().map(|k| press(*k, true, m)));
            f.push(keys.iter().map(|k| press(*k, false, m)).chain([Event::ModifiersChanged(none)]).collect());
            f
        }
        "look" => vec![vec![Event::MouseMoved(Vec2::new(num(1)?, num(2)?))], vec![]],
        "wheel" => vec![vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, num(1)?), phase: egui::TouchPhase::Move, modifiers: none, source: egui::MouseWheelSource::Wheel }], vec![]],
        "gravity" => tap(Key::Tab),
        "jump" => vec![vec![press(Key::V, true, none)]],
        "teleport" => press_with(Key::Space, PointerButton::Middle),
        "confirm" => press_with(Key::Enter, PointerButton::Primary),
        "cancel" => press_with(Key::Escape, PointerButton::Secondary),
        "tap" => tap(key(arg(1))?),
        "repeat" => {
            let k = key(arg(1))?;
            vec![vec![press(k, true, none), Event::Text(arg(1).into())]; num(2)?.max(1.0) as usize]
        }
        "release" => vec![vec![press(key(arg(1))?, false, none)], vec![]],
        "focuslost" => vec![vec![Event::WindowFocused(false)], vec![]],
        x => return Err(format!("walk:{x}: unknown ui-script walk step")),
    };
    Ok(Scripted { start: arg(0) == "start", frames })
}

/// `walkdump`: the active view's camera (at the end of the line exactly), and the walk.
pub fn dump(st: &State) -> String {
    let c = &st.cam;
    let e = c.eye();
    let w = st.walk.run.as_ref().map(|r| &r.walk);
    let floor = st.scene.as_ref().map_or(0.0, |s| s.min.y);
    format!(
        "walkdump: walking {} | eye {:.3} {:.3} {:.3} | above ground {:.3} | yaw {:.2} pitch {:.2} fov {:.1} | view {} ortho {} | gravity {} standing {} speed {:.3} | cursor {} ({}) | ended {:?} | slowest {:.2} ms | camera {c:?}",
        if w.is_some() { "yes" } else { "no" },
        e.x,
        e.y,
        e.z,
        e.y - floor,
        c.yaw.to_degrees(),
        c.pitch.to_degrees(),
        c.fov_y.to_degrees(),
        st.views.panes[st.views.active].kind.label(),
        c.ortho,
        w.is_some_and(|w| w.gravity),
        w.is_some_and(Walk::grounded),
        w.map_or(0.0, |w| w.set.speed),
        st.walk.cursor,
        os::dump(),
        st.walk.ended,
        st.walk.slowest,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> Run {
        Run::new(Walk::begin(&Camera::default(), ViewKind::Perspective, Settings::default()), 0, Modifiers::NONE, 0)
    }
    fn key(key: Key, pressed: bool) -> Event {
        Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE }
    }
    /// Events that would still reach egui, and the end.
    fn feed(r: &mut Run, ev: Vec<Event>) -> (Vec<Event>, Option<End>) {
        let mut end = None;
        let out = ev.into_iter().filter_map(|e| event(r, None, e, &mut end)).collect();
        (out, end)
    }

    #[test]
    fn nothing_typed_or_clicked_gets_past_the_walk() {
        let mut r = run();
        let mut ev: Vec<Event> = Key::ALL.iter().filter(|k| !matches!(k, Key::Escape | Key::Enter)).map(|k| key(*k, true)).collect();
        ev.extend([Event::Text("w".into()), Event::Copy, Event::Cut, Event::Paste("x".into()), Event::PointerMoved(Pos2::ZERO), Event::MouseMoved(Vec2::X), Event::Zoom(2.0)]);
        ev.extend(script("wheel,1").unwrap().frames.concat());
        ev.extend(script("teleport,click").unwrap().frames.concat());
        assert_eq!(feed(&mut r, ev), (vec![], None));
        feed(&mut r, Key::ALL.iter().map(|k| key(*k, false)).collect());
        assert!(r.keys.is_empty() && r.buttons.is_empty());
        // these do no harm, and egui needs them
        let on = vec![key(Key::Backtick, false), Event::WindowFocused(true), Event::ModifiersChanged(Modifiers::NONE)];
        assert_eq!(feed(&mut r, on.clone()).0, on);
    }

    #[test]
    fn the_ends() {
        for (s, want) in [("confirm", End::Keep("confirm")), ("confirm,click", End::Keep("confirm")), ("cancel", End::Restore("cancel")), ("cancel,click", End::Restore("cancel"))] {
            assert_eq!(feed(&mut run(), script(s).unwrap().frames[0].clone()), (vec![], Some(want)), "{s}");
        }
        // the first one counts
        assert_eq!(feed(&mut run(), vec![key(Key::Escape, true), key(Key::Enter, true)]).1, Some(End::Restore("cancel")));
    }

    #[test]
    fn a_key_held_over_the_end_does_nothing() {
        let mut r = run();
        feed(&mut r, vec![key(Key::W, true)]);
        let click = script("confirm,click").unwrap().frames;
        feed(&mut r, click[0].clone());
        let (mut keys, mut buttons) = (r.keys, r.buttons);
        let mut ev = vec![key(Key::W, true), Event::Text("w".into()), key(Key::B, true), click[1][0].clone()];
        swallow_tail(&mut keys, &mut buttons, &mut ev);
        assert_eq!(ev, [key(Key::B, true)]);
        let mut ev = vec![key(Key::W, false), key(Key::W, true)];
        swallow_tail(&mut keys, &mut buttons, &mut ev);
        assert_eq!(ev, [key(Key::W, false), key(Key::W, true)], "let go once, it is a key again");
        assert!(keys.is_empty() && buttons.is_empty());
    }

    #[test]
    fn keys_go_by_their_place() {
        // W A S D on a French keyboard say Z Q S D
        let mut r = run();
        feed(&mut r, vec![Event::Key { key: Key::Z, physical_key: Some(Key::W), pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert!(held(&r.keys, Modifiers::NONE).forward);
        assert!(held(&[Key::ArrowUp].into(), Modifiers::SHIFT).fast && held(&HashSet::new(), Modifiers::ALT).slow);
    }

    #[test]
    fn a_held_key_toggles_once_and_the_wheel_adds_up() {
        let mut r = run();
        feed(&mut r, vec![key(Key::Tab, true), key(Key::Tab, true)]);
        assert!(r.walk.gravity);
        let point = |y| Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, y), phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE, source: egui::MouseWheelSource::Wheel };
        feed(&mut r, vec![point(20.0), point(20.0)]);
        assert_eq!(r.walk.set.speed, 2.5);
        feed(&mut r, vec![point(20.0)]);
        assert!((r.walk.set.speed - 2.75).abs() < 1e-4);
    }

    #[test]
    fn positions_instead_of_steps_do_not_spin_the_view() {
        let mut m = Mouse::default();
        assert_eq!(m.step(Vec2::new(12.0, -3.0)), Vec2::new(12.0, -3.0));
        assert_eq!(m.step(Vec2::new(32000.0, 30000.0)), Vec2::ZERO);
        let d = m.step(Vec2::new(32341.0, 30000.0));
        assert!((d.x - 10.0).abs() < 0.1 && d.y == 0.0, "{d:?}");
    }

    #[test]
    fn script_steps() {
        let h = script("hold,W+D,60,shift").unwrap();
        assert_eq!((h.frames.len(), h.frames[0].len()), (61, 3));
        assert!(script("start").unwrap().start);
        for bad in ["hold,W,x", "fly", "tap,nokey", "hold,W,3,meta"] {
            assert!(script(bad).is_err(), "{bad}");
        }
    }

    /// A table top 1 m above the lowest point of the model, 2 m wide, and one triangle on the ground beside it.
    #[test]
    fn walks_on_the_triangles_of_a_model() {
        use upfit_scene::{Mesh, Node, NodeKind, SubMesh};
        let positions = vec![[-1.0, 1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0], [4.0, 0.0, 0.0], [5.0, 0.0, 0.0], [4.0, 0.0, 1.0]];
        let indices = vec![0, 1, 2, 0, 2, 3, 4, 5, 6];
        let mut sc = upfit_scene::Scene { ..Default::default() };
        sc.meshes.push(Mesh { positions, submeshes: vec![SubMesh { material: 0, start: 0, count: indices.len() as u32 }], indices, ..Default::default() });
        let mut n = Node::new("table", NodeKind::Mesh);
        n.mesh = Some(0);
        sc.add_node(n, None);
        let s = crate::scene::from_scene(std::path::Path::new("table"), sc, false, &mut vec![], &|_, _| {}).unwrap();
        let seen = Model { scene: &s, mask: vec![true; s.nodes.len()] };
        assert_eq!(seen.floor(), 0.0);
        let h = seen.cast(Vec3::new(0.3, 5.0, 0.0), Vec3::NEG_Y).unwrap();
        assert!((h.dist - 4.0).abs() < 1e-3 && h.normal.y.abs() > 0.999, "{h:?}");
        let g = seen.cast(Vec3::new(3.0, 5.0, 3.0), Vec3::NEG_Y).unwrap();
        assert!((g.dist - 5.0).abs() < 1e-3);
        // hidden parts carry nobody
        let hidden = Model { scene: &s, mask: vec![false; s.nodes.len()] };
        assert!((hidden.cast(Vec3::new(0.3, 5.0, 0.0), Vec3::NEG_Y).unwrap().dist - 5.0).abs() < 1e-3);
        for d in [Vec3::new(1.0, 0.05, 0.0), Vec3::new(1.0, -0.001, 0.0)] {
            assert!(seen.cast(Vec3::new(0.0, 5.0, 0.0), d.normalize()).is_none(), "the sky, and beyond the grid: {d}");
        }
        // and a walker: falls onto the table, walks off it, stands on the ground
        let cam = Camera { target: Vec3::new(0.0, 4.0, -5.0), yaw: 0.0, pitch: 0.0, dist: 5.0, center: (s.min + s.max) * 0.5, radius: 3.0, ..Default::default() };
        let mut w = Walk::begin(&cam, ViewKind::Perspective, Settings::default());
        w.toggle_gravity();
        (0..120).for_each(|_| w.step(1.0 / 60.0, &Held::default(), &seen));
        assert!((w.eye.y - 2.6).abs() < 1e-3 && w.grounded(), "{}", w.eye);
        (0..90).for_each(|_| w.step(1.0 / 60.0, &Held { forward: true, ..Default::default() }, &seen));
        assert!((w.eye.y - 1.6).abs() < 1e-3 && w.grounded(), "{}", w.eye);
    }
}
