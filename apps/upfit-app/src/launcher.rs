//! The start screen (one door per product, recent files, "where you left off") and the
//! page of Upfit Check. Studio and Sirens are the editor with another workspace; Check is the
//! "Verify files" window of `verify_ui` on a page of its own. All of it is one process.
//!
//! The start screen comes up only when Upfit is started with nothing to do ([`starts_on`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use serde::{Deserialize, Serialize};

use crate::app::State;
use crate::brand::{self, Art};
use crate::theme::{self, ACCENT, BG, BG_DARK, BG_RAISED, BORDER, ORANGE, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::{probe, probe_in};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Product {
    #[default]
    Studio,
    Sirens,
    Check,
    /// Not built yet: its door only says so.
    Guard,
}

impl Product {
    pub const ALL: [Product; 4] = [Product::Studio, Product::Sirens, Product::Check, Product::Guard];
    /// Those that can be opened.
    pub const LIVE: [Product; 3] = [Product::Studio, Product::Sirens, Product::Check];

    pub fn id(self) -> &'static str {
        ["studio", "sirens", "check", "guard"][self as usize]
    }
    pub fn name(self) -> &'static str {
        ["Upfit Studio", "Upfit Sirens", "Upfit Check", "Upfit Guard"][self as usize]
    }
    pub fn parse(s: &str) -> Option<Product> {
        Self::LIVE.into_iter().find(|p| p.id() == s)
    }
    fn about(self) -> &'static str {
        match self {
            Product::Studio => "The full vehicle workshop: model, materials, rig, collision, lights and game data, up to the finished package.",
            Product::Sirens => "Just the lights: paint flash patterns on a grid and see them run on your car.",
            Product::Check => "Finds mistakes in car packs and FiveM resources made with any tool, and repairs what is safe to repair.",
            Product::Guard => "Protection for finished models.",
        }
    }
    fn art(self) -> Art {
        match self {
            Product::Studio => Art::Studio,
            Product::Sirens => Art::Sirens,
            Product::Check => Art::Check,
            Product::Guard => Art::Guard,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Editor,
    Launcher,
    Check,
}

/// Arguments that say how to show the window, not what to do in it.
const NEUTRAL: [&str; 5] = ["log", "size", "ui_scale", "no_vsync", "no_bc"];

/// Where a start lands. `given` = names of the arguments on the command line, `setting` = "open this
/// product directly". Any argument that asks for something keeps the start as it was in older versions.
pub fn starts_on(given: &[String], check: bool, setting: Option<Product>) -> (Screen, Option<Product>) {
    if check {
        return (Screen::Check, None);
    }
    if given.iter().any(|g| g == "start_screen") {
        return (Screen::Launcher, None);
    }
    if !given.iter().all(|g| NEUTRAL.contains(&g.as_str())) {
        return (Screen::Editor, None);
    }
    match setting {
        None | Some(Product::Guard) => (Screen::Launcher, None),
        Some(Product::Check) => (Screen::Check, None),
        p => (Screen::Editor, p),
    }
}

// ------------------------------------------------------------------------------ recent files

const MAX_RECENT: usize = 12;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    /// UTC, RFC 3339
    #[serde(default)]
    at: String,
    /// id of the product it was last open in
    #[serde(default)]
    product: String,
}

#[derive(Serialize, Deserialize)]
struct RecentFile {
    #[serde(default, deserialize_with = "crate::settings_file::list")]
    items: Vec<Recent>,
}

fn recent_path() -> PathBuf {
    upfit_export::game::folders().state.join("recent.json")
}

/// The same file twice is one entry, the newest first.
fn remember(list: &mut Vec<Recent>, path: &Path, product: Product, at: String) {
    let key = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    list.retain(|r| key(&r.path) != key(path));
    list.insert(0, Recent { path: path.to_path_buf(), at, product: product.id().into() });
    list.truncate(MAX_RECENT);
}

/// A file was loaded.
pub fn opened(st: &mut State, path: &Path) {
    let p = product(st);
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    remember(&mut st.launcher.recent, &path, p, upfit_project::time::now_rfc3339());
    write_recent(st);
}

fn write_recent(st: &mut State) {
    if !st.launcher.keep {
        return;
    }
    let p = recent_path();
    // a list of shortcuts: losing it costs nothing, so a failure is only logged
    if let Err(e) = crate::settings_file::write(&p, &RecentFile { items: st.launcher.recent.clone() }) {
        log::warn!("recent files not saved: {e}");
    }
}

