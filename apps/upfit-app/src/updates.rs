//! The update check in the window (`upfit-update` does the work). Without a feed address and a release key in
//! the build nothing of it is shown, no file is read and no connection is made.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Label, RichText};
use upfit_update::{Channel, Checker, LastCheck};

use crate::app::State;
use crate::theme::{ACCENT, BORDER, STRONG, TEXT, TEXT_DIM};
use crate::ui_script::probe;

#[derive(Default)]
pub struct UpdatesUi(
    Checker,
    /// the first start: said on the start screen, or its card was closed
    bool,
    /// a scripted run: no check by itself, no text of the first start
    bool,
);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Once at start. Scripted runs never ask the real server by themselves and have no card over what they click, unless
/// `UPFIT_SCRIPT_UPDATES` is set; the menu entry and the button are there as always. Without a settings folder of their
/// own they leave the user's file alone.
pub fn init(st: &mut State, ctx: &egui::Context) {
    let a = &st.args;
    let scripted = a.window_shot.is_some() || a.screenshot.is_some() || !a.ui_script.is_empty() || a.bench.is_some();
    let file = (!scripted || std::env::var_os("UPFIT_CONFIG_DIR").is_some()).then(|| upfit_export::game::config_dir().join("update_check.json"));
    st.updates.2 = scripted && std::env::var_os("UPFIT_SCRIPT_UPDATES").is_none();
    let quiet = st.updates.2;
    let c = &mut st.updates.0;
    *c = Checker::new(upfit_update::source(), env!("CARGO_PKG_VERSION"), file);
    if !quiet {
        let ctx = ctx.clone();
        c.start(now(), move || ctx.request_repaint());
    }
}

