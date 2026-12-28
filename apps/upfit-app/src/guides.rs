//! Round 204: a short guide per program (Studio, Sirens, Check), as drawn in round 193. A small card beside the real
//! control, everything else a little darker. It comes up the first time a program is used, can be closed at every step
//! and is opened again from the Help menu (in Check: the button "Guide").
//!
//! It never blocks: clicks go through to the program, a click beside the card takes the darkness away, and while
//! another window is open the card is gone. Which guide was seen is kept with the set-up (`onboarding.rs`).

use eframe::egui::{self, CornerRadius, FontId, Key, Label, Margin, Modifiers, Order, Pos2, Rect, RichText, Stroke, StrokeKind, Vec2};
use serde::{Deserialize, Serialize};

use crate::app::{State, Tab};
use crate::keys::{Btn, MouseBind};
use crate::launcher::{Product, Screen};
use crate::setup_art::rich;
use crate::theme::{self, ACCENT, STRONG, TEXT, TEXT_DIM};
use crate::ui_script::{drawn, probe_in, shown};

/// Which guides are over, and whether none is wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    studio: bool,
    sirens: bool,
    check: bool,
    off: bool,
}

impl Seen {
    pub fn has(&self, p: Product) -> bool {
        match p {
            Product::Studio => self.studio,
            Product::Sirens => self.sirens,
            Product::Check => self.check,
            Product::Guard => true,
        }
    }
    pub fn set(&mut self, p: Product) {
        match p {
            Product::Studio => self.studio = true,
            Product::Sirens => self.sirens = true,
            Product::Check => self.check = true,
            Product::Guard => {}
        }
    }
    /// Comes up by itself.
    fn wants(&self, p: Product) -> bool {
        !self.off && !self.has(p)
    }
}

/// What a step points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    View,
    Scene,
    Level,
    Properties,
    Build,
    Grid,
    Ready,
    Play,
    Speed,
    Choose,
    Findings,
    Fix,
    NotChecked,
}

impl At {
    /// The panel it is in: brought to the front, and without it the step is left out.
    fn panel(self) -> Option<(&'static str, Tab)> {
        Some(match self {
            At::View => ("viewport", Tab::Viewport),
            At::Scene => ("scene", Tab::Scene),
            At::Properties => ("properties", Tab::Properties),
            At::Build => ("preflight", Tab::Preflight),
            At::Grid | At::Ready | At::Play | At::Speed => ("siren_grid", Tab::SirenGrid),
            _ => return None,
        })
    }
}

/// The steps of a guide. `gone` = the user closed that panel or bar, `findings` = what a check found, once it ran.
fn stops(p: Product, gone: &dyn Fn(&str) -> bool, findings: Option<bool>) -> Vec<At> {
    let all: &[At] = match p {
        Product::Studio => &[At::View, At::Scene, At::Level, At::Properties, At::Build],
        Product::Sirens => &[At::Grid, At::Ready, At::Play, At::Speed],
        Product::Check => &[At::Choose, At::Findings, At::Fix, At::NotChecked],
        Product::Guard => &[],
    };
    let there = |a: &At| match a {
        At::Level => !gone("levels"),
        // nothing was found: there is nothing to read or to fix
        At::Findings | At::Fix => findings != Some(false),
        a => a.panel().is_none_or(|x| !gone(x.0)),
    };
    all.iter().copied().filter(there).collect()
}

/// What has to happen before a step can be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    /// a car has to be open
    Car,
    /// the car has no siren pattern to show
    Pattern,
    /// nothing was checked yet: the card is away until then
    Results,
}

#[derive(Clone, Copy, Debug)]
struct On {
    program: Product,
    at: At,
    /// everything else is darker
    dark: bool,
    /// its panel was asked to come to the front
    asked: bool,
    by_hand: bool,
}

#[derive(Default)]
pub struct Guide {
    on: Option<On>,
    /// where the card was drawn; nothing while it is away
    card: Option<Rect>,
    /// its size, for the place of the next one
    size: Vec2,
    /// the last click was on the card: it has the keyboard
    held: bool,
}

/// From the Help menu.
pub fn start(st: &mut State, program: Product) {
    let first = stops(program, &|_| false, None)[0];
    st.onboarding.guide.on = Some(On { program, at: first, dark: true, asked: false, by_hand: true });
    st.onboarding.guide.held = false;
}

