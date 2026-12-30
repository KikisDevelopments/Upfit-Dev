//! Cars in `.rpf` archives. Opens the archive on a worker thread, lets the user choose a car when there are
//! several, and hands it to the window that opens a loose `.yft` too (`import_ui`).
//!
//! An archive with AES encryption needs a key that is in every copy of the game. After a click Upfit reads it from the user's
//! own `GTA5.exe` and keeps it in [`PackUi`] until it closes. It is never written anywhere; `KeySource` prints no bytes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Align2, Key, Modifiers, RichText, Stroke};
use upfit_import::pack::{explain, Encryption, KeySource, Pack, PackCar, PackError};
use upfit_import::{FormatKind, ImportError, ImportOptions, Progress};

use crate::app::State;
use crate::import_ui::{Dialog, FileRow, Mode, Origin, ParentChoice};
use crate::lock_api::{self, LockState};
use crate::theme::{ACCENT, ORANGE, STRONG, TEXT, TEXT_DIM};
use crate::ui_script::{probe, shown};

/// Said wherever Upfit offers to open an encrypted pack.
pub const NOT_TRIED: &str = "This has not been tried on a real encrypted pack yet.";

/// Said before the key is read.
pub const HOW_KEY: &str = "Upfit will read GTA5.exe of your own game, take the key from it and keep it in memory until you close Upfit. It saves the key nowhere and changes nothing in the game folder.";

/// The line of the import report under a refusal from here.
pub const HOW: &str = "read from a pack";

/// A car and the archive it is read from.
pub type FromPack = (Arc<Pack>, PackCar);

enum Out {
    /// The archive, the key it was opened with, and for the only car in it why it is refused.
    Opened(Arc<Pack>, Option<KeySource>, Option<ImportError>),
    /// The chosen car, looked at.
    Looked(Arc<Pack>, PackCar, Option<ImportError>),
    Failed(PackError),
    Cancelled,
}

struct Job {
    path: PathBuf,
    origin: Origin,
    rx: Receiver<Out>,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<(String, f32)>>,
}

enum Ask {
    Cars { pack: Arc<Pack>, origin: Origin, sel: usize, fresh: bool },
    Key { path: PathBuf, origin: Origin, game: Option<PathBuf>, error: Option<String> },
}

#[derive(Default)]
pub struct PackUi {
    job: Option<Job>,
    ask: Option<Ask>,
    /// For this session only. Never write it anywhere.
    key: Option<KeySource>,
}

/// The key of this session, if the user has let Upfit read it.
pub fn key(st: &State) -> Option<KeySource> {
    st.import.pack.key.clone()
}

pub fn set_key(st: &mut State, key: KeySource) {
    st.import.pack.key = Some(key);
}

/// GTA5.exe in the folder of the Export tab, else in the one Upfit finds.
pub fn game_exe(st: &State) -> Option<PathBuf> {
    Some(crate::export_panel::gta_dir(st)).filter(|d| !d.as_os_str().is_empty()).map(|d| d.join("GTA5.exe")).filter(|p| p.is_file())
}

pub fn busy(st: &State) -> bool {
    st.import.pack.job.is_some()
}

