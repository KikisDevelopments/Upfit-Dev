//! File verifier: checks GTA V vehicle files and emergency add-on configs that
//! Upfit did NOT make. The rules come from the game's files and public guides.
//!
//! # API (also what a window needs)
//!
//! | step | call |
//! |---|---|
//! | list every check | [`registry`] -> `&[CheckInfo]`, [`info`] (`id`) |
//! | check files, packs or a folder of packs | [`verify`] (`&[PathBuf]`, [`Options`]) -> [`Report`] |
//! | the same without a disk (tests, an editor buffer) | [`Scan`] + [`verify_scan`] |
//! | what was found | [`Report::findings`] ([`Finding`]: file, line, column, check, severity, what is wrong, what happens in game, how to fix it, source) |
//! | what was NOT read | [`Report::not_read`], [`Report::notes`], [`PROMISE`]: always show them |
//! | text for a person / a forum post | [`text_report`] |
//! | the same on another thread, with progress and cancel | [`verify_with`], [`verify_scan_with`] ([`Control`]) |
//! | the lines around a finding | [`text::excerpt`] |
//! | repair one finding | [`plan_fixes_with`] (a filter over the findings, such as [`Finding::same`]) |
//! | take a repair back | [`undo_fixes`] ([`FixResult::saved`]) |
//! | fixes | [`plan_fixes`] -> [`FixPlan`] (changed files with old and new text), [`apply_fixes`] writes them after copying the originals, [`fix`] = both until nothing is left |
//!
//! The engine knows nothing about an open project. Severity rule: [`Severity::Error`] only where
//! a source shows a crash or a file the game / plugin cannot load ([`CheckInfo::evidence`]).
//!
//! Files are untrusted: see [`reader`] for the limits; nothing is executed or fetched.

mod checks;
mod control;
mod fix;
pub mod game;
mod kinds;
mod lua;
pub mod reader;
mod registry;
mod report;
mod scan;
pub mod text;

use std::path::PathBuf;

use serde::Serialize;
pub use upfit_meta::SirenLimit;

pub use control::{Control, Stage};
pub use fix::{apply_fixes, fix, plan_fixes, plan_fixes_with, undo_fixes, FileFix, FixOptions, FixPlan, FixResult, Saved, UndoResult};
pub use kinds::{detect, FileKind};
pub use registry::{info, not_built, registry, NotBuilt};
pub use report::text_report;
pub use scan::{Body, Entry, Pack, PackKind, Scan, AES_CLOSED};
pub use upfit_rpf::KeySource;

/// What a clean result means. Always printed.
pub const PROMISE: &str = "Upfit checks these files for the mistakes we know about. No findings means none of those mistakes were found. It does not mean the game cannot crash.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Worth knowing.
    Info,
    /// Loads, but something is wrong or missing.
    Warning,
    /// A source shows a crash, or the game or plugin cannot load the file or car.
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "ERROR",
            Severity::Warning => "WARNING",
            Severity::Info => "INFO",
        }
    }
}

/// Where a check applies / which game a pack is checked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    /// Single player (LSPDFR).
    Sp,
    Fivem,
    Both,
}

/// How well the rule is backed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// Source code, a measurement, or many separate reports.
    High,
    /// Repeated in guides.
    Medium,
    /// One claim, or sources disagree.
    Low,
}

impl Evidence {
    pub fn words(self) -> &'static str {
        match self {
            Evidence::High => "well proven",
            Evidence::Medium => "reported by guides",
            Evidence::Low => "one report only, or sources disagree",
        }
    }
}

/// One registry entry.
#[derive(Debug, Clone, Serialize)]
pub struct CheckInfo {
    /// Stable id.
    pub id: &'static str,
    pub title: &'static str,
    /// 1 = the file itself, 2 = values, 3 = links between files, 4 = add-on configs.
    pub level: u8,
    pub severity: Severity,
    pub platform: Platform,
    pub evidence: Evidence,
    pub source: &'static str,
    pub default_on: bool,
    /// [`fix`] can repair (some of) its findings.
    pub has_fix: bool,
}