/// Beside "Start screen" on the page of Upfit Check.
pub fn check_button(st: &mut State, ui: &mut egui::Ui) {
    let r = ui.button("Guide");
    probe_in(ui, "check_guide", r.rect);
    if r.on_hover_text("Shows in four short steps how Upfit Check works").clicked() {
        start(st, Product::Check);
    }
}

/// Over: finished, skipped or closed. It does not come by itself again.
fn end(st: &mut State) {
    if let Some(on) = st.onboarding.guide.on.take() {
        st.onboarding.seen.guides.set(on.program);
        crate::onboarding::save(st);
    }
    st.onboarding.guide.card = None;
}

/// Results of a check are on the page; are there findings?
fn findings() -> Option<bool> {
    drawn(|n| n == "verify_again")?;
    Some(drawn(|n| n.starts_with("verify_row_") || n == "verify_preview").is_some())
}

fn list(st: &State, on: &On) -> Vec<At> {
    let l = &st.ws.layout;
    let gone = |name: &str| match name {
        "levels" => l.bars_off.iter().any(|b| b == "levels"),
        // asked for by hand: a closed panel opens again
        n => !on.by_hand && l.hidden.iter().any(|h| h == n),
    };
    stops(on.program, &gone, findings())
}

fn waits(st: &mut State, on: &On) -> Option<Wait> {
    match on.program {
        Product::Check => (on.at != At::Choose && findings().is_none()).then_some(Wait::Results),
        _ if st.scene.as_ref().is_none_or(|s| s.doc.is_none()) => Some(Wait::Car),
        Product::Sirens => crate::lighting_panel::sirens(st).is_none().then_some(Wait::Pattern),
        _ => None,
    }
}

/// The step after or before `at` in `v`.
fn step(v: &[At], at: At, by: i32) -> Option<At> {
    let i = v.iter().position(|a| *a == at)? as i32 + by;
    usize::try_from(i).ok().and_then(|i| v.get(i)).copied()
}

/// Next (`by` = 1; after the last step the guide is over) or Back.
fn turn(st: &mut State, by: i32) {
    let Some(on) = st.onboarding.guide.on else { return };
    match step(&list(st, &on), on.at, by) {
        Some(at) => st.onboarding.guide.on = Some(On { at, dark: true, asked: false, ..on }),
        None if by > 0 => end(st),
        None => {}
    }
}

/// Before the program's own keys: they belong to the card only after a click on it.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if matches!(st.launcher.screen, Screen::Launcher | Screen::Setup) {
        return;
    }
    let g = &st.onboarding.guide;
    let (Some(on), true) = (g.on, g.held && g.card.is_some() && ctx.memory(|m| m.focused().is_none())) else { return };
    if crate::keys::take_ctx(ctx, "cancel") {
        return end(st);
    }
    let arrow = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let next = crate::keys::take_ctx(ctx, "confirm") | arrow(Key::ArrowRight);
    let back = arrow(Key::ArrowLeft);
    if waits(st, &on).is_none() && (next || back) {
        turn(st, if next { 1 } else { -1 });
    }
}

// ------------------------------------------------------------------------------ texts

fn drag(b: &MouseBind, first: bool) -> String {
    let btn = match b.btn {
        Btn::Left => "left",
        Btn::Middle => "middle",
        Btn::Right => "right",
        Btn::Both => "left and right",
    };
    let keys: String = [(b.ctrl, "[Ctrl] "), (b.shift, "[Shift] "), (b.alt, "[Alt] ")].iter().filter(|k| k.0).map(|k| k.1).collect();
    match (first, keys.is_empty()) {
        (true, true) => format!("Drag with the *{btn} mouse button*"),
        (true, false) => format!("Hold {keys}and drag with the *{btn} mouse button*"),
        (false, true) => format!(", or with the {btn} one"),
        (false, false) => format!(", or hold {keys}and drag with the {btn} one"),
    }
}

