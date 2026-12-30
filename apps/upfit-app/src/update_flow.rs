//! From "Update now" to the new version. `upfit-update` gets the installer, checks it and starts it; here are the
//! questions, the windows, and what a start finds after an update. Nothing begins without a click.

use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui::{self, Label, RichText};
use upfit_update::{friendly, Arrival, Failure, HandOver, Left, Next, SettingsFiles, State as Get, Updater, Version, Wait};

use crate::app::State;
use crate::import_ui::After;
use crate::theme::{ACCENT, BORDER, STRONG, TEXT, TEXT_DIM};
use crate::ui_script::{probe, shown};

const READY: &str = "The update is ready. Upfit closes, installs the new version and opens again. Your settings, themes, workspaces and projects stay as they are.";

#[derive(Default)]
pub struct Flow {
    step: Step,
    /// why "Install and restart" did not go on. The update is still ready
    hint: Option<Failure>,
    /// what this start found, until OK
    arrival: Arrival,
}

#[derive(Default)]
enum Step {
    #[default]
    Idle,
    /// Download and checks, up to "The update is ready"
    Getting(Box<Updater>),
    /// Setup was started; true: the user gave up the unsaved changes
    Starting(HandOver, Next, bool),
    /// Setup waits for the end of this process
    Leaving(Left),
    Failed(Failure),
}

fn updates() -> PathBuf {
    upfit_export::game::config_dir().join("updates")
}

fn current() -> Option<Version> {
    Version::parse(env!("CARGO_PKG_VERSION")).ok()
}

fn is_scripted(a: &crate::Args) -> bool {
    a.window_shot.is_some() || a.screenshot.is_some() || !a.ui_script.is_empty() || a.bench.is_some()
}

/// Before there is a window. False: Setup is still replacing the program, so end again; it opens Upfit when it is done.
pub fn begin(args: &mut crate::Args) -> bool {
    let by_setup = std::mem::take(&mut args.after_update);
    // how Setup starts Upfit is not a wish of the user: the start screen comes as always
    args.given.retain(|g| g != "after_update");
    let Some(current) = current().filter(|_| upfit_update::installed_copy()) else { return true };
    if is_scripted(args) && std::env::var_os("UPFIT_CONFIG_DIR").is_none() {
        return true;
    }
    let arrival = upfit_update::arrive(&updates(), &current, by_setup);
    if arrival == Arrival::TooEarly {
        return false;
    }
    upfit_update::say_that_upfit_runs();
    if let (true, Arrival::Updated { next, .. } | Arrival::NotUpdated { next, .. }) = (by_setup, &arrival) {
        if let Some(p) = next.open.as_ref().filter(|p| args.open.is_none() && p.exists()) {
            args.open = Some(p.clone());
            args.given.push("open".into());
        }
    }
    args.arrival = arrival;
    true
}

/// Once at start, after [`begin`].
pub fn init(st: &mut State) {
    let arrival = st.args.arrival.clone();
    if matches!(arrival, Arrival::Updated { .. }) {
        // Setup is still finishing, and the old programs are kept until this version has run for a moment
        let clean = || {
            for _ in 0..12 {
                std::thread::sleep(Duration::from_secs(10));
                upfit_update::clean_updates(&updates());
            }
        };
        let _ = std::thread::Builder::new().name("upfit-update-clean".into()).spawn(clean);
    }
    st.updates.3.arrival = arrival;
}

/// "Update now" and "Try again".
pub fn start(st: &mut State, ctx: &egui::Context) {
    let ctx = ctx.clone();
    let wake = move || ctx.request_repaint();
    if let Step::Getting(u) = &mut st.updates.3.step {
        return u.start(wake);
    }
    // the notice may be about something newer by now: the updater asks for exactly the version on screen
    if let Some(mut u) = st.updates.0.updater(updates()) {
        u.start(wake);
        st.updates.3 = Flow { step: Step::Getting(Box::new(u)), ..Flow::default() };
        st.launcher.about = false;
    }
}

/// Is there an "Update now" to click?
pub fn offered(st: &State) -> bool {
    st.updates.0.notice().is_some() && st.updates.0.against().is_none() && matches!(st.updates.3.step, Step::Idle)
}

/// What Upfit is doing that an update would break off, as it fits into "Upfit is still ...".
fn working(st: &State) -> Option<&'static str> {
    let checks = [
        (st.is_loading() || st.import.job.is_some(), "reading a file"),
        (st.batch.busy() || st.export.working(), "exporting"),
        (crate::lod_panel::busy(st), "making LODs"),
        (crate::modify_panel::busy(st), "changing the mesh"),
        (st.bake.job_running(), "baking"),
        (crate::template_ui::working(st), "saving a template"),
        (crate::verify_ui::until(st, "verify-running") == Some(true), "checking files"),
        (crate::addon_tools::until(st, "atools-working") == Some(true), "running an add-on"),
    ];
    checks.into_iter().find(|c| c.0).map(|c| c.1)
}