/// What the disk says about the recent files. A lost network drive can take many seconds to answer,
/// so it is asked on a thread.
struct Peek {
    missing: BTreeSet<PathBuf>,
    left: Option<Left>,
}

/// "Where you left off" of the newest project.
struct Left {
    path: PathBuf,
    glance: crate::notes_ui::Glance,
}

fn peek(list: &[Recent]) -> Peek {
    let missing: BTreeSet<PathBuf> = list.iter().map(|r| r.path.clone()).filter(|p| !p.exists()).collect();
    let left = list.iter().find(|r| r.path.join("project.json").is_file()).and_then(|r| Some(Left { path: r.path.clone(), glance: crate::notes_ui::glance(&r.path)? }));
    Peek { missing, left }
}

// ------------------------------------------------------------------------------ state

#[derive(Default)]
pub struct LauncherUi {
    pub screen: Screen,
    /// the editor was on screen in this run
    pub visited: bool,
    /// the screen the start screen was opened from; Esc goes back there
    back: Option<Screen>,
    /// setting: skip the start screen and open this
    pub start: Option<Product>,
    pub recent: Vec<Recent>,
    /// recent files are written to the settings folder
    keep: bool,
    peek: Option<Peek>,
    peek_rx: Option<Receiver<Peek>>,
    msg: Option<String>,
    /// give the first door the keyboard
    fresh: bool,
    focused: String,
    pub about: bool,
    pub copied: bool,
    pub credits: Option<PathBuf>,
    icon: Option<Art>,
}

/// At start, after the settings were read. Returns the workspace change a direct start needs.
pub fn init(st: &mut State, ctx: &egui::Context) {
    let scripted = st.args.window_shot.is_some() || st.args.screenshot.is_some() || !st.args.ui_script.is_empty() || st.args.bench.is_some();
    st.launcher.keep = !scripted || std::env::var_os("UPFIT_CONFIG_DIR").is_some();
    if st.launcher.keep {
        if let Some(f) = crate::settings_file::read(&recent_path(), "Your list of recent files", RecentFile { items: vec![] }) {
            st.launcher.recent = f.items.into_iter().take(MAX_RECENT).collect();
        }
    }
    let (screen, p) = starts_on(&st.args.given, st.args.check, st.launcher.start);
    match screen {
        Screen::Launcher => show(st, ctx),
        Screen::Check => {
            enter(st, Product::Check);
            crate::verify_ui::add_paths(st, st.args.files.clone());
        }
        Screen::Editor => {}
    }
    if let Some(p) = p {
        enter(st, p);
    }
}

/// The product of the editor's workspace.
fn editor_product(st: &State) -> Product {
    if st.ws.preset == "sirens" { Product::Sirens } else { Product::Studio }
}

pub fn product(st: &State) -> Product {
    if st.launcher.screen == Screen::Check { Product::Check } else { editor_product(st) }
}

pub fn product_name(st: &State) -> &'static str {
    if st.launcher.screen == Screen::Launcher { "Upfit" } else { product(st).name() }
}

pub fn art(st: &State) -> Art {
    if st.launcher.screen == Screen::Launcher { Art::Mark } else { product(st).art() }
}

pub fn title(st: &State, file: &str, unsaved: bool) -> String {
    let p = product_name(st);
    if file.is_empty() || st.launcher.screen != Screen::Editor { p.to_string() } else { format!("{}{file} — {p}", if unsaved { "*" } else { "" }) }
}

/// Every frame: the window's icon follows the product.
pub fn sync_icon(st: &mut State, ctx: &egui::Context) {
    let a = art(st);
    if st.launcher.icon != Some(a) {
        st.launcher.icon = Some(a);
        ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(brand::window_icon(a)))));
    }
}

/// Show the start screen (menu item, button on the Check page).
pub fn show(st: &mut State, ctx: &egui::Context) {
    let l = &mut st.launcher;
    if l.screen != Screen::Launcher {
        l.back = (l.visited || l.screen == Screen::Check).then_some(l.screen);
    }
    l.screen = Screen::Launcher;
    l.fresh = true;
    l.msg = None;
    l.peek = None;
    let list = l.recent.clone();
    let (tx, rx) = mpsc::channel();
    let c = ctx.clone();
    let t = std::thread::Builder::new().name("upfit-recent".into()).spawn(move || {
        let _ = tx.send(peek(&list));
        c.request_repaint();
    });
    l.peek_rx = t.is_ok().then_some(rx);
}