/// How the view is turned with this mouse and these keys.
fn look_around(orbit: &[MouseBind], frame: &str) -> String {
    let turn: String = orbit.iter().take(2).enumerate().map(|(i, b)| drag(b, i == 0)).collect();
    let mut t = if turn.is_empty() { String::new() } else { format!("{turn}. ") };
    t += "The wheel zooms.";
    if !frame.is_empty() {
        t += &format!(" [{frame}] brings the selected part close.");
    }
    t
}

fn text(st: &State, at: At) -> (&'static str, String) {
    let preset = st.ws.preset.as_str();
    match at {
        At::View => ("Look around the car", look_around(&st.ws.nav.orbit, &crate::keys::label("view.frame_sel"))),
        At::Scene => ("Pick a part", "Click it in this list or on the car. It is marked in both places. The eye hides a part.".into()),
        At::Level => (
            "Choose what a click picks",
            match preset {
                "blender" => format!("In Object Mode a click picks a whole part. [{}] changes to Edit Mode, where it picks points, edges or faces.", crate::keys::label("level.toggle_edit")),
                "zmodeler" => "*Objects* picks a whole part. *Vertices*, *Edges* and *Polygons* pick its points, edges and faces.".into(),
                _ => "*Object* picks a whole part. *Vertex*, *Edge* and *Polygon* pick its points, edges and faces. Point at a button to see its name.".into(),
            },
        ),
        At::Properties => ("Edit the part here", "Name, position and materials are under *Properties*. The other tabs hold the rest, such as *Lighting* and *Meta*, the car's game data.".into()),
        At::Build => ("Check, then build", "*Preflight* lists what to fix, and *Fix* repairs it where Upfit can. When you are done, open *Export* and press *Build package*.".into()),
        At::Grid => ("One column is one siren", "The 32 rows are steps in time, from top to bottom. A coloured cell means lit. Drag to paint, right-drag to erase.".into()),
        At::Ready => ("Start from a ready-made pattern", "Click *Wig-wag* or *Strobe* to fill all columns. Select columns first to fill only those.".into()),
        At::Play => ("Watch it on the car", "Press *Play*. The lamps flash here and on the car.".into()),
        At::Speed => ("Set the speed", "*BPM* is how many steps play per minute. More is faster. The *Game* buttons set common speeds.".into()),
        At::Choose => ("Add your pack", "Choose files or a whole folder, or drop them on this window. *Check my GTA V folder* looks at your installed game. Checking changes nothing.".into()),
        At::Findings => ("Read what was found", "Red is an error, amber a warning, blue a note. Click a finding to see what it does in the game.".into()),
        At::Fix => ("Fix it safely", "*Fix this…* first shows the changed lines. Nothing is written until you press *Write*. Upfit keeps a copy, and *Undo* brings it back.".into()),
        At::NotChecked => ("See what was not checked", "Upfit looks for the mistakes it knows. Files it could not check are listed here, so still try the pack in the game.".into()),
    }
}

fn wait_text(w: Wait) -> (&'static str, &'static str) {
    match w {
        Wait::Car => ("Open a car first", "Press *Open file…* or drop a file here: a ZModeler 3 file (.z3d) or a finished car (.yft). Take a copy of a car you have. The guide goes on when it is open."),
        Wait::Pattern => ("Start with a pattern", "This car has no siren setting yet. Press *Blank grid* to start empty, or *Vanilla 13* for the light bar of a police car. The guide goes on then."),
        Wait::Results => ("", ""),
    }
}

// ------------------------------------------------------------------------------ places

/// The 3D views inside their panel: all of them together. `State::viewport_rect` is only the view under the
/// pointer, so a card placed beside it ran away from the mouse as soon as there were two views.
fn views(st: &State, panel: Rect) -> Rect {
    let docked = crate::views::visible(st).into_iter().filter(|&i| !st.views.is_float(i)).map(|i| st.views.panes[i].rect);
    all_views(docked, panel)
}

fn all_views(views: impl Iterator<Item = Rect>, panel: Rect) -> Rect {
    let r = views.filter(|r| r.is_positive()).reduce(|a, b| a.union(b)).map(|r| r.intersect(panel));
    r.filter(|r| r.is_positive()).unwrap_or(panel)
}