/// One of the windows here is on screen.
pub fn active(st: &State) -> bool {
    busy(st) || st.import.pack.ask.is_some()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Open the archive `path`.
pub fn begin(st: &mut State, path: PathBuf, origin: Origin) {
    lock_api::sync_addon_checks(st.args.addon_root.as_deref());
    st.import.pack.ask = None;
    let key = st.import.pack.key.clone();
    read(st, path, origin, move || Ok(key));
}

/// Start a worker. The same function polls all of them.
fn work(st: &mut State, path: PathBuf, origin: Origin, f: impl FnOnce(&Progress) -> Out + Send + 'static) {
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(Mutex::new(("Starting".to_string(), 0.0f32)));
    let (tx, rx) = mpsc::channel();
    let (c2, p2, ctx) = (cancel.clone(), progress.clone(), st.modify_ctx());
    let spawned = std::thread::Builder::new().name("upfit-pack".into()).spawn(move || {
        let rep = |s: &str, f: f32| {
            *p2.lock().unwrap() = (s.to_string(), f);
            if let Some(c) = &ctx {
                c.request_repaint();
            }
        };
        let out = f(&Progress { report: &rep, cancel: Some(&c2) });
        let _ = tx.send(if c2.load(Ordering::Relaxed) { Out::Cancelled } else { out });
        if let Some(c) = &ctx {
            c.request_repaint();
        }
    });
    if let Err(e) = spawned {
        st.status = format!("{} was not opened: {e}", file_name(&path));
        return;
    }
    st.status = format!("Opening {}…", file_name(&path));
    st.import.pack.job = Some(Job { path, origin, rx, cancel, progress });
}

fn read(st: &mut State, path: PathBuf, origin: Origin, key: impl FnOnce() -> Result<Option<KeySource>, PackError> + Send + 'static) {
    let p = path.clone();
    work(st, path, origin, move |progress| {
        (progress.report)("Opening the pack", 0.05);
        let r = key().and_then(|k| Ok((Pack::open(&p, k.as_ref(), progress)?, k)));
        match r {
            Err(e) => Out::Failed(e),
            Ok((None, _)) => Out::Cancelled,
            Ok((Some(pack), k)) => {
                (progress.report)("Looking at the car", 0.95);
                let refused = if let [car] = pack.cars() { pack.refusal(car) } else { None };
                Out::Opened(Arc::new(pack), k, refused)
            }
        }
    });
}

/// Read the key from the game program, then open.
fn read_with_game(st: &mut State, path: PathBuf, origin: Origin, exe: PathBuf) {
    read(st, path, origin, move || KeySource::from_game_exe(exe).map(Some));
}

/// The car was chosen from the list.
fn choose(st: &mut State, pack: Arc<Pack>, origin: Origin, car: PackCar) {
    work(st, pack.path().to_path_buf(), origin, move |progress| {
        (progress.report)("Looking at the car", 0.5);
        let refused = pack.refusal(&car);
        Out::Looked(pack, car, refused)
    });
}

fn refuse(st: &mut State, path: &Path, why: String, lock: Option<LockState>) {
    crate::import_ui::refuse_with(st, path, why, HOW, lock);
}

fn ask_for_key(st: &mut State, path: PathBuf, origin: Origin, error: Option<String>) {
    let game = game_exe(st);
    st.status = format!("{} is encrypted", file_name(&path));
    st.import.pack.ask = Some(Ask::Key { path, origin, game, error });
}

/// Every frame: what the worker has to say.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    let Some(job) = &st.import.pack.job else { return };
    let out = match job.rx.try_recv() {
        Ok(o) => o,
        Err(mpsc::TryRecvError::Empty) => {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        Err(mpsc::TryRecvError::Disconnected) => Out::Failed(PackError::Io(std::io::Error::other("reading stopped unexpectedly"))),
    };
    let Some(job) = st.import.pack.job.take() else { return };
    match out {
        Out::Cancelled => st.status = "Cancelled - nothing was opened".into(),
        Out::Failed(PackError::Encrypted(Encryption::Aes)) => ask_for_key(st, job.path, job.origin, None),
        Out::Failed(e @ (PackError::KeyNotFound | PackError::WrongKey)) => {
            let why = explain(&job.path, &e);
            st.import.log.push(why.clone());
            ask_for_key(st, job.path, job.origin, Some(why));
        }
        Out::Failed(e) => refuse(st, &job.path, explain(&job.path, &e), None),
        Out::Opened(pack, key, refused) => {
            let had_key = key.is_some();
            if had_key {
                st.import.pack.key = key;
            }
            match pack.cars() {
                [] if !had_key && pack.closed_inside(Encryption::Aes) => ask_for_key(st, job.path, job.origin, None),
                [] => refuse(st, &job.path, pack.no_car(), None),
                [car] => {
                    let car = car.clone();
                    looked(st, pack, car, refused, job.origin);
                }
                cars => {
                    st.status = format!("{} holds {} cars: choose one", pack.file_name(), cars.len());
                    st.import.pack.ask = Some(Ask::Cars { pack, origin: job.origin, sel: 0, fresh: true });
                }
            }
        }
        Out::Looked(pack, car, refused) => looked(st, pack, car, refused, job.origin),
    }
}

/// The car goes to the window of a loose `.yft`, or is refused with the same words.
fn looked(st: &mut State, pack: Arc<Pack>, car: PackCar, refused: Option<ImportError>, origin: Origin) {
    if let Some(e) = refused {
        refuse(st, &car.files.yft, crate::import_ui::plain(&e), lock_api::from_import_error(&e));
        return;
    }
    let f = &car.files;
    let row = |p: &Option<PathBuf>, role: &str| p.clone().map(|path| FileRow { path, role: role.into(), on: true, exists: true });
    let files = [row(&Some(f.yft.clone()), "model"), row(&f.hi, "high detail (_hi.yft: L0)"), row(&f.ytd, "textures (.ytd)"), row(&f.ytd_hi, "full-size textures (+hi.ytd)")].into_iter().flatten().collect();
    let has_doc = st.scene.as_ref().is_some_and(|s| s.doc.is_some());
    st.status = format!("{} from {}: check the files, then Open", car.name, pack.file_name());
    st.import.dlg = Some(Dialog {
        kind: FormatKind::Yft,
        path: f.yft.clone(),
        origin,
        files,
        mode: (origin != Origin::Drop || !has_doc).then_some(Mode::NewProject),
        parent: if st.selected.is_some() { ParentChoice::Selected } else { ParentChoice::Chassis },
        opts: ImportOptions::default(),
        loaded: None,
        units: usize::MAX,
        width_target: 0.0,
        mats: vec![],
        tex_dir: String::new(),
        error: None,
        view: (35.0, 20.0),
        from_file: None,
        lock: Some(LockState::None),
        sirens: Default::default(),
        over_ok: false,
        pack: Some((pack, car)),
    });
}

// ------------------------------------------------------------------------- windows

fn frame(title: String) -> egui::Window<'static> {
    egui::Window::new(RichText::new(title).size(crate::theme::pt(14.0)).strong().color(STRONG()))
        .id(egui::Id::unique("pack_window"))
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .pivot(Align2::CENTER_CENTER)
}

