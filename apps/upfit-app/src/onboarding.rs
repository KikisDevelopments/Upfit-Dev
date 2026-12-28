//! Round 204: the set-up at the first start (welcome, layout, game folder, the three programs, the first car), as
//! drawn in round 193. It comes up once by itself: after a new install, and once for people whose settings are from
//! a version before it. Help > "Set-up and first steps…" opens it again. The guides are in `guides.rs`.
//!
//! What was seen is kept in `editor_settings.json` under `setup` and `guides`. A file without `setup` is from before
//! this round. Nothing else is written unless the user presses the main button of the layout or the folder screen.
//!
//! Switched off in runs with a script, a screenshot or a benchmark, unless `UPFIT_SCRIPT_SETUP` is set, and in every
//! run with `UPFIT_NO_SETUP`.

use std::path::PathBuf;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use serde::{Deserialize, Serialize};

use crate::app::State;
use crate::brand::{self, Art};
use crate::keys::{Btn, Keymap, MouseBind, NavStyle, Preset};
use crate::launcher::{self, Product, Screen};
use crate::layout::{self, WorkspaceFile};
use crate::setup_art::{self as art, lerp, rich, Pic};
use crate::theme::{self, ACCENT, BG, BG_DARK, BG_INPUT, BORDER, ORANGE, STRONG, TEXT, TEXT_DIM};
use crate::tokens::Theme;
use crate::ui_script::{probe_in, shown};
use crate::workspace::Todo;

// ------------------------------------------------------------------------------ what was seen

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Layout,
    #[cfg(windows)]
    Folder,
    Programs,
    FirstCar,
}

impl Step {
    pub const ALL: &'static [Step] = &[
        Step::Welcome,
        Step::Layout,
        #[cfg(windows)]
        Step::Folder,
        Step::Programs,
        Step::FirstCar,
    ];

    /// (name in the settings file, name in the list)
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Step::Welcome => ("welcome", "Welcome"),
            Step::Layout => ("layout", "Layout"),
            #[cfg(windows)]
            Step::Folder => ("game_folder", "Game folder"),
            Step::Programs => ("programs", "Three programs"),
            Step::FirstCar => ("first_car", "First car"),
        }
    }
    fn place(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
    fn next(self) -> Option<Step> {
        Self::ALL.get(self.place() + 1).copied()
    }
    fn back(self) -> Option<Step> {
        self.place().checked_sub(1).map(|i| Self::ALL[i])
    }
}

const DONE: &str = "done";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Setup {
    /// the screen it stopped at, or "done"
    at: String,
    /// there were settings before this set-up existed
    #[serde(default)]
    had_beta: bool,
}

/// The part of `editor_settings.json` that belongs to the set-up and the guides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// `None`: this Upfit was never started before
    #[serde(default, skip_serializing_if = "Option::is_none")]
    setup: Option<Setup>,
    #[serde(default)]
    pub guides: crate::guides::Seen,
}

impl Seen {
    /// The first start of an Upfit that has the set-up.
    fn begin(&mut self, had_settings: bool) {
        self.setup.get_or_insert_with(|| Setup { at: Step::Welcome.names().0.into(), had_beta: had_settings });
    }
    /// Where to go on. `None`: it was finished or skipped.
    fn open_at(&self) -> Option<Step> {
        let at = self.setup.as_ref().map_or("", |s| s.at.as_str());
        (at != DONE).then(|| Step::ALL.iter().copied().find(|s| s.names().0 == at).unwrap_or(Step::Welcome))
    }
    fn reached(&mut self, s: Step) {
        self.begin(false);
        if let Some(x) = self.setup.as_mut().filter(|x| x.at != DONE) {
            x.at = s.names().0.into();
        }
    }
    fn finish(&mut self) {
        self.begin(false);
        if let Some(x) = &mut self.setup {
            x.at = DONE.into();
        }
    }
    fn had_beta(&self) -> bool {
        self.setup.as_ref().is_some_and(|s| s.had_beta)
    }
}

/// Files an Upfit before this round leaves in its settings folder.
fn had_settings() -> bool {
    let d = upfit_export::game::config_dir();
    ["workspace.json", "workspace_studio.json", "editor_settings.json", "view_settings.json"].iter().any(|f| d.join(f).is_file()) || upfit_export::game::folders().state.join("recent.json").is_file()
}

// ------------------------------------------------------------------------------ the layout choice

/// The three to choose from: (id, name, line under the name, keys)
const CARDS: [(&str, &str, &str, Preset); 3] = [
    ("upfit", "Upfit", "If you are new to 3D", Preset::Upfit),
    ("zmodeler", "ZModeler", "If you come from ZModeler 3", Preset::Zmodeler),
    ("blender", "Blender", "If you come from Blender", Preset::Blender),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    /// the layout the user has, when it is not simply one of the three
    Own,
    Card(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Colours {
    /// those of the layout; "Keep mine" when the user has colours of their own
    Match,
    Dark,
    Light,
}

/// The user's Studio workspace, and what was chosen.
#[derive(Clone, Debug)]
struct Look {
    now: WorkspaceFile,
    own: bool,
    /// the user changed colours
    mine: bool,
    pick: Pick,
    colours: Colours,
}

/// What pressing the main button of the layout screen does. Carried out by the app, which has the panels.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// save the workspace as it is under this name first
    save_as: Option<String>,
    before: Theme,
    studio: WorkspaceFile,
    new_layout: bool,
}

impl Plan {
    pub fn todo(&self) -> Vec<Todo> {
        self.save_as.iter().cloned().map(Todo::SaveAs).chain([Todo::Apply(Box::new(self.studio.clone()))]).collect()
    }
}

/// The same colours; text size, spacing and scale are settings of their own.
fn same_colours(a: &Theme, b: &Theme) -> bool {
    a.id == b.id && a.light == b.light && a.colors == b.colors
}

fn is_builtin(t: &Theme) -> bool {
    Theme::builtin(&t.id).is_some_and(|b| same_colours(&b, t))
}

/// The colours of `colours` with the sizes of `sizes`.
fn with_sizes(colours: Theme, sizes: &Theme) -> Theme {
    Theme { font_delta: sizes.font_delta, ui_scale: sizes.ui_scale, density: sizes.density, ..colours }
}

fn theme_of(preset: &str) -> Theme {
    layout::builtin(preset).map(|f| f.theme).unwrap_or_default()
}

/// Is this more than one of the three as Upfit made it? Colours do not count, they have a row of their own.
fn is_own(f: &WorkspaceFile) -> bool {
    let Some(b) = layout::builtin(&f.preset).filter(|_| CARDS.iter().any(|c| c.0 == f.preset)) else { return true };
    f.custom || f.name != b.name || f.keymap != b.keymap || f.navigation != b.navigation || !crate::preset_rev::is_untouched(&b.layout, &f.layout)
}

impl Look {
    fn new(now: WorkspaceFile) -> Look {
        let own = is_own(&now);
        let builtin = is_builtin(&now.theme);
        let colours = match now.theme.id.as_str() {
            _ if !builtin || same_colours(&now.theme, &theme_of(&now.preset)) => Colours::Match,
            "light" => Colours::Light,
            "upfit-dark" => Colours::Dark,
            _ => Colours::Match,
        };
        // a built-in theme that belongs to another layout is a choice of the user too
        let mine = !builtin || colours == Colours::Match && !same_colours(&now.theme, &theme_of(&now.preset));
        let pick = if own { Pick::Own } else { Pick::Card(CARDS.iter().position(|c| c.0 == now.preset).unwrap_or(0)) };
        Look { now, own, mine, pick, colours }
    }

    /// The workspace that is asked for.
    fn wanted(&self) -> WorkspaceFile {
        let mut f = match self.pick {
            Pick::Card(i) if self.own || CARDS[i].0 != self.now.preset => layout::builtin(CARDS[i].0).unwrap_or_else(|| self.now.clone()),
            _ => self.now.clone(),
        };
        let colours = match self.colours {
            Colours::Match if self.mine => self.now.theme.clone(),
            Colours::Match => theme_of(&f.preset),
            Colours::Dark => Theme::default(),
            Colours::Light => Theme::builtin("light").unwrap_or_default(),
        };
        // a spelled-out built-in theme and a short one are the same: keep what the file has
        f.theme = if same_colours(&colours, &self.now.theme) { self.now.theme.clone() } else { with_sizes(colours, &self.now.theme) };
        f
    }

    /// `None`: everything is that way already.
    fn plan(&self, taken: &[String]) -> Option<Plan> {
        let studio = self.wanted();
        let new_layout = !matches!(self.pick, Pick::Own) && (self.own || studio.preset != self.now.preset);
        let new_colours = !same_colours(&studio.theme, &self.now.theme);
        if !new_layout && !new_colours {
            return None;
        }
        // nothing the user made is lost: an own layout, or own colours, are saved first
        let lose = new_layout && self.own || new_colours && !is_builtin(&self.now.theme);
        Some(Plan { save_as: lose.then(|| free_name(&self.now.name, taken)), before: self.now.theme.clone(), studio, new_layout })
    }

    fn name(&self) -> &'static str {
        match self.pick {
            Pick::Own => "Your own",
            Pick::Card(i) => CARDS[i].1,
        }
    }
}

