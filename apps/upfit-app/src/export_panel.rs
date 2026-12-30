//! Export panel: one-click package + game test.
//!
//! * **Package**: model name (from the project metadata), output dir, title / author / credits
//!   (project settings in `Scene::props`), Build = in-memory export of the document (.yft/_hi.yft/
//!   .ytd/+hi.ytd, the CLI's `export_vehicle`) + `upfit_export::package::build_package` with the
//!   project's metadata and the lighting editor's carcols -> LML package + FiveM resource +
//!   CREDITS.txt. Shows the verdict, preflight counts, file sizes, template fallbacks, warnings.
//! * **Game**: GTA folder (auto-detected from Steam), RAGEPluginHook, park dir, spawn name.
//!   Install to game (earlier Upfit test package parked, mods.xml), Uninstall and put the others back, the list
//!   of what is installed; Launch game (RPH or Steam); Force the game to close; in developer (debug) builds only
//!   "Auto-spawn via Simple Trainer (experimental)" = `tools/gta_run_test.sh` streamed into the log.
//! * **Verdict**: OpenIV.log `openBulk` tail of our files, RPH crash lines / crash-dialog titles,
//!   game process state (refresh, auto every 5 s while the game runs).
//! * Only show what would happen: every game action prints its steps instead of doing them.
//!
//! **Game** and **Verdict** need an installed GTA V, so they exist only on Windows (`cfg(windows)`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Color32, FontId, RichText, Stroke};
#[cfg(windows)]
use upfit_export::game::{self, ActionReport, GameSettings, InstalledMod, LogVerdict};
use upfit_export::package::{build_package, PackageOptions, PackageReport};
use upfit_meta::template;

use crate::app::State;
use crate::lock_api::{self, LockState};
use crate::theme::{ACCENT, BG_INPUT, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::{card, chip, section};

#[allow(non_snake_case)]

fn GREEN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))
}

type Shared<T> = Arc<Mutex<T>>;

type BuildResult = Result<Built, String>;
/// Package report, notes, the author lock read back from each written .yft, and the add-on pack.
type Built = (PackageReport, Vec<String>, Vec<(String, LockState)>, Option<Result<upfit_export::dlc::DlcReport, String>>);
type BuildSlot = Shared<Option<BuildResult>>;

pub struct ExportUi {
    pub out_dir: String,
    #[cfg(windows)]
    pub settings: GameSettings,
    #[cfg(windows)]
    pub dry_run: bool,
    #[cfg(windows)]
    pub park_others: bool,
    #[cfg(windows)]
    pub use_rph: bool,
    /// Developer builds only.
    #[cfg(all(windows, debug_assertions))]
    pub auto_spawn: bool,
    building: Option<BuildSlot>,
    build_started: Option<Instant>,
    pub report: Option<PackageReport>,
    pub notes: Vec<String>,
    pub error: Option<String>,
    #[cfg(windows)]
    pub installed: Vec<InstalledMod>,
    #[cfg(windows)]
    pub verdict: Option<LogVerdict>,
    #[cfg(windows)]
    verdict_at: Option<Instant>,
    pub log: Shared<Vec<String>>,
    #[cfg(windows)]
    harness: Option<std::process::Child>,
    #[cfg(windows)]
    settings_loaded: bool,
    /// the build refusal (Mod kits add-on off + kits in the project)
    pub kit_refusal: Option<String>,
    /// author lock read back from every .yft of the last build
    pub locks: Vec<(String, LockState)>,
    /// "Also build a dlc.rpf"
    pub dlc: crate::dlc_ui::DlcUi,
    /// the user answered the question about scripts for the package that is built
    #[cfg(windows)]
    scripts_answered: bool,
    /// Install as soon as the running build is done.
    #[cfg(windows)]
    install_after: bool,
}

impl ExportUi {
    /// A package is being built.
    pub fn working(&self) -> bool {
        self.building.is_some()
    }

    /// The last build is over, with a package or an error.
    pub fn idle(&self) -> bool {
        self.building.is_none() && (self.report.is_some() || self.error.is_some())
    }
}

impl Default for ExportUi {
    fn default() -> Self {
        ExportUi {
            out_dir: String::new(),
            #[cfg(windows)]
            settings: GameSettings::default(),
            #[cfg(windows)]
            dry_run: false,
            #[cfg(windows)]
            park_others: false,
            #[cfg(windows)]
            use_rph: true,
            #[cfg(all(windows, debug_assertions))]
            auto_spawn: false,
            building: None,
            build_started: None,
            report: None,
            notes: vec![],
            error: None,
            #[cfg(windows)]
            installed: vec![],
            #[cfg(windows)]
            verdict: None,
            #[cfg(windows)]
            verdict_at: None,
            log: Default::default(),
            #[cfg(windows)]
            harness: None,
            #[cfg(windows)]
            settings_loaded: false,
            kit_refusal: None,
            locks: vec![],
            dlc: Default::default(),
            #[cfg(windows)]
            scripts_answered: false,
            #[cfg(windows)]
            install_after: false,
        }
    }
}