/// Go to a product. The editor keeps one workspace for Studio and one for Sirens.
pub fn enter(st: &mut State, p: Product) {
    st.launcher.msg = None;
    st.launcher.screen = match p {
        Product::Guard => return,
        Product::Check => Screen::Check,
        p => {
            if editor_product(st) != p {
                st.ws.todo.push(crate::workspace::Todo::Product(p));
            }
            Screen::Editor
        }
    };
}

fn go_back(st: &mut State) {
    if let Some(b) = st.launcher.back {
        st.launcher.screen = b;
    }
}

fn open_file(st: &mut State, ctx: &egui::Context, p: Product, path: PathBuf) {
    enter(st, p);
    st.open(ctx, path);
}

/// Which product takes a dropped file: `door` = the one it was dropped on. `Err` = what to say.
fn drop_on(door: Option<Product>, path: &Path, is_dir: bool, editor: Product) -> Result<Product, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let model = crate::import_ui::droppable(path);
    let files = is_dir || matches!(ext.as_str(), "meta" | "xml" | "lua");
    match door {
        Some(Product::Guard) => Err("Upfit Guard is not built yet. Nothing was opened.".into()),
        Some(Product::Check) => Ok(Product::Check),
        Some(p) if model => Ok(p),
        Some(p) => Err(format!("{} opens vehicle models and Upfit projects. Drop this on Upfit Check to look for mistakes in it.", p.name())),
        None if model => Ok(editor),
        None if files => Ok(Product::Check),
        None => Err(format!("Upfit does not open files of this kind: {}", path.file_name().unwrap_or_default().to_string_lossy())),
    }
}

/// Where the mouse is while files are dragged: Windows sends no mouse moves to the window then.
fn drag_pos(st: &State, ctx: &egui::Context) -> Option<Pos2> {
    let hover = ctx.input(|i| i.pointer.hover_pos());
    if !st.args.ui_script.is_empty() {
        return hover;
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Point(i32, i32);
        #[link(name = "user32")]
        extern "system" {
            fn GetCursorPos(p: *mut Point) -> i32;
        }
        let mut p = Point(0, 0);
        // SAFETY: a documented call that writes one POINT, which `p` is.
        let ok = unsafe { GetCursorPos(&mut p) } != 0;
        if let (true, Some(r)) = (ok, ctx.input(|i| i.viewport().inner_rect)) {
            let k = ctx.pixels_per_point();
            return Some(Pos2::new(p.0 as f32 / k - r.left(), p.1 as f32 / k - r.top()));
        }
    }
    hover
}

// ------------------------------------------------------------------------------ the start screen

/// What only the app can do (its file dialogs).
pub enum Ask {
    File,
    Project,
}

const GAP: f32 = 14.0;

fn small(t: &str) -> RichText {
    RichText::new(t).size(10.5).color(TEXT_FAINT())
}

fn outlined(t: &str) -> egui::Button<'static> {
    egui::Button::new(t.to_string()).fill(BG()).stroke(Stroke::new(1.0, BORDER()))
}