/// A name for the user's workspace that no saved one has.
fn free_name(name: &str, taken: &[String]) -> String {
    let base = if layout::BUILTIN.iter().any(|b| b.1 == name) { "My layout" } else { name };
    let free = |n: &String| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} {i}") }).find(free).unwrap_or_default()
}

/// Sirens opened for the first time: its own panels, with the mouse, keys and colours of Studio.
pub fn first_sirens(studio: &WorkspaceFile) -> WorkspaceFile {
    let f = layout::builtin("sirens").unwrap_or_else(|| studio.clone());
    WorkspaceFile { keymap: studio.keymap.clone(), navigation: studio.navigation.clone(), theme: studio.theme.clone(), ..f }
}

/// Sirens was used before: it takes what was chosen here. Its panels stay, and so do keys, mouse and colours the
/// user changed there.
fn follow(sirens: &mut WorkspaceFile, p: &Plan) {
    if p.new_layout {
        if sirens.keymap.changes.is_empty() {
            sirens.keymap = p.studio.keymap.clone();
        }
        if Preset::ALL.iter().any(|x| NavStyle::preset(*x) == sirens.navigation) {
            sirens.navigation = p.studio.navigation.clone();
        }
    }
    if !same_colours(&p.before, &p.studio.theme) && (is_builtin(&sirens.theme) || same_colours(&sirens.theme, &p.before)) {
        sirens.theme = with_sizes(p.studio.theme.clone(), &sirens.theme);
    }
}

/// After Studio has its new layout. `keep`: workspaces are written to the settings folder.
pub fn sirens_follow(st: &mut State, keep: bool, p: &Plan) {
    let file = layout::product_path(Product::Sirens);
    let there = st.ws.other.take().filter(|f| f.preset == "sirens").or_else(|| keep.then(|| WorkspaceFile::load_kept(&file, "Your saved workspace")).flatten());
    let Some(mut f) = there else { return };
    follow(&mut f, p);
    if keep {
        if let Err(e) = f.save(&file) {
            log::warn!("{e}");
        }
    }
    st.ws.other = Some(f);
}

/// The Studio workspace while Sirens is the one in use.
pub fn kept_studio(st: &State, keep: bool) -> WorkspaceFile {
    let file = || {
        let mut f = keep.then(|| WorkspaceFile::load_kept(&layout::product_path(Product::Studio), "Your saved workspace")).flatten()?;
        let _ = crate::preset_rev::settle(&mut f);
        Some(f)
    };
    st.ws.other.clone().filter(|f| f.preset != "sirens").or_else(file).unwrap_or_else(|| layout::builtin("upfit").unwrap())
}

// ------------------------------------------------------------------------------ the game folder

#[derive(Default)]
struct Folder {
    asked: bool,
    looking: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    dir: Option<PathBuf>,
    /// why the chosen folder is not the right one
    wrong: Option<String>,
    used: Option<bool>,
}

#[cfg(windows)]
mod game_folder {
    use std::path::{Path, PathBuf};

    use upfit_export::game::{config_dir, detect_gta_dir, GameSettings};

    /// `None` = it is the right folder.
    pub fn fault(d: &Path) -> Option<String> {
        if d.join("GTA5.exe").is_file() {
            return None;
        }
        Some(if d.join("GTA5_Enhanced.exe").is_file() { "This is GTA V Enhanced. Upfit needs the folder of GTA V Legacy.".into() } else { format!("There is no GTA5.exe in {}", d.display()) })
    }

    /// The saved folder, else the one Upfit finds.
    pub fn look() -> Option<PathBuf> {
        let saved = || GameSettings::path().is_file().then(|| GameSettings::load_or_detect().gta_dir);
        saved().filter(|d| fault(d).is_none()).or_else(detect_gta_dir)
    }

    pub fn keep(dir: &Path) -> std::io::Result<()> {
        let p = GameSettings::path();
        let mut s = if p.is_file() { GameSettings::load_or_detect() } else { GameSettings { park_dir: config_dir().join("parked"), ..Default::default() } };
        if s.gta_dir == dir && p.is_file() {
            return Ok(());
        }
        s.gta_dir = dir.to_path_buf();
        crate::settings_file::write(&p, &s)
    }
}

/// Scripted runs: what looking for the game finds (`none` = nothing), and what the folder window returns.
#[cfg(windows)]
fn scripted_folder(st: &State, name: &str) -> Option<Option<PathBuf>> {
    let v = std::env::var_os(name).filter(|_| !st.args.ui_script.is_empty())?;
    Some((v != "none").then(|| v.into()))
}

#[cfg(windows)]
fn look_for_game(st: &mut State, ctx: &egui::Context) {
    let fixed = scripted_folder(st, "UPFIT_SETUP_GTA");
    let Some(run) = st.onboarding.run.as_mut() else { return };
    let (tx, rx) = std::sync::mpsc::channel();
    let c = ctx.clone();
    // it asks the registry and looks at drives: not in the window's own thread
    let t = std::thread::Builder::new().name("upfit-find-game".into()).spawn(move || {
        let _ = tx.send(fixed.unwrap_or_else(game_folder::look));
        c.request_repaint();
    });
    run.folder = Folder { asked: true, looking: t.is_ok().then_some(rx), ..Default::default() };
}

#[cfg(windows)]
fn choose_folder(st: &mut State) {
    let picked = scripted_folder(st, "UPFIT_SETUP_PICK").unwrap_or_else(|| rfd::FileDialog::new().set_title("Choose the folder that holds GTA5.exe").pick_folder());
    if let (Some(d), Some(run)) = (picked, st.onboarding.run.as_mut()) {
        run.folder.wrong = game_folder::fault(&d);
        if run.folder.wrong.is_none() {
            run.folder.dir = Some(d);
        }
    }
}

/// The folder is kept. False: it could not be written, and the screen says so.
#[cfg(windows)]
fn use_folder(st: &mut State) -> bool {
    let Some(d) = st.onboarding.run.as_ref().and_then(|r| r.folder.dir.clone()) else { return false };
    if st.onboarding.save_to.is_some() {
        if let Err(e) = game_folder::keep(&d) {
            if let Some(run) = st.onboarding.run.as_mut() {
                run.folder.wrong = Some(format!("The folder could not be saved: {e}"));
            }
            return false;
        }
    }
    st.export.settings.gta_dir = d;
    true
}

// ------------------------------------------------------------------------------ state

#[derive(Default)]
pub struct Onboarding {
    pub seen: Seen,
    /// an older Upfit was here
    had: bool,
    /// `None`: nothing is written (scripted runs without a settings folder of their own)
    save_to: Option<PathBuf>,
    /// set-up and guides may come up by themselves
    pub auto: bool,
    run: Option<Run>,
    pub guide: crate::guides::Guide,
}

impl Onboarding {
    /// Made before anything else of the start: later there are files of this start in the settings folder.
    pub fn new() -> Onboarding {
        Onboarding { had: had_settings(), ..Default::default() }
    }
}

/// Where the user goes when it is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Back {
    Start,
    To(Product),
}

struct Run {
    step: Step,
    back: Back,
    /// opened from a menu, not by itself
    again: bool,
    /// read when the layout screen opens
    look: Option<Look>,
    /// name of the chosen layout, for the list
    chosen: Option<&'static str>,
    folder: Folder,
    /// colours on screen while they are tried out
    trying: Option<Theme>,
}

pub enum Ask {
    Layout(Box<Plan>),
    File,
}

pub fn save(st: &State) {
    let o = &st.onboarding;
    if let Some(Err(e)) = o.save_to.as_ref().map(|p| crate::settings_file::write(p, &o.seen)) {
        log::warn!("not remembered that the set-up or a guide was seen: {e}");
    }
}

/// Where a start with nothing to do lands. `None`: there is a file or a command. The switches of a test run do not count.
fn plain_start(given: &[String], check: bool, scripted: bool, setting: Option<Product>) -> Option<Back> {
    // "Args" is the name clap gives to all of them together
    let test = ["Args", "ui_script", "window_shot", "addon_root", "start_screen"];
    let given: Vec<String> = given.iter().filter(|g| !(scripted && test.contains(&g.as_str()))).cloned().collect();
    if given.iter().any(|g| g == "start_screen") || launcher::starts_on(&given, check, None).0 != Screen::Launcher {
        return None;
    }
    Some(match launcher::starts_on(&given, check, setting) {
        (Screen::Check, _) => Back::To(Product::Check),
        (_, Some(p)) => Back::To(p),
        _ => Back::Start,
    })
}