/// The control on screen, and a second one that belongs to it.
fn anchor(st: &State, at: At, w: Option<Wait>) -> (Option<Rect>, Option<Rect>) {
    let one = |name: &'static str| drawn(|n| n == name);
    let tab = |t: Tab| st.ws.tab_rects.get(&t).copied();
    let panel = |t: Tab| {
        let name = format!("panel_{t:?}");
        drawn(|n| n == name)
    };
    let a = match (w, at) {
        (Some(Wait::Car), _) => one("view_open_file").map(|r| Rect::from_min_max(r.min - Vec2::new(12.0, 92.0), r.max + Vec2::new(290.0, 12.0))).or_else(|| panel(Tab::Viewport)),
        (Some(_), _) => panel(Tab::SirenGrid),
        (_, At::View) => panel(Tab::Viewport).map(|r| views(st, r)),
        (_, At::Scene) => panel(Tab::Scene),
        (_, At::Level) => drawn(|n| matches!(n, "level_vertex" | "level_edge" | "level_polygon" | "level_element" | "level_object" | "bar_level_vertex" | "bar_level_edge" | "bar_level_polygon" | "bar_level_object" | "header_mode" | "header_level_vertex" | "header_level_edge" | "header_level_polygon")),
        // with the row of its tabs
        (_, At::Properties) => panel(Tab::Properties).map(|r| tab(Tab::Properties).map_or(r, |t| Rect::from_min_max(Pos2::new(r.left(), t.top().min(r.top())), r.max))),
        (_, At::Build) => return (panel(Tab::Preflight), tab(Tab::Export)),
        // under its two rows of buttons, over its status line
        (_, At::Grid) => panel(Tab::SirenGrid).zip(one("grid_play")).map(|(r, p)| Rect::from_min_max(Pos2::new(p.left() - 6.0, p.bottom() + 5.0), r.max - Vec2::new(6.0, 26.0))),
        // the column left of the pattern, down to the last ready-made one
        (_, At::Ready) => panel(Tab::SirenGrid).zip(one("grid_play")).map(|(r, p)| {
            let rows = crate::siren_grid::GENERATORS.len() as f32;
            Rect::from_min_max(r.min, Pos2::new(p.left() - 6.0, (r.top() + 48.0 + rows * 24.0).min(r.bottom())))
        }),
        (_, At::Play) => return (one("grid_play"), panel(Tab::Viewport).map(|r| views(st, r))),
        (_, At::Speed) => drawn(|n| n.starts_with("bpm_") && n.contains("_grid")),
        (_, At::Choose) => drawn(|n| matches!(n, "verify_pick_files" | "verify_pick_folder" | "verify_pick_game")),
        (_, At::Findings) => one("verify_list"),
        (_, At::Fix) => one("verify_detail").or_else(|| one("verify_preview")),
        (_, At::NotChecked) => one("verify_foot"),
    };
    (a.filter(|r| r.is_positive()), None)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Right,
    Left,
    Below,
    Above,
    /// no room beside it: in its lower right corner
    Inside,
}

const GAP: f32 = 14.0;

/// Where the card goes: beside the control when it fits, always whole in the window.
fn place(a: Rect, size: Vec2, screen: Rect) -> (Pos2, Side) {
    let s = screen.shrink(8.0);
    let mid_y = (a.top() + (a.height() * 0.3).min(120.0)).clamp(s.top(), (s.bottom() - size.y).max(s.top()));
    let mid_x = (a.left() + (a.width() * 0.1).min(40.0)).clamp(s.left(), (s.right() - size.x).max(s.left()));
    // a wide flat thing has its card under or over it, others beside
    let flat = a.width() > a.height() * 3.0;
    let beside = [(Side::Right, a.right() + GAP + size.x <= s.right(), Pos2::new(a.right() + GAP, mid_y)), (Side::Left, a.left() - GAP - size.x >= s.left(), Pos2::new(a.left() - GAP - size.x, mid_y))];
    let over = [(Side::Below, a.bottom() + GAP + size.y <= s.bottom(), Pos2::new(mid_x, a.bottom() + GAP)), (Side::Above, a.top() - GAP - size.y >= s.top(), Pos2::new(mid_x, a.top() - GAP - size.y))];
    let order = if flat { over.into_iter().chain(beside) } else { beside.into_iter().chain(over) };
    let mut order = order.filter(|x| x.1);
    let fallback = Pos2::new((a.right() - size.x - GAP).clamp(s.left(), (s.right() - size.x).max(s.left())), (a.bottom() - size.y - GAP).clamp(s.top(), (s.bottom() - size.y).max(s.top())));
    order.next().map_or((fallback, Side::Inside), |x| (x.2, x.0))
}