/// The build was stopped because the project holds mod kits while the Mod kits
/// add-on is off. Two explicit ways on: switch the add-on on, or build a plain car.
pub fn kit_refusal_window(st: &mut State, ctx: &egui::Context) {
    let Some(msg) = st.export.kit_refusal.clone() else { return };
    let mut close = false;
    let mut action = 0u8;
    let screen = ctx.content_rect();
    let w = 560.0f32.min(screen.width() - 40.0);
    egui::Window::new(RichText::new("Export stopped: mod kits in this project").font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())))
        .id(egui::Id::unique("export_kit_refusal"))
        .collapsible(false)
        .resizable(false)
        .default_width(w)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(screen.center())
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_width(w);
            ui.add(egui::Label::new(RichText::new(&msg).size(crate::theme::pt(12.5)).color(TEXT())).wrap());
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new("Nothing has been built. Your kits stay in the project either way.").size(crate::theme::pt(11.5)).color(TEXT_DIM())).wrap());
            ui.add_space(8.0);
            let r = ui.add(egui::Button::new(RichText::new("Switch Mod kits on").color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
            crate::ui_script::probe("export_refusal_switch_on", r.rect);
            if r.on_hover_text("Mod parts become their own .yft files and the kits go into carcols.meta, as before. Press Build package again afterwards.").clicked() {
                action = 1;
            }
            ui.add_space(4.0);
            let r = ui.add(egui::Button::new(RichText::new("Export anyway as a plain car: mod parts are left out and no kits are written").color(TEXT())).wrap());
            crate::ui_script::probe("export_refusal_plain_car", r.rect);
            if r.clicked() {
                action = 2;
            }
            ui.add_space(4.0);
            let r = ui.button("Cancel");
            crate::ui_script::probe("export_refusal_cancel", r.rect);
            close = r.clicked();
        });
    match action {
        1 => {
            st.export.kit_refusal = None;
            crate::modkit_ui::switch_addon_on(st);
            log(st, "Mod kits switched on: press Build package again");
        }
        2 => {
            st.export.kit_refusal = None;
            log(st, "export anyway as a plain car (mod parts left out, no kits written)");
            start_build_with(st, false, true);
        }
        _ if close => st.export.kit_refusal = None,
        _ => {}
    }
}

/// The source folder this program runs from (`target/release/upfit.exe`), found at
/// run time. None on a PC without the sources; the build PC's folder is not in the program.
pub fn dev_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).find(|d| d.join("apps/upfit-app/Cargo.toml").is_file()).map(PathBuf::from)
}

/// Where exports go until the user picks a folder: `out/` of the sources, else `Documents/Upfit/Exports`.
pub fn default_out() -> PathBuf {
    dev_root().map(|r| r.join("out")).unwrap_or_else(|| upfit_export::game::home_dir().unwrap_or_default().join("Documents/Upfit/Exports"))
}

pub fn log(st: &State, line: impl Into<String>) {
    let l = line.into();
    println!("export: {l}");
    st.export.log.lock().unwrap().push(l);
}

#[cfg(windows)]
fn log_action(st: &State, what: &str, r: &ActionReport) {
    log(st, format!("{what}{}", if r.dry_run { " (only shown, nothing changed)" } else { "" }));
    for s in &r.steps {
        log(st, format!("  {s}"));
    }
    for w in &r.warnings {
        log(st, format!("  warning: {w}"));
    }
}

fn model_name(st: &State) -> String {
    crate::meta_panel::current(st).and_then(|(s, _)| template::model_name(&s)).unwrap_or_else(|| crate::meta_panel::default_name(st))
}

/// The game folder of this tab, also before the tab was ever shown (Upfit Check started on its own).
pub fn gta_dir(st: &State) -> PathBuf {
    if st.export.settings_loaded { st.export.settings.gta_dir.clone() } else { GameSettings::load_or_detect().gta_dir }
}

fn ensure_settings(st: &mut State) {
    #[cfg(windows)]
    if !st.export.settings_loaded {
        st.export.settings = GameSettings::load_or_detect();
        st.export.settings_loaded = true;
        if st.export.settings.spawn_name.is_empty() {
            st.export.settings.spawn_name = model_name(st);
        }
        st.export.installed = game::installed(&st.export.settings);
    }
    if st.export.out_dir.is_empty() {
        st.export.out_dir = default_out().join(model_name(st)).display().to_string().replace('\\', "/");
    }
}

fn prop_text(st: &State, key: &str) -> String {
    st.scene.as_ref().and_then(|s| s.doc.as_ref()).and_then(|d| d.prop(key)).unwrap_or("").to_string()
}

fn set_setting(st: &mut State, key: &str, value: &str) {
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    if let Some(e) = upfit_project::meta::setting_edit(d, key, value) {
        st.apply_edit(e, None);
    }
}

/// The project's "Lock model" setting (scene property, undoable like Title / Author).
pub fn lock_wanted(st: &State) -> bool {
    prop_text(st, lock_api::PROP_LOCK) == "1"
}

/// What the last build's files say about the lock.
pub fn lock_dump(st: &State) -> String {
    format!("export lock-setting {} | built [{}]", lock_wanted(st), st.export.locks.iter().map(|(n, l)| format!("{n}: {}", l.label())).collect::<Vec<_>>().join(", "))
}

// ---------------------------------------------------------------------------------- build

/// Start a background build (export + package). `sync` blocks (CLI automation).
pub fn start_build(st: &mut State, sync: bool) {
    start_build_with(st, sync, false)
}

/// `plain_car` = the user chose "Export anyway as a plain car" in the refusal
/// window (Mod kits add-on off, kits in the project).
pub fn start_build_with(st: &mut State, sync: bool, plain_car: bool) {
    build(st, sync, plain_car, false)
}

/// The build after the question about scripts.
pub fn build_answered(st: &mut State, sync: bool, plain_car: bool) {
    build(st, sync, plain_car, true)
}

/// The build after the question about the `dlc.rpf`.
pub fn build_again(st: &mut State, plain_car: bool, answered: bool) {
    build(st, false, plain_car, answered)
}

/// The answer was Cancel: nothing is built, and nothing is installed after it.
pub fn build_cancelled(st: &mut State) {
    #[cfg(windows)]
    {
        st.export.install_after = false;
    }
    st.status = "Cancelled - nothing was built".into();
}

/// The template the Meta tab shows ships as it is, but only for files the package has no text for yet:
/// `apply_scene_props` has already put the project's siren and light ids into its carvariations.meta.
fn add_template(o: &mut PackageOptions, set: std::collections::BTreeMap<String, String>) {
    for (file, text) in set {
        o.metadata.entry(file).or_insert(text);
    }
}