/// At start, after the start screen or the program was chosen: the set-up goes in front of it.
pub fn init(st: &mut State) {
    let a = &st.args;
    let scripted = a.window_shot.is_some() || a.screenshot.is_some() || !a.ui_script.is_empty() || a.bench.is_some();
    let on = std::env::var_os("UPFIT_NO_SETUP").is_none() && (!scripted || std::env::var_os("UPFIT_SCRIPT_SETUP").is_some());
    let plain = plain_start(&a.given, a.check, scripted, st.launcher.start);
    st.onboarding.auto = on;
    if scripted && std::env::var_os("UPFIT_CONFIG_DIR").is_none() {
        return;
    }
    let path = crate::selected_mode::settings_path();
    if let Some(s) = crate::settings_file::read(&path, "Your editor settings", Seen::default()) {
        st.onboarding.seen = s;
    }
    st.onboarding.save_to = Some(path);
    if !on {
        return;
    }
    if st.onboarding.seen.setup.is_none() {
        // written at once: after a start with a file the other settings would look like an older Upfit's
        st.onboarding.seen.begin(st.onboarding.had);
        save(st);
    }
    let (Some(step), Some(back)) = (st.onboarding.seen.open_at(), plain) else { return };
    // the way to that program is taken when the set-up is over
    st.ws.todo.clear();
    begin(st, step, back, false);
}

fn begin(st: &mut State, step: Step, back: Back, again: bool) {
    st.onboarding.run = Some(Run { step, back, again, look: None, chosen: None, folder: Folder::default(), trying: None });
    st.launcher.screen = Screen::Setup;
}

/// From a menu or the start screen.
pub fn open(st: &mut State) {
    let back = match st.launcher.screen {
        Screen::Setup => return,
        Screen::Launcher => Back::Start,
        _ => Back::To(launcher::product(st)),
    };
    begin(st, Step::Welcome, back, true);
}

/// Finished or skipped. Everything that was not confirmed is as before.
fn close(st: &mut State, ctx: &egui::Context, back: Option<Back>) {
    let Some(run) = st.onboarding.run.take() else { return };
    st.onboarding.seen.finish();
    save(st);
    if run.trying.is_some() {
        theme::install(ctx, &st.ws.theme);
    }
    st.launcher.screen = if st.launcher.visited { Screen::Editor } else { Screen::Launcher };
    match back.unwrap_or(run.back) {
        Back::Start => launcher::show(st, ctx),
        Back::To(p) => launcher::enter(st, p),
    }
}

fn go(st: &mut State, ctx: &egui::Context, to: Step) {
    let Some(run) = st.onboarding.run.as_mut() else { return };
    run.step = to;
    run.look = None;
    if run.trying.take().is_some() {
        theme::install(ctx, &st.ws.theme);
    }
    st.onboarding.seen.reached(to);
    save(st);
}

/// The layout screen is open and does not know the user's workspace yet.
pub fn wants_layout(st: &State) -> bool {
    st.onboarding.run.as_ref().is_some_and(|r| r.step == Step::Layout && r.look.is_none())
}

pub fn layout_is(st: &mut State, now: WorkspaceFile) {
    if let Some(r) = st.onboarding.run.as_mut() {
        r.look = Some(Look::new(now));
    }
}

// ------------------------------------------------------------------------------ the ways back to it

/// At the top of the Help menu.
pub fn help_menu(st: &mut State, ui: &mut egui::Ui) {
    let r = crate::menu::btn(ui, "", "Set-up and first steps…");
    crate::ui_script::probe("menu_setup", r.rect);
    if r.clicked() {
        ui.close();
        open(st);
    }
    let p = launcher::product(st);
    let r = crate::menu::btn(ui, "", format!("Guide to {}", p.name()));
    crate::ui_script::probe("menu_guide", r.rect);
    if r.clicked() {
        ui.close();
        crate::guides::start(st, p);
    }
    ui.separator();
}

/// Beside "About" on the start screen.
pub fn link(st: &mut State, ui: &mut egui::Ui) {
    let r = ui.add(egui::Button::new(RichText::new("Set-up and first steps").size(theme::pt(11.5))).frame(false));
    probe_in(ui, "launch_setup", r.rect);
    if r.clicked() {
        open(st);
    }
}

// ------------------------------------------------------------------------------ the screens

/// What the buttons at the bottom ask for.
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Next,
    Back,
    Skip,
    /// the second button of the folder and the last screen
    Other,
    To(Step),
}

fn button(ui: &mut egui::Ui, text: &str, main: bool, name: &str) -> bool {
    let b = egui::Button::new(RichText::new(text).color(if main { theme::MAIN_TEXT() } else { TEXT() })).min_size(Vec2::new(64.0, 32.0));
    let r = ui.scope(|ui| {
        ui.spacing_mut().button_padding.x = 16.0;
        ui.add(if main { b.fill(ACCENT()) } else { b })
    });
    let r = r.inner;
    probe_in(ui, name, r.rect);
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(2.0), theme::rad(4), Stroke::new(2.0, theme::FOCUS()), StrokeKind::Outside);
    }
    r.clicked()
}

pub fn screen(st: &mut State, ui: &mut egui::Ui) -> Option<Ask> {
    let ctx = ui.ctx().clone();
    let Some(run) = st.onboarding.run.as_mut() else {
        // cannot happen; never leave the user on an empty screen
        st.launcher.screen = Screen::Launcher;
        return None;
    };
    // the chosen colours are shown at once; they are only kept with the main button
    if let Some(t) = run.look.as_ref().map(|l| l.wanted().theme) {
        if run.trying.as_ref().unwrap_or(&st.ws.theme) != &t {
            theme::install(&ctx, &t);
            run.trying = Some(t);
        }
    }
    #[cfg(windows)]
    if run.step == Step::Folder {
        if let Some(d) = run.folder.looking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            run.folder.dir = d;
            run.folder.looking = None;
        }
        if !run.folder.asked {
            look_for_game(st, &ctx);
        }
    }
    let run = st.onboarding.run.as_ref()?;
    let step = run.step;
    shown("setup_step", &step.names().0);
    let full = ctx.content_rect();
    // 0 = 1280 x 720 and smaller, 1 = 1920 x 1080 and larger
    let k = ((full.width() - 1280.0) / 640.0).min((full.height() - 720.0) / 360.0).clamp(0.0, 1.0);
    let list = full.width() >= 1000.0;
    let mut act = None;
    bottom(st, ui, k, &mut act);
    if list {
        steps(st, ui, k, &mut act);
    }
    let mut folder = None;
    egui::CentralPanel::default().frame(egui::Frame::new().fill(BG())).show(ui, |ui| {
        let (left, right) = (lerp(28.0, 72.0, k), lerp(28.0, 100.0, k));
        let top = lerp(20.0, 84.0, k);
        let tall = ui.available_height();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let w = (ui.available_width() - left - right).min(1400.0);
            egui::Frame::new().inner_margin(Margin { left: left as i8, right: 0, top: top as i8, bottom: 8 }).show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                let page = Page { w, h: tall - top - 12.0, k };
                match step {
                    Step::Welcome => welcome(st, ui, &page),
                    Step::Layout => layout_page(st, ui, &page),
                    #[cfg(windows)]
                    Step::Folder => folder = folder_page(st, ui, &page),
                    Step::Programs => programs(ui, &page),
                    Step::FirstCar => first_car(st, ui, &page),
                }
            });
        });
    });
    // keys: Enter = the main button, Esc = one screen back, never out of all of them
    // while the question about unsaved changes is in front, nothing behind it acts
    if st.import.unsaved.is_some() {
        act = None;
    } else {
        if ctx.memory(|m| m.focused().is_none()) && crate::keys::take_ctx(&ctx, "confirm") {
            act = Some(Act::Next);
        }
        if crate::keys::take_ctx(&ctx, "cancel") {
            act = Some(Act::Back);
        }
    }
    #[cfg(windows)]
    match folder {
        Some(FolderDo::Choose) => choose_folder(st),
        Some(FolderDo::Again) => look_for_game(st, &ctx),
        None => {}
    }
    #[cfg(not(windows))]
    let _: Option<()> = folder;
    act.and_then(|a| perform(st, &ctx, a))
}

