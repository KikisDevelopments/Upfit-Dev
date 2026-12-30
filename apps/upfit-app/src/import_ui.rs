//! The import side of the File menu (built on the core's `upfit-import`).
//!
//! * **File ▸ Open** of a `.yft` (GTA V vehicle) shows the files found beside it (`_hi.yft`,
//!   `.ytd`, `+hi.ytd`) with tick boxes plus Add / Remove, then opens it as an UNSAVED new
//!   project (the source files are never written; Save asks for a project folder).
//! * **File ▸ Import…** (OBJ / glTF / GLB / FBX) and drag-and-drop: an options dialog (units with
//!   a size read-out and "scale to width", up / forward axis, flips, smoothing angle, texture
//!   folder, a material mapping table, a small 3D wire preview), then either a new project or a
//!   merge into the open project under a chosen parent as ONE undo step.
//! * Every read runs on a worker thread with progress and Cancel; an **Import report** window
//!   follows every import (counts, notes, what was approximated or dropped, timing; copy to
//!   clipboard) and stays reachable from File ▸ Import reports. Refusals (locked, encrypted,
//!   malformed files) are shown in plain words.
//! * A `.z3d` or an Upfit project opened or dropped while a model is open (and **File ▸ Merge…**)
//!   gets the same window with two answers: merge it into the open model, or open it as a new one.
//!   Every way of replacing the open model asks first when that would lose unsaved changes.
//! * **File ▸ Export ▸ OBJ…** writes the selection, the selected subtree or the whole scene.
//!
//! The app parses nothing itself: every read / merge / write is a call into `upfit-import`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, Vec2};
use glam::{Mat3, Vec3};
use upfit_import::{Axis, FormatKind, ImportError, ImportOptions, ImportReport, MaterialChoice, MaterialMap, ObjExportOptions, ObjLods, Preview};

use crate::app::State;
use crate::lock_api::{self, LockState};
use crate::saved_project::{self, Pending};
use crate::theme::{ACCENT, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn WARN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0xFF, 0x9F, 0x1C))

}
#[allow(non_snake_case)]
fn BAD() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xF0, 0x5A, 0x5A))
}
#[allow(non_snake_case)]
fn OK_GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0xD9, 0x7B))
}
/// Preview triangles kept for the dialog's wire preview.
const PREVIEW_TRIS: usize = 6000;

/// Where an import was started from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// File ▸ Open (a .yft): a new project by default.
    Open,
    /// File ▸ Import….
    Import,
    /// Dropped on the window: asks "new project or into this one" when something is open.
    Drop,
    /// File ▸ Merge….
    Merge,
}

/// What to do once the unsaved changes of the open model are dealt with.
#[derive(Clone, Debug, PartialEq)]
pub enum After {
    Open(PathBuf),
    /// The import window's "as a new model".
    Dialog,
    /// Upfit closes.
    Exit,
    /// Upfit closes, and the installer of a newer version starts.
    Update,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    NewProject,
    IntoCurrent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentChoice {
    Selected,
    Chassis,
    Root,
}

impl ParentChoice {
    fn id(self) -> &'static str {
        match self {
            ParentChoice::Selected => "selected",
            ParentChoice::Chassis => "chassis",
            ParentChoice::Root => "root",
        }
    }
}

/// Units presets of the options dialog (file unit -> metres).
const UNITS: [(&str, &str, f32); 5] = [("m", "metres", 1.0), ("cm", "centimetres", 0.01), ("mm", "millimetres", 0.001), ("in", "inches", 0.0254), ("ft", "feet", 0.3048)];

const AXES: [(Axis, &str); 6] = [(Axis::PosX, "+X"), (Axis::NegX, "-X"), (Axis::PosY, "+Y"), (Axis::NegY, "-Y"), (Axis::PosZ, "+Z"), (Axis::NegZ, "-Z")];

/// GTA vehicle shaders offered for new materials (filtered by the exporter's templates).
const SHADERS: [&str; 10] = ["vehicle_mesh", "vehicle_paint1", "vehicle_paint2", "vehicle_paint3", "vehicle_mesh_enveff", "vehicle_lightsemissive", "vehicle_vehglass", "vehicle_badges", "vehicle_decal", "vehicle_shuts"];

/// One file of the open-.yft list.
#[derive(Clone, Debug)]
pub struct FileRow {
    pub path: PathBuf,
    pub role: String,
    pub on: bool,
    pub exists: bool,
}

/// One incoming material: what it becomes.
#[derive(Clone, Debug, PartialEq)]
pub enum MatChoice {
    /// A new material with this shader (the core's default first).
    Shader(String),
    /// An existing material of the open scene (into the current project only).
    Existing(String),
}

#[derive(Clone, Debug)]
pub struct MatRow {
    pub source: String,
    pub triangles: usize,
    pub textures: Vec<String>,
    pub core_default: String,
    pub choice: MatChoice,
}

/// A read model kept while the dialog is open (re-used by "Import" when nothing that needs the
/// file again changed).
pub struct Loaded {
    pub scene: upfit_scene::Scene,
    pub report: ImportReport,
    /// options the scene currently reflects (re-applied in place on unit / axis changes)
    pub opts: ImportOptions,
    pub preview: Preview,
    pub read_ms: f64,
}

pub struct Dialog {
    pub kind: FormatKind,
    pub path: PathBuf,
    pub origin: Origin,
    /// .yft: the model and its companions (tick = used)
    pub files: Vec<FileRow>,
    pub mode: Option<Mode>,
    pub parent: ParentChoice,
    pub opts: ImportOptions,
    pub loaded: Option<Loaded>,
    pub units: usize,
    pub width_target: f32,
    pub mats: Vec<MatRow>,
    pub tex_dir: String,
    pub error: Option<String>,
    /// preview camera (yaw, pitch) in degrees
    pub view: (f32, f32),
    /// FBX - units / axes were filled in from the file (the note says so) and what
    /// the file holds that is not imported
    pub from_file: Option<(String, Vec<String>)>,
    /// author lock of the .yft (the "Author lock:" line)
    pub lock: Option<LockState>,
    /// `.z3d` / project: where its sirens go, and "merge anyway" above the siren limit
    pub sirens: upfit_import::native::SirenPlan,
    pub over_ok: bool,
    /// the archive the car is read from; `path` and `files` then begin with its path
    pub pack: Option<crate::pack_ui::FromPack>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    /// read for the options dialog (preview, sizes, materials)
    Read,
    /// read + merge into the open project
    Merge,
}

type ReadResult = Result<(upfit_scene::Scene, ImportReport, f64), ImportError>;

pub struct Job {
    purpose: Purpose,
    rx: Receiver<ReadResult>,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<(String, f32)>>,
    pub t0: Instant,
    pub frames: Vec<Instant>,
    pub path: PathBuf,
}

/// One entry of the reports list (File ▸ Import reports).
#[derive(Clone, Debug)]
pub struct ReportEntry {
    pub title: String,
    pub file: PathBuf,
    pub report: Option<ImportReport>,
    pub refusal: Option<String>,
    pub how: String,
    pub timing: String,
    /// author lock of a .yft (None = another format)
    pub lock: Option<LockState>,
}

impl ReportEntry {
    pub fn text(&self) -> String {
        let mut s = format!("{}\n{}\n{}\n", self.title, self.file.display(), self.how);
        if let Some(l) = &self.lock {
            s += &format!("Author lock: {}\n", l.label());
        }
        if let Some(r) = &self.refusal {
            s += &format!("NOT IMPORTED: {r}\n");
        }
        if let Some(r) = &self.report {
            s += &r.to_text();
            s.push('\n');
        }
        if !self.timing.is_empty() {
            s += &format!("Timing: {}\n", self.timing);
        }
        s
    }
}

/// What the last merge did (scripted checks).
#[derive(Clone, Debug, Default)]
pub struct MergeInfo {
    pub nodes_before: usize,
    pub nodes_after: usize,
    pub added: usize,
    pub roots: Vec<usize>,
    pub hash_before: u64,
    pub preview_size: [f32; 3],
    pub label: String,
}

/// OBJ export dialog.
pub struct ExportDlg {
    pub scope: usize,
    pub opts: ObjExportOptions,
    pub path: String,
    pub last: Option<String>,
}

#[derive(Default)]
pub struct ImportUi {
    pub dlg: Option<Dialog>,
    pub job: Option<Job>,
    pub reports: Vec<ReportEntry>,
    pub report_open: bool,
    pub report_sel: usize,
    pub export: Option<ExportDlg>,
    pub log: Vec<String>,
    pub merge: Option<MergeInfo>,
    /// a new-project load in flight: (path, report slot filled by the worker, how)
    pending_new: Option<(PathBuf, Arc<Mutex<Option<ImportReport>>>, String, Instant)>,
    /// author lock of that file (for its report)
    pending_lock: Option<LockState>,
    remembered: BTreeMap<String, ImportOptions>,
    loaded_mem: bool,
    save_to: Option<PathBuf>,
    /// longest UI frame interval while the last job ran (ms)
    pub last_max_frame: f64,
    cli_done: bool,
    /// The question about unsaved changes is on screen; what follows it.
    pub unsaved: Option<After>,
    /// The next close request is final: the question was answered, or a scripted run is over.
    pub may_close: bool,
    /// The question of `saved_project` is on screen; what follows it, and why a save failed.
    pub ask_save: Option<Pending>,
    pub ask_error: Option<String>,
    /// opening an archive
    pub pack: crate::pack_ui::PackUi,
}

// ------------------------------------------------------------------------- helpers

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Files the import dialog handles (File ▸ Open routes them here).
pub fn wants_dialog(p: &Path) -> bool {
    matches!(ext(p).as_str(), "yft" | "obj" | "fbx" | "ytd" | "ydr") || upfit_import::pack::is_pack(p)
}

/// Any model Upfit can take from a drop.
pub fn droppable(p: &Path) -> bool {
    matches!(ext(p).as_str(), "yft" | "obj" | "fbx" | "gltf" | "glb" | "ytd" | "ydr" | "z3d" | "upfit") || p.is_dir() && ext(p) == "upfit" || upfit_import::pack::is_pack(p)
}

/// The answer to a dropped file that Studio cannot open.
fn not_a_model(p: &Path) -> String {
    let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
    format!("Upfit cannot open {name}. It opens .z3d, .yft, .rpf, .fbx, .obj, .glb and .upfit. To look for mistakes in .meta, .xml or .lua files, use Tools ▸ Check packs and files…")
}

fn fmt_key(k: FormatKind) -> &'static str {
    match k {
        FormatKind::Glb | FormatKind::Gltf => "gltf",
        k => k.label(),
    }
}

/// A file of Upfit's own kind (`.z3d`, project): merged as it is, nothing to convert.
fn is_native(k: FormatKind) -> bool {
    upfit_import::native::is_native(Some(k))
}

/// [`is_native`] by name, before the file is looked at.
pub fn native_path(p: &Path) -> bool {
    matches!(ext(p).as_str(), "z3d" | "upfit")
}

/// Open or merge? Asked for a `.z3d` or a project while a model is open that it can be merged into.
pub fn asks(st: &State, p: &Path) -> bool {
    native_path(p) && doc(st).is_some()
}

/// Opening another model now would lose changes. An open project does not lose any: every edit is
/// in its folder at once and comes back when it is opened again.
pub fn loses_changes(st: &State) -> bool {
    doc(st).is_some() && st.history.is_dirty() && (st.project.is_none() || st.project_diverged)
}

/// True = go on. Else the question is on screen, and `then` follows the answer.
pub fn may_replace(st: &mut State, then: After) -> bool {
    if loses_changes(st) {
        st.import.unsaved = Some(then);
        return false;
    }
    true
}