fn build(st: &mut State, sync: bool, plain_car: bool, answered: bool) {
    st.export.kit_refusal = None;
    #[cfg(windows)]
    let after = std::mem::take(&mut st.export.install_after);
    crate::modkit_ui::follow_switch(st);
    let decision = match st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
        Some(d) => upfit_addons::native::kit_export(d, crate::modkit_ui::on(st), plain_car),
        None => upfit_addons::native::KitExport::Normal,
    };
    let plain_note = match decision {
        upfit_addons::native::KitExport::Refused(m) => {
            log(st, format!("not built: {m}"));
            st.export.kit_refusal = Some(m);
            return;
        }
        upfit_addons::native::KitExport::PlainCar(n) => Some(n),
        upfit_addons::native::KitExport::Normal => None,
    };
    let name = model_name(st);
    let contributors = crate::addons_ui::contributors(st);
    // before anything is written (`--export-build` has nobody to ask: it leaves the
    // scripts out and says so)
    if !answered && !contributors.is_empty() {
        let left = upfit_export::package::scripts_left_out(&upfit_export::package::Contributors(contributors.clone()), &name);
        if !sync && crate::scripts_ui::ask(st, crate::scripts_ui::Then::Build { plain_car }, left) {
            log(st, "build waits for your answer about scripts");
            return;
        }
    }
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else {
        st.export.error = Some("open a model or project first".into());
        return;
    };
    let doc = d.clone();
    let out = PathBuf::from(&st.export.out_dir);
    let Some(dlc) = crate::dlc_ui::before(st, &name, &out, plain_car, answered) else {
        #[cfg(windows)]
        {
            st.export.install_after = after;
        }
        log(st, "build waits for your answer about the dlc.rpf");
        return;
    };
    let set = crate::meta_panel::current(st).unwrap_or_default().0;
    let missing = crate::meta_panel::not_stored(st);
    let wanted = lock_wanted(st);
    let lock = wanted && upfit_export::lock::AVAILABLE;
    let slot: BuildSlot = Default::default();
    let s2 = slot.clone();
    let job = move || {
        let r = (|| -> BuildResult {
            let mut opts = upfit_export::ExportOptions { name: name.clone(), grouping: upfit_export::mesh::Grouping::PerShader, box_collision: false, ..Default::default() };
            lock_api::lock_export(&mut opts, lock);
            let x = if plain_note.is_some() { upfit_export::export_vehicle_plain(&doc, &opts) } else { upfit_export::export_vehicle(&doc, &opts) }.map_err(|e| format!("export: {e:#}"))?;
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            for (n, b) in &x.files {
                std::fs::write(out.join(n), b).map_err(|e| format!("{n}: {e}"))?;
            }
            let mut o = PackageOptions::new(&out, &name);
            lock_api::lock_package(&mut o, lock);
            let mut notes = o.apply_scene_props(&doc.props);
            if wanted && !lock {
                notes.push(upfit_export::lock::NOT_LOCKED.into());
            }
            if plain_note.is_some() {
                // plain car = no kits in carcols / carvariations, no mod files
                o.kits = None;
                notes.retain(|n| !n.starts_with("mod kits:"));
            }
            // enabled add-ons (ULC -> ulc.lua in the FiveM resource, ...)
            o.contributors = upfit_export::package::Contributors(contributors);
            if !missing.is_empty() {
                add_template(&mut o, set);
                notes.push(format!("not in the project, so with the values of the game's police car: {}", missing.join(", ")));
            }
            build_package(&o).map(|mut r| {
                if let Some(n) = &plain_note {
                    r.warnings.push(n.clone());
                    notes.push(n.clone());
                }
                // what the report says about the lock is read back from the shipped files
                let locks = lock_api::check_dir(&r.lml_dir.join("stream"));
                let mods = || upfit_export::package::kit_stream_files(&o).0;
                let pack = dlc.map(|existing| upfit_export::dlc::build(&r.lml_dir, &out, &name, &mods(), o.names.as_ref(), existing));
                (r, notes, locks, pack)
            })
        })();
        *s2.lock().unwrap() = Some(r);
    };
    st.export.report = None;
    #[cfg(windows)]
    {
        st.export.scripts_answered = answered;
        st.export.install_after = after;
    }
    st.export.locks.clear();
    st.export.error = None;
    st.export.build_started = Some(Instant::now());
    log(st, format!("build {} -> {}", model_name(st), st.export.out_dir));
    if sync {
        job();
    } else {
        std::thread::Builder::new().name("upfit-package".into()).spawn(job).expect("spawn build");
    }
    st.export.building = Some(slot);
    poll_build(st);
}

fn poll_build(st: &mut State) {
    let Some(slot) = st.export.building.clone() else { return };
    let r = slot.lock().unwrap().take();
    if let Some(r) = r {
        st.export.building = None;
        let ms = st.export.build_started.map(|t| t.elapsed().as_millis()).unwrap_or(0);
        match r {
            Ok((rep, notes, locks, pack)) => {
                if let Some(p) = &pack {
                    log(st, crate::dlc_ui::log_line(p));
                }
                st.export.dlc.done = pack;
                log(st, format!("built in {ms} ms: verdict {} · preflight {}E/{}W/{}I · {:.1} MB", rep.verdict(), rep.preflight.0, rep.preflight.1, rep.preflight.2, rep.total_bytes() as f64 / 1e6));
                st.status = format!("Package built: {} ({})", rep.lml_dir.display(), rep.verdict());
                log(st, format!("author lock: {}", locks.iter().map(|(n, l)| format!("{n} {}", l.label())).collect::<Vec<_>>().join(", ")));
                st.export.locks = locks;
                st.export.notes = notes;
                for l in script_lines(st, &rep) {
                    log(st, l.0);
                }
                st.export.report = Some(rep);
                #[cfg(windows)]
                if std::mem::take(&mut st.export.install_after) {
                    do_install(st);
                }
            }
            Err(e) => {
                #[cfg(windows)]
                {
                    st.export.install_after = false;
                }
                log(st, format!("build failed: {e}"));
                st.export.error = Some(e);
            }
        }
    }
}