/// The whole state machine of the screens.
fn perform(st: &mut State, ctx: &egui::Context, a: Act) -> Option<Ask> {
    let run = st.onboarding.run.as_mut()?;
    let step = run.step;
    let on = |st: &mut State| {
        if let Some(n) = step.next() {
            go(st, ctx, n);
        }
    };
    match (a, step) {
        (Act::Skip, _) => close(st, ctx, None),
        (Act::To(s), _) => go(st, ctx, s),
        (Act::Back, _) => match step.back() {
            Some(s) => go(st, ctx, s),
            None if run.again => close(st, ctx, None),
            None => {}
        },
        (Act::Next, Step::Layout) => {
            let taken: Vec<String> = st.ws.saved.iter().map(|s| s.0.clone()).collect();
            let look = run.look.as_ref()?;
            let plan = look.plan(&taken);
            run.chosen = Some(look.name());
            if plan.is_some() {
                // from here on they are the user's colours: nothing to put back
                run.trying = None;
            }
            on(st);
            return plan.map(|p| Ask::Layout(Box::new(p)));
        }
        #[cfg(windows)]
        (Act::Next, Step::Folder) => {
            if run.folder.dir.is_none() {
                choose_folder(st);
            } else if use_folder(st) {
                if let Some(run) = st.onboarding.run.as_mut() {
                    run.folder.used = Some(true);
                }
                on(st);
            }
        }
        #[cfg(windows)]
        (Act::Other, Step::Folder) => {
            run.folder.used = Some(false);
            on(st);
        }
        (Act::Next, Step::FirstCar) => {
            close(st, ctx, Some(Back::Start));
            return Some(Ask::File);
        }
        (Act::Other, Step::FirstCar) => close(st, ctx, Some(Back::Start)),
        _ => on(st),
    }
    None
}

/// The bar at the bottom.
fn bottom(st: &State, ui: &mut egui::Ui, k: f32, act: &mut Option<Act>) {
    let Some(run) = &st.onboarding.run else { return };
    let main = match run.step {
        Step::Welcome => "Choose my layout".to_string(),
        Step::Layout => match run.look.as_ref().map(|l| l.pick) {
            Some(Pick::Card(i)) => format!("Use {} layout", CARDS[i].1),
            _ => "Keep my layout".into(),
        },
        #[cfg(windows)]
        Step::Folder => if run.folder.dir.is_some() { "Use this folder".into() } else { String::new() },
        Step::Programs => "Show me the first car".into(),
        Step::FirstCar => "Open file…".into(),
    };
    let other = match run.step {
        #[cfg(windows)]
        Step::Folder => "Decide later",
        Step::FirstCar => "Go to the start screen",
        _ => "",
    };
    shown("setup_main", &main);
    let pad = lerp(22.0, 78.0, k);
    let right = if ui.ctx().content_rect().width() >= 1000.0 { lerp(28.0, 100.0, k) } else { 28.0 };
    egui::Panel::bottom("setup_foot").exact_size(lerp(52.0, 68.0, k)).resizable(false).show_separator_line(false).frame(egui::Frame::new().fill(BG_DARK()).inner_margin(Margin { left: pad as i8, right: right as i8, top: 0, bottom: 0 })).show(ui, |ui| {
        let r = ui.max_rect();
        ui.painter().hline(r.left() - pad..=r.right() + right, r.top() + 0.5, Stroke::new(1.0, BORDER()));
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if button(ui, if run.again { "Close" } else { "Skip set-up" }, false, "setup_skip") {
                *act = Some(Act::Skip);
            }
            if !run.again && ui.available_width() > 640.0 {
                ui.add_space(4.0);
                ui.label(RichText::new("You find it again under Help.").size(theme::pt(11.0)).color(TEXT_DIM()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !main.is_empty() && button(ui, &main, true, "setup_next") {
                    *act = Some(Act::Next);
                }
                if !other.is_empty() && button(ui, other, false, "setup_later") {
                    *act = Some(Act::Other);
                }
                if run.step.back().is_some() && button(ui, "Back", false, "setup_back") {
                    *act = Some(Act::Back);
                }
            });
        });
    });
}

/// The column on the left: logo, and the five screens by name.
fn steps(st: &State, ui: &mut egui::Ui, k: f32, act: &mut Option<Act>) {
    let Some(run) = &st.onboarding.run else { return };
    let w = lerp(236.0, 440.0, k);
    egui::Panel::left("setup_steps").exact_size(w).resizable(false).show_separator_line(false).frame(egui::Frame::new().fill(BG_DARK())).show(ui, |ui| {
        let r = ui.max_rect();
        ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, BORDER()));
        let logo = lerp(40.0, 66.0, k);
        let at = Pos2::new(r.left() + lerp(22.0, 88.0, k), r.top() + lerp(28.0, 100.0, k));
        brand::paint(ui.painter(), if run.trying.as_ref().unwrap_or(&st.ws.theme).light { Art::WordLight } else { Art::WordDark }, at, logo);
        let (pad, h, gap) = (lerp(12.0, 78.0, k), lerp(46.0, 62.0, k), lerp(6.0, 8.0, k));
        let mut y = at.y + logo + lerp(24.0, 46.0, k);
        for (n, s) in Step::ALL.iter().enumerate() {
            let row = Rect::from_min_size(Pos2::new(r.left() + pad, y), Vec2::new(w - pad - lerp(12.0, 42.0, k), h));
            y += h + gap;
            let (now, past) = (*s == run.step, n < run.step.place());
            let resp = ui.interact(row, ui.scope_id().with(("setup_row", n)), if past { Sense::click() } else { Sense::hover() });
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, past, now, s.names().1));
            probe_in(ui, &format!("setup_screen_{}", n + 1), row);
            let p = ui.painter();
            if now {
                theme::panel_on_page(p, row);
                p.rect_filled(row.shrink(1.0), theme::rad(6), theme::BG_RAISED());
                theme::lit_edge(p, row);
            } else if past && resp.hovered() {
                p.rect_filled(row, theme::rad(6), theme::TAB_HOVER());
            }
            if resp.has_focus() {
                p.rect_stroke(row, theme::rad(6), Stroke::new(2.0, theme::FOCUS()), StrokeKind::Inside);
            }
            let c = Pos2::new(row.left() + lerp(24.0, 28.0, k), row.center().y);
            if past {
                art::tick(p, c, 12.0);
            } else {
                let (fill, edge, text) = if now { (STRONG(), STRONG(), BG_DARK()) } else { (Color32::TRANSPARENT, theme::BTN_ACTIVE(), TEXT_DIM()) };
                p.circle(c, 12.0, fill, Stroke::new(1.5, edge));
                p.text(c, Align2::CENTER_CENTER, n + 1, FontId::new(theme::pt(11.4), theme::bold()), text);
            }
            let below = match s {
                Step::Layout if past => run.chosen.unwrap_or(""),
                #[cfg(windows)]
                Step::Folder if past => run.folder.used.map_or("", |u| if u { "Found" } else { "Later" }),
                _ => "",
            };
            let x = c.x + 26.0;
            let name = FontId::new(theme::pt(15.0), theme::medium());
            let col = if now || past { STRONG() } else { TEXT_DIM() };
            if below.is_empty() {
                p.text(Pos2::new(x, c.y), Align2::LEFT_CENTER, s.names().1, name, col);
            } else {
                p.text(Pos2::new(x, c.y + 1.0), Align2::LEFT_BOTTOM, s.names().1, name, col);
                p.text(Pos2::new(x, c.y + 2.0), Align2::LEFT_TOP, below, FontId::proportional(theme::pt(11.0)), TEXT_DIM());
            }
            if resp.clicked() {
                *act = Some(Act::To(*s));
            }
        }
    });
}

/// Size of the area for a screen, and how roomy the window is (0 to 1).
struct Page {
    w: f32,
    h: f32,
    k: f32,
}

/// The heading of a screen. Returns the height that is left under it.
fn head(ui: &mut egui::Ui, g: &Page, title: &str, below: &str) -> f32 {
    let from = ui.cursor().top();
    ui.add(egui::Label::new(RichText::new(title).font(FontId::new(theme::pt(20.0), theme::bold())).color(STRONG())).wrap());
    ui.add_space(2.0);
    ui.add(egui::Label::new(RichText::new(below).size(theme::pt(15.0)).color(TEXT_DIM())).wrap());
    ui.add_space(lerp(12.0, 24.0, g.k));
    g.h - (ui.cursor().top() - from)
}