/// One thing that is wrong.
#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub check: &'static str,
    pub severity: Severity,
    /// Path as scanned (relative to the folder that was given, `/` separated). A finding about a
    /// folder ends with `/`; there is no file to show for it.
    pub file: String,
    /// From 1; 0 = the whole file.
    pub line: u32,
    pub column: u32,
    /// Name of the pack / resource the file belongs to.
    pub pack: String,
    /// Car or setting it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// What is wrong, in plain words.
    pub message: String,
    /// What happens in game.
    pub effect: String,
    /// What to do about it.
    pub hint: String,
    pub evidence: Evidence,
    pub source: &'static str,
    /// [`fix`] can repair this one.
    pub fixable: bool,
    #[serde(skip)]
    pub(crate) action: Option<fix::Action>,
}

impl Finding {
    /// The same thing found by another run over the same, unchanged files.
    pub fn same(&self, o: &Finding) -> bool {
        (self.check, &self.file, self.line, self.column, &self.message) == (o.check, &o.file, o.line, o.column, &o.message)
    }
}

/// Which files were read, as what.
#[derive(Debug, Clone, Serialize)]
pub struct FileInfo {
    pub file: String,
    pub pack: String,
    pub kind: FileKind,
}

/// A group of files that were not read.
#[derive(Debug, Clone, Serialize)]
pub struct NotRead {
    pub reason: &'static str,
    pub count: usize,
    /// Up to 5 names.
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
}

/// Result of a run.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub counts: Counts,
    pub packs: Vec<Pack>,
    /// Files that were read and checked.
    pub checked: Vec<FileInfo>,
    pub not_read: Vec<NotRead>,
    /// Checks that could not run, and why.
    pub notes: Vec<String>,
    pub promise: &'static str,
    pub elapsed_ms: u64,
}

/// What to run.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Force a platform for every pack; `None` = decide per pack from its files.
    pub platform: Option<Platform>,
    /// Only these checks (ids; `link.*` works). Empty = all that are on by default.
    pub only: Vec<String>,
    pub skip: Vec<String>,
    pub min_severity: Option<Severity>,
    /// The siren limit of the game these packs run in: 32 = players have the limit adjuster.
    /// `None` = nobody said. Then the plain game is assumed for the findings, but no id that would be
    /// right with the adjuster is changed.
    pub siren_limit: Option<SirenLimit>,
    /// For packed archives with AES encryption: the key from the user's own game. Without it they are listed as not read.
    pub key: Option<KeySource>,
}

impl Options {
    pub fn wants(&self, id: &str) -> bool {
        let hit = |l: &[String]| l.iter().any(|p| p == id || p.strip_suffix('*').is_some_and(|q| id.starts_with(q)));
        if self.only.is_empty() {
            registry::info(id).is_some_and(|c| c.default_on) && !hit(&self.skip)
        } else {
            hit(&self.only) && !hit(&self.skip)
        }
    }
    /// Ids or patterns in `only` / `skip` that match no check.
    pub fn unknown_ids(&self) -> Vec<String> {
        self.only
            .iter()
            .chain(&self.skip)
            .filter(|p| !registry().iter().any(|c| c.id == p.as_str() || p.strip_suffix('*').is_some_and(|q| c.id.starts_with(q))))
            .cloned()
            .collect()
    }
}

/// Check files, packed archives, pack folders or folders of packs.
pub fn verify(paths: &[PathBuf], opts: &Options) -> std::io::Result<Report> {
    Ok(verify_with(paths, opts, &Control::default())?.expect("nobody cancels").1)
}

/// Check a prepared file list.
pub fn verify_scan(scan: &Scan, opts: &Options) -> Report {
    verify_scan_with(scan, opts, &Control::default()).expect("nobody cancels")
}

/// [`verify`] for a worker thread: progress and cancel through `ctl`. `None` = cancelled.
/// The scan comes back too: [`Scan::disk`] and [`plan_fixes_with`] want it.
pub fn verify_with(paths: &[PathBuf], opts: &Options, ctl: &Control) -> std::io::Result<Option<(Scan, Report)>> {
    let Some(scan) = Scan::from_paths_and_key(paths, opts.key.as_ref(), ctl)? else { return Ok(None) };
    let r = verify_scan_with(&scan, opts, ctl);
    Ok(r.map(|r| (scan, r)))
}

/// [`verify_scan`] with progress and cancel. `None` = cancelled.
pub fn verify_scan_with(scan: &Scan, opts: &Options, ctl: &Control) -> Option<Report> {
    checks::run(scan, opts, ctl).map(|r| r.0)
}