// ---------------------------------------------------------------------------------- game

#[cfg(windows)]
fn refresh_installed(st: &mut State) {
    st.export.installed = game::installed(&st.export.settings);
}

/// Scripts in the package and scripts left out of it, one line each; true = left out.
fn script_lines(st: &State, rep: &PackageReport) -> Vec<(String, bool)> {
    let by = |v: &[upfit_export::contrib::ScriptUse]| {
        let v: Vec<_> = crate::scripts_ui::group(v.to_vec(), |_| false).into_iter().collect();
        (!v.is_empty()).then(|| crate::scripts_ui::list(&v, |id| crate::scripts_ui::addon_name(st, id)))
    };
    let mut out = vec![];
    out.extend(by(&rep.scripts).map(|l| (format!("scripts in this package: {l}"), false)));
    out.extend(by(&rep.left_out).map(|l| (format!("scripts left out, no permission: {l}"), true)));
    out
}

/// After the question. A new permission means building again first: the scripts are not
/// in the package on disk.
#[cfg(windows)]
pub fn install_answered(st: &mut State, rebuild: bool) {
    st.export.scripts_answered = true;
    if rebuild {
        st.export.install_after = true;
        build(st, false, false, true);
    } else {
        do_install(st);
    }
}

#[cfg(windows)]
pub fn do_install(st: &mut State) {
    let Some(rep) = st.export.report.clone() else {
        st.export.error = Some("Build the package first".into());
        return;
    };
    // a permission that was taken back since the build counts here too
    let gone: Vec<String> = match &st.addons.mgr {
        Some(m) => rep.scripts.iter().filter(|s| m.needs_script_consent(&s.addon)).map(|s| s.addon.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
        None => vec![],
    };
    if !gone.is_empty() {
        let e = format!("This package holds scripts of {}, which is no longer allowed to ship them. Build the package again.", gone.iter().map(|id| crate::scripts_ui::addon_name(st, id)).collect::<Vec<_>>().join(", "));
        log(st, format!("not installed: {e}"));
        st.export.error = Some(e);
        return;
    }
    let left: Vec<_> = rep.left_out.iter().filter(|s| s.layout == upfit_export::package::PackageLayout::Lml).cloned().collect();
    if !st.export.scripts_answered && !st.args.export_install && crate::scripts_ui::ask(st, crate::scripts_ui::Then::Install, left) {
        return;
    }
    match game::install(&st.export.settings, &rep.lml_dir, st.export.park_others, st.export.dry_run) {
        Ok(r) => log_action(st, "install to game", &r),
        Err(e) => log(st, format!("not installed: {e}")),
    }
    refresh_installed(st);
}

#[cfg(windows)]
fn do_uninstall(st: &mut State, restore: bool) {
    match game::uninstall(&st.export.settings, restore, st.export.dry_run) {
        Ok(r) => log_action(st, "uninstall", &r),
        Err(e) => log(st, format!("uninstall: {e}")),
    }
    refresh_installed(st);
}

/// The test harness (`tools/gta_run_test.sh`) is a developer tool. It is not in
/// release builds: no code, no text, no checkbox.
#[cfg(all(windows, debug_assertions))]
fn auto_spawn(st: &mut State) {
    let Some(rep) = st.export.report.clone() else {
        st.export.error = Some("Build the package first".into());
        return;
    };
    let label = format!("app_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
    let cmd = game::auto_spawn_command(&dev_root().unwrap_or_default(), &rep.lml_dir, &st.export.settings.spawn_name, &label);
    log(st, format!("auto-spawn (experimental): {}", cmd.join(" ")));
    if st.export.dry_run {
        log(st, "  (only shown: not started; it moves every other lml package out by itself)");
        return;
    }
    match std::process::Command::new(&cmd[0]).args(&cmd[1..]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn() {
        Ok(mut child) => {
            for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
                let lg = st.export.log.clone();
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    for l in std::io::BufReader::new(pipe).lines().map_while(Result::ok) {
                        lg.lock().unwrap().push(format!("  harness: {l}"));
                    }
                });
            }
            st.export.harness = Some(child);
        }
        Err(e) => log(st, format!("harness: {e}")),
    }
}

#[cfg(windows)]
pub fn do_launch(st: &mut State) {
    #[cfg(debug_assertions)]
    if st.export.auto_spawn {
        return auto_spawn(st);
    }
    match game::launch(&st.export.settings, st.export.use_rph, st.export.dry_run) {
        Ok(r) => {
            log_action(st, "launch game", &r);
            log(st, format!("spawn {} yourself, then press \"Read the logs\"", st.export.settings.spawn_name));
            st.export.verdict_at = Some(Instant::now());
        }
        Err(e) => log(st, format!("launch: {e}")),
    }
}

#[cfg(windows)]
fn do_kill(st: &mut State) {
    let r = game::kill_game(st.export.dry_run);
    log_action(st, "force the game to close", &r);
    if !st.export.dry_run {
        if let Some(mut c) = st.export.harness.take() {
            let _ = c.kill();
        }
    }
}

#[cfg(windows)]
pub fn refresh_verdict(st: &mut State) {
    let v = game::verdict(&st.export.settings, &st.export.settings.spawn_name);
    st.export.verdict = Some(v);
    st.export.verdict_at = Some(Instant::now());
}

/// Per frame: build completion, harness exit, periodic verdict while the game runs.
pub fn tick(st: &mut State) {
    poll_build(st);
    #[cfg(windows)]
    watch_game(st);
}

