//! `upfit-cli verify`: check files Upfit did not make, optionally repair them.

use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::{Args, ValueEnum};
use upfit_verify::{self as v, FixOptions, Options, Platform, Report, Severity};

use crate::out;

/// Errors found (nothing went wrong with the run itself).
const EXIT_ERRORS: i32 = 2;

#[derive(Clone, Copy, ValueEnum)]
enum PlatformArg {
    /// single player (LSPDFR)
    Sp,
    /// FiveM server resources
    Fivem,
    /// decide per pack from its files
    Auto,
}

#[derive(Clone, Copy, ValueEnum)]
enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    fn severity(self) -> Severity {
        match self {
            Level::Info => Severity::Info,
            Level::Warning => Severity::Warning,
            Level::Error => Severity::Error,
        }
    }
}

#[derive(Args)]
#[command(after_help = "\
Exit codes of this command: 0 nothing wrong (warnings and infos are printed but do not count), \
1 warnings with --strict, 2 errors found (or wrong usage), 3 the run itself failed.

Examples:
  upfit-cli verify \"D:\\Downloads\\mycar\"             a car pack or FiveM resource
  upfit-cli verify \"D:\\server\\resources\\[cars]\"     every pack in a folder, and clashes between them
  upfit-cli verify \"D:\\Games\\Grand Theft Auto V\" --only game.addon_cars
                                                      count the add-on cars installed in the game (reads only)
  upfit-cli verify dlc.rpf                            a packed add-on (reads only; --fix does not write into archives)
  upfit-cli verify handling.meta                      one file (links to other files are not checked)
  upfit-cli verify mycar --fix --dry-run              show what --fix would change
  upfit-cli verify mycar --fix                        repair; the originals go to upfit-backup-<date>")]
pub struct VerifyArgs {
    /// files, .rpf archives, pack folders, FiveM resources, or folders of these. An archive is checked like the folder it would unpack to
    #[arg(required_unless_present = "list_checks")]
    paths: Vec<PathBuf>,
    /// which game the files are for
    #[arg(long, value_enum, default_value_t = PlatformArg::Auto)]
    platform: PlatformArg,
    /// sirens per car in the game these files are for: 20 = the game alone, 32 = every player has the
    /// SirenSetting Limit Adjuster. Not given: siren ids above 255 are reported but never changed
    #[arg(long, value_name = "20|32")]
    siren_limit: Option<v::SirenLimit>,
    /// run only these checks (comma separated ids; `link.*` works)
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// leave these checks out
    #[arg(long, value_delimiter = ',')]
    skip: Vec<String>,
    /// hide findings below this level
    #[arg(long, value_enum, default_value_t = Level::Info)]
    min_severity: Level,
    /// repair what can be repaired safely, after copying the originals
    #[arg(long)]
    fix: bool,
    /// show the changes --fix would make, write nothing
    #[arg(long)]
    dry_run: bool,
    /// keep the originals below this folder instead of beside each file
    #[arg(long, value_name = "DIR")]
    backup_dir: Option<PathBuf>,
    /// folder of your GTA V, only for .rpf archives with AES encryption: the key is read from its GTA5.exe and not saved
    #[arg(long)]
    gta: Option<PathBuf>,
    /// list every check with its level, severity and source, and what is not covered
    #[arg(long)]
    list_checks: bool,
}

