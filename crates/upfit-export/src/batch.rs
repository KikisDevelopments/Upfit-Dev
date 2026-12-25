//! Batch re-export: many `.upfit` projects / bare `.z3d` files -> one full
//! package each (`<out_root>/<name>/{<name>.yft,_hi.yft,.ytd,+hi.ytd, lml/<name>, fivem/<name>}`,
//! exactly what `upfit-cli package <input> --out <out_root>/<name>` writes), plus an optional
//! combined FiveM resource holding every car (`<out_root>/fivem-pack/<pack>/`).
//!
//! # API (stable; the app's Batch export dialog builds on it)
//!
//! | step | call |
//! |---|---|
//! | pick inputs (files / folders, scanned recursively) | [`collect_inputs`] -> `Vec<BatchInput>` |
//! | run | [`run_batch`] (`&[BatchInput]`, [`BatchOptions`], progress callback `Fn(&BatchProgress)`) -> [`BatchReport`] |
//! | one item (what the batch calls per input) | [`build_one`] -> [`BatchItemResult`]; [`resolve_name`] |
//! | combined FiveM pack | [`build_fivem_pack`] (also run by `run_batch` when `BatchOptions::fivem_pack` is set) |
//! | output | [`BatchReport::to_json`] (`batch-report.json`, schema [`BATCH_REPORT_FORMAT`]), [`BatchReport::table`] |
//! | cancel | `BatchOptions::cancel` (an `Arc<AtomicBool>`): items not yet started end as `Skipped` with reason "cancelled" |
//!
//! Semantics:
//! * one input failing never aborts the batch (its result is `Failed` + reason);
//! * skip-unchanged: each output dir carries [`STAMP_FILE`] = hash of (exporter version, the
//!   project's committed `scene.json` without its journal `state` | the z3d bytes, the package
//!   options). Same hash + every listed output file present -> `Skipped`, no work. `force` redoes;
//! * parallel: `threads` workers (0 = min(4, cores)); each worker exports one car at a time;
//!   inputs are read-only (projects are loaded from their committed scene, never opened for edit,
//!   so nothing in a project folder is written);
//! * earlier builds of a package are parked (`<out_root>/<name>/parked/`) by the package builder.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// `batch-report.json` schema version.
pub const BATCH_REPORT_FORMAT: u32 = 1;
/// Per-output skip-unchanged stamp (JSON: [`Stamp`]).
pub const STAMP_FILE: &str = ".upfit_batch_stamp.json";
/// Report file name written into `out_root`.
pub const REPORT_FILE: &str = "batch-report.json";
/// Bumped when exporter output for the same input changes; part of the skip hash. (96: packages
/// built before the script rules must not be skipped as unchanged.)
pub const EXPORTER_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+export96");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchInputKind {
    /// An Upfit project folder (`*.upfit`, has `scene.json`).
    Project,
    /// A bare ZModeler `.z3d` (vanilla police metadata templates).
    Z3d,
}

/// One thing to build.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchInput {
    pub path: PathBuf,
    pub kind: BatchInputKind,
    /// Model / package name. None = project metadata model name, else the file/folder stem
    /// (lowercased, non `[a-z0-9_]` dropped).
    pub name: Option<String>,
}

/// Batch options.
#[derive(Debug, Clone)]
pub struct BatchOptions {
    /// Every package goes to `<out_root>/<name>/`.
    pub out_root: PathBuf,
    /// Rebuild even when the stamp says unchanged.
    pub force: bool,
    /// Worker threads (0 = min(4, available cores); always capped at 8).
    pub threads: usize,
    /// Also build one combined FiveM resource `<out_root>/fivem-pack/<name>/` with every car
    /// that built (merged metas, siren/light id clash check).
    pub fivem_pack: Option<String>,
    /// Package author / version overrides (None = project metadata / builder default).
    pub author: Option<String>,
    pub version: Option<String>,
    /// Write `<out_root>/batch-report.json` (default true).
    pub write_report: bool,
    /// Set to true from another thread to stop starting new items.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Lock all: every exported model. Off = each project's own `upfit.meta.lock`
    /// decides.
    pub lock: bool,
    /// Add-ons (`upfit_addons::AddonBatch`): their files go into every package, and one
    /// combined set into the pack. None = no add-on files.
    pub addons: Option<BatchHook>,
}