fn text(ui: &mut egui::Ui, t: &str, size: f32, c: egui::Color32) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(size)).color(c)).wrap())
}

fn main_button(ui: &mut egui::Ui, on: bool, t: &str) -> egui::Response {
    ui.add_enabled(on, egui::Button::new(RichText::new(t).strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()))
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    if st.import.pack.job.is_some() {
        progress_window(st, ctx);
        return;
    }
    // a question about unsaved changes goes first
    if st.import.unsaved.is_some() {
        return;
    }
    match st.import.pack.ask.take() {
        Some(Ask::Cars { pack, origin, sel, fresh }) => cars_window(st, ctx, pack, origin, sel, fresh),
        Some(Ask::Key { path, origin, game, error }) => key_window(st, ctx, path, origin, game, error),
        None => {}
    }
}

fn progress_window(st: &mut State, ctx: &egui::Context) {
    let Some(job) = &st.import.pack.job else { return };
    let (stage, f) = job.progress.lock().unwrap().clone();
    let mut cancel = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    frame(format!("Opening {}", file_name(&job.path))).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(crate::theme::pt(14.0)));
            let r = ui.add(egui::ProgressBar::new(f).desired_width(280.0).text(RichText::new(&stage).size(crate::theme::pt(11.0))));
            probe("pack_progress", r.rect);
            let r = ui.button("Cancel");
            probe("pack_cancel", r.rect);
            cancel |= r.clicked();
        });
    });
    if cancel {
        job.cancel.store(true, Ordering::Relaxed);
    }
}

fn cars_window(st: &mut State, ctx: &egui::Context, pack: Arc<Pack>, origin: Origin, mut sel: usize, fresh: bool) {
    let n = pack.cars().len();
    let (up, down, home, end, enter, esc) = ctx.input_mut(|i| {
        let mut k = |k| i.consume_key(Modifiers::NONE, k);
        (k(Key::ArrowUp), k(Key::ArrowDown), k(Key::Home), k(Key::End), k(Key::Enter), k(Key::Escape))
    });
    let before = sel;
    sel = if home { 0 } else if end { n - 1 } else { (sel + down as usize).saturating_sub(up as usize).min(n - 1) };
    let (mut go, mut cancel) = (enter, esc);
    frame("Choose a car".into()).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
        ui.set_width(460.0);
        text(ui, &format!("{} holds {n} cars. Which one do you want to open?", pack.file_name()), 12.5, TEXT());
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("pack_cars").num_columns(3).striped(true).spacing([18.0, 4.0]).min_col_width(100.0).show(ui, |ui| {
                for h in ["Car", "High detail (_hi)", "Textures"] {
                    text(ui, h, 11.0, TEXT_DIM());
                }
                ui.end_row();
                for (i, c) in pack.cars().iter().enumerate() {
                    let r = ui.selectable_label(i == sel, &c.name);
                    probe(&format!("pack_car_{i}"), r.rect);
                    if i == sel && (fresh || before != sel) {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        sel = i;
                    }
                    go |= r.double_clicked();
                    let yes = |b: bool| if b { "yes" } else { "no" };
                    text(ui, yes(c.files.hi.is_some()), 12.0, TEXT_DIM());
                    text(ui, yes(c.files.ytd.is_some()), 12.0, TEXT_DIM());
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let r = main_button(ui, true, "Open");
            probe("pack_open", r.rect);
            go |= r.clicked();
            let r = ui.button("Cancel");
            probe("pack_close", r.rect);
            cancel |= r.clicked();
            text(ui, "Arrow keys choose, Enter opens", 11.0, TEXT_DIM());
        });
    });
    if cancel {
        st.status = "Cancelled - nothing was opened".into();
    } else if go {
        let car = pack.cars()[sel].clone();
        choose(st, pack, origin, car);
    } else {
        st.import.pack.ask = Some(Ask::Cars { pack, origin, sel, fresh: false });
    }
}