/// Cards of the same height side by side: (icon, colour, heading, text).
fn notes(ui: &mut egui::Ui, w: f32, cards: &[(&str, Color32, &str, &str)]) {
    let gap = 14.0;
    let one = (w - gap * (cards.len() as f32 - 1.0)) / cards.len() as f32;
    let texts: Vec<_> = cards.iter().map(|c| ui.painter().layout_job(rich(c.3, theme::pt(13.0), TEXT_DIM(), one - 62.0))).collect();
    let h = texts.iter().map(|t| t.size().y).fold(0.0, f32::max) + 48.0;
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    for (i, (c, t)) in cards.iter().zip(texts).enumerate() {
        let b = Rect::from_min_size(r.min + Vec2::new(i as f32 * (one + gap), 0.0), Vec2::new(one, h));
        art::raised(ui.painter(), b);
        crate::icons::paint(ui.painter(), c.0, b.min + Vec2::new(25.0, 23.0), 18.0, c.1);
        ui.painter().text(b.min + Vec2::new(46.0, 14.0), Align2::LEFT_TOP, c.2, FontId::new(theme::pt(13.0), theme::bold()), STRONG());
        ui.painter().galley(b.min + Vec2::new(46.0, 34.0), t, TEXT_DIM());
    }
}

fn welcome(st: &State, ui: &mut egui::Ui, g: &Page) {
    let left = head(ui, g, "Welcome to Upfit", "Edit emergency vehicles for GTA V: the model, its lights and the files the game needs.");
    let h = (left - 110.0).min(g.w / 2.6).max(80.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(g.w, h), Sense::hover());
    art::picture(ui, Pic::Welcome, r, art::WHOLE, 6);
    ui.painter().rect_stroke(r, theme::rad(6), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
    ui.add_space(14.0);
    let beta = ("status.warning", ORANGE(), "This is a beta. Keep your original files.", "Try every car in the game before you share it.");
    let new = ("status.info", theme::LINK(), "New since beta 1", "A new look, this set-up and a short guide in each program. Your own layout, keys and colours are kept.");
    let had = st.onboarding.seen.had_beta();
    shown("setup_had_beta", &had);
    notes(ui, g.w, &[beta, new][..if had { 2 } else { 1 }]);
}

// ------------------------------------------------------------------------------ the layout screen

/// The binding with the fewest keys to hold: the one to learn first.
fn easiest(v: &[MouseBind]) -> MouseBind {
    v.iter().copied().min_by_key(|b| b.ctrl as u8 + b.shift as u8 + b.alt as u8).unwrap_or(MouseBind::new(Btn::Middle, false, false, false))
}

/// (keys to press first, the three level keys, the key that moves), read from the key table.
fn keys_of(p: Preset) -> (String, [String; 3], String) {
    let km = Keymap::preset(p);
    let first = |id: &str| km.keys(id).first().map(|c| c.show()).unwrap_or_default();
    let or = |a: String, b: &str| if a.is_empty() { first(b) } else { a };
    (first("level.toggle_edit"), ["level.vertex", "level.edge", "level.polygon"].map(first), or(first("tool.move"), "transform.move"))
}

fn radio(p: &egui::Painter, c: Pos2, on: bool) {
    if on {
        p.circle_filled(c, 8.5, ACCENT());
        p.circle_filled(c, 3.5, theme::MAIN_TEXT());
    } else {
        p.circle_stroke(c, 8.0, Stroke::new(1.5, TEXT_DIM()));
    }
}

fn frame_of_choice(p: &egui::Painter, r: Rect, on: bool, hot: bool, focus: bool) {
    let (w, c) = if on { (2.0, theme::FOCUS()) } else if hot { (1.0, TEXT_DIM()) } else { (0.0, BORDER()) };
    p.rect_stroke(r, theme::rad(6), Stroke::new(w, c), StrokeKind::Inside);
    if focus {
        p.rect_stroke(r.expand(3.0), CornerRadius::same(8), Stroke::new(2.0, theme::FOCUS()), StrokeKind::Outside);
    }
}

fn layout_page(st: &mut State, ui: &mut egui::Ui, g: &Page) {
    let mut left = head(ui, g, "Choose your layout", "Take the one your hands know. It sets the mouse, the keys and the panels.");
    let Some(look) = st.onboarding.run.as_mut().and_then(|r| r.look.as_mut()) else { return };
    if look.own {
        let (r, resp) = ui.allocate_exact_size(Vec2::new(g.w, 52.0), Sense::click());
        let on = look.pick == Pick::Own;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, "Keep my layout"));
        probe_in(ui, "setup_layout_own", r);
        let p = ui.painter();
        art::raised(p, r);
        frame_of_choice(p, r, on, resp.hovered(), resp.has_focus());
        radio(p, Pos2::new(r.left() + 24.0, r.center().y), on);
        let name = if layout::BUILTIN.iter().any(|b| b.1 == look.now.name) { "Keep my layout".to_string() } else { format!("Keep my layout, “{}”", look.now.name) };
        p.text(Pos2::new(r.left() + 46.0, r.top() + 8.0), Align2::LEFT_TOP, name, FontId::new(theme::pt(13.0), theme::bold()), STRONG());
        p.text(Pos2::new(r.left() + 46.0, r.top() + 28.0), Align2::LEFT_TOP, "Your panels, keys and colours stay as they are. If you pick another layout, Upfit saves this one first.", FontId::proportional(theme::pt(11.0)), TEXT_DIM());
        if resp.clicked() {
            look.pick = Pick::Own;
        }
        ui.add_space(12.0);
        left -= 64.0;
    }
    // ---- the three
    let gap = lerp(11.0, 20.0, g.k);
    let one = (g.w - 2.0 * gap) / 3.0;
    let pad = lerp(8.0, 13.0, g.k);
    let inner = one - 2.0 * pad;
    let (name_h, mouse_h, row_h) = (50.0, lerp(110.0, 158.0, g.k), lerp(32.0, 44.0, g.k));
    let rest = pad + name_h + mouse_h + 2.0 * row_h + 10.0;
    let pic_h = (left - 58.0 - rest).min(inner * 0.5625).max(44.0);
    let (all, _) = ui.allocate_exact_size(Vec2::new(g.w, rest + pic_h), Sense::hover());
    for (i, (id, name, who, preset)) in CARDS.iter().enumerate() {
        let r = Rect::from_min_size(all.min + Vec2::new(i as f32 * (one + gap), 0.0), Vec2::new(one, all.height()));
        let resp = ui.interact(r, ui.scope_id().with(("setup_card", i)), Sense::click());
        let on = look.pick == Pick::Card(i);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
        probe_in(ui, &format!("setup_layout_{id}"), r);
        art::raised(ui.painter(), r);
        let x = r.left() + pad;
        let pic = Rect::from_min_size(Pos2::new(x, r.top() + pad), Vec2::new(inner, pic_h));
        art::picture(ui, [Pic::Upfit, Pic::Zmodeler, Pic::Blender][i], pic, art::WHOLE, 4);
        let p = ui.painter();
        frame_of_choice(p, r, on, resp.hovered(), resp.has_focus());
        let mut y = pic.bottom();
        radio(p, Pos2::new(x + 13.0, y + 20.0), on);
        p.text(Pos2::new(x + 32.0, y + 8.0), Align2::LEFT_TOP, *name, FontId::new(theme::pt(17.0), theme::bold()), STRONG());
        p.text(Pos2::new(x + 32.0, y + 31.0), Align2::LEFT_TOP, *who, FontId::proportional(theme::pt(11.0)), TEXT_DIM());
        y += name_h;
        // the mouse, with the button to hold filled in: what differs most, and needs no reading
        let nav = NavStyle::preset(*preset);
        let inset = Rect::from_min_size(Pos2::new(x, y), Vec2::new(inner, mouse_h));
        p.rect(inset, theme::rad(4), BG_INPUT(), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
        for (n, (what, b)) in [("Turn the view", easiest(&nav.orbit)), ("Slide the view", easiest(&nav.pan))].into_iter().enumerate() {
            let c = Pos2::new(inset.left() + inner * (0.25 + 0.5 * n as f32), inset.top());
            let size = mouse_h * 0.42;
            let holds: Vec<&str> = [(b.ctrl, "Ctrl"), (b.shift, "Shift"), (b.alt, "Alt")].into_iter().filter(|m| m.0).map(|m| m.1).collect();
            let mid = Pos2::new(c.x + if holds.is_empty() { 0.0 } else { 18.0 }, c.y + mouse_h * 0.12 + size * 0.5);
            art::mouse(p, mid, size, b.btn);
            if !holds.is_empty() {
                art::cap(p, Pos2::new(mid.x - size * 0.31 - 8.0, mid.y), &holds.join("+"));
            }
            let t = inset.bottom() - lerp(43.0, 56.0, g.k);
            p.text(Pos2::new(c.x, t), Align2::CENTER_TOP, what, FontId::new(theme::pt(13.0), theme::bold()), STRONG());
            p.text(Pos2::new(c.x, t + 20.0), Align2::CENTER_TOP, b.show(), FontId::proportional(theme::pt(11.0)), TEXT_DIM());
        }
        y += mouse_h + 4.0;
        let (before, levels, moves) = keys_of(*preset);
        let label = |y: f32, t: &str| p.text(Pos2::new(x + 2.0, y + row_h * 0.5), Align2::LEFT_CENTER, t, FontId::proportional(theme::pt(13.0)), TEXT_DIM());
        label(y, "Points, edges, faces");
        let mut kx = r.right() - pad;
        for l in levels.iter().rev() {
            kx = art::cap(p, Pos2::new(kx, y + row_h * 0.5), l).left() - 5.0;
        }
        if !before.is_empty() {
            let t = p.text(Pos2::new(kx - 1.0, y + row_h * 0.5), Align2::RIGHT_CENTER, "then", FontId::proportional(theme::pt(11.0)), TEXT_DIM());
            art::cap(p, Pos2::new(t.left() - 6.0, y + row_h * 0.5), &before);
        }
        y += row_h;
        p.hline(x..=r.right() - pad, y, Stroke::new(1.0, BORDER()));
        label(y, "Move them");
        art::cap(p, Pos2::new(r.right() - pad, y + row_h * 0.5), &moves);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            look.pick = Pick::Card(i);
        }
    }
    // ---- colours
    ui.add_space(lerp(12.0, 24.0, g.k));
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new("Colours").font(FontId::new(theme::pt(13.0), theme::bold())).color(STRONG()));
        ui.add_space(6.0);
        for (c, t, name) in [(Colours::Match, if look.mine { "Keep mine" } else { "Match the layout" }, "match"), (Colours::Dark, "Dark", "dark"), (Colours::Light, "Light", "light")] {
            let r = ui.add(egui::Button::selectable(look.colours == c, t).frame_when_inactive(true).min_size(Vec2::new(0.0, 28.0)));
            probe_in(ui, &format!("setup_colours_{name}"), r.rect);
            if r.clicked() {
                look.colours = c;
            }
        }
        ui.add_space(8.0);
        ui.add(egui::Label::new(rich("Change both at any time in the *Workspace* menu.", theme::pt(11.0), TEXT_DIM(), f32::INFINITY)));
    });
    // the arrows go through the choices, also when nothing has the focus
    let step = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) as i32 - i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) as i32);
    if step != 0 {
        let at = if let Pick::Card(i) = look.pick { i as i32 } else { -1 };
        let to = (at + step).clamp(if look.own { -1 } else { 0 }, 2);
        look.pick = if to < 0 { Pick::Own } else { Pick::Card(to as usize) };
    }
    shown("setup_pick", &format!("{:?} own {} colours {:?} mine {}", look.pick, look.own, look.colours, look.mine));
}