pub fn screen(st: &mut State, ui: &mut egui::Ui) -> Option<Ask> {
    let ctx = ui.ctx().clone();
    if let Some(p) = st.launcher.peek_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        st.launcher.peek = Some(p);
        st.launcher.peek_rx = None;
    }
    let mut ask = None;
    let mut go: Option<(Product, Option<PathBuf>)> = None;
    footer(st, ui, &ctx);
    let mut doors: Vec<(Product, Rect)> = vec![];
    egui::CentralPanel::default().frame(egui::Frame::new().fill(BG_DARK())).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let full = ui.available_rect_before_wrap();
            let w = (full.width() - 56.0).clamp(300.0, 1180.0);
            // on a tall window the page sits a little lower
            let top = full.top() + ((ui.clip_rect().height() - 640.0) * 0.22).clamp(14.0, 90.0);
            let r = Rect::from_min_size(Pos2::new(full.center().x - w * 0.5, top), Vec2::new(w, full.height().max(100.0)));
            ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                head(st, ui);
                ui.add_space(16.0);
                let dragging = ctx.input(|i| !i.raw.hovered_files.is_empty());
                let over = if dragging { ctx.request_repaint(); drag_pos(st, &ctx) } else { None };
                doors = doors_ui(st, ui, over, &mut go);
                if let Some(m) = &st.launcher.msg {
                    ui.add_space(8.0);
                    let r = ui.add(egui::Label::new(RichText::new(m).color(ORANGE())).wrap());
                    probe_in(ui, "launch_msg", r.rect);
                }
                ui.add_space(20.0);
                lower(st, ui, &mut go, &mut ask);
                ui.add_space(12.0);
            });
        });
    });
    let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
    if let Some(first) = dropped.first() {
        let at = drag_pos(st, &ctx);
        let door = doors.iter().find(|d| at.is_some_and(|p| d.1.contains(p))).map(|d| d.0);
        match drop_on(door, first, first.is_dir(), editor_product(st)) {
            Ok(Product::Check) => {
                enter(st, Product::Check);
                crate::verify_ui::add_paths(st, dropped);
                return None;
            }
            Ok(p) => go = Some((p, Some(first.clone()))),
            Err(m) => st.launcher.msg = Some(m),
        }
    }
    match go {
        Some((p, None)) => enter(st, p),
        Some((p, Some(f))) => open_file(st, &ctx, p, f),
        None if !st.launcher.about && crate::keys::take_ctx(&ctx, "cancel") => go_back(st),
        None => {}
    }
    ask
}

fn head(st: &mut State, ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 50.0), Sense::hover());
    brand::paint(ui.painter(), if st.ws.theme.light { Art::WordLight } else { Art::WordDark }, r.min, 50.0);
    if let Some(b) = st.launcher.back {
        let name = if b == Screen::Check { Product::Check } else { editor_product(st) }.name();
        let br = Rect::from_min_max(Pos2::new(r.right() - 190.0, r.center().y - 14.0), Pos2::new(r.right(), r.center().y + 14.0));
        // a layer of its own: `put` would move the doors up
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(br));
        let b = u.add_sized(br.size(), outlined(&format!("Back to {name}   Esc")));
        probe_in(ui, "launch_back", b.rect);
        if b.clicked() {
            go_back(st);
        }
    }
}

fn doors_ui(st: &mut State, ui: &mut egui::Ui, over: Option<Pos2>, go: &mut Option<(Product, Option<PathBuf>)>) -> Vec<(Product, Rect)> {
    const PAD: f32 = 18.0;
    const ICON: f32 = 56.0;
    let w = ui.available_width();
    let cols = if w >= 960.0 { 4 } else if w >= 520.0 { 2 } else { 1 };
    let dw = (w - GAP * (cols - 1) as f32) / cols as f32;
    let text: Vec<_> = Product::ALL.iter().map(|p| ui.painter().layout(p.about().into(), FontId::proportional(13.0), if *p == Product::Guard { TEXT_FAINT() } else { TEXT_DIM() }, dw - 2.0 * PAD)).collect();
    // as high as the longest text needs: nothing is cut off in any font size
    let h = PAD + ICON + 14.0 + text.iter().map(|g| g.size().y).fold(0.0, f32::max) + 14.0 + 18.0 + PAD;
    let mut out = vec![];
    st.launcher.focused.clear();
    let first = Product::ALL.chunks(cols).map(<[Product]>::to_vec).collect::<Vec<_>>();
    let mut text = text.into_iter();
    ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);
    for row in first {
        ui.horizontal(|ui| {
            for p in row {
                let live = p != Product::Guard;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(dw, h), if live { Sense::click() } else { Sense::hover() });
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, live, p.name()));
                probe_in(ui, &format!("door_{}", p.id()), r);
                let hot = live && (resp.hovered() || over.is_some_and(|o| r.contains(o)));
                if resp.has_focus() {
                    st.launcher.focused = p.id().into();
                }
                if st.launcher.fresh && p == editor_product(st) {
                    resp.request_focus();
                    st.launcher.fresh = false;
                }
                let q = ui.painter();
                let line = if resp.has_focus() { Stroke::new(2.0, ACCENT()) } else { Stroke::new(1.0, if hot { ACCENT() } else { BORDER() }) };
                q.rect(r, CornerRadius::same(8), if hot { BG_RAISED() } else if live { BG() } else { Color32::TRANSPARENT }, line, StrokeKind::Inside);
                let at = r.min + Vec2::splat(PAD);
                let icon = if live { brand::paint(q, p.art(), at, ICON) } else { brand::paint_off(q, p.art(), at, ICON) };
                let (x, size) = (icon.right() + 12.0, 21.0);
                let mut job = egui::text::LayoutJob::default();
                let (c1, c2) = if live { (STRONG(), TEXT()) } else { (TEXT_FAINT(), TEXT_FAINT()) };
                job.append("upfit", 0.0, egui::TextFormat::simple(FontId::new(size, theme::bold()), c1));
                job.append(p.id(), size * 0.28, egui::TextFormat::simple(FontId::proportional(size), c2));
                let g = q.layout_job(job);
                q.galley(Pos2::new(x, at.y + (ICON - g.size().y) * 0.5), g, c1);
                q.galley(Pos2::new(at.x, at.y + ICON + 14.0), text.next().unwrap(), TEXT_DIM());
                let low = Pos2::new(at.x, r.bottom() - PAD);
                if live {
                    q.text(low, egui::Align2::LEFT_BOTTOM, format!("Open {}", &p.name()[6..]), FontId::new(13.0, theme::bold()), theme::MONO_ACCENT());
                } else {
                    q.text(low, egui::Align2::LEFT_BOTTOM, "Coming soon", FontId::new(13.0, theme::bold()), TEXT_FAINT());
                    crate::icons::tip_text(resp.clone(), p.name(), "This product is not built yet.", None);
                }
                if live && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    *go = Some((p, None));
                }
                out.push((p, r));
            }
        });
    }
    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
    out
}