#[derive(Debug, PartialEq, Eq)]
enum Gate {
    Wait(Failure),
    /// Work would be lost: ask first.
    Ask,
    Go,
}

fn gate(working: Option<&'static str>, others: bool, loses_changes: bool) -> Gate {
    match (working, others, loses_changes) {
        (Some(work), ..) => Gate::Wait(Failure::Busy(work)),
        (None, true, _) => Gate::Wait(Failure::OtherWindow),
        (None, false, true) => Gate::Ask,
        (None, false, false) => Gate::Go,
    }
}

/// "Install and restart".
fn install(st: &mut State) {
    st.updates.3.hint = None;
    match gate(working(st), upfit_update::others_running(), crate::import_ui::loses_changes(st)) {
        Gate::Wait(why) => st.updates.3.hint = Some(why),
        Gate::Ask => {
            // the same question as for closing; its answer leads to `hand_over`
            crate::import_ui::may_replace(st, After::Update);
        }
        Gate::Go => hand_over(st),
    }
}

/// Opened again by the new version: the project, or the model that was not changed.
fn open_again(st: &State) -> Option<PathBuf> {
    let p = match &st.project {
        Some(p) => p.root().to_owned(),
        None => st.scene.as_ref().map(|s| s.path.clone()).filter(|p| crate::import_ui::native_path(p))?,
    };
    std::path::absolute(p).ok()
}

/// Nothing speaks against it any more: copy the settings, start Setup. Upfit is still open then.
pub fn hand_over(st: &mut State) {
    let given_up = crate::import_ui::loses_changes(st);
    let next = Next { open: open_again(st), notes: st.updates.0.notice().map(|r| r.notes.clone()).unwrap_or_default() };
    let Step::Getting(u) = &mut st.updates.3.step else { return };
    let version = u.version().clone();
    let Some(installer) = u.take() else { return };
    let (config, addons) = (upfit_export::game::config_dir(), upfit_export::game::addons_dir());
    let library = upfit_export::game::library_settings_file();
    let files = SettingsFiles { config: &config, addons: &addons, library: library.as_deref() };
    st.updates.3.step = match upfit_update::backup_settings(files, &updates(), &version, crate::updates::now()) {
        Err(e) => {
            log::warn!("settings not copied before the update: {e}");
            Step::Failed(Failure::Backup)
        }
        Ok(_) => match HandOver::start(installer) {
            Ok(h) => Step::Starting(h, next, given_up),
            Err(why) => Step::Failed(why),
        },
    };
}

/// Before every frame, also while the window is minimised. Never waits.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    let soon = |ms| ctx.request_repaint_after(Duration::from_millis(ms));
    let failed = match &mut st.updates.3.step {
        Step::Idle | Step::Failed(_) => return,
        Step::Getting(u) => {
            // the updater wakes the window by itself
            u.poll();
            return;
        }
        Step::Leaving(left) => {
            soon(100);
            left.given_up().then_some(Failure::StillOpen)
        }
        Step::Starting(h, ..) => match h.poll() {
            Wait::Starting => {
                soon(50);
                None
            }
            Wait::Failed(why) => Some(why),
            Wait::Ready => leave(st).err(),
        },
    };
    if let Some(why) = failed {
        st.updates.3.step = Step::Failed(why);
        // the next X asks again
        st.import.may_close = false;
    }
}

fn leave(st: &mut State) -> Result<(), Failure> {
    let lost = crate::import_ui::loses_changes(st);
    let Step::Starting(h, next, given_up) = std::mem::take(&mut st.updates.3.step) else { return Ok(()) };
    if lost && !given_up {
        // changed since the question. Dropping `h` calls it off
        return Err(Failure::StillOpen);
    }
    let left = h.go(&updates(), &current().ok_or(Failure::BadManifest)?, next)?;
    st.updates.3.step = Step::Leaving(left);
    crate::import_ui::close_now(st);
    Ok(())
}

enum Do {
    Cancel,
    Install,
    Later,
    Again,
    Page,
    Close,
    Details(PathBuf),
}

fn text(ui: &mut egui::Ui, t: &str) {
    let r = ui.add(Label::new(RichText::new(t).color(TEXT())).wrap());
    probe("update_text", r.rect);
    shown("update text", &t);
}

fn title(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).size(crate::theme::pt(14.0)).strong().color(STRONG()));
    ui.add_space(2.0);
    shown("update title", &t);
}