/// What add-ons contribute to a batch. One object per run: it remembers the cars it was shown.
pub trait BatchAddons: Send + Sync {
    /// Called for every car that loads, also for one that is skipped as unchanged (the pack needs
    /// it). Returns the car's contributors for its own package.
    fn car(&self, name: &str, scene: &upfit_scene::Scene) -> Vec<Arc<dyn crate::package::PackageContributor>>;
    /// Before the cars are built: does an add-on want to see all cars with these project
    /// properties together, to write one set of single-player files for them?
    fn wants_fleet(&self, _props: &[(String, String)]) -> bool {
        false
    }
    /// One such car. Called for each, one after the other, before [`BatchAddons::fleet_ready`].
    fn fleet_car(&self, _name: &str, _scene: &upfit_scene::Scene) {}
    /// All cars of the export, in order.
    fn fleet_ready(&self, _cars: &[String]) {}
    /// Part of the skip hash: changes when another add-on version would write other files. Empty =
    /// no add-on takes part, and the hash is that of a run without add-ons.
    fn fingerprint(&self, name: &str) -> String;
    /// The add-on files of a pack of `cars`.
    fn pack(&self, pack: &str, cars: &[String]) -> PackContribution;
}

/// `Clone` / `Debug` wrapper.
#[derive(Clone)]
pub struct BatchHook(pub Arc<dyn BatchAddons>);

impl std::fmt::Debug for BatchHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BatchHook")
    }
}

/// See [`BatchAddons::pack`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackContribution {
    /// (path in the resource, contents).
    pub files: Vec<(String, Vec<u8>)>,
    pub fxmanifest_lines: Vec<String>,
    pub warnings: Vec<String>,
    /// Cars that get in each other's way; the pack is written but not `ok`.
    pub clashes: Vec<String>,
    /// Files and manifest lines by add-on. `files` / `fxmanifest_lines` above have no
    /// owner, so they are held to the rules of an add-on that may not ship scripts.
    pub parts: Vec<PackPart>,
}

/// What one add-on writes into a pack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackPart {
    /// Add-on id.
    pub addon: String,
    /// See [`crate::package::Contribution::scripts_allowed`].
    pub scripts_allowed: bool,
    /// (path in the resource, contents).
    pub files: Vec<(String, Vec<u8>)>,
    pub fxmanifest_lines: Vec<String>,
}

impl BatchOptions {
    pub fn new(out_root: impl Into<PathBuf>) -> Self {
        BatchOptions { out_root: out_root.into(), force: false, threads: 0, fivem_pack: None, author: None, version: None, write_report: true, cancel: None, lock: false, addons: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    /// Built, preflight clean, no warnings.
    Ok,
    /// Built with warnings (package / preflight warnings).
    Warnings,
    /// Not built (reason in `reason`); also preflight errors.
    Failed,
    /// Unchanged since the last build (stamp matched) or cancelled.
    Skipped,
}

/// Result of one input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchItemResult {
    pub input: PathBuf,
    pub kind: BatchInputKind,
    /// Model / package name ("" when it could not be determined).
    pub name: String,
    pub status: BatchStatus,
    /// Failure / skip reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Informative notes (package builder notes, exporter notes/warnings); never change the status.
    #[serde(default)]
    pub notes: Vec<String>,
    /// Preflight validator counts over the stream files (errors, warnings, infos).
    pub preflight: [usize; 3],
    /// Preflight errors = `preflight[0]` (the number the dialog shows).
    pub validator_errors: usize,
    /// `<out_root>/<name>`.
    pub out_dir: PathBuf,
    /// (relative path in the LML package, bytes).
    #[serde(default)]
    pub files: Vec<(String, u64)>,
    pub total_bytes: u64,
    pub duration_ms: u64,
    /// Skip hash of this build (hex).
    pub hash: String,
}

/// Combined FiveM resource.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FivemPackResult {
    pub name: String,
    pub dir: PathBuf,
    /// Cars merged into the pack.
    pub cars: Vec<String>,
    /// Id / name clashes (siren setting ids, light setting ids, model names, handling names).
    /// Non-empty = the pack was still written but `ok` is false.
    pub clashes: Vec<String>,
    pub warnings: Vec<String>,
    pub ok: bool,
    /// Files add-ons wrote for the whole pack.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addon_files: Vec<String>,
    /// Every add-on script in the pack / left out of it (see [`crate::contrib`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<crate::contrib::ScriptUse>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<crate::contrib::ScriptUse>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BatchCounts {
    pub ok: usize,
    pub warnings: usize,
    pub failed: usize,
    pub skipped: usize,
}