/// Nothing else is in front: no window, no running walk or drag, nothing being loaded.
fn free(st: &State, ctx: &egui::Context) -> bool {
    let mine = egui::Id::unique("guide_card");
    // panels and views the user let float are windows too, but they belong to the layout
    let docked: Vec<egui::Id> = (0..24).map(|i| egui::Id::unique(format!("window {:?}", egui_dock::SurfaceIndex(i)))).chain((0..8).map(|i| egui::Id::unique(("upfit_float_view", i as usize)))).collect();
    let window = ctx.memory(|m| m.areas().visible_layer_ids().into_iter().any(|l| l.order == Order::Middle && l.id != mine && !docked.contains(&l.id)));
    !window && !st.is_loading() && !crate::walk_ui::active(st) && !st.launcher.about
}

/// At the end of every frame, over the editor and over the page of Upfit Check.
pub fn show(st: &mut State, ctx: &egui::Context) {
    let program = crate::launcher::product(st);
    st.onboarding.guide.card = None;
    if st.onboarding.guide.on.is_some_and(|o| o.program != program) {
        st.onboarding.guide.on = None;
    }
    if !free(st, ctx) {
        return;
    }
    if st.onboarding.guide.on.is_none() && st.onboarding.auto && st.onboarding.seen.guides.wants(program) {
        let on = On { program, at: At::View, dark: true, asked: false, by_hand: false };
        let Some(at) = list(st, &on).first().copied() else { return };
        st.onboarding.guide.on = Some(On { at, ..on });
        st.onboarding.guide.held = false;
    }
    let Some(on) = st.onboarding.guide.on else { return };
    let wait = waits(st, &on);
    let steps = list(st, &on);
    if wait == Some(Wait::Results) {
        return;
    }
    // the panel was closed meanwhile, or the next check found nothing: go on with what comes after it
    let Some(n) = steps.iter().position(|a| *a == on.at) else {
        match steps.last() {
            Some(a) => st.onboarding.guide.on = Some(On { at: *a, ..on }),
            None => end(st),
        }
        return ctx.request_repaint();
    };
    let (a, second) = anchor(st, on.at, wait);
    if a.is_none() && !on.asked {
        let to = if wait == Some(Wait::Car) { Some(Tab::Viewport) } else { on.at.panel().map(|p| p.1) };
        if program != Product::Check {
            st.props_tab_request = to;
        }
        if let Some(o) = &mut st.onboarding.guide.on {
            o.asked = true;
        }
        return ctx.request_repaint();
    }
    draw(st, ctx, &on, wait, (n, steps.len()), (a, second));
}

/// Everything but `holes` a little darker.
fn darken(p: &egui::Painter, screen: Rect, holes: &[Rect]) {
    let col = theme::shade(125);
    // rows between the edges of the holes; in each row what no hole covers
    let mut ys: Vec<f32> = holes.iter().flat_map(|h| [h.top(), h.bottom()]).chain([screen.top(), screen.bottom()]).map(|y| y.clamp(screen.top(), screen.bottom())).collect();
    ys.sort_by(f32::total_cmp);
    for y in ys.windows(2).filter(|y| y[1] - y[0] > 0.01) {
        let mut open: Vec<Rect> = holes.iter().copied().filter(|h| h.top() < y[1] - 0.005 && h.bottom() > y[0] + 0.005).collect();
        open.sort_by(|a, b| a.left().total_cmp(&b.left()));
        let mut x = screen.left();
        for h in open {
            if h.left() > x {
                p.rect_filled(Rect::from_min_max(Pos2::new(x, y[0]), Pos2::new(h.left(), y[1])), CornerRadius::ZERO, col);
            }
            x = x.max(h.right());
        }
        if x < screen.right() {
            p.rect_filled(Rect::from_min_max(Pos2::new(x, y[0]), Pos2::new(screen.right(), y[1])), CornerRadius::ZERO, col);
        }
    }
}

enum Do {
    Next,
    Back,
    Skip,
}