#[cfg(windows)]
fn watch_game(st: &mut State) {
    if let Some(c) = st.export.harness.as_mut() {
        if let Ok(Some(status)) = c.try_wait() {
            st.export.harness = None;
            log(st, format!("harness exited ({status})"));
            refresh_verdict(st);
        }
    }
    let running = st.export.verdict.as_ref().map(|v| v.game_running).unwrap_or(false) || st.export.harness.is_some();
    if running && st.export.verdict_at.is_some_and(|t| t.elapsed().as_secs() >= 5) {
        refresh_verdict(st);
    }
}

// ---------------------------------------------------------------------------------- panel

pub fn export_ui(st: &mut State, ui: &mut egui::Ui) {
    if st.scene.as_ref().and_then(|s| s.doc.as_ref()).is_none() {
        ui.label(RichText::new("Open a model or project to export it.").color(TEXT_FAINT()));
        return;
    }
    ensure_settings(st);
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("export_scroll").show(ui, |ui| {
        package_ui(st, ui);
        // mod part files + carcols Kits / carvariations link the package will hold
        let name = model_name(st);
        crate::modkit_ui::export_section(st, ui, &name);
        crate::addons_ui::export_lines(st, ui);
        crate::library_panel::credits_ui(st, ui);
        #[cfg(windows)]
        {
            game_ui(st, ui);
            verdict_ui(st, ui);
        }
        log_ui(st, ui);
        // scripted clicks scroll the panel
        crate::ui_script::scroll_pending(ui);
    });
}

/// The export report's lock line (from the locks read back from the files).
fn lock_report(locks: &[(String, LockState)]) -> (String, Color32) {
    let names = |on: bool| locks.iter().filter(|(_, l)| l.refused() == on).map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ");
    match (names(true), names(false)) {
        (l, u) if u.is_empty() => (format!("Author lock: locked ({l})"), GREEN()),
        (l, _) if l.is_empty() => ("Author lock: none".into(), TEXT_DIM()),
        (l, u) => (format!("Author lock: locked ({l}), NOT locked ({u})"), ORANGE()),
    }
}