/// Upfit is asked to close: File > Exit, the window's X, Alt+F4, the taskbar. With changes that would be
/// lost the window stays and asks first. Every screen: Studio, Sirens, Check and the start screen share
/// the one open model. Called from `App::logic`, which also runs while the window is minimised.
pub fn close_requested(st: &mut State, ctx: &egui::Context) {
    if !ctx.input(|i| i.viewport().close_requested()) || st.import.may_close || may_replace(st, After::Exit) {
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    if ctx.input(|i| i.viewport().minimized) == Some(true) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
    ctx.request_repaint();
}

fn is_generic(k: FormatKind) -> bool {
    matches!(k, FormatKind::Obj | FormatKind::Gltf | FormatKind::Glb | FormatKind::Fbx)
}

fn mem_path() -> PathBuf {
    upfit_export::game::config_dir().join("import_options.json")
}

fn mem_load(st: &mut State) {
    if st.import.loaded_mem {
        return;
    }
    st.import.loaded_mem = true;
    let scripted = st.args.window_shot.is_some() || st.args.screenshot.is_some() || !st.args.ui_script.is_empty() || st.args.bench.is_some();
    if scripted && std::env::var_os("UPFIT_CONFIG_DIR").is_none() {
        return;
    }
    let p = mem_path();
    if let Some(m) = crate::settings_file::read(&p, "Your import settings", BTreeMap::<String, ImportOptions>::new()) {
        st.import.remembered = m;
    }
    st.import.save_to = Some(p);
}

fn mem_save(st: &mut State, k: FormatKind, o: &ImportOptions) {
    let mut o = o.clone();
    o.material_map.clear();
    st.import.remembered.insert(fmt_key(k).to_string(), o);
    if let Some(p) = &st.import.save_to {
        if let Err(e) = crate::settings_file::write(p, &st.import.remembered) {
            log::warn!("import settings not saved: {e}");
        }
    }
}

/// The file's companions as tickable rows (the model first).
fn file_rows(path: &Path, probe: &upfit_import::Probe) -> Vec<FileRow> {
    let mut v = vec![FileRow { path: path.to_path_buf(), role: "model".into(), on: true, exists: true }];
    for c in &probe.companions {
        let role = match c.role {
            upfit_import::dialog::Role::Model => "base model (.yft)",
            upfit_import::dialog::Role::HighDetail => "high detail (_hi.yft: L0)",
            upfit_import::dialog::Role::Textures => "textures (.ytd)",
            upfit_import::dialog::Role::HighTextures => "full-size textures (+hi.ytd)",
            upfit_import::dialog::Role::MaterialLibrary => "materials (.mtl)",
            upfit_import::dialog::Role::Buffer => "geometry buffer (.bin)",
            upfit_import::dialog::Role::Image => "texture image",
        };
        v.push(FileRow { path: c.path.clone(), role: role.into(), on: c.exists, exists: c.exists });
    }
    v
}

/// Shader picked for a material by its name (glass, lights, paint), else the core's default.
fn guess_shader(name: &str, core_default: &str) -> String {
    let n = name.to_ascii_lowercase();
    let pick = if n.contains("glass") || n.contains("window") || n.contains("windscreen") {
        "vehicle_vehglass"
    } else if n.contains("light") || n.contains("lamp") || n.contains("lens") || n.contains("emissive") || n.contains("siren") {
        "vehicle_lightsemissive"
    } else if n.contains("paint") || n.contains("body") || n.contains("carpaint") {
        "vehicle_paint1"
    } else {
        core_default
    };
    if upfit_export::templates::templates().shader(pick).is_some() {
        pick.to_string()
    } else {
        core_default.to_string()
    }
}

fn mat_rows(p: &Preview) -> Vec<MatRow> {
    p.materials
        .iter()
        .map(|m| MatRow { source: m.name.clone(), triangles: m.triangles, textures: m.textures.clone(), core_default: m.default_shader.clone(), choice: MatChoice::Shader(guess_shader(&m.name, &m.default_shader)) })
        .collect()
}

fn material_map(rows: &[MatRow]) -> Vec<MaterialMap> {
    rows.iter()
        .filter_map(|r| match &r.choice {
            MatChoice::Shader(s) if *s == r.core_default => None,
            MatChoice::Shader(s) => Some(MaterialMap { source: r.source.clone(), choice: MaterialChoice::Shader(s.clone()) }),
            MatChoice::Existing(n) => Some(MaterialMap { source: r.source.clone(), choice: MaterialChoice::Existing(n.clone()) }),
        })
        .collect()
}

/// Plain words for an import error.
pub fn plain(e: &ImportError) -> String {
    match e {
        ImportError::Io { path, msg } => format!("{} could not be read: {msg}", path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
        ImportError::Malformed { path, format, reason } => format!("{} is not a valid {format} file ({reason}). It may be damaged, cut short or saved by a tool Upfit does not understand.", path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
        ImportError::Refused { path, reason } => format!("{} was not opened: {reason}.", path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
        // a lock found while reading: the same words as the check before reading
        ImportError::Protected { .. } | ImportError::Unverified { .. } => lock_api::from_import_error(e).and_then(|l| l.message()).unwrap_or_default(),
        ImportError::Cancelled => "Cancelled - nothing was changed.".into(),
        ImportError::Other(s) => s.clone(),
    }
}

/// A file with an author lock (or an unrecognised lock record): nothing is read into
/// the scene, the same window as every other refusal, no way around it.
pub fn refuse_locked(st: &mut State, path: &Path, lock: LockState) {
    let why = lock.message().unwrap_or_default();
    refuse_with(st, path, why, "checked before anything was opened", Some(lock));
}

fn refuse(st: &mut State, path: &Path, why: String, how: &str) {
    // the reader may refuse a lock itself (a file swapped while the dialog was open): same words
    // (a file inside an archive is no file on disk; `pack_ui` has already asked for its lock)
    let lock = (path.is_file() && lock_api::is_yft(path)).then(|| lock_api::check(path));
    if let Some(l) = lock.clone().filter(LockState::refused) {
        refuse_locked(st, path, l);
        return;
    }
    refuse_with(st, path, why, how, lock);
}

pub fn refuse_with(st: &mut State, path: &Path, why: String, how: &str, lock: Option<LockState>) {
    st.status = format!("Not imported: {why}");
    st.import.log.push(format!("refused {}: {why}", path.display()));
    st.import.reports.push(ReportEntry { title: format!("Not imported: {}", path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()), file: path.to_path_buf(), report: None, refusal: Some(why), how: how.into(), timing: String::new(), lock });
    st.import.report_sel = st.import.reports.len() - 1;
    st.import.report_open = true;
}

// ------------------------------------------------------------------------- begin

/// Start an Open / Import / Drop of `path`: probe it, refuse in plain words or open the dialog
/// (generic formats start reading at once for the preview).
pub fn begin(st: &mut State, path: PathBuf, origin: Origin) {
    mem_load(st);
    if st.import.job.is_some() || st.is_loading() || crate::pack_ui::busy(st) {
        st.status = "An import is already running".into();
        return;
    }
    if upfit_import::pack::is_pack(&path) {
        st.import.dlg = None;
        crate::pack_ui::begin(st, path, origin);
        return;
    }
    let has_doc = doc(st).is_some();
    if native_path(&path) && !has_doc {
        // nothing to merge into: File ▸ Open
        if let Some(ctx) = st.modify_ctx() {
            st.open_now(&ctx, path);
        }
        return;
    }
    lock_api::sync_addon_checks(st.args.addon_root.as_deref());
    let t = Instant::now();
    let probe = upfit_import::probe(&path);
    st.import.log.push(format!("probe {}: {:?}, {} companion(s), refusal {:?} ({:.0} ms)", path.display(), probe.format, probe.companions.len(), probe.refusal, t.elapsed().as_secs_f64() * 1000.0));
    // author locks are honoured before anything is read. The probe looked at the model
    // and its _hi.yft (one locked file refuses the vehicle); this names the file and its author
    use upfit_import::RefusalKind as K;
    if matches!(probe.refusal_kind, Some(K::Protected | K::Unverified)) {
        let files: Vec<PathBuf> = std::iter::once(path.clone()).chain(probe.companions.iter().map(|c| c.path.clone())).collect();
        if let Some((p, l)) = lock_api::first_refused(&files) {
            refuse_locked(st, &p, l);
            return;
        }
    }
    let lock = (probe.format == FormatKind::Yft && probe.refusal.is_none()).then_some(LockState::None);
    if let Some(r) = probe.refusal.clone() {
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        refuse(st, &path, format!("{name} was not opened: {r}."), "checked before reading");
        return;
    }
    let kind = probe.format;
    let mode = match origin {
        Origin::Open | Origin::Drop if is_native(kind) => None,
        Origin::Open => Some(Mode::NewProject),
        Origin::Merge => Some(Mode::IntoCurrent),
        Origin::Import if !has_doc => Some(Mode::NewProject),
        Origin::Import => Some(Mode::IntoCurrent),
        Origin::Drop if !has_doc => Some(Mode::NewProject),
        Origin::Drop => None,
    };
    let mut opts = st.import.remembered.get(fmt_key(kind)).cloned().unwrap_or_default();
    // an FBX knows its own units and axes; they win over the remembered ones
    let mut from_file = None;
    if kind == FormatKind::Fbx {
        if let Some(f) = crate::parity_api::fbx_facts(&path) {
            opts.scale = f.scale;
            opts.up = f.up;
            opts.forward = f.forward;
            opts.source_left_handed = f.left_handed;
            st.import.log.push(format!("fbx: {}", f.note));
            from_file = Some((f.note, f.skipped));
        }
    }
    let units = UNITS.iter().position(|u| (u.2 - opts.scale).abs() < 1e-6).unwrap_or(usize::MAX);
    let parent = if st.selected.is_some() { ParentChoice::Selected } else { ParentChoice::Chassis };
    let tex_dir = opts.texture_dirs.first().map(|p| p.display().to_string()).unwrap_or_default();
    st.import.dlg = Some(Dialog { kind, path: path.clone(), origin, files: file_rows(&path, &probe), mode, parent, opts, loaded: None, units, width_target: 0.0, mats: vec![], tex_dir, error: None, view: (35.0, 20.0), from_file, lock, sirens: Default::default(), over_ok: false, pack: None });
    if is_generic(kind) || is_native(kind) {
        start_read(st, Purpose::Read);
    }
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    st.status = match (is_native(kind), mode) {
        (true, None) => format!("{name}: merge it into the open model, or open it as a new one?"),
        (true, _) => format!("{name}: choose where it goes, then merge"),
        _ => format!("{name}: check the options, then Import"),
    };
}

fn dlg_paths(d: &Dialog) -> Vec<PathBuf> {
    d.files.iter().filter(|f| f.on).map(|f| f.path.clone()).collect()
}

/// Read the files of the window: from disk, or out of the archive they are in.
fn read_scene(pack: &Option<crate::pack_ui::FromPack>, paths: &[PathBuf], opts: &ImportOptions, progress: &upfit_import::Progress) -> Result<(upfit_scene::Scene, ImportReport), ImportError> {
    match pack {
        Some((p, car)) => upfit_import::pack::import_from_pack(p, car, paths, opts, progress),
        None => upfit_import::import_to_scene_with(paths, opts, progress),
    }
}

fn start_read(st: &mut State, purpose: Purpose) {
    let Some(d) = st.import.dlg.as_ref() else { return };
    let pack = d.pack.clone();
    let paths = dlg_paths(d);
    let mut opts = d.opts.clone();
    if purpose == Purpose::Merge {
        opts.material_map = material_map(&d.mats);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(Mutex::new(("Starting".to_string(), 0.0f32)));
    let (tx, rx) = mpsc::channel();
    let (c2, p2) = (cancel.clone(), progress.clone());
    let ctx = st.modify_ctx();
    let path = d.path.clone();
    let _ = std::thread::Builder::new().name("upfit-import".into()).spawn(move || {
        let t = Instant::now();
        let rep = |s: &str, f: f32| {
            *p2.lock().unwrap() = (s.to_string(), f);
            if let Some(c) = &ctx {
                c.request_repaint();
            }
        };
        let r = read_scene(&pack, &paths, &opts, &upfit_import::Progress { report: &rep, cancel: Some(&c2) }).map(|(s, r)| (s, r, t.elapsed().as_secs_f64() * 1000.0));
        let _ = tx.send(r);
        if let Some(c) = &ctx {
            c.request_repaint();
        }
    });
    st.import.job = Some(Job { purpose, rx, cancel, progress, t0: Instant::now(), frames: vec![], path });
}

/// Called every frame: worker results, drag-and-drop.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    // --import / --drop once the window (and an --open model) is up
    if !st.import.cli_done && !st.is_loading() && (st.args.open.is_none() || st.scene.is_some() || st.import.dlg.is_some()) {
        st.import.cli_done = true;
        if let Some(p) = st.args.import.clone() {
            begin(st, p, Origin::Import);
        } else if let Some(p) = st.args.drop.clone().filter(|p| crate::refimage_ui::is_image(p)) {
            // --drop of an image = dropped on the active view
            crate::refimage_ui::drop_on_view(st, &p, None);
        } else if let Some(p) = st.args.drop.clone() {
            drop_path(st, p);
        }
    }
    // drag-and-drop (the batch and the "Upfit Check" windows take drops while they are open)
    if !st.batch.open && !st.verify.open {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        // an image file dropped on a view becomes that view's reference image
        if st.scene.is_some() {
            if let Some(p) = dropped.iter().find(|p| crate::refimage_ui::is_image(p)).cloned() {
                let at = ctx.input(|i| i.pointer.hover_pos());
                crate::refimage_ui::drop_on_view(st, &p, at);
            }
        }
        if let Some(p) = dropped.iter().find(|p| droppable(p)) {
            drop_file(st, p.clone());
        } else if let Some(p) = dropped.iter().find(|p| st.scene.is_none() || !crate::refimage_ui::is_image(p)) {
            st.status = not_a_model(p);
        }
    }
    crate::pack_ui::tick(st, ctx);
    let Some(job) = st.import.job.as_mut() else { return };
    job.frames.push(Instant::now());
    let r = match job.rx.try_recv() {
        Ok(r) => r,
        Err(mpsc::TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
            return;
        }
        Err(mpsc::TryRecvError::Disconnected) => Err(ImportError::Other("The import stopped because of an error in Upfit. Nothing was changed. Please report the file that caused it.".into())),
    };
    let job = st.import.job.take().unwrap();
    let max = job.frames.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).fold(0.0, f64::max);
    st.import.last_max_frame = max;
    st.import.log.push(format!("{:?} job finished in {:.0} ms; UI frames {} longest interval {max:.1} ms", job.purpose, job.t0.elapsed().as_secs_f64() * 1000.0, job.frames.len()));
    match (job.purpose, r) {
        (_, Err(ImportError::Cancelled)) => {
            st.status = "Import cancelled - nothing was changed".into();
            if let Some(d) = st.import.dlg.as_mut() {
                d.error = Some("Reading cancelled. Change the options and press Re-read, or Cancel the import.".into());
            }
        }
        (Purpose::Read, Err(e)) => {
            let why = plain(&e);
            st.import.dlg = None;
            refuse(st, &job.path, why, "reading the file");
        }
        (Purpose::Read, Ok((scene, report, ms))) => {
            let plan = doc(st).map(|d| upfit_import::native::SirenPlan::of(&scene, d)).unwrap_or_default();
            let Some(d) = st.import.dlg.as_mut().filter(|d| d.path == job.path) else { return };
            let preview = upfit_import::preview(&scene, PREVIEW_TRIS);
            d.sirens = plan;
            if d.mats.is_empty() && !is_native(d.kind) {
                d.mats = mat_rows(&preview);
            }
            if d.width_target <= 0.0 {
                d.width_target = (preview.size[0] * 100.0).round() / 100.0;
            }
            d.loaded = Some(Loaded { scene, report, opts: d.opts.clone(), preview, read_ms: ms });
            d.error = None;
            log::info!("read {} in {ms:.0} ms, longest frame {max:.1} ms", job.path.display());
            st.status = format!("Read {}", job.path.file_name().unwrap_or(job.path.as_os_str()).to_string_lossy());
        }
        (Purpose::Merge, Err(e)) => {
            let why = plain(&e);
            refuse(st, &job.path, why, "merging into the open model");
        }
        (Purpose::Merge, Ok((scene, report, ms))) => {
            merge(st, scene, report, ms, max);
        }
    }
}

fn drop_file(st: &mut State, p: PathBuf) {
    st.import.log.push(format!("dropped {}", p.display()));
    // a .z3d or a project: the same question as File ▸ Open
    if native_path(&p) {
        if let Some(ctx) = st.modify_ctx() {
            st.open(&ctx, p);
        }
    } else {
        begin(st, p, Origin::Drop);
    }
}

/// Scripted drop (`--drop PATH`): the same path a real drop takes.
pub fn drop_path(st: &mut State, p: PathBuf) {
    drop_file(st, p);
}

// ------------------------------------------------------------------------- confirm

fn parent_index(st: &State, c: ParentChoice) -> Option<usize> {
    let d = doc(st)?;
    match c {
        ParentChoice::Selected => st.selected.or_else(|| st.selection.nodes.first().copied()),
        ParentChoice::Chassis => upfit_scene::edit_rig::find_by_name(d, "chassis"),
        ParentChoice::Root => None,
    }
    // "scene root" is inside a scene layer when the file has layers
    .or_else(|| crate::tree::top_parent(d, None))
}

fn parent_label(st: &State, c: ParentChoice) -> String {
    let name = |i: Option<usize>| i.and_then(|i| doc(st).filter(|d| !crate::tree::is_frame_doc(d, i)).map(|d| d.nodes[i].name.clone()));
    match c {
        ParentChoice::Selected => name(parent_index(st, c)).map(|n| format!("Selected part ({n})")).unwrap_or_else(|| "Selected part (nothing selected: scene root)".into()),
        ParentChoice::Chassis => name(parent_index(st, c)).map(|n| format!("chassis ({n})")).unwrap_or_else(|| "the top level (this model has no chassis)".into()),
        ParentChoice::Root => "Scene root".into(),
    }
}

/// The Import / Open button.
fn confirm(st: &mut State) {
    let Some(d) = st.import.dlg.as_ref() else { return };
    let Some(mode) = d.mode else {
        st.status = "Choose: open it as a new model, or merge it into the open model".into();
        return;
    };
    let kind = d.kind;
    let opts = d.opts.clone();
    if !is_native(kind) {
        mem_save(st, kind, &opts);
    }
    match mode {
        Mode::NewProject => {
            if may_replace(st, After::Dialog) {
                open_new(st);
            }
        }
        Mode::IntoCurrent => {
            if !saved_project::save_and_go(st, Pending::Merge) {
                let why = st.status.clone();
                if let Some(d) = st.import.dlg.as_mut() {
                    d.error = Some(why);
                }
            }
        }
    }
}

/// The import window's choice "into the open model", which is a saved project now.
pub fn go_on(st: &mut State) {
    // re-use the read scene when the material choices need nothing from the file
    let reuse = st.import.dlg.as_ref().is_some_and(|d| d.loaded.as_ref().is_some_and(|l| l.opts == d.opts) && material_map(&d.mats).is_empty());
    if reuse {
        let d = st.import.dlg.as_mut().unwrap();
        let l = d.loaded.take().unwrap();
        let mf = st.import.last_max_frame;
        merge(st, l.scene, l.report, l.read_ms, mf);
    } else {
        start_read(st, Purpose::Merge);
    }
}

/// "Open as a new model" for a `.z3d` or a project.
fn open_native(st: &mut State) {
    let Some(d) = st.import.dlg.take() else { return };
    if let Some(j) = st.import.job.take() {
        // the preview is still being read: nobody waits for it any more
        j.cancel.store(true, Ordering::Relaxed);
    }
    proceed_if_saved(st, After::Open(d.path));
}

fn proceed_if_saved(st: &mut State, a: After) {
    if may_replace(st, a.clone()) {
        proceed(st, a);
    }
}

fn proceed(st: &mut State, a: After) {
    match a {
        After::Open(p) => {
            if let Some(ctx) = st.modify_ctx() {
                st.open_now(&ctx, p);
            }
        }
        After::Dialog => open_new(st),
        After::Exit => close_now(st),
        After::Update => crate::update_flow::hand_over(st),
    }
}

/// Close without another question.
pub fn close_now(st: &mut State) {
    st.import.may_close = true;
    if let Some(ctx) = st.modify_ctx() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// What the question says: (what happens to the model, save button, other button).
fn unsaved_texts(then: &After, project: bool) -> (&'static str, &'static str, &'static str) {
    match (then, project) {
        (After::Exit, true) => ("Closing Upfit now would lose them.", "Save and close", "Don't save"),
        (After::Exit, false) => ("Closing Upfit now would lose them.", "Save as a project and close", "Don't save"),
        (After::Update, true) => ("Upfit has to close to install the update.", "Save and update", "Update without saving"),
        (After::Update, false) => ("Upfit has to close to install the update.", "Save as a project and update", "Update without saving"),
        (_, true) => ("Opening another model closes it.", "Save and open", "Open without saving"),
        (_, false) => ("Opening another model closes it.", "Save as a project and open", "Open without saving"),
    }
}

/// The open model has changes that opening another one, or closing Upfit, would lose. Every screen draws it once: the
/// normal view (`window`), the pattern grid that fills the window, the start screen with Upfit Check, and the set-up
/// (all three in `app.rs`).
pub fn unsaved_window(st: &mut State, ctx: &egui::Context) {
    let Some(then) = st.import.unsaved.clone() else { return };
    let name = st.scene.as_ref().map(|s| s.file_name.clone()).unwrap_or_default();
    let (what, save, discard) = unsaved_texts(&then, st.project.is_some());
    let mut act = 0u8;
    egui::Window::new(RichText::new("Unsaved changes").size(crate::theme::pt(14.0)).strong().color(crate::theme::STRONG()))
        .id(egui::Id::unique("unsaved_changes"))
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(460.0);
            let r = ui.add(egui::Label::new(RichText::new(format!("{name} has changes that are not saved. {what}")).size(crate::theme::pt(12.5)).color(TEXT())).wrap());
            crate::ui_script::probe("unsaved_window", r.rect);
            crate::ui_script::shown("unsaved buttons", &format!("{save} / {discard}"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new(save).strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                crate::ui_script::probe("unsaved_save", r.rect);
                if r.clicked() {
                    act = 1;
                }
                let r = ui.button(discard);
                crate::ui_script::probe("unsaved_discard", r.rect);
                if r.clicked() {
                    act = 2;
                }
                let r = ui.button("Cancel");
                crate::ui_script::probe("unsaved_cancel", r.rect);
                if r.clicked() {
                    act = 3;
                }
            });
        });
    match act {
        1 if saved_project::save(st) => {}
        2 => {}
        // not saved: the question stays, the status line says why
        1 | 0 => return,
        _ => {
            st.import.unsaved = None;
            st.status = "Cancelled - nothing was changed".into();
            return;
        }
    }
    st.import.unsaved = None;
    proceed(st, then);
}

/// New project: read + convert + upload on the loader thread (progress card + Cancel).
fn open_new(st: &mut State) {
    let Some(d) = st.import.dlg.take() else { return };
    let Some(ctx) = st.modify_ctx() else { return };
    let paths = dlg_paths(&d);
    let mut opts = d.opts.clone();
    opts.material_map = material_map(&d.mats);
    let slot: Arc<Mutex<Option<ImportReport>>> = Arc::new(Mutex::new(None));
    let slot2 = slot.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let bc = st.renderer.uploader().bc;
    let path = d.path.clone();
    let p2 = path.clone();
    let how = match (&d.pack, d.kind) {
        (Some((p, _)), _) => format!("opened as a new project from {} file(s) of {}", paths.len(), p.file_name()),
        (None, FormatKind::Yft) => format!("opened as a new project from {} file(s)", paths.len()),
        _ => "imported as a new project".to_string(),
    };
    let pack = d.pack;
    // what the list of recent files opens again
    let file = pack.as_ref().map_or(path.clone(), |(p, _)| p.path().to_path_buf());
    st.import.pending_new = Some((path, slot, how, Instant::now()));
    st.import.pending_lock = d.lock.clone();
    st.open_with(
        &ctx,
        file,
        Box::new(move |report| {
            let t0 = Instant::now();
            let rep = |s: &str, f: f32| report(s, f * 0.6);
            let (scene, mut r) = read_scene(&pack, &paths, &opts, &upfit_import::Progress { report: &rep, cancel: Some(&c2) }).map_err(|e| anyhow::anyhow!("{}", plain(&e)))?;
            let read_ms = t0.elapsed().as_secs_f64() * 1000.0;
            r.note(format!("read in {read_ms:.0} ms on the loader thread"));
            *slot2.lock().unwrap() = Some(r);
            let mut timings = vec![("import".to_string(), read_ms)];
            report("Decoding textures", 0.62);
            let mut s = crate::scene::from_scene(&p2, scene, bc, &mut timings, report)?;
            s.timings = timings;
            s.load_ms = t0.elapsed().as_secs_f64() * 1000.0;
            Ok(s)
        }),
        Some(cancel),
    );
}

/// After the loader delivered an imported scene: unsaved new project, report, title.
pub fn after_load(st: &mut State) {
    let Some((path, slot, how, t0)) = st.import.pending_new.take() else { return };
    let rep = slot.lock().unwrap().take();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(s) = st.scene.as_mut() {
        s.source = "import";
        s.file_name = format!("{name} (imported)");
    }
    st.project = None;
    st.project_dir = None;
    let max = st.load_frames_max();
    let lock = st.import.pending_lock.take();
    let timing = format!("{ms:.0} ms click to ready (read + textures + GPU upload on the loader thread); longest UI frame {max:.1} ms");
    st.status = format!("{name}: {how} - not saved yet (File ▸ Save project as… picks a project folder; the source files are never written)");
    st.import.reports.push(ReportEntry { title: format!("Imported {name}"), file: path, report: rep, refusal: None, how, timing, lock });
    st.import.report_sel = st.import.reports.len() - 1;
    st.import.report_open = true;
}

/// The loader failed (refusal, damaged file, cancel).
pub fn load_failed(st: &mut State, e: &str) {
    let Some((path, _, how, _)) = st.import.pending_new.take() else { return };
    if e.contains("Cancelled") {
        st.status = "Import cancelled - nothing was changed".into();
        return;
    }
    refuse(st, &path, e.to_string(), &how);
}

/// Merge a read scene into the open project: ONE undo step, new parts selected and framed.
fn merge(st: &mut State, scene: upfit_scene::Scene, report: ImportReport, read_ms: f64, max_frame: f64) {
    let Some(d) = st.import.dlg.as_ref() else { return };
    let lock = d.lock.clone();
    let path = d.path.clone();
    let parent_c = d.parent;
    let preview_size = d.loaded.as_ref().map(|l| l.preview.size).unwrap_or_else(|| upfit_import::preview(&scene, 1).size);
    let map = material_map(&d.mats);
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let native = is_native(d.kind);
    let over_ok = d.over_ok;
    let label = format!("{} {name}", if native { "Merge" } else { "Import" });
    let pidx = parent_index(st, parent_c);
    let plabel = parent_label(st, parent_c);
    let t = Instant::now();
    let nodes_before = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    let hash_before = crate::import_ui::geometry_hash(st);
    let Some(p) = st.project.as_mut() else { return };
    let parent = pidx.and_then(|i| p.node_id(i));
    let depth = p.undo_depth();
    let into = upfit_import::IntoProject { parent, materials: upfit_import::MaterialPolicy::Convert, label: Some(label.clone()), material_map: map, allow_over_siren_limit: over_ok };
    let res = upfit_import::merge::merge_scene(p, scene, report, &into);
    let res = match res {
        Ok(r) => r,
        Err(e) => {
            let why = plain(&e);
            if native {
                st.import.dlg = None;
            }
            refuse(st, &path, why, "merging into the open model");
            return;
        }
    };
    let merge_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t2 = Instant::now();
    if let Err(e) = crate::library_panel::rebuild_from_project(st) {
        st.status = format!("Merged, but the view could not be rebuilt: {e}");
    }
    crate::library_panel::push_project_mark(st, &label, depth);
    let rebuild_ms = t2.elapsed().as_secs_f64() * 1000.0;
    // select the new parts (Object level: they can be moved at once) and frame them
    let roots: Vec<usize> = st.project.as_ref().map(|p| res.roots.iter().filter_map(|r| p.node_index(*r)).collect()).unwrap_or_default();
    if !roots.is_empty() {
        st.selection.mode = crate::selection::SelectMode::Object;
        st.selection.nodes = roots.clone();
        st.select(roots.last().copied(), true);
        st.selection_changed();
        for &r in &roots {
            let mut k = Some(r);
            while let Some(i) = k {
                st.expanded.insert(i);
                k = doc(st).and_then(|d| d.nodes[i].parent);
            }
        }
        // frame the new parts with some of the car around them (as the library insert does)
        crate::library_panel::frame_insert(st, 0.0);
    }
    let nodes_after = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    st.recent.retain(|r| r != &path);
    st.recent.insert(0, path.clone());
    st.recent.truncate(8);
    let timing = format!("read {read_ms:.1} ms (worker), merge {merge_ms:.0} ms + view rebuild {rebuild_ms:.0} ms (UI thread); longest UI frame while reading {max_frame:.1} ms");
    let done = if native { "Merged" } else { "Imported" };
    st.status = crate::keys::words(format!("{done} {name} under {plabel}: {} part{} added and selected (W / drag moves them) - one Ctrl+Z removes them all", res.nodes.len(), if res.nodes.len() == 1 { "" } else { "s" }));
    st.import.merge = Some(MergeInfo { nodes_before, nodes_after, added: res.nodes.len(), roots: roots.clone(), hash_before, preview_size, label: label.clone() });
    st.import.reports.push(ReportEntry { title: format!("{done} {name} into the project"), file: path, report: Some(res.report), refusal: None, how: format!("merged under {plabel} as one undo step ({label})"), timing, lock });
    st.import.report_sel = st.import.reports.len() - 1;
    st.import.report_open = true;
    st.import.dlg = None;
}

/// Triangles per part and LOD level, the alternatives dummy ('Options', not
/// exported) left out: `parts: N parts; L0..L4 totals; name a/b/c/d/e; ...` sorted by name.
pub fn parts_summary(st: &State) -> String {
    let Some(d) = doc(st) else { return "parts: -".into() };
    let mut parts: BTreeMap<String, [usize; 5]> = BTreeMap::new();
    let mut tot = [0usize; 5];
    for (i, n) in d.nodes.iter().enumerate() {
        let (Some(m), Some(l)) = (n.mesh, n.lod) else { continue };
        let upfit_scene::LodLevel::L(k) = l.level else { continue };
        if k > 4 {
            continue;
        }
        let mut a = n.parent;
        let mut skip = false;
        while let Some(p) = a {
            if d.nodes[p].name.eq_ignore_ascii_case("options") {
                skip = true;
            }
            a = d.nodes[p].parent;
        }
        if skip {
            continue;
        }
        let part = n.parent.map(|p| d.nodes[p].name.clone()).unwrap_or_else(|| d.nodes[i].name.clone());
        let t = d.meshes[m].indices.len() / 3;
        parts.entry(part.to_ascii_lowercase()).or_default()[k as usize] += t;
        tot[k as usize] += t;
    }
    let list: Vec<String> = parts.iter().map(|(n, c)| format!("{n} {}/{}/{}/{}/{}", c[0], c[1], c[2], c[3], c[4])).collect();
    format!("parts: {} parts; L0..L4 totals {}/{}/{}/{}/{}; {}", parts.len(), tot[0], tot[1], tot[2], tot[3], tot[4], list.join("; "))
}

/// Hash of every mesh's positions / indices / normals (the dump's `geometry hash`).
pub fn geometry_hash(st: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(d) = doc(st) {
        for m in &d.meshes {
            for p in &m.positions {
                p.map(f32::to_bits).hash(&mut h);
            }
            m.indices.hash(&mut h);
            if let Some(n) = &m.normals {
                for x in n {
                    x.map(f32::to_bits).hash(&mut h);
                }
            }
        }
    }
    h.finish()
}

// ------------------------------------------------------------------------- options

/// Re-apply unit / axis / flip changes to the read model in place (no re-read), else mark it
/// stale (smoothing angle / texture folder need the file again).
fn options_changed(d: &mut Dialog) {
    let Some(l) = d.loaded.as_mut() else { return };
    let mut new = d.opts.clone();
    new.material_map = l.opts.material_map.clone();
    match upfit_import::reapply_options(&mut l.scene, &l.opts, &new) {
        Ok(true) => {
            l.opts = new;
            l.preview = upfit_import::preview(&l.scene, PREVIEW_TRIS);
            d.width_target = (l.preview.size[0] * 1000.0).round() / 1000.0;
            d.error = None;
        }
        Ok(false) => d.error = Some("This change needs the file read again: press Re-read.".into()),
        Err(e) => d.error = Some(e),
    }
}

fn axis_combo(ui: &mut egui::Ui, id: &str, v: &mut Axis) -> bool {
    let cur = AXES.iter().find(|a| a.0 == *v).map(|a| a.1).unwrap_or("?");
    let mut ch = false;
    let r = egui::ComboBox::from_id_salt(id).selected_text(cur).width(56.0).show_ui(ui, |ui| {
        for (a, t) in AXES {
            let r = ui.selectable_label(*v == a, t);
            crate::ui_script::probe(&format!("{id}_{}", t.replace('+', "p").replace('-', "n").to_lowercase()), r.rect);
            if r.clicked() {
                *v = a;
                ch = true;
            }
        }
    });
    crate::ui_script::probe(id, r.response.rect);
    ch
}

/// Size of the read model in metres, from the preview (X width, Y height, Z length).
fn size_of(d: &Dialog) -> Option<[f32; 3]> {
    d.loaded.as_ref().filter(|l| l.preview.triangles > 0).map(|l| l.preview.size)
}

fn fmt_m(v: f32) -> String {
    if v >= 0.995 {
        format!("{v:.2} m")
    } else {
        format!("{:.0} cm", v * 100.0)
    }
}

/// The options / file-list dialog.
pub fn window(st: &mut State, ctx: &egui::Context) {
    report_window(st, ctx);
    export_window(st, ctx);
    unsaved_window(st, ctx);
    saved_project::window(st, ctx);
    crate::pack_ui::window(st, ctx);
    if st.import.dlg.is_none() {
        return;
    }
    let has_doc = doc(st).is_some();
    let ready_project = saved_project::ready(st);
    let (save_text, save_why) = (saved_project::button(st, &Pending::Merge), saved_project::why(st, &Pending::Merge));
    // a project cannot be merged into itself
    let own = st.project.as_ref().is_some_and(|p| st.import.dlg.as_ref().is_some_and(|d| same_path(p.root(), &d.path)));
    let doc_mats: Vec<String> = doc(st).map(|d| d.materials.iter().map(|m| m.name.clone()).collect()).unwrap_or_default();
    let parent_labels: Vec<(ParentChoice, String)> = [ParentChoice::Selected, ParentChoice::Chassis, ParentChoice::Root].into_iter().map(|c| (c, parent_label(st, c))).collect();
    let job = st.import.job.as_ref().map(|j| (j.progress.lock().unwrap().clone(), j.t0.elapsed().as_secs_f32(), j.cancel.clone(), j.purpose));
    let mut open = true;
    let mut go = false;
    let mut reread = false;
    let mut cancel_job = false;
    let mut add_file = false;
    let mut open_it = false;
    let d = st.import.dlg.as_mut().unwrap();
    let generic = is_generic(d.kind);
    let title = match (d.kind, d.origin) {
        (FormatKind::Yft, _) => "Open GTA V vehicle (.yft)".to_string(),
        (k, o) if is_native(k) => {
            let name = d.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if matches!(o, Origin::Open | Origin::Drop) { format!("Open or merge {name}") } else { format!("Merge {name}") }
        }
        _ => format!("Import {}", d.kind.label().to_uppercase()),
    };
    let screen = ctx.content_rect();
    egui::Window::new(RichText::new(title).size(crate::theme::pt(14.0)).strong().color(crate::theme::STRONG()))
        .id(egui::Id::unique("import_dialog"))
        .open(&mut open)
        .collapsible(false)
        .fade_in(false)
        .fade_out(false)
        .resizable(false)
        .default_pos(Pos2::new(screen.center().x - 330.0, 70.0))
        .max_height(screen.height() - 120.0)
        .show(ctx, |ui| {
            let native = is_native(d.kind);
            ui.set_width(if generic || native { 660.0 } else { 560.0 });
            let r = ui.label(RichText::new(d.path.display().to_string()).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            crate::ui_script::probe("import_window", r.rect);
            // ---- files (a .yft and what was found beside it)
            if d.kind == FormatKind::Yft {
                if let Some(l) = &d.lock {
                    lock_line(ui, l);
                }
                ui.add_space(4.0);
                match &d.pack {
                    Some((p, _)) => crate::theme::sub(ui, &format!("Files (from {}; untick to leave one out)", p.file_name())),
                    None => crate::theme::sub(ui, "Files (found beside the .yft; untick to leave one out)"),
                };
                for n in d.pack.iter().flat_map(|(_, c)| &c.notes) {
                    ui.add(egui::Label::new(RichText::new(n).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
                }
                let mut remove = None;
                egui::Grid::new("import_files").num_columns(4).spacing([8.0, 3.0]).show(ui, |ui| {
                    for (i, f) in d.files.iter_mut().enumerate() {
                        let r = ui.add_enabled(i > 0 && f.exists, egui::Checkbox::new(&mut f.on, ""));
                        crate::ui_script::probe(&format!("import_file_{i}"), r.rect);
                        let name = f.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        ui.label(RichText::new(name).size(crate::theme::pt(12.0)).color(if f.exists { TEXT() } else { TEXT_FAINT() }));
                        ui.label(RichText::new(if f.exists { f.role.clone() } else { format!("{} - not found", f.role) }).size(crate::theme::pt(11.0)).color(if f.exists { TEXT_DIM() } else { WARN() }));
                        if i > 0 {
                            let r = ui.small_button("Remove");
                            crate::ui_script::probe(&format!("import_file_remove_{i}"), r.rect);
                            if r.clicked() {
                                remove = Some(i);
                            }
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
                if let Some(i) = remove {
                    d.files.remove(i);
                }
                let r = ui.button("Add file…").on_hover_text("Add another .ytd / _hi.yft (e.g. a texture dictionary kept in another folder)");
                crate::ui_script::probe("import_add_file", r.rect);
                add_file = r.clicked();
                let used = d.files.iter().filter(|f| f.on).count();
                ui.label(RichText::new(format!("{used} file(s) will be read. Opening makes an UNSAVED new project: the {} never written; Save asks for a project folder.", if d.pack.is_some() { "pack is" } else { ".yft files are" })).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            }
            // ---- where it goes
            if native {
                native_ui(ui, d, own);
            }
            if has_doc {
                ui.add_space(6.0);
                if !native {
                    crate::theme::sub(ui, "Where");
                    if d.mode.is_none() {
                        ui.label(RichText::new("A model is open: open this one as a new model, or merge it into the open model?").size(crate::theme::pt(12.0)).color(WARN()));
                    }
                    ui.horizontal(|ui| {
                        let r = ui.radio(d.mode == Some(Mode::NewProject), "Open as a new model");
                        crate::ui_script::probe("import_mode_new", r.rect);
                        if r.clicked() {
                            d.mode = Some(Mode::NewProject);
                        }
                        let r = ui.radio(d.mode == Some(Mode::IntoCurrent), "Merge into the open model");
                        crate::ui_script::probe("import_mode_into", r.rect);
                        if r.clicked() {
                            d.mode = Some(Mode::IntoCurrent);
                        }
                    });
                }
                if (d.mode == Some(Mode::IntoCurrent) || native) && !own {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if native { "merge under" } else { "parent" }).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                        let cur = parent_labels.iter().find(|p| p.0 == d.parent).map(|p| p.1.clone()).unwrap_or_default();
                        let cb = egui::ComboBox::from_id_salt("import_parent").selected_text(cur).width(260.0).show_ui(ui, |ui| {
                            for (c, l) in &parent_labels {
                                let r = ui.selectable_label(d.parent == *c, l);
                                crate::ui_script::probe(&format!("import_parent_{}", c.id()), r.rect);
                                if r.clicked() {
                                    d.parent = *c;
                                }
                            }
                        });
                        crate::ui_script::probe("import_parent", cb.response.rect);
                    });
                    if !ready_project {
                        let r = ui.add(egui::Label::new(RichText::new(&save_why).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
                        crate::ui_script::probe("import_needs_project", r.rect);
                    }
                }
            }
            if generic {
                options_ui(ui, d, &doc_mats);
            }
            if let Some(e) = &d.error {
                ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(11.5)).color(WARN())).wrap());
            }
            // ---- progress + buttons
            ui.add_space(6.0);
            if let Some(((stage, f), secs, _, _)) = &job {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(crate::theme::pt(14.0)));
                    ui.add(egui::ProgressBar::new(*f).desired_width(220.0).text(RichText::new(format!("{stage} · {secs:.1} s")).size(crate::theme::pt(11.0))));
                    let r = ui.button("Cancel reading");
                    crate::ui_script::probe("import_cancel_job", r.rect);
                    cancel_job = r.clicked();
                });
            }
            ui.horizontal(|ui| {
                let into = native || d.mode == Some(Mode::IntoCurrent);
                let ready = job.is_none() && (native || d.mode.is_some()) && (!(generic || native) || d.loaded.is_some()) && !(native && (own || !d.sirens.over.is_empty() && !d.over_ok));
                let txt = match (d.kind, d.mode) {
                    _ if into && !ready_project => save_text.as_str(),
                    _ if into => "Merge into the open model",
                    (FormatKind::Yft, Some(Mode::NewProject)) => "Open",
                    (_, Some(Mode::NewProject)) if has_doc => "Open as a new model",
                    _ => "Import",
                };
                crate::ui_script::shown("import button", &txt);
                let r = ui.add_enabled(ready, egui::Button::new(RichText::new(txt).strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()).min_size(Vec2::new(90.0, 24.0)));
                crate::ui_script::probe("import_go", r.rect);
                go = r.clicked();
                if native && matches!(d.origin, Origin::Open | Origin::Drop) {
                    let r = ui.add(egui::Button::new("Open as a new model").min_size(Vec2::new(90.0, 24.0)));
                    crate::ui_script::probe("import_open_new", r.rect);
                    open_it = r.clicked();
                }
                if generic {
                    let r = ui.add_enabled(job.is_none(), egui::Button::new("Re-read"));
                    crate::ui_script::probe("import_reread", r.rect);
                    reread = r.on_hover_text("Read the file again with these options (needed after a smoothing angle or texture folder change)").clicked();
                }
                let r = ui.button("Cancel");
                crate::ui_script::probe("import_close", r.rect);
                if r.clicked() {
                    cancel_job = true;
                    d.error = Some("__close".into());
                }
            });
        });
    let close = !open || st.import.dlg.as_ref().is_some_and(|d| d.error.as_deref() == Some("__close"));
    if cancel_job {
        if let Some(j) = &st.import.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
    if close {
        st.import.dlg = None;
        st.status = "Import closed - nothing was changed".into();
        return;
    }
    if add_file {
        if let Some(p) = rfd::FileDialog::new().set_title("Add a file to this vehicle").add_filter("GTA V vehicle files", &["yft", "ytd"]).pick_file() {
            // a locked file is not added
            if let Some((p, l)) = lock_api::first_refused([&p]) {
                refuse_locked(st, &p, l);
            } else if let Some(d) = st.import.dlg.as_mut() {
                d.files.push(FileRow { role: if ext(&p) == "ytd" { "textures (.ytd, added)".into() } else { "model (added)".into() }, path: p, on: true, exists: true });
            }
        }
    }
    if open_it {
        open_native(st);
        return;
    }
    if reread {
        if let Some(d) = st.import.dlg.as_mut() {
            d.loaded = None;
            d.error = None;
        }
        start_read(st, Purpose::Read);
    }
    if go {
        if let Some(d) = st.import.dlg.as_mut().filter(|d| is_native(d.kind)) {
            d.mode = Some(Mode::IntoCurrent);
        }
        confirm(st);
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// What a `.z3d` or a project brings: preview, size, counts, sirens.
fn native_ui(ui: &mut egui::Ui, d: &mut Dialog, own: bool) {
    ui.add_space(6.0);
    if own {
        let r = ui.add(egui::Label::new(RichText::new("This project is the open model, so it cannot be merged into itself. To double a part, copy it in the scene tree.").size(crate::theme::pt(12.0)).color(WARN())).wrap());
        crate::ui_script::probe("import_own_project", r.rect);
        return;
    }
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        crate::theme::heading(ui, "What is in the file", "");
        match (&d.loaded, size_of(d)) {
            (Some(l), s) => {
                let c = &l.report.counts;
                ui.label(RichText::new(format!("{} nodes, {} meshes, {} triangles", c.nodes, c.meshes, c.triangles)).size(crate::theme::pt(12.0)).color(TEXT()));
                ui.label(RichText::new(format!("{} materials, {} textures", c.materials, c.textures)).size(crate::theme::pt(12.0)).color(TEXT()));
                if let Some(s) = s {
                    ui.label(RichText::new(format!("{} wide, {} high, {} long", fmt_m(s[0]), fmt_m(s[1]), fmt_m(s[2]))).size(crate::theme::pt(12.0)).color(TEXT()));
                }
            }
            _ => {
                ui.label(RichText::new("reading the file…").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            }
        }
        ui.add_space(6.0);
        crate::theme::heading(ui, "If you merge it", "");
        let mut lines = vec![
            "The parts keep the place they have in their own file.".to_string(),
            "A material the open model has already is used again. A part or material that only shares its name gets a new one (_2).".to_string(),
            crate::keys::words("The report lists every change. One Ctrl+Z takes the merge back."),
        ];
        let moved: Vec<(String, String)> = d.sirens.moves.iter().filter(|m| m.0 != m.1).map(|m| (format!("siren{}", m.0), format!("siren{}", m.1))).collect();
        if let Some(t) = crate::library_panel::siren_summary(&moved) {
            lines.push(format!("Siren numbers that are taken move: {t}."));
        }
        // columns stretch what stands in them, and with it the gaps between words
        ui.vertical(|ui| {
            for l in lines {
                ui.add(egui::Label::new(RichText::new(l).size(crate::theme::pt(11.5)).color(TEXT_DIM())).wrap());
            }
        });
        if let Some(p) = d.sirens.problem() {
            let r = ui.add(egui::Label::new(RichText::new(p).size(crate::theme::pt(11.5)).color(WARN())).wrap());
            crate::ui_script::probe("import_siren_limit", r.rect);
            let r = ui.checkbox(&mut d.over_ok, "Merge anyway");
            crate::ui_script::probe("import_over_ok", r.rect);
        }
        let ui = &mut cols[1];
        crate::theme::heading(ui, "Preview", "drag to turn");
        preview_ui(ui, d);
    });
}

/// Units, axes, flips, smoothing, textures, the size read-out, materials and the preview.
fn options_ui(ui: &mut egui::Ui, d: &mut Dialog, doc_mats: &[String]) {
    let mut changed = false;
    ui.add_space(6.0);
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        crate::theme::sub(ui, "Units and axes");
        // FBX files carry their own units and axes
        if let Some((note, skipped)) = &d.from_file {
            let r = ui.add(egui::Label::new(RichText::new(note).size(crate::theme::pt(10.5)).color(crate::theme::LINK())).wrap());
            crate::ui_script::probe("import_fbx_note", r.rect);
            if !skipped.is_empty() {
                ui.add(egui::Label::new(RichText::new(format!("Not imported: {} (listed in the report).", skipped.join(", "))).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
            }
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("file units").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            let cur = UNITS.get(d.units).map(|u| u.1.to_string()).unwrap_or_else(|| format!("custom × {}", d.opts.scale));
            let cb = egui::ComboBox::from_id_salt("import_units").selected_text(cur).width(120.0).show_ui(ui, |ui| {
                for (i, (k, l, s)) in UNITS.iter().enumerate() {
                    let r = ui.selectable_label(d.units == i, *l);
                    crate::ui_script::probe(&format!("import_units_{k}"), r.rect);
                    if r.clicked() {
                        d.units = i;
                        d.opts.scale = *s;
                        changed = true;
                    }
                }
            });
            crate::ui_script::probe("import_units", cb.response.rect);
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("scale").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            let r = ui.add(egui::DragValue::new(&mut d.opts.scale).speed(0.001).range(0.00001..=1000.0).max_decimals(5));
            crate::ui_script::probe("import_scale", r.rect);
            if r.changed() {
                d.units = UNITS.iter().position(|u| (u.2 - d.opts.scale).abs() < 1e-6).unwrap_or(usize::MAX);
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("up").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            changed |= axis_combo(ui, "import_up", &mut d.opts.up);
            ui.label(RichText::new("front").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            changed |= axis_combo(ui, "import_fwd", &mut d.opts.forward);
        });
        ui.horizontal_wrapped(|ui| {
            let r = ui.checkbox(&mut d.opts.flip_winding, "flip faces");
            crate::ui_script::probe("import_flip_faces", r.rect);
            changed |= r.changed();
            let r = ui.checkbox(&mut d.opts.flip_v, "flip V");
            crate::ui_script::probe("import_flip_v", r.rect);
            changed |= r.changed();
            let r = ui.checkbox(&mut d.opts.source_left_handed, "left-handed file").on_hover_text("The file uses a mirrored (left-handed) frame: skip the X mirror");
            changed |= r.changed();
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("smoothing angle").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            let r = ui.add(egui::DragValue::new(&mut d.opts.smoothing_angle_deg).speed(0.5).range(0.0..=180.0).suffix("°").max_decimals(0)).on_hover_text("Normals are computed where the file has none; faces meeting at a sharper angle get a hard edge (needs Re-read)");
            crate::ui_script::probe("import_smoothing", r.rect);
            if r.changed() {
                d.error = Some("The smoothing angle is used while reading: press Re-read.".into());
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("texture folder").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            let r = ui.add(egui::TextEdit::singleline(&mut d.tex_dir).desired_width(150.0).hint_text("(model folder)"));
            crate::ui_script::probe("import_tex_dir", r.rect);
            if r.lost_focus() {
                d.opts.texture_dirs = if d.tex_dir.trim().is_empty() { vec![] } else { vec![PathBuf::from(d.tex_dir.trim())] };
                d.error = Some("Texture folders are searched while reading: press Re-read.".into());
            }
            if ui.small_button("…").on_hover_text("Pick a folder").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    d.tex_dir = p.display().to_string();
                    d.opts.texture_dirs = vec![p];
                    d.error = Some("Texture folders are searched while reading: press Re-read.".into());
                }
            }
        });
        // size read-out
        ui.add_space(4.0);
        crate::theme::sub(ui, "Size");
        match size_of(d) {
            Some(s) => {
                let r = ui.label(RichText::new(format!("This model will be {} wide, {} high and {} long.", fmt_m(s[0]), fmt_m(s[1]), fmt_m(s[2]))).size(crate::theme::pt(12.5)).strong().color(TEXT()));
                crate::ui_script::probe("import_size_readout", r.rect);
                if s[0] > 4.0 || s[2] > 12.0 {
                    ui.label(RichText::new("That is larger than a car: check the units (centimetres?)").size(crate::theme::pt(11.0)).color(WARN()));
                } else if s[0].max(s[2]) < 0.02 {
                    ui.label(RichText::new("That is very small: check the units (metres vs millimetres?)").size(crate::theme::pt(11.0)).color(WARN()));
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new("scale to width").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                    let r = ui.add(egui::DragValue::new(&mut d.width_target).speed(0.005).range(0.001..=10000.0).suffix(" m").max_decimals(3));
                    crate::ui_script::probe("import_width", r.rect);
                    let b = ui.button("Apply");
                    crate::ui_script::probe("import_width_apply", b.rect);
                    if (b.clicked() || r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) && s[0] > 1e-6 && d.width_target > 0.0 {
                        d.opts.scale *= d.width_target / s[0];
                        d.units = usize::MAX;
                        changed = true;
                    }
                });
            }
            None => {
                ui.label(RichText::new("reading the file…").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            }
        }
        // preview
        let ui = &mut cols[1];
        crate::theme::heading(ui, "Preview", "drag to turn");
        preview_ui(ui, d);
    });
    if changed {
        options_changed(d);
    }
    // material table
    ui.add_space(6.0);
    crate::theme::sub(ui, "Materials (each incoming material becomes…)");
    if d.mats.is_empty() {
        ui.label(RichText::new("(after reading)").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        return;
    }
    let tpl = upfit_export::templates::templates();
    let into = d.mode == Some(Mode::IntoCurrent);
    egui::ScrollArea::vertical().id_salt("import_mats").max_height(150.0).show(ui, |ui| {
        egui::Grid::new("import_mat_grid").num_columns(3).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
            ui.label(RichText::new("in the file").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.label(RichText::new("triangles · textures").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.label(RichText::new("becomes").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.end_row();
            for (k, m) in d.mats.iter_mut().enumerate() {
                ui.label(RichText::new(&m.source).size(crate::theme::pt(12.0)).color(TEXT()));
                ui.label(RichText::new(format!("{} · {}", m.triangles, if m.textures.is_empty() { "no texture".to_string() } else { m.textures.join(", ") })).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                let cur = match &m.choice {
                    MatChoice::Shader(s) => format!("new: {s}{}", if *s == m.core_default { " (default)" } else { "" }),
                    MatChoice::Existing(n) => format!("existing: {n}"),
                };
                let cb = egui::ComboBox::from_id_salt(("import_mat", k)).selected_text(cur).width(230.0).height(300.0).show_ui(ui, |ui| {
                    ui.label(RichText::new("New material with shader").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                    for s in SHADERS.iter().filter(|s| tpl.shader(s).is_some()) {
                        let r = ui.selectable_label(m.choice == MatChoice::Shader(s.to_string()), *s);
                        crate::ui_script::probe(&format!("import_mat_{k}_{s}"), r.rect);
                        if r.clicked() {
                            m.choice = MatChoice::Shader(s.to_string());
                        }
                    }
                    if into {
                        ui.separator();
                        ui.label(RichText::new("Existing material of the project").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                        for (j, n) in doc_mats.iter().enumerate() {
                            let r = ui.selectable_label(m.choice == MatChoice::Existing(n.clone()), n);
                            crate::ui_script::probe(&format!("import_mat_{k}_existing_{j}"), r.rect);
                            if r.clicked() {
                                m.choice = MatChoice::Existing(n.clone());
                            }
                        }
                    }
                });
                crate::ui_script::probe(&format!("import_mat_{k}"), cb.response.rect);
                ui.end_row();
            }
        });
    });
}

/// Small wire preview of the read model (painter lines, no GPU): drag turns it.
fn preview_ui(ui: &mut egui::Ui, d: &mut Dialog) {
    let size = Vec2::new(ui.available_width().min(320.0), 220.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::drag());
    crate::ui_script::probe("import_preview", rect);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6.0, crate::theme::fit(Color32::from_rgb(14, 15, 17)));
    if resp.dragged() {
        let dl = resp.drag_delta();
        d.view.0 += dl.x * 0.5;
        d.view.1 = (d.view.1 + dl.y * 0.5).clamp(-89.0, 89.0);
    }
    let Some(l) = d.loaded.as_ref() else {
        p.text(rect.center(), Align2::CENTER_CENTER, "reading…", FontId::proportional(crate::theme::pt(12.0)), TEXT_DIM());
        return;
    };
    let pv = &l.preview;
    if pv.positions.is_empty() {
        p.text(rect.center(), Align2::CENTER_CENTER, "no geometry", FontId::proportional(crate::theme::pt(12.0)), TEXT_DIM());
        return;
    }
    let (mn, mx) = (Vec3::from(pv.min), Vec3::from(pv.max));
    let c = (mn + mx) * 0.5;
    let r = ((mx - mn).length() * 0.5).max(1e-6);
    // display: ZModeler space mirrors X; turn by yaw / pitch, project orthographically
    let rot = Mat3::from_rotation_x(-d.view.1.to_radians()) * Mat3::from_rotation_y(d.view.0.to_radians());
    let s = rect.width().min(rect.height()) * 0.42 / r;
    let to = |q: Vec3| {
        let v = rot * (Vec3::new(-(q.x - c.x), q.y - c.y, q.z - c.z));
        rect.center() + Vec2::new(v.x * s, -v.y * s)
    };
    let col = Color32::from_rgba_unmultiplied(0x6E, 0xA8, 0xFF, 120);
    let stroke = Stroke::new(0.6, col);
    let pts: Vec<Pos2> = pv.positions.iter().map(|q| to(Vec3::from(*q))).collect();
    let mut shapes = Vec::with_capacity(pv.indices.len());
    for t in pv.indices.chunks_exact(3) {
        let (a, b, cc) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
        // separate segments: a closed line's miter joins spike far out on thin triangles
        shapes.push(egui::Shape::line_segment([a, b], stroke));
        shapes.push(egui::Shape::line_segment([b, cc], stroke));
        shapes.push(egui::Shape::line_segment([cc, a], stroke));
    }
    p.extend(shapes);
    // bounding box + size labels
    let corner = |i: usize| Vec3::new(if i & 1 == 0 { mn.x } else { mx.x }, if i & 2 == 0 { mn.y } else { mx.y }, if i & 4 == 0 { mn.z } else { mx.z });
    let bstroke = Stroke::new(1.0, WARN().gamma_multiply(0.7));
    for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
        p.line_segment([to(corner(a)), to(corner(b))], bstroke);
    }
    p.text(rect.left_bottom() + Vec2::new(8.0, -8.0), Align2::LEFT_BOTTOM, format!("{} × {} × {}  ·  {} tris{}", fmt_m(pv.size[0]), fmt_m(pv.size[1]), fmt_m(pv.size[2]), pv.triangles, if pv.triangles > pv.indices.len() / 3 { " (preview shows a part)" } else { "" }), FontId::proportional(crate::theme::pt(11.0)), TEXT_DIM());
    // up / front hint
    let o = rect.left_top() + Vec2::new(44.0, 36.0);
    let dirv = |dv: Vec3| {
        let v = rot * Vec3::new(-dv.x, dv.y, dv.z);
        Vec2::new(v.x, -v.y)
    };
    let (up, fw) = (dirv(Vec3::Y), dirv(Vec3::NEG_Z));
    p.line_segment([o, o + up * 18.0], Stroke::new(1.5, OK_GREEN()));
    p.text(o + up * 18.0 + Vec2::new(0.0, -7.0), Align2::CENTER_CENTER, "up", FontId::proportional(crate::theme::pt(10.0)), OK_GREEN());
    p.line_segment([o, o + fw * 18.0], Stroke::new(1.5, BAD()));
    let lab = if fw.length() > 0.3 { o + fw * 18.0 + fw.normalized() * 14.0 } else { o + Vec2::new(16.0, 10.0) };
    let lab = Pos2::new(lab.x.clamp(rect.left() + 18.0, rect.right() - 18.0), lab.y.clamp(rect.top() + 8.0, rect.bottom() - 8.0));
    p.text(lab, Align2::CENTER_CENTER, "front", FontId::proportional(crate::theme::pt(10.0)), BAD());
}

// ------------------------------------------------------------------------- report window

/// The read-only "Author lock:" line (import dialog, import reports).
fn lock_line(ui: &mut egui::Ui, l: &LockState) {
    let c = if l.refused() { WARN() } else { TEXT_DIM() };
    let r = ui.label(RichText::new(format!("Author lock: {}", l.label())).size(crate::theme::pt(11.5)).color(c));
    crate::ui_script::probe("import_lock_line", r.rect);
}

pub fn report_window(st: &mut State, ctx: &egui::Context) {
    if !st.import.report_open || st.import.reports.is_empty() {
        return;
    }
    let mut open = true;
    let sel = st.import.report_sel.min(st.import.reports.len() - 1);
    let mut pick = sel;
    let mut copy = None;
    let screen = ctx.content_rect();
    let entries: Vec<(usize, String)> = st.import.reports.iter().enumerate().map(|(i, e)| (i, e.title.clone())).collect();
    let e = st.import.reports[sel].clone();
    egui::Window::new(RichText::new("Import report").size(crate::theme::pt(14.0)).strong().color(crate::theme::STRONG()))
        .id(egui::Id::unique("import_report"))
        .open(&mut open)
        .collapsible(false)
        .fade_in(false)
        .fade_out(false)
        .default_pos(Pos2::new(screen.center().x - 280.0, 90.0))
        .default_width(560.0)
        .max_height(screen.height() - 140.0)
        .show(ctx, |ui| {
            ui.set_width(560.0);
            if entries.len() > 1 {
                let cb = egui::ComboBox::from_id_salt("import_report_pick").selected_text(&entries[sel].1).width(420.0).show_ui(ui, |ui| {
                    for (i, t) in &entries {
                        if ui.selectable_label(*i == sel, t).clicked() {
                            pick = *i;
                        }
                    }
                });
                crate::ui_script::probe("import_report_pick", cb.response.rect);
            }
            let r = ui.label(RichText::new(&e.title).size(crate::theme::pt(13.5)).strong().color(if e.refusal.is_some() { BAD() } else { TEXT() }));
            crate::ui_script::probe("import_report_title", r.rect);
            ui.label(RichText::new(e.file.display().to_string()).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            ui.label(RichText::new(&e.how).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            if let Some(l) = &e.lock {
                lock_line(ui, l);
            }
            if let Some(why) = &e.refusal {
                ui.add_space(4.0);
                egui::Frame::new().fill(BAD().gamma_multiply(0.15)).stroke(Stroke::new(1.0, BAD().gamma_multiply(0.6))).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(format!("Nothing was imported. {why}")).size(crate::theme::pt(12.5)).color(TEXT())).wrap());
                    // the text for a pack says all of it
                    if e.lock.is_some() || e.how != crate::pack_ui::HOW {
                        let advice = e.lock.as_ref().unwrap_or(&LockState::Invalid).advice();
                        ui.add(egui::Label::new(RichText::new(advice).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
                    }
                });
            }
            egui::ScrollArea::vertical().id_salt("import_report_scroll").max_height(screen.height() - 320.0).show(ui, |ui| {
                if let Some(r) = &e.report {
                    let c = &r.counts;
                    ui.add_space(4.0);
                    crate::theme::sub(ui, "What came in");
                    egui::Grid::new("import_counts").num_columns(4).spacing([18.0, 2.0]).show(ui, |ui| {
                        for (k, v) in [("parts", c.parts), ("nodes", c.nodes), ("meshes", c.meshes), ("triangles", c.triangles), ("vertices", c.vertices), ("materials", c.materials), ("textures", c.textures), ("bones", c.bones), ("collision meshes", c.collision_meshes)].chunks(2).flat_map(|x| x.iter().copied()).collect::<Vec<_>>() {
                            ui.label(RichText::new(k).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                            ui.label(RichText::new(v.to_string()).size(crate::theme::pt(12.0)).strong().color(TEXT()));
                            if k == "nodes" || k == "triangles" || k == "materials" || k == "bones" {
                                ui.end_row();
                            }
                        }
                    });
                    let section = |ui: &mut egui::Ui, t: &str, col: Color32, items: Vec<String>| {
                        if items.is_empty() {
                            return;
                        }
                        ui.add_space(4.0);
                        ui.label(RichText::new(t).size(crate::theme::pt(10.5)).strong().color(col));
                        for i in items {
                            ui.add(egui::Label::new(RichText::new(format!("•  {i}")).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
                        }
                    };
                    let fmt = |d: &upfit_import::Dropped| if d.item.is_empty() { format!("{}: {}", d.what, d.reason) } else { format!("{} '{}': {}", d.what, d.item, d.reason) };
                    // where the car's values come from, in the words of the command-line tool, above the long lists
                    let (meta, notes): (Vec<String>, Vec<String>) = r.notes.iter().cloned().partition(|n| n.starts_with(upfit_export::own_metas::TAG));
                    for (i, m) in meta.iter().enumerate() {
                        crate::ui_script::shown(&format!("import meta {i}"), m);
                    }
                    section(ui, "Meta files", TEXT_FAINT(), meta);
                    section(ui, &format!("Dropped - NOT imported ({})", r.dropped.len()), BAD(), r.dropped.iter().map(fmt).collect());
                    section(ui, &format!("Approximated ({})", r.approximated.len()), WARN(), r.approximated.iter().map(fmt).collect());
                    section(ui, &format!("Warnings ({})", r.warnings.len()), WARN(), r.warnings.clone());
                    section(ui, "Notes", TEXT_FAINT(), notes);
                    if r.dropped.is_empty() && r.approximated.is_empty() {
                        ui.label(RichText::new("Nothing was dropped or approximated.").size(crate::theme::pt(11.5)).color(OK_GREEN()));
                    }
                    section(ui, "Files read", TEXT_FAINT(), r.files.iter().map(|p| p.display().to_string()).collect());
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let r = ui.button("Copy to clipboard");
                crate::ui_script::probe("import_report_copy", r.rect);
                if r.clicked() {
                    copy = Some(e.text());
                }
                let r = ui.button("Close");
                crate::ui_script::probe("import_report_close", r.rect);
                if r.clicked() {
                    st.import.report_open = false;
                }
            });
        });
    if let Some(t) = copy {
        ctx.copy_text(t.clone());
        st.status = format!("Import report copied to the clipboard ({} lines)", t.lines().count());
        st.import.log.push(st.status.clone());
    }
    st.import.report_sel = pick;
    if !open {
        st.import.report_open = false;
    }
}

// ------------------------------------------------------------------------- export OBJ

pub fn open_export(st: &mut State) {
    if doc(st).is_none() {
        st.status = "Export OBJ: open a model first".into();
        return;
    }
    let stem = st.scene.as_ref().and_then(|s| s.path.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "export".into());
    let dir = st.args.obj_export_dir.clone().or_else(|| upfit_export::game::home_dir().map(|h| h.join("Documents"))).unwrap_or_else(|| PathBuf::from("."));
    let scope = if st.selection.nodes.is_empty() && st.selected.is_none() { 2 } else { 0 };
    st.import.export = Some(ExportDlg { scope, opts: ObjExportOptions::default(), path: dir.join(format!("{stem}.obj")).display().to_string().replace('\\', "/"), last: None });
}

fn export_roots(st: &State, scope: usize) -> Vec<usize> {
    match scope {
        0 => {
            let mut v = st.selection.nodes.clone();
            if v.is_empty() {
                v.extend(st.selected);
            }
            v
        }
        1 => {
            // the selected node's top part (its subtree up to the node under the scene root)
            let Some(mut n) = st.selected.or_else(|| st.selection.nodes.first().copied()) else { return vec![] };
            if let Some(d) = doc(st) {
                while let Some(p) = d.nodes[n].parent {
                    if d.nodes[p].parent.is_none() || d.nodes[p].name.eq_ignore_ascii_case("chassis") {
                        break;
                    }
                    n = p;
                }
            }
            vec![n]
        }
        _ => vec![],
    }
}

fn export_window(st: &mut State, ctx: &egui::Context) {
    if st.import.export.is_none() {
        return;
    }
    let sel_n = st.selection.nodes.len().max(st.selected.is_some() as usize);
    let sel_name = st.selected.and_then(|i| doc(st).map(|d| d.nodes[i].name.clone())).unwrap_or_else(|| "-".into());
    let mut open = true;
    let mut go = false;
    let mut browse = false;
    let e = st.import.export.as_mut().unwrap();
    egui::Window::new(RichText::new("Export OBJ").size(crate::theme::pt(14.0)).strong().color(crate::theme::STRONG()))
        .id(egui::Id::unique("obj_export"))
        .open(&mut open)
        .collapsible(false)
        .fade_in(false)
        .fade_out(false)
        .resizable(false)
        .default_pos(Pos2::new(ctx.content_rect().center().x - 230.0, 120.0))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            crate::theme::sub(ui, "What");
            for (k, t) in [(0, format!("Selection ({sel_n} object(s))")), (1, format!("Subtree of the selected part ({sel_name})")), (2, "Whole scene".to_string())] {
                let r = ui.radio(e.scope == k, t);
                crate::ui_script::probe(&format!("objx_scope_{k}"), r.rect);
                if r.clicked() {
                    e.scope = k;
                }
            }
            ui.add_space(4.0);
            crate::theme::sub(ui, "Options");
            ui.horizontal(|ui| {
                ui.label(RichText::new("scale (metres ×)").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                let r = ui.add(egui::DragValue::new(&mut e.opts.scale).speed(0.01).range(0.0001..=1000.0).max_decimals(4));
                crate::ui_script::probe("objx_scale", r.rect);
                ui.label(RichText::new("up").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                axis_combo(ui, "objx_up", &mut e.opts.up);
                ui.label(RichText::new("front").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                axis_combo(ui, "objx_fwd", &mut e.opts.forward);
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut e.opts.right_handed, "right-handed (Blender, 3ds Max)");
                ui.checkbox(&mut e.opts.flip_v, "flip V");
                let r = ui.checkbox(&mut e.opts.copy_textures, "copy textures next to the .mtl");
                crate::ui_script::probe("objx_copy_tex", r.rect);
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("levels of detail").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                ui.radio_value(&mut e.opts.lods, ObjLods::L0, "L0 only");
                ui.radio_value(&mut e.opts.lods, ObjLods::All, "all (one object per slot)");
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("file").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                let r = ui.add(egui::TextEdit::singleline(&mut e.path).desired_width(330.0));
                crate::ui_script::probe("objx_path", r.rect);
                browse = ui.small_button("…").clicked();
            });
            if let Some(l) = &e.last {
                ui.add(egui::Label::new(RichText::new(l).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
            }
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new("Export").strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()).min_size(Vec2::new(90.0, 24.0)));
                crate::ui_script::probe("objx_go", r.rect);
                go = r.clicked();
                let r = ui.button("Close");
                crate::ui_script::probe("objx_close", r.rect);
                if r.clicked() {
                    e.last = Some("__close".into());
                }
            });
        });
    if browse {
        if let Some(p) = rfd::FileDialog::new().add_filter("Wavefront OBJ", &["obj"]).set_file_name("export.obj").save_file() {
            if let Some(e) = st.import.export.as_mut() {
                e.path = p.display().to_string();
            }
        }
    }
    if !open || st.import.export.as_ref().is_some_and(|e| e.last.as_deref() == Some("__close")) {
        st.import.export = None;
        return;
    }
    if go {
        let (scope, opts, path) = {
            let e = st.import.export.as_ref().unwrap();
            (e.scope, e.opts.clone(), PathBuf::from(e.path.trim()))
        };
        let roots = export_roots(st, scope);
        if scope != 2 && roots.is_empty() {
            st.import.export.as_mut().unwrap().last = Some("Nothing selected: pick a part, or choose Whole scene.".into());
            return;
        }
        let t = Instant::now();
        let msg = match doc(st).map(|d| upfit_import::export_obj(d, &roots, &path, &opts)) {
            Some(Ok(r)) => format!(
                "Wrote {} ({} object(s), {} triangles, {} material(s){}) in {:.0} ms{}",
                r.obj.display(),
                r.objects,
                r.triangles,
                r.materials,
                if r.textures.is_empty() { String::new() } else { format!(", {} texture file(s)", r.textures.len()) },
                t.elapsed().as_secs_f64() * 1000.0,
                {
                    let mut w: Vec<&String> = Vec::new();
                    for x in &r.warnings {
                        if !w.contains(&x) {
                            w.push(x);
                        }
                    }
                    if w.is_empty() { String::new() } else { format!(" · {}", w.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("; ")) }
                }
            ),
            Some(Err(e)) => format!("Export failed: {}", plain(&e)),
            None => "Export OBJ: nothing open".into(),
        };
        st.status = msg.clone();
        st.import.log.push(msg.clone());
        st.import.export.as_mut().unwrap().last = Some(msg);
    }
}

// ------------------------------------------------------------------------- menu + dump

/// File-menu entries (Open is in the app's own File menu).
pub fn import_dialog(st: &mut State) {
    if let Some(p) = rfd::FileDialog::new().set_title("Import a model").add_filter("Models (.z3d, OBJ, glTF, GLB, FBX)", &["z3d", "obj", "gltf", "glb", "fbx"]).add_filter("Autodesk FBX", &["fbx"]).pick_file() {
        begin(st, p, Origin::Import);
    }
}

/// File ▸ Merge…: a `.z3d` into the open model.
pub fn merge_dialog(st: &mut State) {
    if doc(st).is_none() {
        st.status = "Merge: open a model first".into();
        return;
    }
    if let Some(p) = rfd::FileDialog::new().set_title("Merge a .z3d into the open model").add_filter("ZModeler 3 file (.z3d)", &["z3d"]).pick_file() {
        begin(st, p, Origin::Merge);
    }
}

fn merge_project_dialog(st: &mut State) {
    if let Some(p) = rfd::FileDialog::new().set_title("Merge an Upfit project (.upfit folder) into the open model").pick_folder() {
        if upfit_import::detect(&p) == FormatKind::Project {
            begin(st, p, Origin::Merge);
        } else {
            st.status = format!("{} is not an Upfit project. Pick the folder whose name ends in .upfit.", p.display());
        }
    }
}

pub fn file_menu(st: &mut State, ui: &mut egui::Ui) {
    let open = doc(st).is_some();
    let r = crate::menu::add(ui, open, "file.merge", "Merge…   .z3d into the open model", |b| b);
    crate::ui_script::probe("menu_merge", r.rect);
    if r.on_disabled_hover_text("Open a model first").clicked() {
        ui.close();
        merge_dialog(st);
    }
    let r = crate::menu::add(ui, open, "file.merge", "Merge project (.upfit folder)…", |b| b);
    crate::ui_script::probe("menu_merge_project", r.rect);
    if r.on_disabled_hover_text("Open a model first").clicked() {
        ui.close();
        merge_project_dialog(st);
    }
    let r = crate::menu::btn(ui, "file.import", "Import model…   OBJ / glTF / GLB / FBX / .z3d");
    crate::ui_script::probe("menu_import", r.rect);
    if r.clicked() {
        ui.close();
        import_dialog(st);
    }
    let has_doc = doc(st).is_some();
    let em = crate::menu::sub(ui, "file.export", "Export", |ui| {
        let r = crate::menu::add(ui, true, "file.export", "Game files (.yft / .ytd)…", |b| b.shortcut_text(crate::keys::label("file.export")));
        crate::ui_script::probe("menu_export_game", r.rect);
        if r.on_hover_text("Opens the Export tab, which writes the game files").clicked() {
            ui.close();
            crate::commands::run(st, "file.export");
        }
        let r = crate::menu::add(ui, has_doc, "file.export", "OBJ…   selection / subtree / whole scene", |b| b);
        crate::ui_script::probe("menu_export_obj", r.rect);
        if r.clicked() {
            ui.close();
            open_export(st);
        }
    });
    crate::ui_script::probe("menu_export", em.response.rect);
    let n = st.import.reports.len();
    let r = crate::menu::add(ui, n > 0, "", format!("Import reports ({n})"), |b| b);
    crate::ui_script::probe("menu_import_reports", r.rect);
    if r.clicked() {
        ui.close();
        st.import.report_sel = n.saturating_sub(1);
        st.import.report_open = true;
    }
}

/// Loader progress card: the Cancel button while an import loads as a new project.
pub fn cancel_button(st: &mut State, ui: &mut egui::Ui) {
    if let Some(c) = st.load_cancel.clone() {
        let r = ui.small_button("Cancel");
        crate::ui_script::probe("load_cancel", r.rect);
        if r.clicked() {
            c.store(true, Ordering::Relaxed);
            st.status = "Cancelling…".into();
        }
    }
}

/// One line for the lock checks: what is open, what was refused and why.
pub fn lock_dump(st: &State) -> String {
    let last = st.import.reports.last();
    format!(
        "open {} | nodes {} meshes {} dochash {} geometry {:016x} | dialog {} | refusal shown {} | report {:?} refusal {:?} author-lock {}",
        st.scene.as_ref().map(|s| s.file_name.clone()).unwrap_or_else(|| "-".into()),
        doc(st).map(|d| d.nodes.len()).unwrap_or(0),
        doc(st).map(|d| d.meshes.len()).unwrap_or(0),
        crate::ui_script::doc_hash(st),
        geometry_hash(st),
        st.import.dlg.as_ref().map(|d| format!("open (author-lock {})", d.lock.as_ref().map(LockState::label).unwrap_or_else(|| "-".into()))).unwrap_or_else(|| "-".into()),
        st.import.report_open && last.is_some_and(|r| r.refusal.is_some()),
        last.map(|r| r.title.as_str()).unwrap_or("-"),
        last.and_then(|r| r.refusal.as_deref()).unwrap_or("-"),
        last.and_then(|r| r.lock.as_ref()).map(LockState::label).unwrap_or_else(|| "-".into()),
    )
}

/// The newest report as it is shown, on one line.
pub fn report_dump(st: &State) -> String {
    let text = st.import.reports.last().map(|r| r.text().lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" / "));
    format!("importdump: open {} | {}", st.import.report_open, text.unwrap_or_else(|| "no report".into()))
}

pub fn dump(st: &State) -> String {
    let dlg = st.import.dlg.as_ref().map(|d| {
        let size = size_of(d).map(|s| format!("{:.4}x{:.4}x{:.4}", s[0], s[1], s[2])).unwrap_or_else(|| "-".into());
        format!(
            "dialog {} {:?} mode {:?} files [{}] scale {} up {:?} fwd {:?} size {size} mats [{}] loaded {} error {:?}",
            d.path.display(),
            d.kind,
            d.mode,
            d.files.iter().map(|f| format!("{}{}", if f.on { "" } else { "-" }, f.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())).collect::<Vec<_>>().join(","),
            d.opts.scale,
            d.opts.up,
            d.opts.forward,
            d.mats.iter().map(|m| format!("{}={:?}", m.source, m.choice)).collect::<Vec<_>>().join(","),
            d.loaded.is_some(),
            d.error
        )
    });
    let merge = st.import.merge.as_ref().map(|m| {
        // bounds of the merged roots now (world, display space) vs the dialog's read-out
        let b = m.roots.iter().filter_map(|&r| st.scene.as_ref().filter(|s| r < s.nodes.len() && m.nodes_after == s.nodes.len()).and_then(|s| s.subtree_bounds(r, &[]))).fold(None, |acc: Option<(Vec3, Vec3)>, (a, b)| Some(acc.map_or((a, b), |(x, y)| (x.min(a), y.max(b)))));
        let bs = b.map(|(a, b)| b - a).map(|s| format!("{:.4}x{:.4}x{:.4}", s.x, s.y, s.z)).unwrap_or_else(|| "-".into());
        format!(
            "merge '{}' nodes {} -> {} (+{}) roots {:?} hash before {:016x} preview size {:.4}x{:.4}x{:.4} merged bounds {bs}",
            m.label, m.nodes_before, m.nodes_after, m.added, m.roots, m.hash_before, m.preview_size[0], m.preview_size[1], m.preview_size[2]
        )
    });
    format!(
        "import: {} | {} | reports {} (open {}) last {:?} | job {} | last job longest frame {:.1} ms | export {:?} | log {:?}",
        dlg.unwrap_or_else(|| "dialog -".into()),
        merge.unwrap_or_else(|| "merge -".into()),
        st.import.reports.len(),
        st.import.report_open,
        st.import.reports.last().map(|r| (r.title.clone(), r.refusal.clone(), r.report.as_ref().map(|x| (x.counts.nodes, x.counts.triangles, x.counts.materials, x.counts.textures, x.counts.bones, x.dropped.len(), x.approximated.len())))),
        st.import.job.as_ref().map(|j| format!("{:?} {:.1}s", j.purpose, j.t0.elapsed().as_secs_f32())).unwrap_or_else(|| "-".into()),
        st.import.last_max_frame,
        st.import.export.as_ref().and_then(|e| e.last.clone()),
        st.import.log.last()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same question for opening and closing, in words that fit.
    #[test]
    fn the_question_names_what_happens() {
        for project in [true, false] {
            let (what, save, discard) = unsaved_texts(&After::Exit, project);
            assert!(what.contains("Closing Upfit") && save.ends_with("close"), "{what} {save}");
            assert_eq!(discard, "Don't save");
            let (what, save, discard) = unsaved_texts(&After::Update, project);
            assert!(what.contains("close to install") && save.ends_with("and update") && discard == "Update without saving");
            for then in [After::Dialog, After::Open("a.z3d".into())] {
                let (what, save, discard) = unsaved_texts(&then, project);
                assert!(what.contains("Opening another model") && save.ends_with("open") && discard == "Open without saving");
            }
            assert_eq!(save.contains("as a project"), !project);
        }
    }

    #[test]
    fn material_defaults_and_map() {
        assert_eq!(guess_shader("Headlight_lens", "vehicle_mesh"), "vehicle_lightsemissive");
        assert_eq!(guess_shader("window_glass", "vehicle_mesh"), "vehicle_vehglass");
        assert_eq!(guess_shader("bracket", "vehicle_mesh"), "vehicle_mesh");
        let rows = vec![
            MatRow { source: "a".into(), triangles: 1, textures: vec![], core_default: "vehicle_mesh".into(), choice: MatChoice::Shader("vehicle_mesh".into()) },
            MatRow { source: "b".into(), triangles: 1, textures: vec![], core_default: "vehicle_mesh".into(), choice: MatChoice::Shader("vehicle_paint1".into()) },
            MatRow { source: "c".into(), triangles: 1, textures: vec![], core_default: "vehicle_mesh".into(), choice: MatChoice::Existing("chrome".into()) },
        ];
        let m = material_map(&rows);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].choice, MaterialChoice::Shader("vehicle_paint1".into()));
        assert_eq!(m[1].choice, MaterialChoice::Existing("chrome".into()));
    }

    #[test]
    fn routes_and_sizes() {
        assert!(wants_dialog(Path::new("a/B.YFT")));
        assert!(wants_dialog(Path::new("x.obj")));
        // asked about in `asks`, once a model is open
        assert!(!wants_dialog(Path::new("x.z3d")) && native_path(Path::new("a/X.Z3D")) && native_path(Path::new("car.upfit")) && !native_path(Path::new("x.glb")));
        assert!(droppable(Path::new("x.glb")));
        assert!(!droppable(Path::new("x.txt")));
        assert_eq!(fmt_m(1.2234), "1.22 m");
        assert_eq!(fmt_m(0.35), "35 cm");
    }
}