fn draw(st: &mut State, ctx: &egui::Context, on: &On, wait: Option<Wait>, (n, all): (usize, usize), (a, second): (Option<Rect>, Option<Rect>)) {
    const W: f32 = 352.0;
    let screen = ctx.content_rect();
    let guess = if st.onboarding.guide.size.y > 40.0 { st.onboarding.guide.size } else { Vec2::new(W, 190.0) };
    let (pos, side) = match a {
        Some(a) => place(a, guess, screen),
        None => (screen.max - guess - Vec2::new(16.0, 44.0), Side::Inside),
    };
    let (title, body) = match wait {
        Some(w) => (wait_text(w).0, wait_text(w).1.to_string()),
        None => text(st, on.at),
    };
    let last = n + 1 == all;
    let mut act = None;
    let mut off = st.onboarding.seen.guides.off;
    let light = st.ws.theme.light;
    let r = egui::Area::new(egui::Id::unique("guide_card")).order(Order::Middle).movable(false).fade_in(false).fixed_pos(pos).constrain_to(screen).show(ctx, |ui| {
        let holes: Vec<Rect> = [a, second].into_iter().flatten().map(|r| r.expand(3.0).intersect(screen.shrink(1.0))).collect();
        let p = ui.painter().with_clip_rect(screen);
        if on.dark {
            darken(&p, screen, &holes);
        }
        for h in &holes {
            p.rect_stroke(*h, theme::rad(4), Stroke::new(2.0, if light { theme::FOCUS() } else { STRONG() }), StrokeKind::Inside);
        }
        let f = theme::raised();
        let edge = Stroke::new(1.0, theme::BTN_ACTIVE());
        let out = f.stroke(edge).shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: theme::shade(170) }).show(ui, |ui| {
            ui.set_width(W);
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::Frame::new().inner_margin(Margin { left: 18, right: 18, top: 14, bottom: 14 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(title).font(FontId::new(theme::pt(15.0), theme::bold())).color(STRONG()));
                ui.add_space(6.0);
                let w = ui.available_width();
                ui.add(Label::new(rich(&body, theme::pt(13.0), TEXT(), w)).wrap());
                if wait.is_some() {
                    return;
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.set_min_height(30.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(all as f32 * 22.0 - 4.0, 3.0), egui::Sense::hover());
                    for i in 0..all {
                        let d = Rect::from_min_size(r.min + Vec2::new(i as f32 * 22.0, 0.0), Vec2::new(18.0, 3.0));
                        ui.painter().rect_filled(d, CornerRadius::same(1), if i <= n { STRONG() } else { theme::BTN_ACTIVE() });
                    }
                    ui.label(RichText::new(format!("{} of {all}", n + 1)).size(theme::pt(11.0)).color(TEXT_DIM()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().button_padding.x = 14.0;
                        let size = Vec2::new(0.0, 30.0);
                        let r = ui.add(egui::Button::new(RichText::new(if last { "Finish" } else { "Next" }).color(theme::MAIN_TEXT())).fill(ACCENT()).min_size(size));
                        probe_in(ui, "guide_next", r.rect);
                        if r.clicked() {
                            act = Some(Do::Next);
                        }
                        if n > 0 {
                            let r = ui.add(egui::Button::new("Back").min_size(size));
                            probe_in(ui, "guide_back", r.rect);
                            if r.clicked() {
                                act = Some(Do::Back);
                            }
                        }
                    });
                });
            });
            // the quiet row at the bottom
            let top = ui.cursor().top();
            ui.painter().hline(ui.min_rect().left()..=ui.min_rect().left() + W, top, Stroke::new(1.0, theme::BORDER()));
            egui::Frame::new().inner_margin(Margin { left: 18, right: 18, top: 9, bottom: 9 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.set_min_height(20.0);
                    if last && wait.is_none() {
                        let t = if on.program == Product::Check { "See it again: press Guide at the top right".to_string() } else { format!("See it again: Help > Guide to {}", on.program.name()) };
                        ui.label(RichText::new(t).size(theme::pt(11.0)).color(TEXT_DIM()));
                        return;
                    }
                    let r = ui.add(egui::Link::new(RichText::new("Skip this guide").size(theme::pt(11.0)).color(theme::LINK())));
                    probe_in(ui, "guide_skip", r.rect);
                    if r.clicked() {
                        act = Some(Do::Skip);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r = ui.checkbox(&mut off, RichText::new("Don't show guides again").size(theme::pt(11.0)).color(TEXT_DIM()));
                        probe_in(ui, "guide_off", r.rect);
                    });
                });
            });
        });
        let card = out.response.rect;
        theme::lit_edge(ui.painter(), card);
        if let Some(a) = a {
            pointer(ui.painter(), card, a, side, edge);
        }
        card
    });
    let card = r.inner;
    if (card.size() - guess).length() > 1.0 {
        // its height is only known now: put it in the right place
        ctx.request_repaint();
    }
    crate::ui_script::probe_seen("guide_card", card, screen);
    shown("guide_at", &format!("{:.0} {:.0}", card.left(), card.top()));
    shown("guide", &format!("{} {:?} {} of {all} wait {wait:?} dark {} side {side:?} anchor {} title {title}", on.program.id(), on.at, n + 1, on.dark, a.is_some()));
    let g = &mut st.onboarding.guide;
    g.card = Some(card);
    g.size = card.size();
    if let Some(p) = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None }) {
        g.held = card.contains(p);
        if !g.held {
            if let Some(o) = &mut g.on {
                o.dark = false;
            }
        }
    }
    if off != st.onboarding.seen.guides.off {
        st.onboarding.seen.guides.off = off;
        crate::onboarding::save(st);
    }
    match act {
        Some(Do::Next) => turn(st, 1),
        Some(Do::Back) => turn(st, -1),
        Some(Do::Skip) => end(st),
        None => return,
    }
    ctx.request_repaint();
}