fn lower(st: &mut State, ui: &mut egui::Ui, go: &mut Option<(Product, Option<PathBuf>)>, ask: &mut Option<Ask>) {
    let has_card = st.notes.card_on && st.launcher.peek.as_ref().is_some_and(|p| p.left.is_some());
    let area = ui.available_rect_before_wrap();
    if has_card && area.width() >= 760.0 {
        let cw = (area.width() * 0.36).min(410.0);
        let col = |x0: f32, x1: f32| egui::UiBuilder::new().max_rect(Rect::from_min_max(Pos2::new(x0, area.top()), Pos2::new(x1, area.bottom()))).layout(egui::Layout::top_down(egui::Align::Min));
        let a = ui.scope_builder(col(area.left(), area.left() + cw), |ui| left_off(st, ui, go)).response.rect;
        let b = ui.scope_builder(col(area.left() + cw + 26.0, area.right()), |ui| recent_ui(st, ui, go, ask)).response.rect;
        ui.advance_cursor_after_rect(a.union(b));
    } else {
        if has_card {
            left_off(st, ui, go);
            ui.add_space(14.0);
        }
        recent_ui(st, ui, go, ask);
    }
}

fn left_off(st: &mut State, ui: &mut egui::Ui, go: &mut Option<(Product, Option<PathBuf>)>) {
    let Some(l) = st.launcher.peek.as_ref().and_then(|p| p.left.as_ref()) else { return };
    let product = st.launcher.recent.iter().find(|r| r.path == l.path).and_then(|r| Product::parse(&r.product)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.set_height(26.0);
        ui.label(small("WHERE YOU LEFT OFF"));
    });
    let r = egui::Frame::new().fill(BG()).stroke(Stroke::new(1.0, BORDER())).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.add(egui::Label::new(RichText::new(name_of(&l.path)).font(FontId::new(15.0, theme::bold())).color(STRONG())).truncate());
        let g = &l.glance;
        ui.add(egui::Label::new(RichText::new(&g.when).size(12.0).color(TEXT_DIM())).wrap());
        for c in g.changes.iter().take(3) {
            ui.add(egui::Label::new(RichText::new(c).size(12.0).color(TEXT())).truncate());
        }
        if let Some(a) = &g.at {
            ui.add(egui::Label::new(RichText::new(a).size(12.0).color(TEXT_DIM())).truncate());
        }
        if g.to_do > 0 {
            ui.label(RichText::new(format!("{} open on the checklist", g.to_do)).size(12.0).color(TEXT_DIM()));
        }
        ui.add_space(4.0);
        let r = ui.add(egui::Button::new(RichText::new("Continue").color(STRONG())).fill(ACCENT()));
        probe_in(ui, "launch_continue", r.rect);
        if r.on_hover_text(format!("Opens it in {}", product.name())).clicked() {
            *go = Some((product, Some(l.path.clone())));
        }
    });
    probe_in(ui, "launch_left_off", r.response.rect);
}