// ------------------------------------------------------------------------------ the folder screen

#[cfg(windows)]
#[derive(Clone, Copy)]
enum FolderDo {
    Choose,
    Again,
}

#[cfg(windows)]
fn folder_page(st: &State, ui: &mut egui::Ui, g: &Page) -> Option<FolderDo> {
    let f = &st.onboarding.run.as_ref()?.folder;
    let mut out = None;
    head(ui, g, "Where is GTA V?", "Upfit needs this folder only to try a finished car in single player.");
    let h = lerp(112.0, 172.0, g.k);
    let (r, _) = ui.allocate_exact_size(Vec2::new(g.w, h), Sense::hover());
    art::raised(ui.painter(), r);
    let tile = Rect::from_min_size(Pos2::new(r.left() + lerp(16.0, 34.0, g.k), r.center().y - h * 0.3), Vec2::splat(h * 0.6));
    ui.painter().rect(tile, theme::rad(6), BG_INPUT(), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
    crate::icons::paint(ui.painter(), "vehicle.game_install", tile.center(), (h * 0.34).round(), STRONG());
    let x = tile.right() + lerp(18.0, 30.0, g.k);
    let keys = Rect::from_min_max(Pos2::new(r.right() - if f.dir.is_some() { 200.0 } else { 262.0 }, r.top()), Pos2::new(r.right() - 16.0, r.bottom()));
    let wide = keys.left() - 12.0 - x;
    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(keys).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if f.looking.is_none() {
        if button(&mut u, if f.dir.is_some() { "Choose another folder…" } else { "Choose folder…" }, f.dir.is_none(), "setup_folder_pick") {
            out = Some(FolderDo::Choose);
        }
        if f.dir.is_none() && button(&mut u, "Look again", false, "setup_folder_again") {
            out = Some(FolderDo::Again);
        }
    }
    let p = ui.painter();
    let title = |t: &str, y: f32, dx: f32| p.text(Pos2::new(x + dx, y), Align2::LEFT_CENTER, t, FontId::new(theme::pt(15.0), theme::bold()), STRONG());
    let state = if f.looking.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        title("Looking for GTA V…", r.center().y, 0.0);
        "looking".to_string()
    } else if let Some(d) = &f.dir {
        let y = r.center().y - 20.0;
        art::tick(p, Pos2::new(x + 9.0, y), 8.0);
        title("Upfit found your game", y, 26.0);
        let line = Rect::from_min_size(Pos2::new(x, r.center().y - 1.0), Vec2::new(wide, 30.0));
        p.rect(line, theme::rad(4), theme::INK(), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
        let font = FontId::monospace(theme::pt(13.0));
        let path = d.display().to_string();
        let t = crate::verify_ui::tail(&path, ((wide - 20.0) / 8.3) as usize);
        let job = egui::text::LayoutJob::simple_singleline(t, font, TEXT());
        let galley = p.layout_job(job);
        p.with_clip_rect(line).galley(Pos2::new(line.left() + 10.0, line.center().y - galley.size().y * 0.5), galley, TEXT());
        path
    } else {
        let t = p.layout_job(rich("It looked in your Steam libraries and in the usual Rockstar and Epic folders. Choose the folder that holds GTA5.exe.", theme::pt(13.0), TEXT_DIM(), wide));
        let y = r.center().y - t.size().y * 0.5 - 2.0;
        crate::icons::paint(p, "status.warning", Pos2::new(x + 9.0, y), 18.0, ORANGE());
        title("Upfit did not find GTA V", y, 26.0);
        p.galley(Pos2::new(x, y + 14.0), t, TEXT_DIM());
        "none".into()
    };
    shown("setup_folder", &state);
    if let Some(w) = &f.wrong {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            crate::icons::show(ui, "status.warning", 16.0, ORANGE());
            let r = ui.add(egui::Label::new(RichText::new(w).color(TEXT())).wrap());
            probe_in(ui, "setup_folder_wrong", r.rect);
        });
        shown("setup_folder_wrong", w);
    }
    ui.add_space(lerp(12.0, 22.0, g.k));
    // ---- what needs it, and what does not
    let gap = lerp(14.0, 22.0, g.k);
    let one = (g.w - gap) * 0.5;
    let row = lerp(48.0, 64.0, g.k);
    let (r, _) = ui.allocate_exact_size(Vec2::new(g.w, 52.0 + 3.0 * row), Sense::hover());
    type Row = (&'static str, &'static str, &'static str);
    let lists: [(&str, [Row; 3]); 2] = [
        ("Needs the folder", [("vehicle.game_install", "Install to game", "Puts your car into the game, and takes it out again."), ("siren.play", "Launch game", "Starts GTA V from Upfit."), ("panel.health", "Verdict", "Reads the game's logs to see whether the car loaded.")]),
        ("Works without it", [("file.open", "Open, edit and save cars", "Everything in Studio and Sirens."), ("panel.preflight", "Find mistakes", "Preflight and Upfit Check."), ("vehicle.package", "Build the package", "For single player and for a FiveM server.")]),
    ];
    for (i, (t, rows)) in lists.into_iter().enumerate() {
        let b = Rect::from_min_size(r.min + Vec2::new(i as f32 * (one + gap), 0.0), Vec2::new(one, r.height()));
        let p = ui.painter();
        art::raised(p, b);
        let x = b.left() + lerp(16.0, 30.0, g.k);
        p.text(Pos2::new(x, b.top() + 24.0), Align2::LEFT_CENTER, t, FontId::new(theme::pt(15.0), theme::bold()), STRONG());
        for (n, (icon, a, c)) in rows.into_iter().enumerate() {
            let y = b.top() + 46.0 + n as f32 * row;
            crate::icons::paint(p, icon, Pos2::new(x + 9.0, y + 10.0), 18.0, TEXT_DIM());
            p.text(Pos2::new(x + 34.0, y), Align2::LEFT_TOP, a, FontId::new(theme::pt(13.0), theme::bold()), STRONG());
            p.text(Pos2::new(x + 34.0, y + 20.0), Align2::LEFT_TOP, c, FontId::proportional(theme::pt(13.0)), TEXT_DIM());
        }
    }
    ui.add_space(lerp(10.0, 20.0, g.k));
    ui.add(egui::Label::new(RichText::new("The path of the folder stays on this PC. Upfit writes into the folder only when you install or uninstall a car. GTA V Legacy only, not Enhanced.").color(TEXT_DIM())).wrap());
    out
}