/// The first one is the main one, if it is marked.
fn buttons(ui: &mut egui::Ui, main: bool, list: Vec<(&str, &str, Do)>) -> Option<Do> {
    let mut what = None;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (i, (name, label, d)) in list.into_iter().enumerate() {
            let main = main && i == 0;
            let b = egui::Button::new(RichText::new(label).color(if main { crate::theme::MAIN_TEXT() } else { TEXT() })).stroke(egui::Stroke::new(1.0, BORDER()));
            let r = ui.add(if main { b.fill(ACCENT()) } else { b });
            probe(&format!("update_{name}"), r.rect);
            if r.clicked() {
                what = Some(d);
            }
        }
    });
    what
}

/// Would the same click have another result a moment later?
fn worth_another_try(f: Failure) -> bool {
    use Failure::*;
    matches!(f, NoConnection | TimedOut | Status(_) | Interrupted | NoSpace | Disk | WrongFile | Backup | Blocked | StillOpen)
}

fn failure(ui: &mut egui::Ui, why: Failure) -> Option<Do> {
    text(ui, &why.to_string());
    let mut list = vec![("page", "Open download page", Do::Page)];
    if worth_another_try(why) {
        list.push(("again", "Try again", Do::Again));
    }
    list.push(("close", "Close", Do::Close));
    buttons(ui, true, list)
}

fn getting(ui: &mut egui::Ui, u: &Updater, hint: Option<Failure>) -> Option<Do> {
    title(ui, &format!("Update to Upfit {}", friendly(&u.version().to_string())));
    let bar = |ui: &mut egui::Ui, part: f32, t: String| {
        let r = ui.add(egui::ProgressBar::new(part).desired_width(ui.available_width()).fill(ACCENT()).text(RichText::new(t).size(crate::theme::pt(10.5))));
        probe("update_progress", r.rect);
    };
    match u.state() {
        Get::Idle => Some(Do::Close),
        Get::Downloading(p) => {
            let mb = |b: u64| b as f64 / 1e6;
            let t = if p.total == 0 { "Asking the update server…".into() } else { format!("Downloading: {:.1} of {:.1} MB", mb(p.done), mb(p.total)) };
            bar(ui, if p.total == 0 { 0.0 } else { p.done as f32 / p.total as f32 }, t);
            buttons(ui, false, vec![("cancel", "Cancel", Do::Cancel)])
        }
        Get::Verifying => {
            bar(ui, 1.0, "Checking the downloaded file…".into());
            buttons(ui, false, vec![("cancel", "Cancel", Do::Cancel)])
        }
        Get::Ready(_) => {
            text(ui, READY);
            if let Some(why) = hint {
                ui.add_space(4.0);
                let r = ui.add(Label::new(RichText::new(why.to_string()).color(crate::theme::ORANGE())).wrap());
                probe("update_hint", r.rect);
                shown("update hint", &why.to_string());
            }
            buttons(ui, true, vec![("install", "Install and restart", Do::Install), ("not_now", "Later", Do::Later)])
        }
        Get::Failed(why) => failure(ui, *why),
    }
}

fn arrived(ui: &mut egui::Ui, a: &Arrival) -> Option<Do> {
    match a {
        Arrival::Updated { to, next } => {
            title(ui, &format!("Updated to Upfit {}", friendly(&to.to_string())));
            if !next.notes.is_empty() {
                ui.label(RichText::new("What's new").color(TEXT_DIM()));
                egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| text(ui, &next.notes));
            }
            buttons(ui, true, vec![("ok", "OK", Do::Close)])
        }
        Arrival::NotUpdated { to, log, .. } => {
            title(ui, "The update was not installed");
            text(ui, &format!("Upfit {} was not installed. You still have {}. Nothing of yours was changed.", friendly(&to.to_string()), crate::about::name()));
            let mut list = vec![("page", "Open download page", Do::Page)];
            list.extend(log.clone().map(|p| ("details", "Show details", Do::Details(p))));
            list.push(("ok", "OK", Do::Close));
            buttons(ui, true, list)
        }
        Arrival::Nothing | Arrival::TooEarly => None,
    }
}