fn name_of(p: &Path) -> String {
    let n = p.file_name().unwrap_or_default().to_string_lossy();
    n.strip_suffix(".upfit").unwrap_or(&n).to_string()
}

fn recent_ui(st: &mut State, ui: &mut egui::Ui, go: &mut Option<(Product, Option<PathBuf>)>, ask: &mut Option<Ask>) {
    ui.horizontal(|ui| {
        ui.set_height(26.0);
        ui.label(small("RECENT"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.add(outlined("Open project…"));
            probe_in(ui, "launch_open_project", r.rect);
            if r.on_hover_text("An Upfit project is a folder that ends in .upfit").clicked() {
                *ask = Some(Ask::Project);
            }
            let r = ui.add(outlined("Open file…"));
            probe_in(ui, "launch_open_file", r.rect);
            if r.on_hover_text(".z3d, .yft, .glb, .fbx or .obj").clicked() {
                *ask = Some(Ask::File);
            }
        });
    });
    if st.launcher.recent.is_empty() {
        ui.add_space(6.0);
        let r = ui.add(egui::Label::new(RichText::new("Nothing opened yet. Open a file, or drop one on a door above.").color(TEXT_DIM())).wrap());
        probe_in(ui, "launch_no_recent", r.rect);
        crate::updates::first_start(st, ui);
        return;
    }
    let now = upfit_project::time::now_rfc3339();
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut bad = None;
    let gone = st.launcher.peek.as_ref().map(|p| &p.missing);
    for (i, e) in st.launcher.recent.iter().take(5).enumerate() {
        let missing = gone.is_some_and(|m| m.contains(&e.path));
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name_of(&e.path)));
        probe_in(ui, &format!("recent_{i}"), r);
        let q = ui.painter();
        if resp.hovered() {
            q.rect_filled(r, CornerRadius::same(6), BG_RAISED());
        }
        if resp.has_focus() {
            q.rect_stroke(r, CornerRadius::same(6), Stroke::new(2.0, ACCENT()), StrokeKind::Inside);
        }
        let p = Product::parse(&e.product).unwrap_or_default();
        let when = if missing { "not found".into() } else { upfit_project::notes::ago(&e.at, &now).unwrap_or_default() };
        let a = q.text(Pos2::new(r.right() - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, when, FontId::proportional(11.5), if missing { ORANGE() } else { TEXT_DIM() });
        let right = Pos2::new((a.left() - 14.0).min(r.right() - 110.0), r.center().y);
        let b = q.text(right, egui::Align2::RIGHT_CENTER, &p.name()[6..], FontId::proportional(11.5), TEXT_FAINT());
        let line = |t: String, size: f32, y: f32, c: Color32, cut_start: bool| {
            let room = (b.left() - 14.0 - r.left() - 10.0).max(40.0);
            let t = if cut_start { crate::verify_ui::tail(&t, (room / (size * 0.56)) as usize) } else { t };
            let mut job = egui::text::LayoutJob::simple_singleline(t, FontId::proportional(size), c);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let g = q.layout_job(job);
            q.galley(Pos2::new(r.left() + 10.0, y), g, c);
        };
        line(name_of(&e.path), 13.5, r.top() + 4.0, if missing { TEXT_FAINT() } else { STRONG() }, false);
        line(e.path.parent().map(|d| d.display().to_string()).unwrap_or_default(), 11.0, r.top() + 23.0, TEXT_FAINT(), true);
        if resp.on_hover_text(e.path.display().to_string()).clicked() {
            if missing {
                bad = Some(i);
            } else {
                *go = Some((p, Some(e.path.clone())));
            }
        }
    }
    if let Some(i) = bad {
        let e = st.launcher.recent.remove(i);
        st.launcher.msg = Some(format!("{} is not there any more, so it was taken off the list.", e.path.display()));
        write_recent(st);
    }
    crate::updates::first_start(st, ui);
}

fn footer(st: &mut State, ui: &mut egui::Ui, ctx: &egui::Context) {
    egui::Panel::bottom("launch_foot").frame(egui::Frame::new().fill(BG()).inner_margin(Margin::symmetric(16, 7))).show(ui, |ui| {
        ui.horizontal(|ui| {
            let r = ui.label(RichText::new(format!("Upfit {} · {}", crate::about::version(), crate::about::LICENCE)).size(11.5).color(TEXT_DIM()));
            probe_in(ui, "launch_version", r.rect);
            let r = ui.add(egui::Button::new(RichText::new("About").size(11.5)).frame(false));
            probe_in(ui, "launch_about", r.rect);
            if r.clicked() {
                crate::about::open(st);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                start_setting(st, ui, "launch");
            });
        });
    });
    let _ = ctx;
}