// ------------------------------------------------------------------------------ the last two screens

fn programs(ui: &mut egui::Ui, g: &Page) {
    let left = head(ui, g, "Which program do you need?", "All three are in Upfit. You choose one on the start screen.");
    let gap = lerp(10.0, 20.0, g.k);
    let h = ((left - 34.0 - 2.0 * gap) / 3.0).clamp(104.0, 226.0);
    let rows = [
        (Art::Studio, "Studio", "To change the car", "Parts, materials, doors, lights and game data, up to the finished package.", Pic::Blender, art::CAR),
        (Art::Sirens, "Sirens", "To do only the lights", "Paint flash patterns on a grid and see them run on your car.", Pic::Sirens, art::GRID),
        (Art::Check, "Check", "Before you release a pack", "Finds mistakes in packs made with any tool, and repairs what is safe to repair.", Pic::Check, art::LIST),
    ];
    for (icon, name, when, what, pic, part) in rows {
        let (r, _) = ui.allocate_exact_size(Vec2::new(g.w, h), Sense::hover());
        art::raised(ui.painter(), r);
        let cut = r.right() - g.w * 0.44;
        art::picture(ui, pic, Rect::from_min_max(Pos2::new(cut, r.top() + 1.0), r.max - Vec2::splat(1.0)), part, 4);
        let p = ui.painter();
        p.vline(cut, r.y_range(), Stroke::new(1.0, BORDER()));
        let size = lerp(56.0, 84.0, g.k);
        let tile = Pos2::new(r.left() + lerp(16.0, 30.0, g.k), r.center().y - size * 0.5);
        brand::paint(p, icon, tile, size);
        let x = tile.x + size + lerp(16.0, 28.0, g.k);
        let text = p.layout_job(rich(what, theme::pt(13.0), TEXT_DIM(), cut - 16.0 - x));
        let y = r.center().y - (52.0 + text.size().y) * 0.5;
        p.text(Pos2::new(x, y), Align2::LEFT_TOP, name, FontId::new(theme::pt(17.0), theme::bold()), STRONG());
        p.text(Pos2::new(x, y + 27.0), Align2::LEFT_TOP, when, FontId::new(theme::pt(13.0), theme::bold()), STRONG());
        p.galley(Pos2::new(x, y + 48.0), text, TEXT_DIM());
        ui.add_space(gap);
    }
    ui.add(egui::Label::new(rich("Studio and Sirens can work on the same open car. To switch, choose *File > Start screen*.", theme::pt(13.0), TEXT_DIM(), g.w)).wrap());
}