fn key_window(st: &mut State, ctx: &egui::Context, path: PathBuf, origin: Origin, mut game: Option<PathBuf>, error: Option<String>) {
    let name = file_name(&path);
    let (enter, mut cancel) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
    let mut go = enter && game.is_some();
    let mut pick = false;
    let what = format!("{name} is encrypted (AES), or an archive in it is. The key to open it is in every copy of the game.");
    let how = HOW_KEY;
    frame("This pack is encrypted".into()).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
        ui.set_width(480.0);
        let r = text(ui, &what, 12.5, TEXT());
        probe("pack_key_window", r.rect);
        ui.add_space(4.0);
        text(ui, how, 12.5, TEXT());
        ui.add_space(4.0);
        text(ui, NOT_TRIED, 12.0, ORANGE());
        shown("pack key text", &format!("{what} {how} {NOT_TRIED}"));
        if let Some(e) = &error {
            ui.add_space(6.0);
            egui::Frame::new().stroke(Stroke::new(1.0, ORANGE())).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::same(6)).show(ui, |ui| text(ui, e, 12.0, TEXT()));
        }
        ui.add_space(6.0);
        match &game {
            Some(g) => text(ui, &g.display().to_string(), 11.0, TEXT_DIM()),
            None => text(ui, "Upfit did not find the game. Choose its GTA5.exe.", 12.0, TEXT()),
        };
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let r = main_button(ui, game.is_some(), "Read the key and open");
            probe("pack_key_go", r.rect);
            go |= r.clicked();
            let r = ui.button("Choose GTA5.exe…");
            probe("pack_key_pick", r.rect);
            pick = r.clicked();
            let r = ui.button("Cancel");
            probe("pack_close", r.rect);
            cancel |= r.clicked();
        });
    });
    if pick {
        if let Some(p) = rfd::FileDialog::new().set_title("Choose GTA5.exe of your game").add_filter("GTA5.exe", &["exe"]).pick_file() {
            game = Some(p);
        }
    }
    match game {
        _ if cancel => st.status = "Cancelled - nothing was opened".into(),
        Some(exe) if go => read_with_game(st, path, origin, exe),
        game => st.import.pack.ask = Some(Ask::Key { path, origin, game, error }),
    }
}

// ------------------------------------------------------------------------- scripts

pub fn until(st: &State, cond: &str) -> Option<bool> {
    (cond == "pack-idle").then(|| st.import.pack.job.is_none())
}

/// `packdump`
pub fn dump(st: &State) -> String {
    let p = &st.import.pack;
    let ask = match &p.ask {
        None => "-".to_string(),
        Some(Ask::Cars { pack, sel, .. }) => {
            let cars: Vec<String> = pack.cars().iter().map(|c| format!("{} hi {} textures {}", c.name, c.files.hi.is_some(), c.files.ytd.is_some())).collect();
            format!("cars [{}] selected {sel}", cars.join(", "))
        }
        Some(Ask::Key { game, error, .. }) => format!("key game {} error {error:?}", game.is_some()),
    };
    let last = st.import.reports.last().and_then(|r| r.refusal.as_deref()).unwrap_or("-");
    let job = p.job.as_ref().map_or("-".into(), |j| j.progress.lock().unwrap().0.clone());
    let open = st.scene.as_ref().map_or("-", |s| s.file_name.as_str());
    let files = st.import.dlg.as_ref().filter(|d| d.pack.is_some()).map_or("-".into(), |d| d.files.iter().map(|f| file_name(&f.path)).collect::<Vec<_>>().join(","));
    format!("packdump: job {job} | ask {ask} | files {files} | has key {} | open {open} | refusal {last} | status {:?}", p.key.is_some(), st.status)
}