/// "Do not show this at start, open ... directly", on the start screen and in the settings window.
/// Laid out from the right when `ui` is.
pub fn start_setting(st: &mut State, ui: &mut egui::Ui, from: &str) {
    let was = st.launcher.start;
    let mut direct = was.is_some();
    let mut p = was.unwrap_or(editor_product(st));
    let right = ui.layout().prefer_right_to_left();
    let combo = |ui: &mut egui::Ui, p: &mut Product| {
        let r = egui::ComboBox::from_id_salt(format!("{from}_start_product")).selected_text(p.name()).width(120.0).show_ui(ui, |ui| {
            for x in Product::LIVE {
                let r = ui.selectable_value(p, x, x.name());
                probe(&format!("{from}_start_{}", x.id()), r.rect);
            }
        });
        probe_in(ui, &format!("{from}_start_product"), r.response.rect);
    };
    if right {
        combo(ui, &mut p);
    }
    let r = ui.checkbox(&mut direct, "Skip the start screen and open");
    probe_in(ui, &format!("{from}_start_direct"), r.rect);
    if !right {
        combo(ui, &mut p);
    }
    // picking another product in the list also means "open it directly"
    let picked = p != was.unwrap_or(editor_product(st));
    let now = (direct || picked).then_some(p);
    if now != was {
        st.launcher.start = now;
        crate::selected_mode::save(st);
    }
}

// ------------------------------------------------------------------------------ Upfit Check

/// The page of Upfit Check: the verifier and nothing else.
pub fn check_page(st: &mut State, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    egui::Panel::top("check_head").frame(egui::Frame::new().fill(BG_DARK()).inner_margin(Margin::symmetric(14, 8))).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.label(RichText::new("upfit").font(FontId::new(19.0, theme::bold())).color(STRONG()));
            ui.label(RichText::new("check").size(19.0).color(TEXT()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui.button("About");
                probe_in(ui, "check_about", r.rect);
                if r.clicked() {
                    crate::about::open(st);
                }
                let r = ui.button("Start screen");
                probe_in(ui, "check_start_screen", r.rect);
                if crate::icons::tip(r, "app.start_screen", None).clicked() {
                    show(st, &ctx);
                }
            });
        });
    });
    egui::CentralPanel::default().frame(egui::Frame::new().fill(BG()).inner_margin(Margin::same(14))).show(ui, |ui| crate::verify_ui::page(st, ui));
}

// ------------------------------------------------------------------------------ scripts

/// `until:screen=check`, `until:launch-ready` (the disk answered), `until:file-open`.
pub fn until(st: &State, cond: &str) -> Option<bool> {
    let (c, n) = cond.split_once('=').unwrap_or((cond, ""));
    Some(match c {
        "screen" => format!("{:?}", st.launcher.screen).to_lowercase() == n,
        "launch-ready" => st.launcher.peek.is_some(),
        "file-open" => st.scene.is_some() && !st.is_loading(),
        _ => return None,
    })
}