fn first_car(st: &mut State, ui: &mut egui::Ui, g: &Page) {
    let left = head(ui, g, "Your first car, in four steps", "From your file to the game.");
    // the menu entry has ZModeler's name in that layout
    let save = if st.ws.preset == "zmodeler" { "Save As…" } else { "Save project as…" };
    let undo = crate::keys::label("edit.undo");
    let cards = [
        ("1", "Open it", "A ZModeler 3 file (.z3d) or a finished car (.yft). Keep its .ytd and .meta files beside it.".to_string()),
        ("2", "Save a project", format!("*File > {save}* Upfit works in its own folder. Your file is not changed.")),
        ("3", "Change it", format!("Click a part and edit it. *{undo}* takes a change back.")),
        ("4", "Check and build", "Fix what *Preflight* lists. Then press *Build package* on the *Export* tab.".to_string()),
    ];
    let gap = lerp(12.0, 20.0, g.k);
    let one = (g.w - 3.0 * gap) / 4.0;
    let pad = lerp(8.0, 13.0, g.k);
    let texts: Vec<_> = cards.iter().map(|c| ui.painter().layout_job(rich(&c.2, theme::pt(13.0), TEXT_DIM(), one - 2.0 * pad - 8.0))).collect();
    let text_h = texts.iter().map(|t| t.size().y).fold(0.0, f32::max);
    let pic_h = (left - 170.0 - text_h).min(one * 0.88).clamp(90.0, 260.0);
    let (all, _) = ui.allocate_exact_size(Vec2::new(g.w, pic_h + text_h + pad + 58.0), Sense::hover());
    for (i, ((n, name, _), text)) in cards.iter().zip(texts).enumerate() {
        let r = Rect::from_min_size(all.min + Vec2::new(i as f32 * (one + gap), 0.0), Vec2::new(one, all.height()));
        art::raised(ui.painter(), r);
        let pic = Rect::from_min_size(r.min + Vec2::splat(pad), Vec2::new(one - 2.0 * pad, pic_h));
        ui.painter().rect(pic, theme::rad(4), BG_INPUT(), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
        match i {
            0 => art::files(ui.painter(), pic),
            1 => art::project(ui.painter(), pic),
            2 => art::picture(ui, Pic::Blender, pic.shrink(1.0), art::CAR, 4),
            _ => art::packages(ui.painter(), pic),
        }
        let p = ui.painter();
        let y = pic.bottom() + 12.0;
        let font = |f: FontFamily| FontId::new(theme::pt(15.0), f);
        let a = p.text(Pos2::new(pic.left() + 4.0, y), Align2::LEFT_TOP, *n, font(FontFamily::Proportional), TEXT_DIM());
        p.text(Pos2::new(a.right() + 7.0, y), Align2::LEFT_TOP, *name, font(theme::bold()), STRONG());
        p.galley(Pos2::new(pic.left() + 4.0, y + 26.0), text, TEXT_DIM());
    }
    ui.add_space(lerp(12.0, 24.0, g.k));
    notes(ui, g.w, &[("status.info", STRONG(), "Take a copy of a car you have", "Upfit comes without a sample car. A short guide shows you round when your car is open.")]);
    ui.add_space(4.0);
    crate::updates::first_start(st, ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn b(id: &str) -> WorkspaceFile {
        layout::builtin(id).unwrap()
    }

    #[test]
    fn a_new_user_sees_every_screen_once() {
        let mut s = Seen::default();
        s.begin(false);
        let mut at = s.open_at();
        assert_eq!(at, Some(Step::Welcome));
        let mut n = 0;
        while let Some(x) = at {
            s.reached(x);
            assert_eq!(s.open_at(), Some(x), "closed half way: it goes on there");
            n += 1;
            at = x.next();
        }
        assert_eq!(n, Step::ALL.len());
        s.finish();
        assert_eq!((s.open_at(), s.had_beta()), (None, false));
        // opened again from the menu: it stays finished
        s.reached(Step::Layout);
        s.begin(true);
        assert_eq!((s.open_at(), s.had_beta()), (None, false));
    }

    #[test]
    fn skipping_at_any_screen_is_for_good() {
        for x in Step::ALL {
            let mut s = Seen::default();
            s.begin(true);
            s.reached(*x);
            s.finish();
            let back: Seen = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!((back.open_at(), back.had_beta()), (None, true), "{x:?}");
        }
    }

    #[test]
    fn the_way_there_and_back() {
        for (i, s) in Step::ALL.iter().enumerate() {
            assert_eq!(s.place(), i);
            assert_eq!(s.next().and_then(Step::back), s.next().map(|_| *s));
        }
        assert_eq!((Step::Welcome.back(), Step::FirstCar.next()), (None, None));
    }

    /// `editor_settings.json` as beta 1.1 writes it.
    const BETA_11: &str = r#"{
  "selected_mode": true,
  "left_off_card": false,
  "start": "sirens",
  "presence": false
}"#;

    #[test]
    fn settings_of_beta_1_1_round_trip() {
        let p = crate::settings_file::tests::folder().join("editor_settings.json");
        std::fs::write(&p, BETA_11).unwrap();
        let mut s = crate::settings_file::read(&p, "Test", Seen::default()).unwrap();
        assert_eq!(s, Seen::default(), "no flag: not seen yet");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), BETA_11, "reading changes nothing");
        s.begin(true);
        assert_eq!((s.open_at(), s.had_beta()), (Some(Step::Welcome), true));
        s.finish();
        s.guides.set(Product::Check);
        crate::settings_file::write(&p, &s).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        let old: serde_json::Value = serde_json::from_str(BETA_11).unwrap();
        for (k, x) in old.as_object().unwrap() {
            assert_eq!(&v[k], x, "{k}");
        }
        assert_eq!(crate::settings_file::read(&p, "Test", Seen::default()).unwrap(), s);
        // the older Upfit writes its own four values again: ours stay in the file
        crate::settings_file::write(&p, &old).unwrap();
        assert_eq!(crate::settings_file::read(&p, "Test", Seen::default()).unwrap(), s);
        // a value nobody can read costs only itself
        std::fs::write(&p, r#"{"selected_mode":true,"setup":5,"guides":{"studio":true}}"#).unwrap();
        let s = crate::settings_file::read(&p, "Test", Seen::default()).unwrap();
        assert!(s.setup.is_none() && s.guides.has(Product::Studio));
    }

    #[test]
    fn only_a_start_with_nothing_to_do_shows_it() {
        let plain = |v: &[&str], check, scripted| plain_start(&g(v), check, scripted, None).is_some();
        assert!(plain(&[], false, false));
        assert!(plain(&["log", "size"], false, false));
        for x in ["open", "files", "workspace", "start_screen", "ui_script", "addon_root"] {
            assert!(!plain(&[x], false, false), "{x}");
        }
        assert!(!plain(&[], true, false));
        // its own suite starts it with these
        assert!(plain(&["size", "Args", "ui_script", "window_shot", "log", "addon_root", "start_screen"], false, true));
        assert!(!plain(&["ui_script", "open"], false, true));
        // afterwards it goes where the start would have gone
        let to = |p| plain_start(&[], false, false, p).unwrap();
        assert_eq!((to(None), to(Some(Product::Sirens)), to(Some(Product::Check))), (Back::Start, Back::To(Product::Sirens), Back::To(Product::Check)));
    }

    #[test]
    fn pressing_on_without_a_choice_changes_nothing() {
        for id in ["upfit", "zmodeler", "blender", "compact"] {
            for theme in Theme::BUILTIN {
                let mut f = b(id);
                f.theme = with_sizes(Theme::builtin(theme).unwrap(), &Theme { ui_scale: 1.25, ..Default::default() });
                let l = Look::new(f.clone());
                assert_eq!((l.plan(&[]), l.wanted()), (None, f), "{id} {theme}");
            }
        }
        let mut f = b("zmodeler");
        f.theme.set("accent", Color32::RED);
        f.keymap.changes.insert("view.quad".into(), vec!["Ctrl+Q".into()]);
        let l = Look::new(f.clone());
        assert_eq!((l.own, l.mine, l.pick), (true, true, Pick::Own));
        assert_eq!((l.plan(&[]), l.wanted()), (None, f));
    }

    #[test]
    fn what_counts_as_an_own_layout() {
        assert!(CARDS.iter().all(|c| !is_own(&b(c.0))));
        assert!(is_own(&b("compact")), "not one of the three");
        assert!(is_own(&WorkspaceFile { custom: true, ..b("upfit") }));
        assert!(is_own(&WorkspaceFile { name: "Night shift".into(), ..b("upfit") }));
        assert!(is_own(&WorkspaceFile { navigation: NavStyle { invert_wheel: true, ..Default::default() }, ..b("upfit") }));
        let mut f = b("upfit");
        f.layout.hidden.push("health".into());
        f.layout.view_rows = false;
        assert!(is_own(&f));
        f = b("upfit");
        f.theme = Theme::builtin("light").unwrap();
        assert!(!is_own(&f), "colours have a row of their own");
        assert_eq!(Look::new(f).colours, Colours::Light);
    }

    #[test]
    fn a_new_layout_brings_only_what_was_picked() {
        let mut f = b("upfit");
        f.theme.ui_scale = 1.3;
        let mut l = Look::new(f);
        l.pick = Pick::Card(2);
        let p = l.plan(&[]).unwrap();
        assert_eq!((p.studio.preset.as_str(), p.studio.theme.id.as_str(), p.studio.theme.ui_scale, p.save_as.is_none()), ("blender", "blender", 1.3, true));
        l.colours = Colours::Light;
        let p = l.plan(&[]).unwrap();
        assert_eq!((p.studio.keymap.preset, p.studio.theme.id.as_str()), (Preset::Blender, "light"));
        // only the colours
        l.pick = Pick::Card(0);
        let p = l.plan(&[]).unwrap();
        assert_eq!((p.new_layout, p.save_as.is_none(), p.studio.theme.id.as_str()), (false, true, "light"));
        assert_eq!(WorkspaceFile { theme: Theme::default(), ..p.studio }, WorkspaceFile { theme: Theme::default(), ..b("upfit") });
    }

    #[test]
    fn nothing_of_the_users_own_is_lost() {
        let mut f = WorkspaceFile { name: "Night shift".into(), custom: true, ..b("zmodeler") };
        f.theme = Theme { id: "user-Rust".into(), name: "Rust".into(), ..Default::default() };
        f.theme.set("accent", Color32::RED);
        let mut l = Look::new(f.clone());
        l.pick = Pick::Card(0);
        let p = l.plan(&g(&["night shift", "Other"])).unwrap();
        assert_eq!(p.save_as.as_deref(), Some("Night shift 2"));
        assert_eq!(p.studio.theme, f.theme, "own colours go along");
        assert!(matches!(&p.todo()[..], [Todo::SaveAs(n), Todo::Apply(w)] if n == "Night shift 2" && w.preset == "upfit"));
        // own colours are replaced only when others are picked, and saved first
        l.pick = Pick::Own;
        l.colours = Colours::Dark;
        let p = l.plan(&[]).unwrap();
        assert_eq!((p.save_as.as_deref(), p.studio.theme.id.as_str(), p.studio.name.as_str()), (Some("Night shift"), "upfit-dark", "Night shift"));
        assert_eq!(free_name("ZModeler", &g(&["My layout"])), "My layout 2");
    }

    #[test]
    fn sirens_follows_the_choice() {
        // opened for the first time
        let f = first_sirens(&b("zmodeler"));
        assert_eq!((f.preset.as_str(), &f.layout, &f.name), ("sirens", &b("sirens").layout, &b("sirens").name));
        assert_eq!((f.keymap.preset, &f.navigation, f.theme.id.as_str()), (Preset::Zmodeler, &NavStyle::preset(Preset::Zmodeler), "zmodeler"));
        assert_eq!(first_sirens(&b("upfit")), b("sirens"), "as before for Upfit's own layout");
        // used before
        let mut l = Look::new(b("upfit"));
        l.pick = Pick::Card(1);
        let p = l.plan(&[]).unwrap();
        let mut f = b("sirens");
        f.layout.hidden.push("health".into());
        let panels = f.layout.clone();
        follow(&mut f, &p);
        assert_eq!((f.keymap.preset, f.navigation.preset, f.theme.id.as_str(), &f.layout), (Preset::Zmodeler, Preset::Zmodeler, "zmodeler", &panels));
        // with keys, mouse and colours of its own
        let mut f = b("sirens");
        f.keymap.changes.insert("view.quad".into(), vec!["Ctrl+Q".into()]);
        f.navigation.invert_orbit = true;
        f.theme.set("accent", Color32::RED);
        let mine = f.clone();
        follow(&mut f, &p);
        assert_eq!(f, mine);
        // colours alone leave the keys
        l.pick = Pick::Card(0);
        l.colours = Colours::Light;
        let mut f = b("sirens");
        follow(&mut f, &l.plan(&[]).unwrap());
        assert_eq!((f.keymap.preset, f.theme.id.as_str()), (Preset::Upfit, "light"));
    }

    #[test]
    fn the_keys_on_the_cards() {
        let s = |v: [&str; 3]| v.map(String::from);
        assert_eq!(keys_of(Preset::Upfit), (String::new(), s(["2", "4", "3"]), "W".into()));
        assert_eq!(keys_of(Preset::Zmodeler), (String::new(), s(["1", "2", "3"]), "Alt+M".into()));
        assert_eq!(keys_of(Preset::Blender), ("Tab".into(), s(["1", "2", "3"]), "G".into()));
        let m = |p| (easiest(&NavStyle::preset(p).orbit).show(), easiest(&NavStyle::preset(p).pan).show());
        assert_eq!(m(Preset::Upfit), ("Middle drag".into(), "Right drag".into()));
        assert_eq!(m(Preset::Zmodeler), ("Alt+Left drag".into(), "Middle drag".into()));
        assert_eq!(m(Preset::Blender), ("Middle drag".into(), "Shift+Middle drag".into()));
    }

    #[cfg(windows)]
    #[test]
    fn the_right_game_folder() {
        let d = crate::settings_file::tests::folder();
        assert!(game_folder::fault(&d).unwrap().contains("no GTA5.exe"));
        std::fs::write(d.join("GTA5_Enhanced.exe"), "").unwrap();
        assert!(game_folder::fault(&d).unwrap().contains("Legacy"));
        std::fs::write(d.join("GTA5.exe"), "").unwrap();
        assert_eq!(game_folder::fault(&d), None);
    }
}