pub fn run(a: VerifyArgs) -> Result<i32> {
    if a.list_checks {
        list();
        return Ok(out::EXIT_OK);
    }
    let mut opts = Options {
        platform: match a.platform {
            PlatformArg::Sp => Some(Platform::Sp),
            PlatformArg::Fivem => Some(Platform::Fivem),
            PlatformArg::Auto => None,
        },
        only: a.only,
        skip: a.skip,
        min_severity: None,
        siren_limit: a.siren_limit,
        key: None,
    };
    let unknown = opts.unknown_ids();
    if !unknown.is_empty() {
        bail!("no such check: {} (see --list-checks)", unknown.join(", "));
    }
    let min = a.min_severity.severity();
    if let Some(gta) = &a.gta {
        let closed = |e: &v::Entry| matches!(e.body, v::Body::Closed(v::AES_CLOSED));
        if v::Scan::from_paths(&a.paths)?.entries.iter().any(closed) {
            opts.key = Some(crate::rpf_cmd::game_key(gta)?);
        }
    }
    if a.dry_run {
        let (report, plan) = v::plan_fixes(&v::Scan::from_paths_and_key(&a.paths, opts.key.as_ref(), &v::Control::default())?.unwrap_or_default(), &opts);
        out::json(&serde_json::json!({"report": filtered(&report, min), "fix": {"dry_run": true, "plan": plan}}));
        say!("{}", v::text_report(&report, min));
        for f in &plan.files {
            say!("Would change {}", f.file);
            for l in &f.diff {
                say!("  {l}");
            }
        }
        notes(&plan.changes, &plan.refused);
        if plan.files.is_empty() {
            say!("Nothing here can be repaired automatically.");
        }
        return Ok(code(&report));
    }
    if a.fix {
        let (report, done) = v::fix(&a.paths, &opts, &FixOptions { backup_dir: a.backup_dir })?;
        out::json(&serde_json::json!({"report": filtered(&report, min), "fix": {"dry_run": false, "result": done}}));
        say!("{}", v::text_report(&report, min));
        notes(&done.changes, &done.refused);
        for (f, b) in &done.backups {
            say!("Original of {f} kept as {}", b.display());
        }
        say!("{} file(s) changed. The report above shows what is left.", done.written.len());
        return Ok(code(&report));
    }
    let report = v::verify(&a.paths, &opts)?;
    out::json(&filtered(&report, min));
    say!("{}", v::text_report(&report, min));
    if a.gta.is_none() && report.not_read.iter().any(|n| n.reason == v::AES_CLOSED) {
        say!("To read the encrypted archives add --gta <folder of your game>.");
    }
    Ok(code(&report))
}

fn notes(changes: &[String], refused: &[String]) {
    changes.iter().for_each(|c| say!("Change: {c}"));
    refused.iter().for_each(|r| say!("Left alone: {r}"));
}

fn filtered(r: &Report, min: Severity) -> serde_json::Value {
    let mut r = r.clone();
    r.findings.retain(|f| f.severity >= min);
    serde_json::to_value(&r).unwrap_or_default()
}

/// Counts are of all findings, so hiding a level never turns a bad result into a good one.
fn code(r: &Report) -> i32 {
    if r.counts.errors > 0 {
        EXIT_ERRORS
    } else if r.counts.warnings > 0 && out::get().strict {
        out::EXIT_FINDINGS
    } else {
        out::EXIT_OK
    }
}

fn list() {
    out::json(&serde_json::json!({"checks": v::registry(), "not_covered": v::not_built(), "promise": v::PROMISE}));
    let mut level = 0;
    for c in v::registry() {
        if c.level != level {
            level = c.level;
            say!("\nLevel {level}: {}", ["the file itself", "values", "links between files", "emergency add-ons"][level as usize - 1]);
        }
        let platform = match c.platform {
            Platform::Sp => "single player",
            Platform::Fivem => "FiveM",
            Platform::Both => "both",
        };
        say!("  {:<20} {:<8} {:<13} {}{}", c.id, c.severity.label(), platform, c.title, if c.has_fix { " [--fix]" } else { "" });
        say!("  {:<20} {}; {}", "", c.evidence.words(), c.source);
    }
    say!("\n[--fix] = can be repaired when the file leaves no doubt about what was meant; `--fix --dry-run` shows it.");
    say!("\nNot covered:");
    v::not_built().iter().for_each(|n| say!("  {:<20} {}", n.id, n.reason));
}