/// `launchdump`: everything a script asserts, on one line.
pub fn dump(st: &State) -> String {
    let l = &st.launcher;
    let left = l.peek.as_ref().and_then(|p| p.left.as_ref()).map(|x| format!("{} | {} | {:?} | {} to do", name_of(&x.path), x.glance.when, x.glance.at, x.glance.to_do));
    format!(
        "launchdump: screen {:?} product {} title {:?} preset {} | focus {} back {:?} | start {} | recent {} [{}] missing {} | left {left:?} | msg {:?} | icon {:?} | 3D made {} model {} | {}",
        l.screen,
        product(st).id(),
        st.window_title,
        st.ws.preset,
        if l.focused.is_empty() { "-" } else { &l.focused },
        l.back,
        l.start.map_or("screen", Product::id),
        l.recent.len(),
        l.recent.iter().map(|r| format!("{}:{}", name_of(&r.path), r.product)).collect::<Vec<_>>().join(", "),
        l.peek.as_ref().map_or(0, |p| p.missing.len()),
        l.msg,
        art(st),
        st.renderer.is_made(),
        st.scene.as_ref().map_or("-", |s| s.file_name.as_str()),
        crate::presence::dump(st),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_a_start_with_nothing_to_do_shows_the_start_screen() {
        assert_eq!(starts_on(&[], false, None), (Screen::Launcher, None));
        assert_eq!(starts_on(&g(&["log", "size", "ui_scale", "no_vsync"]), false, None), (Screen::Launcher, None));
        // every other argument starts as before, whatever the setting says
        use clap::CommandFactory;
        let mut n = 0;
        for a in crate::Args::command().get_arguments() {
            let id = a.get_id().as_str();
            if NEUTRAL.contains(&id) || ["start_screen", "check"].contains(&id) {
                continue;
            }
            n += 1;
            for s in [None, Some(Product::Sirens), Some(Product::Check)] {
                assert_eq!(starts_on(&g(&["log", id]), false, s), (Screen::Editor, None), "{id}");
            }
        }
        assert!(n > 100, "{n} arguments looked at");
        assert!(NEUTRAL.iter().all(|x| crate::Args::command().get_arguments().any(|a| a.get_id() == *x)));
    }

    #[test]
    fn the_setting_opens_a_product_directly() {
        assert_eq!(starts_on(&[], false, Some(Product::Studio)), (Screen::Editor, Some(Product::Studio)));
        assert_eq!(starts_on(&[], false, Some(Product::Sirens)), (Screen::Editor, Some(Product::Sirens)));
        assert_eq!(starts_on(&[], false, Some(Product::Check)), (Screen::Check, None));
        assert_eq!(starts_on(&g(&["start_screen"]), false, Some(Product::Studio)), (Screen::Launcher, None));
        assert_eq!(starts_on(&g(&["check", "files"]), true, None), (Screen::Check, None));
        assert_eq!(Product::parse("guard"), None, "a product that is not built cannot be the start");
    }

    #[test]
    fn every_product_has_an_icon_of_its_own() {
        let icons: std::collections::HashSet<Vec<u8>> = Product::ALL.iter().map(|p| brand::window_icon(p.art()).rgba).collect();
        assert_eq!(icons.len(), Product::ALL.len());
        assert!(!icons.contains(&brand::window_icon(Art::Mark).rgba));
        assert!(!Product::LIVE.contains(&Product::Guard));
    }

    #[test]
    fn a_dropped_file_goes_where_it_belongs() {
        let d = |door, p: &str, dir| drop_on(door, Path::new(p), dir, Product::Studio);
        assert_eq!(d(Some(Product::Sirens), "a/car.z3d", false), Ok(Product::Sirens));
        assert_eq!(d(None, "a/car.UPFIT", true), Ok(Product::Studio), "a project is a folder");
        assert_eq!(d(None, "a/handling.meta", false), Ok(Product::Check));
        assert_eq!(d(None, "a/pack", true), Ok(Product::Check));
        assert_eq!(d(Some(Product::Check), "a/car.z3d", false), Ok(Product::Check));
        assert!(d(Some(Product::Studio), "a/pack", true).unwrap_err().contains("Upfit Check"));
        assert!(d(Some(Product::Guard), "a/car.z3d", false).unwrap_err().contains("not built"));
        assert!(d(None, "a/song.mp3", false).unwrap_err().contains("song.mp3"));
        assert_eq!(drop_on(None, Path::new("x.z3d"), false, Product::Sirens), Ok(Product::Sirens));
    }

    #[test]
    fn recent_files_are_listed_once() {
        let mut l = vec![];
        for i in 0..20 {
            remember(&mut l, Path::new(&format!("C:/cars/{i}.z3d")), Product::Studio, String::new());
        }
        assert_eq!((l.len(), name_of(&l[0].path).as_str()), (MAX_RECENT, "19.z3d"));
        remember(&mut l, Path::new("c:\\CARS\\15.z3d"), Product::Sirens, String::new());
        assert_eq!((l.len(), l[0].product.as_str()), (MAX_RECENT, "sirens"));
        assert_eq!(l.iter().filter(|r| r.path.to_string_lossy().contains("15")).count(), 1);
        // an entry of a newer build with an unknown product still opens
        let f: RecentFile = serde_json::from_str(r#"{"items":[{"path":"C:/x.upfit","product":"guard","new":1}]}"#).unwrap();
        assert_eq!((Product::parse(&f.items[0].product).unwrap_or_default(), name_of(&f.items[0].path).as_str()), (Product::Studio, "x"));
    }
}