/// In the place of the notice, while there is something to say. True: it is on screen.
pub fn window(st: &mut State, ctx: &egui::Context) -> bool {
    let flow = &st.updates.3;
    if let Step::Starting(..) | Step::Leaving(_) = flow.step {
        // nothing can be changed behind it: the question about unsaved work was answered
        egui::Modal::new(egui::Id::unique("update_starting")).show(ctx, |ui| {
            ui.set_width(300.0);
            ui.horizontal(|ui| {
                ui.spinner();
                text(ui, "Starting the installer. Upfit closes in a moment.");
            });
        });
        return true;
    }
    let quiet = matches!(flow.arrival, Arrival::Nothing | Arrival::TooEarly);
    if matches!(flow.step, Step::Idle) && quiet {
        return false;
    }
    let w = egui::Window::new("Update").id(egui::Id::unique("update_flow")).title_bar(false).resizable(false).fade_in(false).fade_out(false);
    let r = w.anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -44.0]).show(ctx, |ui| {
        ui.set_width(400.0);
        match &flow.step {
            Step::Getting(u) => getting(ui, u, flow.hint),
            Step::Failed(why) => {
                title(ui, "The update was not installed");
                failure(ui, *why)
            }
            _ => arrived(ui, &flow.arrival),
        }
    });
    let Some(r) = r else { return true };
    probe("update_flow", r.response.rect);
    match r.inner.flatten() {
        None => {}
        Some(Do::Install) => install(st),
        Some(Do::Again) => {
            if matches!(st.updates.3.step, Step::Failed(_)) {
                st.updates.3.step = Step::Idle;
            }
            start(st, ctx);
        }
        Some(Do::Details(log)) => crate::shell::show_in_folder(&log),
        Some(d) => {
            if matches!(d, Do::Page) {
                crate::shell::web(ctx, st.updates.0.page());
            }
            // Cancel goes back to the notice, the others close it until the next check. Dropping the updater deletes the file
            if !matches!(d, Do::Cancel) {
                st.updates.0.later();
            }
            st.updates.3 = Flow::default();
        }
    }
    true
}

/// `until:update-flow=NAME`, with the first word of [`dump`].
pub fn is_at(st: &State, name: &str) -> bool {
    dump(st).split(' ').next() == Some(name)
}

pub fn dump(st: &State) -> String {
    let flow = &st.updates.3;
    match &flow.step {
        Step::Idle => match &flow.arrival {
            Arrival::Nothing | Arrival::TooEarly => "idle".into(),
            Arrival::Updated { to, .. } => format!("updated to {to}"),
            Arrival::NotUpdated { to, log, .. } => format!("kept, not {to}, log {}", log.is_some()),
        },
        Step::Getting(u) => match u.state() {
            Get::Idle => "idle".into(),
            Get::Downloading(p) if p.done == 0 => "asking".into(),
            Get::Downloading(p) => format!("downloading {} of {}", p.done, p.total),
            Get::Verifying => "verifying".into(),
            Get::Ready(i) => format!("ready {} hint {:?}", name_of(i.path()), flow.hint),
            Get::Failed(why) => format!("failed {why:?}"),
        },
        Step::Starting(..) => "starting".into(),
        Step::Leaving(_) => "leaving".into(),
        Step::Failed(why) => format!("failed {why:?}"),
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_in_progress_and_unsaved_changes_come_before_the_installer() {
        assert_eq!(gate(None, false, false), Gate::Go);
        assert_eq!(gate(None, false, true), Gate::Ask, "unsaved work is never lost without a question");
        assert_eq!(gate(None, true, true), Gate::Wait(Failure::OtherWindow));
        assert_eq!(gate(Some("exporting"), true, true), Gate::Wait(Failure::Busy("exporting")));
        assert_eq!(Failure::Busy("exporting").to_string(), "Upfit is still exporting. The update can start when that is finished.");
    }

    #[test]
    fn a_try_again_is_offered_where_it_can_help() {
        for f in [Failure::Interrupted, Failure::NoSpace, Failure::Blocked, Failure::Status(500)] {
            assert!(worth_another_try(f), "{f:?}");
        }
        for f in [Failure::NotApproved, Failure::Publisher, Failure::Elevated, Failure::Withdrawn, Failure::NotNewer, Failure::BadSignature] {
            assert!(!worth_another_try(f), "{f:?}");
        }
    }

    /// The installer starts Upfit like this. The start screen has to come as after a double click.
    #[test]
    fn the_start_by_setup_is_an_ordinary_one() {
        assert_eq!(upfit_update::AFTER_UPDATE, "--after-update");
        use clap::{CommandFactory, FromArgMatches};
        let m = crate::Args::command().get_matches_from(["upfit", upfit_update::AFTER_UPDATE]);
        let mut a = crate::Args::from_arg_matches(&m).unwrap();
        a.given = crate::given(&m);
        assert!(a.after_update && a.given == ["after_update"]);
        // the test program is no installed copy, so nothing else is looked at
        assert!(begin(&mut a) && a.given.is_empty() && !a.after_update && a.arrival == Arrival::Nothing);
    }
}