/// `batch-report.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchReport {
    pub format: u32,
    pub exporter_version: String,
    /// RFC 3339 UTC.
    pub started: String,
    pub duration_ms: u64,
    pub out_root: PathBuf,
    pub threads: usize,
    pub counts: BatchCounts,
    pub items: Vec<BatchItemResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fivem_pack: Option<FivemPackResult>,
}

/// Progress events (called from worker threads; keep the callback cheap).
#[derive(Debug, Clone, PartialEq)]
pub enum BatchProgress {
    /// Item `index` (of `total`) started.
    Started { index: usize, total: usize, name: String },
    /// Item finished (any status).
    Finished { index: usize, total: usize, result: BatchItemResult },
    /// The combined FiveM pack is being merged.
    Pack { name: String },
    /// Everything done.
    Done { counts: BatchCounts },
}

/// Skip stamp written next to each package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    pub hash: String,
    pub exporter_version: String,
    pub input: PathBuf,
    pub files: Vec<String>,
}

/// Inputs from files and folders: `*.upfit` project folders, `.z3d` files; folders that are
/// not projects are scanned recursively (hidden / `parked` / `target` folders skipped). Sorted,
/// deduped. Unknown files are ignored; a path that does not exist is an error.
pub fn collect_inputs(paths: &[PathBuf]) -> Result<Vec<BatchInput>, String> {
    imp::collect_inputs(paths)
}

/// Model / package name an input builds under: `input.name`, else the project's vehicles.meta
/// model, else the sanitized file / folder stem (`Foo Bar.upfit` -> `foobar`).
pub fn resolve_name(input: &BatchInput) -> Result<String, String> {
    imp::resolve_name(input)
}

/// Build every input; never panics on a bad input. See the module docs.
pub fn run_batch(inputs: &[BatchInput], opts: &BatchOptions, progress: &(dyn Fn(&BatchProgress) + Sync)) -> BatchReport {
    imp::run_batch(inputs, opts, progress)
}

/// The scripts this run would leave out because their add-on has no permission, each
/// once. Asks the add-ons the same way the run does and writes nothing. It loads the projects, so
/// call it on a worker thread.
pub fn scripts_left_out(inputs: &[BatchInput], opts: &BatchOptions) -> Vec<crate::contrib::ScriptUse> {
    imp::scripts_left_out(inputs, opts)
}

/// Build one input into `<out_root>/<name>/` (honours `force` / the stamp).
pub fn build_one(input: &BatchInput, opts: &BatchOptions) -> BatchItemResult {
    imp::build_one(input, opts)
}

/// Merge the built packages `items` (status Ok / Warnings / Skipped-with-output) into one FiveM
/// resource `<out_root>/fivem-pack/<name>/` (earlier pack parked).
pub fn build_fivem_pack(items: &[BatchItemResult], out_root: &Path, name: &str) -> FivemPackResult {
    imp::build_fivem_pack(items, out_root, name, None)
}

impl BatchReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    /// Human table (one line per item + totals).
    pub fn table(&self) -> String {
        imp::table(self)
    }
    /// 0 = all ok/skipped, 1 = warnings only, 3 = any failure (CLI exit-code contract).
    pub fn exit_class(&self) -> i32 {
        if self.counts.failed > 0 || self.fivem_pack.as_ref().is_some_and(|p| !p.ok) {
            3
        } else if self.counts.warnings > 0 {
            1
        } else {
            0
        }
    }
}

mod imp;