fn package_ui(st: &mut State, ui: &mut egui::Ui) {
    let name = model_name(st);
    section(ui, "Package");
    card(ui, |ui| {
        let what = format!("Build package writes {name}.yft, {name}_hi.yft and {name}.ytd into the folder under \"Save to folder\", ready for single player and FiveM. It works from the open model as it is; you do not have to save a project first.");
        let r = ui.add(egui::Label::new(RichText::new(what).size(crate::theme::pt(11.5)).color(TEXT_DIM())).wrap());
        crate::ui_script::probe("export_what", r.rect);
        ui.add_space(4.0);
        egui::Grid::new("exp_pkg").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Model").color(TEXT_DIM()));
            ui.label(RichText::new(&name).monospace().color(crate::theme::STRONG())).on_hover_text("vehicles.meta modelName (rename it in Meta > Vehicle)");
            ui.end_row();
            ui.label(RichText::new("Save to folder").color(TEXT_DIM()));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut st.export.out_dir).desired_width((ui.clip_rect().right() - ui.cursor().left() - 62.0).clamp(90.0, 300.0)).font(egui::TextStyle::Monospace));
                if ui.small_button("…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        st.export.out_dir = p.display().to_string();
                    }
                }
            });
            ui.end_row();
            for (label, key, hint) in [("Title", template::PROP_TITLE, "optional, e.g. Cruiser Utility"), ("Author", template::PROP_AUTHOR, "your name")] {
                ui.label(RichText::new(label).color(TEXT_DIM()));
                let cur = prop_text(st, key);
                let id = ui.scope_id().with(("exp_set", key));
                let mut buf: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or(cur.clone());
                let r = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(hint).desired_width((ui.clip_rect().right() - ui.cursor().left() - 62.0).clamp(90.0, 300.0)));
                crate::ui_script::probe(&format!("export_set_{}", label.to_lowercase()), r.rect);
                crate::ui_script::shown(&format!("export {}", label.to_lowercase()), &format!("{cur:?} hint {hint:?}"));
                if r.has_focus() {
                    ui.data_mut(|d| d.insert_temp(id, buf));
                } else {
                    ui.data_mut(|d| d.remove::<String>(id));
                    if r.lost_focus() && buf != cur {
                        set_setting(st, key, &buf);
                    }
                }
                ui.end_row();
            }
            ui.label(RichText::new("Credits").color(TEXT_DIM())).on_hover_text("Lines for CREDITS.txt, one per line. Parts from the Library add their own.");
            let cur = prop_text(st, template::PROP_CREDITS);
            let id = ui.scope_id().with("exp_credits");
            let mut buf: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or(cur.clone());
            let r = ui.add(egui::TextEdit::multiline(&mut buf).desired_rows(2).desired_width((ui.clip_rect().right() - ui.cursor().left() - 62.0).clamp(90.0, 300.0)).hint_text("model: …\nlightbar: …"));
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, buf));
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
                if r.lost_focus() && buf != cur {
                    set_setting(st, template::PROP_CREDITS, &buf);
                }
            }
            ui.end_row();
        });
        // author lock of the exported .yft files (off by default, saved with the project)
        if upfit_export::lock::AVAILABLE {
            ui.add_space(4.0);
            let mut lock = lock_wanted(st);
            let r = ui.checkbox(&mut lock, "Lock model");
            crate::ui_script::probe("export_lock", r.rect);
            if r.changed() {
                set_setting(st, lock_api::PROP_LOCK, if lock { "1" } else { "" });
            }
            ui.add(egui::Label::new(RichText::new(lock_api::HELP).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
        }
        ui.add_space(4.0);
        crate::dlc_ui::checkbox(st, ui);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let busy = st.export.building.is_some();
            let b = egui::Button::new(RichText::new(if busy { "Building…" } else { "Build package" }).color(crate::theme::MAIN_TEXT())).fill(ACCENT());
            let r = ui.add_enabled(!busy, b);
            // scripted runs click Build after making mod kits
            crate::ui_script::probe_in(ui, "export_build", r.rect);
            if r.on_hover_text("Writes the model, textures and meta files as a single-player package (LML) and a FiveM resource. An earlier build is moved to the folder \"parked\", not deleted.").clicked() {
                start_build(st, false);
            }
            if busy {
                ui.spinner();
            }
            if ui.button("Batch export…").on_hover_text("Rebuild many projects at once, with the progress of each. You can go on working meanwhile.").clicked() {
                crate::batch_dialog::open(st);
            }
            if st.export.report.is_some() {
                let r = ui.button("Check the package");
                crate::ui_script::probe("export_verify", r.rect);
                if crate::icons::tip(r, "tools.verify_export", None).clicked() {
                    crate::verify_ui::open_export(st);
                }
            }
            if let Some(r) = &st.export.report {
                if ui.small_button("Open folder").clicked() {
                    let _ = crate::shell::file_manager().arg(r.lml_dir.parent().unwrap_or(&r.lml_dir)).spawn();
                }
            }
        });
        if let Some(e) = &st.export.error {
            ui.label(RichText::new(e).color(RED()));
        }
        if let Some(r) = st.export.report.clone() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let (txt, c) = match r.verdict() {
                    "OK" => ("Ready", GREEN()),
                    "WARNINGS" => ("Ready, with warnings", ORANGE()),
                    _ => ("Built with errors", RED()),
                };
                ui.label(RichText::new(txt).font(FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(c));
                let n = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
                chip(ui, &n(r.preflight.0, "error"), if r.preflight.0 > 0 { RED() } else { TEXT_FAINT() });
                chip(ui, &n(r.preflight.1, "warning"), if r.preflight.1 > 0 { ORANGE() } else { TEXT_FAINT() });
                chip(ui, &n(r.preflight.2, "note"), TEXT_FAINT());
                chip(ui, &format!("{:.1} MB", r.total_bytes() as f64 / 1e6), TEXT_DIM());
            });
            if !st.export.locks.is_empty() {
                let (t, c) = lock_report(&st.export.locks);
                let r = ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(11.5)).color(c)).wrap());
                crate::ui_script::probe("export_lock_report", r.rect);
            }
            egui::Grid::new("exp_files").num_columns(2).spacing([16.0, 1.0]).show(ui, |ui| {
                for (f, n) in &r.files {
                    let tmpl = r.template_files.iter().any(|t| f.ends_with(t.as_str()));
                    ui.label(RichText::new(f).monospace().size(crate::theme::pt(11.0)).color(if tmpl { TEXT_DIM() } else { TEXT() }));
                    ui.label(RichText::new(format!("{:>9.1} KB{}", *n as f64 / 1024.0, if tmpl { "  (template)" } else { "" })).monospace().size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                    ui.end_row();
                }
            });
            ui.add(egui::Label::new(RichText::new(format!("LML  {}", r.lml_dir.display())).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).truncate());
            ui.add(egui::Label::new(RichText::new(format!("FiveM {}", r.fivem_dir.display())).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).truncate());
            crate::dlc_ui::report(st, ui);
            for (l, left) in script_lines(st, &r) {
                let w = ui.add(egui::Label::new(RichText::new(l).size(crate::theme::pt(11.5)).color(if left { ORANGE() } else { TEXT_DIM() })).wrap());
                crate::ui_script::probe(if left { "export_scripts_left_out" } else { "export_scripts_in" }, w.rect);
            }
            let notes = st.export.notes.iter().map(String::as_str).chain(r.notes.iter().map(|n| in_app(n)));
            for (i, n) in notes.enumerate() {
                crate::ui_script::shown(&format!("export note {i}"), &n);
                ui.label(RichText::new(format!("note: {n}")).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            }
            // scripts without permission have their line above
            for w in r.warnings.iter().filter(|w| !w.contains(upfit_export::contrib::NOT_ALLOWED)) {
                ui.label(RichText::new(format!("⚠ {w}")).size(crate::theme::pt(11.0)).color(ORANGE()));
            }
            let lines = preflight_lines(&r);
            crate::ui_script::shown("export verdict", &format!("{} {}E", r.verdict(), r.preflight.0));
            for (i, (l, error)) in lines.iter().enumerate() {
                if *error {
                    crate::ui_script::shown(&format!("export error {i}"), l);
                    ui.add(egui::Label::new(RichText::new(l).size(crate::theme::pt(11.5)).color(RED())).wrap());
                } else {
                    ui.label(RichText::new(l).size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                }
            }
            for p in &r.parked {
                ui.label(RichText::new(format!("Earlier build moved to {}", p.display())).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            }
        }
    });
}

/// A note of the package builder, with the words that fit this panel.
fn in_app(note: &str) -> &str {
    if note == upfit_export::package::NO_AUTHOR {
        "The package names no author. To set one, fill in Author above."
    } else {
        note
    }
}

/// The findings of a build as the panel lists them, true = an error: every error first, then up to 8 others.
fn preflight_lines(r: &PackageReport) -> Vec<(String, bool)> {
    // "Error: ..." is about the package, "car.yft Severe rule: ..." or "car.yft Error rule: ..." about one file
    let is_error = |l: &str| l.starts_with("Error:") || l.split(' ').nth(1).is_some_and(|w| w == "Error" || w == "Severe");
    let (e, w): (Vec<_>, Vec<_>) = r.preflight_lines.iter().cloned().partition(|l| is_error(l));
    e.into_iter().map(|l| (l, true)).chain(w.into_iter().take(8).map(|l| (l, false))).collect()
}