/// The little triangle at the card's edge.
fn pointer(p: &egui::Painter, card: Rect, a: Rect, side: Side, edge: Stroke) {
    const S: f32 = 7.0;
    let y = a.center().y.clamp(card.top() + 18.0, card.bottom() - 18.0);
    let x = a.center().x.clamp(card.left() + 18.0, card.right() - 18.0);
    let (tip, d) = match side {
        Side::Right => (Pos2::new(card.left() - S, y), Vec2::new(1.0, 0.0)),
        Side::Left => (Pos2::new(card.right() + S, y), Vec2::new(-1.0, 0.0)),
        Side::Below => (Pos2::new(x, card.top() - S), Vec2::new(0.0, 1.0)),
        Side::Above => (Pos2::new(x, card.bottom() + S), Vec2::new(0.0, -1.0)),
        Side::Inside => return,
    };
    let base = tip + d * (S + 1.0);
    let across = Vec2::new(d.y, d.x) * S;
    p.add(egui::Shape::convex_polygon(vec![tip, base + across, base - across], theme::BG_RAISED(), Stroke::NONE));
    p.line_segment([tip, base + across], edge);
    p.line_segment([tip, base - across], edge);
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{NavStyle, Preset};

    const ALL: fn(&str) -> bool = |_| false;

    #[test]
    fn each_guide_comes_once() {
        let mut s = Seen::default();
        for p in Product::LIVE {
            assert!(s.wants(p));
            s.set(p);
            assert!(!s.wants(p), "{p:?}");
        }
        assert!(!Seen::default().wants(Product::Guard), "nothing to guide through");
        let mut s = Seen::default();
        s.set(Product::Sirens);
        assert!(s.wants(Product::Studio) && s.wants(Product::Check), "one for each");
        s.off = true;
        assert!(Product::LIVE.iter().all(|p| !s.wants(*p)), "the box switches the others off too");
        let t: Seen = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(t, s);
        assert_eq!(serde_json::from_str::<Seen>("{}").unwrap(), Seen::default());
    }

    #[test]
    fn the_steps_and_what_is_left_out() {
        let n = |p, f| stops(p, &ALL, f).len();
        assert_eq!((n(Product::Studio, None), n(Product::Sirens, None), n(Product::Check, None), n(Product::Check, Some(true))), (5, 4, 4, 4));
        assert_eq!(stops(Product::Check, &ALL, Some(false)), [At::Choose, At::NotChecked], "nothing found: from the first to the last step");
        assert_eq!(stops(Product::Studio, &|p| p == "scene" || p == "levels", None), [At::View, At::Properties, At::Build]);
        assert!(stops(Product::Sirens, &|p| p == "siren_grid", None).is_empty());
        let v = stops(Product::Studio, &ALL, None);
        assert_eq!((step(&v, At::View, -1), step(&v, At::View, 1), step(&v, At::Build, 1)), (None, Some(At::Scene), None));
        for p in Product::LIVE {
            for a in stops(p, &ALL, None) {
                if let Some((name, tab)) = a.panel() {
                    assert_eq!(crate::layout::tab_name(&tab), Some(name));
                }
            }
        }
    }

    #[test]
    fn the_first_step_names_the_users_own_mouse_and_keys() {
        let t = |p| look_around(&NavStyle::preset(p).orbit, "F");
        assert_eq!(t(Preset::Upfit), "Drag with the *middle mouse button*, or hold [Alt] and drag with the left one. The wheel zooms. [F] brings the selected part close.");
        assert!(t(Preset::Zmodeler).starts_with("Hold [Alt] and drag with the *left mouse button*. The wheel"));
        assert!(t(Preset::Blender).starts_with("Drag with the *middle mouse button*. The wheel"));
        assert_eq!(look_around(&[], ""), "The wheel zooms.");
    }

    #[test]
    fn the_card_is_always_whole_in_the_window() {
        let size = Vec2::new(352.0, 200.0);
        for (w, h) in [(1280.0, 720.0), (1366.0, 768.0), (1920.0, 1080.0), (800.0, 500.0)] {
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
            for x in 0..8 {
                for y in 0..8 {
                    for s in [Vec2::new(60.0, 24.0), Vec2::new(300.0, 500.0), Vec2::new(900.0, 60.0), Vec2::new(w, h)] {
                        let a = Rect::from_min_size(Pos2::new(x as f32 * w / 8.0, y as f32 * h / 8.0), s).intersect(screen);
                        let (at, side) = place(a, size, screen);
                        let card = Rect::from_min_size(at, size);
                        assert!(screen.contains_rect(card), "{a:?} in {w}x{h}: {card:?}");
                        assert!(side == Side::Inside || !card.intersects(a), "{a:?} is covered from {side:?}");
                    }
                }
            }
        }
    }

    /// Owner's report on the beta 2 candidate: with four views the card jumped to the view under the pointer.
    #[test]
    fn the_card_of_the_views_does_not_follow_the_pointer() {
        let panel = Rect::from_min_size(Pos2::new(300.0, 60.0), Vec2::new(1200.0, 900.0));
        let q = |x: f32, y: f32| Rect::from_min_size(Pos2::new(300.0 + x * 600.0, 100.0 + y * 430.0), Vec2::new(600.0, 430.0));
        let four = [q(0.0, 0.0), q(1.0, 0.0), q(0.0, 1.0), q(1.0, 1.0)];
        let a = all_views(four.into_iter(), panel);
        assert_eq!(a, Rect::from_min_max(Pos2::new(300.0, 100.0), Pos2::new(1500.0, 960.0)));
        // the order of the views (which one is loaded) changes nothing, and neither does a view not laid out yet
        let b = all_views(four.into_iter().rev().chain([Rect::NOTHING]), panel);
        assert_eq!(a, b);
        assert_eq!(all_views(std::iter::empty(), panel), panel);
        assert_eq!(all_views([q(0.0, 0.0)].into_iter(), panel), q(0.0, 0.0));
    }

    #[test]
    fn the_control_itself_stays_bright() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0));
        let holes = [Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(200.0, 100.0)), Rect::from_min_size(Pos2::new(250.0, 150.0), Vec2::new(300.0, 200.0))];
        let out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| darken(&ui.painter().with_clip_rect(screen), screen, &holes));
        let dark: Vec<Rect> = out.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some(r.rect) } else { None }).collect();
        let hit = |p: Pos2| dark.iter().filter(|r| r.contains(p)).count();
        for x in 0..50 {
            for y in 0..30 {
                let p = Pos2::new(x as f32 * 20.0 + 7.0, y as f32 * 20.0 + 7.0);
                let hole = holes.iter().any(|h| h.contains(p));
                assert_eq!(hit(p), usize::from(!hole), "{p:?}");
            }
        }
    }
}