/// Every frame, on every screen. Never waits.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    let c = &mut st.updates.0;
    c.poll();
    if c.is_running() {
        // for the time limit; an answer wakes the window by itself
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

fn check_now(st: &mut State, ctx: &egui::Context) {
    let ctx = ctx.clone();
    st.updates.0.check_now(now(), move || ctx.request_repaint());
}

/// Help > Check for updates: the answer is shown in About.
pub fn menu(st: &mut State, ui: &mut egui::Ui) {
    if !st.updates.0.is_available() {
        return;
    }
    let r = crate::menu::btn(ui, "", "Check for updates");
    probe("menu_updates", r.rect);
    if r.clicked() {
        ui.close();
        let ctx = ui.ctx().clone();
        crate::about::open(st);
        check_now(st, &ctx);
    }
}

fn dim(ui: &mut egui::Ui, name: &str, t: &str) {
    let r = ui.add(Label::new(RichText::new(t).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
    probe(name, r.rect);
}

fn contact(c: &Checker) -> String {
    format!("When Upfit starts, at most once a day, it contacts {} to look for a new version. It sends its own version number and nothing else.", c.host())
}

/// The first start only says it. The check runs by itself from the start after that.
fn first_text(c: &Checker) -> String {
    format!("From the next start on: {} You can switch this off under About.", contact(c).replacen("When", "when", 1))
}

/// The first start, under the list of recent files.
pub fn first_start(st: &mut State, ui: &mut egui::Ui) {
    let quiet = st.updates.2;
    let c = &mut st.updates.0;
    if !quiet && c.must_announce() {
        ui.add_space(6.0);
        dim(ui, "launch_updates", &first_text(c));
        c.announced();
        st.updates.1 = true;
    }
}

/// The same for somebody who starts with a file or in Upfit Check and never sees the start screen.
fn first_card(st: &mut State, ctx: &egui::Context) {
    let ui = &mut st.updates;
    if ui.1 || ui.2 || st.launcher.screen == crate::launcher::Screen::Launcher || !ui.0.must_announce() {
        return;
    }
    let w = egui::Window::new("Update check").id(egui::Id::unique("update_first")).title_bar(false).resizable(false).fade_in(false).fade_out(false);
    let r = w.anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -44.0]).show(ctx, |u| {
        u.set_width(320.0);
        dim(u, "update_first_text", &first_text(&ui.0));
        u.add_space(4.0);
        u.horizontal(|u| {
            for (name, label) in [("ok", "OK"), ("off", "Switch it off")] {
                let r = u.add(egui::Button::new(label).stroke(egui::Stroke::new(1.0, BORDER())));
                probe(&format!("update_first_{name}"), r.rect);
                if r.clicked() {
                    ui.1 = true;
                    if name == "off" {
                        ui.0.set_on(false);
                    }
                }
            }
        });
    });
    if r.is_some() {
        ui.0.announced();
    }
}

/// The switch, in About and in the settings window.
fn switch(c: &mut Checker, ui: &mut egui::Ui, from: &str) {
    let mut on = c.is_on();
    let r = ui.checkbox(&mut on, "Check for updates when Upfit starts");
    probe(&format!("{from}_updates_on"), r.rect);
    if r.changed() {
        c.set_on(on);
    }
    if c.channel() == Channel::Stable {
        let mut betas = c.wants_betas();
        let r = ui.checkbox(&mut betas, "Also tell me about beta versions");
        probe(&format!("{from}_updates_betas"), r.rect);
        if r.changed() {
            c.set_betas(betas);
        }
    }
    dim(ui, &format!("{from}_updates_contact"), &contact(c));
    c.announced();
}

pub fn setting(st: &mut State, ui: &mut egui::Ui) {
    let c = &mut st.updates.0;
    if !c.is_available() {
        return;
    }
    ui.add_space(8.0);
    ui.separator();
    ui.label(RichText::new("Updates").strong());
    switch(c, ui, "prefs");
}

fn last(c: &Checker) -> String {
    let Some((at, result)) = c.last_check() else { return "Not checked yet.".into() };
    let time = |t: u64| UNIX_EPOCH.checked_add(Duration::from_secs(t)).map(upfit_project::time::rfc3339).unwrap_or_default();
    let ago = upfit_project::notes::ago(&time(at), &time(now())).unwrap_or_else(|| "at an unknown time".into());
    match result {
        Some(LastCheck::Current) => format!("Last check: {ago}, no newer version."),
        Some(LastCheck::Available(v)) => format!("Last check: {ago}, Upfit {} is available.", upfit_update::friendly(&v.to_string())),
        Some(LastCheck::Failed) => format!("Last check: {ago}, without a result."),
        None => format!("Last check: {ago}."),
    }
}

/// The part of the About window.
pub fn about(st: &mut State, ui: &mut egui::Ui) {
    if !st.updates.0.is_available() {
        return;
    }
    ui.separator();
    let ctx = ui.ctx().clone();
    let c = &st.updates.0;
    let (busy, channel) = (c.is_running(), c.channel().name());
    let text = if busy { "Checking…".to_string() } else { c.message().map_or_else(|| last(c), str::to_owned) };
    let mut go = false;
    ui.horizontal(|ui| {
        let b = egui::Button::new("Check now").stroke(egui::Stroke::new(1.0, BORDER()));
        let r = ui.add_enabled(!busy, b);
        probe("about_check_now", r.rect);
        go = r.clicked();
        let r = ui.add(Label::new(RichText::new(text).color(TEXT())).wrap());
        probe("about_update_result", r.rect);
    });
    dim(ui, "about_channel", &format!("Channel: {channel}"));
    switch(&mut st.updates.0, ui, "about");
    if go {
        check_now(st, &ctx);
    }
}

/// "Upfit ... is available", in the corner. Everything else stays usable.
pub fn notice(st: &mut State, ctx: &egui::Context) {
    enum Do {
        Open,
        Later,
        Skip,
    }
    let Some(release) = st.updates.0.notice() else { return first_card(st, ctx) };
    let (title, notes) = (format!("Upfit {} is available", upfit_update::friendly(&release.version.to_string())), release.notes.clone());
    let shown = title.clone();
    let mut what = None;
    let w = egui::Window::new("Update").id(egui::Id::unique("update_notice")).title_bar(false).resizable(false).fade_in(false).fade_out(false);
    let r = w.anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -44.0]).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(title).size(crate::theme::pt(14.0)).strong().color(STRONG()));
        if !notes.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new("What's new").color(TEXT_DIM()));
            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| ui.add(Label::new(RichText::new(notes).color(TEXT())).wrap()));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (name, label, d) in [("open", "Open download page", Do::Open), ("later", "Later", Do::Later), ("skip", "Skip this version", Do::Skip)] {
                let b = egui::Button::new(RichText::new(label).color(if name == "open" { crate::theme::MAIN_TEXT() } else { TEXT() })).stroke(egui::Stroke::new(1.0, BORDER()));
                let r = ui.add(if name == "open" { b.fill(ACCENT()) } else { b });
                probe(&format!("update_{name}"), r.rect);
                if r.clicked() {
                    what = Some(d);
                }
            }
        });
    });
    if let Some(r) = r {
        crate::ui_script::shown("update title", &shown);
        probe("update_notice", r.response.rect);
    }
    let c = &mut st.updates.0;
    match what {
        Some(Do::Open) => {
            crate::shell::web(ctx, c.page());
            c.later();
        }
        Some(Do::Later) => c.later(),
        Some(Do::Skip) => c.skip(),
        None => {}
    }
}

/// `until:update-idle`
pub fn until(st: &State, cond: &str) -> Option<bool> {
    (cond == "update-idle").then(|| !st.updates.0.is_running())
}

/// `updatedump`
pub fn dump(st: &State) -> String {
    let c = &st.updates.0;
    format!(
        "updatedump: available {} on {} running {} notice {:?} message {:?} last {:?} page {:?}",
        c.is_available(),
        c.is_on(),
        c.is_running(),
        c.notice().map(|r| r.version.to_string()),
        c.message(),
        c.last_check().map(|l| l.1),
        c.page()
    )
}