#[cfg(windows)]
fn game_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "Test in game");
    card(ui, |ui| {
        let mut save = false;
        egui::Grid::new("exp_game").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("GTA V folder").color(TEXT_DIM()));
            ui.horizontal(|ui| {
                let mut g = st.export.settings.gta_dir.display().to_string();
                if ui.add(egui::TextEdit::singleline(&mut g).desired_width(200.0).font(egui::TextStyle::Monospace)).lost_focus() {
                    st.export.settings.gta_dir = PathBuf::from(g.trim());
                    save = true;
                }
                if ui.small_button("Detect").on_hover_text("Looks in your Steam libraries and in the usual Rockstar and Epic folders").clicked() {
                    if let Some(d) = game::detect_gta_dir() {
                        st.export.settings.gta_dir = d;
                        save = true;
                    }
                }
                let ok = st.export.settings.gta_dir.join("GTA5.exe").is_file();
                chip(ui, if ok { "GTA5.exe ✓" } else { "not found" }, if ok { GREEN() } else { RED() });
            });
            ui.end_row();
            ui.label(RichText::new("RAGEPluginHook").color(TEXT_DIM()));
            ui.horizontal(|ui| {
                let rph = st.export.settings.rph();
                ui.add(egui::Label::new(RichText::new(rph.display().to_string()).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM())).truncate());
                chip(ui, if rph.is_file() { "✓" } else { "missing" }, if rph.is_file() { GREEN() } else { TEXT_FAINT() });
            });
            ui.end_row();
            ui.label(RichText::new("Folder for moved packages").color(TEXT_DIM())).on_hover_text("Packages that are replaced, uninstalled or in the way of a test are moved here. Nothing is deleted.");
            let mut p = st.export.settings.park_dir.display().to_string();
            if ui.add(egui::TextEdit::singleline(&mut p).desired_width(260.0).font(egui::TextStyle::Monospace)).lost_focus() {
                st.export.settings.park_dir = PathBuf::from(p.trim());
                save = true;
            }
            ui.end_row();
            ui.label(RichText::new("Spawn name").color(TEXT_DIM()));
            if ui.add(egui::TextEdit::singleline(&mut st.export.settings.spawn_name).desired_width(160.0).font(egui::TextStyle::Monospace)).lost_focus() {
                save = true;
            }
            ui.end_row();
        });
        if save && !st.export.dry_run {
            let _ = st.export.settings.save();
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let r = ui.checkbox(&mut st.export.dry_run, "Only show what would happen");
            crate::ui_script::probe("export_dry_run", r.rect);
            r.on_hover_text("Lists each step in the log and changes nothing.");
            ui.checkbox(&mut st.export.park_others, "Move other packages out while testing").on_hover_text("Keeps one add-on car installed at a time: more than about two overflow the game's own vehicle pool, and LML then blames vehicles.meta");
        });
        ui.horizontal_wrapped(|ui| {
            let built = st.export.report.is_some();
            let r = ui.add_enabled(built, egui::Button::new(RichText::new("Install to game").color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
            crate::ui_script::probe("export_install", r.rect);
            if r.on_hover_text("Copies the package into the lml folder of the game and lists it in mods.xml. The Upfit car installed before is moved out.").clicked() {
                do_install(st);
            }
            let has = game::load_state(&st.export.settings).installed.is_some();
            if ui.add_enabled(has || st.export.dry_run, egui::Button::new("Uninstall and put the others back")).on_hover_text("Moves this car out of the game folder and puts back what its installation had moved out.").clicked() {
                do_uninstall(st, true);
            }
            ui.separator();
            ui.checkbox(&mut st.export.use_rph, "via RAGEPluginHook");
            if ui.button("Launch game").clicked() {
                do_launch(st);
            }
            if ui.button(RichText::new("Force the game to close").color(RED())).on_hover_text("Ends GTA V and RAGEPluginHook at once. Anything not saved in the game is lost.").clicked() {
                do_kill(st);
            }
        });
        #[cfg(debug_assertions)]
        ui.checkbox(&mut st.export.auto_spawn, "Auto-spawn via Simple Trainer (experimental)")
            .on_hover_text("Launch runs tools/gta_run_test.sh instead: it moves every other lml package out, clicks Story Mode, spawns with Simple Trainer and watches 70 s + a drive. Needs Simple Trainer + LSPDFR; off by default.");
        // installed list
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Installed in lml/").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            if ui.small_button("refresh").clicked() {
                refresh_installed(st);
            }
        });
        let state = game::load_state(&st.export.settings);
        let stale = st.export.installed.iter().filter(|m| !m.exists).count();
        for m in st.export.installed.iter().filter(|m| m.exists) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&m.folder).monospace().size(crate::theme::pt(11.0)).color(if m.upfit { ACCENT() } else { TEXT() }));
                if m.upfit {
                    chip(ui, "UPFIT", ACCENT());
                }
                if state.installed.as_deref() == Some(m.folder.as_str()) {
                    chip(ui, "INSTALLED BY UPFIT", GREEN());
                }
                if !m.enabled {
                    chip(ui, "DISABLED", TEXT_FAINT());
                }
                ui.label(RichText::new(&m.name).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            });
        }
        if stale > 0 {
            ui.label(RichText::new(format!("+{stale} in mods.xml without a folder (moved out earlier)")).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        }
        if !state.parked.is_empty() {
            ui.label(RichText::new(format!("Moved out, will be put back: {}", state.parked.iter().map(|p| p.folder.as_str()).collect::<Vec<_>>().join(", "))).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        }
    });
}

#[cfg(windows)]
fn verdict_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "What the logs say");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button(if st.export.verdict.is_some() { "Read the logs again" } else { "Read the logs" }).on_hover_text("Reads OpenIV.log and RagePluginHook.log and looks whether the game is running. Works without a trainer.").clicked() {
                refresh_verdict(st);
            }
            if st.export.harness.is_some() {
                ui.spinner();
                ui.label(RichText::new("harness running").color(crate::theme::LINK()));
            }
        });
        let Some(v) = st.export.verdict.clone() else {
            ui.label(RichText::new("Logs not read yet.").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
            return;
        };
        let c = if v.verdict.starts_with("ALIVE") {
            GREEN()
        } else if v.verdict.starts_with("CRASHED") {
            RED()
        } else {
            TEXT_DIM()
        };
        ui.label(RichText::new(v.plain()).font(FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(c));
        ui.horizontal_wrapped(|ui| {
            chip(ui, if v.game_running { "GTA5 running" } else { "GTA5 not running" }, if v.game_running { GREEN() } else { TEXT_FAINT() });
            chip(ui, if v.rph_running { "RPH running" } else { "RPH not running" }, TEXT_FAINT());
            chip(ui, if v.ours_streamed { "this car's files loaded" } else { "this car's files not loaded" }, if v.ours_streamed { ACCENT() } else { TEXT_FAINT() });
        });
        ui.label(RichText::new("Files the game loaded last (lml/)").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        let name = st.export.settings.spawn_name.to_ascii_lowercase();
        for l in &v.open_bulk {
            let ours = !name.is_empty() && l.to_ascii_lowercase().contains(&name);
            ui.label(RichText::new(l.rsplit("/lml/").next().unwrap_or(l)).monospace().size(crate::theme::pt(10.5)).color(if ours { ACCENT() } else { TEXT_DIM() }));
        }
        for h in &v.crash_hints {
            ui.label(RichText::new(h).size(crate::theme::pt(10.5)).color(RED()));
        }
        ui.label(RichText::new(format!("Last line of OpenIV.log: {}", v.last_line)).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
    });
}

fn log_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "Log");
    let lines = st.export.log.lock().unwrap().clone();
    egui::Frame::new().fill(BG_INPUT()).stroke(Stroke::new(1.0, BORDER())).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical().id_salt("exp_log").max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
            if lines.is_empty() {
                ui.label(RichText::new("—").color(TEXT_FAINT()));
            }
            for l in lines.iter().rev().take(300).rev() {
                ui.label(RichText::new(l).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM()));
            }
        });
    });
}

/// `--export-out DIR`, `--export-build`, `--export-dry-run`, `--export-install`, `--export-launch`,
/// `--export-verdict` (automation/shots; the game actions honour `--export-dry-run` and exist only on Windows).
pub fn apply_cli(st: &mut State) {
    let a = st.args.clone();
    #[cfg(windows)]
    let game = a.export_install || a.export_launch || a.export_verdict || a.export_dry_run;
    #[cfg(not(windows))]
    let game = false;
    let any = a.export_build || a.export_out.is_some() || game;
    if !any {
        return;
    }
    ensure_settings(st);
    if let Some(o) = &a.export_out {
        st.export.out_dir = o.display().to_string();
    }
    #[cfg(windows)]
    {
        st.export.dry_run = a.export_dry_run;
    }
    if a.export_build {
        start_build(st, true);
    }
    #[cfg(windows)]
    {
        if a.export_install {
            do_install(st);
        }
        if a.export_launch {
            do_launch(st);
        }
        if a.export_verdict {
            refresh_verdict(st);
        }
    }
    st.props_tab_request = Some(crate::app::Tab::Export);
    let _ = TEXT();
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_meta::carcols::{self, CarcolsFile};
    use upfit_meta::carvariations::CarVariationsMeta;

    /// What `build` does with the metadata of a project that has these properties.
    fn package(name: &str, props: &[(String, String)]) -> PackageOptions {
        let mut o = PackageOptions::new("unused", name);
        o.apply_scene_props(props);
        let mut set = template::police_set(name, template::DEFAULT_SIREN_ID);
        set.extend(template::from_props(props));
        add_template(&mut o, set);
        o
    }

    /// A siren setting made in the Lighting tab, and nothing done in the Meta tab: the car has to point at it.
    #[test]
    fn the_car_points_at_the_siren_setting_that_ships() {
        let mut siren = carcols::vanilla_presets().0.into_iter().find(|s| s.id == 13).unwrap();
        siren.id = 210;
        let lighting = ("upfit.carcols.sirens".to_string(), serde_json::to_string(&siren).unwrap());
        let handling = (template::PROP_FILES.iter().find(|f| f.0 == template::HANDLING).unwrap().1.to_string(), template::police_set("a", 113)[template::HANDLING].clone());
        for props in [vec![lighting.clone()], vec![lighting, handling]] {
            let o = package("a", &props);
            let v = CarVariationsMeta::parse(&o.metadata[template::CARVARIATIONS]).unwrap().variation(0).unwrap();
            assert_eq!(v.siren_settings, 210, "{} propert(ies)", props.len());
            assert!(CarcolsFile::parse(&o.metadata[template::CARCOLS]).unwrap().to_string().contains("<id value=\"210\" />"));
            assert_eq!(o.metadata.len(), 4);
        }
    }

    /// The error about the siren is the last line of a report; it must not be cut off.
    #[test]
    fn errors_of_a_build_come_first() {
        let mut lines: Vec<String> = (0..12).map(|i| format!("a.yft Warn 12/R{i}: Error: only a word in the text")).collect();
        lines.push("a.yft Error 12/R9: bad".into());
        lines.push(format!("Error: {}", upfit_export::package::undefined_siren_text(199)));
        let r = PackageReport { preflight_lines: lines.clone(), ..Default::default() };
        let v = preflight_lines(&r);
        assert_eq!((v[0].clone(), v[1].clone()), ((lines[12].clone(), true), (lines[13].clone(), true)));
        assert_eq!((v.len(), v[2..].iter().any(|l| l.1)), (10, false));
    }

    #[test]
    fn without_anything_stored_the_template_ships_as_shown() {
        let o = package("a", &[]);
        assert_eq!(o.metadata, template::police_set("a", template::DEFAULT_SIREN_ID));
    }
}
