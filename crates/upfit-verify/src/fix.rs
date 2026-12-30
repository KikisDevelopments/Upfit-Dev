//! Repairs. Only findings that carry an [`Action`] can be fixed: the action says exactly which
//! bytes change, so a file without a finding is never touched and everything else in a changed
//! file stays byte for byte as it was (encoding, line ends and comments included).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::checks::{self, At, Ctx};
use crate::game;
use crate::scan::BACKUP_PREFIX;
use crate::text::encode;
use crate::{Body, Control, FileKind, Finding, Options, Platform, Report, Scan};

/// Replace the text from `start` to `end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Edit {
    pub start: u32,
    pub end: u32,
    pub new: String,
}

/// Give a setting a free id, in every file of its pack that uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Renumber {
    pub at: At,
    pub id: u32,
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// Edits in one file (index into the run's file list).
    Edits(usize, Vec<Edit>),
    Siren(Renumber),
    Light(Renumber),
    Kit(Renumber),
}

/// One changed file.
#[derive(Debug, Clone, Serialize)]
pub struct FileFix {
    pub file: String,
    #[serde(skip)]
    pub disk: Option<PathBuf>,
    #[serde(skip)]
    pub old: Vec<u8>,
    #[serde(skip)]
    pub new: Vec<u8>,
    /// Changed lines: `-` old, `+` new, with line numbers.
    pub diff: Vec<String>,
}

/// What a fix run would change.
#[derive(Debug, Clone, Default, Serialize)]
pub struct FixPlan {
    pub files: Vec<FileFix>,
    /// Plain words, one line per change.
    pub changes: Vec<String>,
    /// Fixable findings that were left alone, and why.
    pub refused: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FixOptions {
    /// Keep the originals here instead of in a dated folder beside each file.
    pub backup_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FixResult {
    /// Files written.
    pub written: Vec<String>,
    /// (changed file, copy of the original).
    pub backups: Vec<(String, PathBuf)>,
    pub changes: Vec<String>,
    pub refused: Vec<String>,
    /// What [`undo_fixes`] needs, one per file written.
    #[serde(skip)]
    pub saved: Vec<Saved>,
}

/// A repaired file and its original.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub file: String,
    pub disk: PathBuf,
    pub copy: PathBuf,
    /// The original, and what the repair wrote.
    old: Vec<u8>,
    new: Vec<u8>,
}

fn setting(c: &Ctx, a: &Action) -> Option<(At, u32, &'static str, Option<&'static str>)> {
    match a {
        Action::Siren(r) => Some((r.at, r.id, "siren id", Some("sirenSettings"))),
        Action::Light(r) => Some((r.at, r.id, "light id", Some("lightSettings"))),
        Action::Kit(r) => Some((r.at, r.id, "mod kit id", None)),
        Action::Edits(..) => None,
    }
    .filter(|(a, ..)| c.files[a.file].doc.is_some())
}

/// Hands out ids that neither the game nor any scanned file uses.
struct Free {
    sirens: HashSet<u32>,
    lights: HashSet<u32>,
    kits: HashSet<u32>,
}

impl Free {
    fn new(c: &Ctx) -> Free {
        let ids = |s: &[checks::Setting], m: u32| s.iter().filter_map(|s| s.id).map(|i| i % m).collect::<HashSet<u32>>();
        let mut f = Free { sirens: ids(&c.ix.sirens, 256), lights: ids(&c.ix.lights, 256), kits: ids(&c.ix.kits, u32::MAX) };
        f.sirens.extend(game::SIRENS.keys());
        f.sirens.extend(c.ix.variations.iter().filter_map(|v| v.siren).map(|i| i % 256));
        f.sirens.extend([0, 255]);
        f.lights.extend(game::LIGHTS.keys());
        f.lights.extend(c.ix.variations.iter().filter_map(|v| v.light));
        f.lights.extend([0, 255]);
        f.kits.extend(game::KITS.keys());
        f
    }
    fn take(&mut self, a: &Action, fivem: bool) -> Option<u32> {
        let (used, mut order): (_, Box<dyn Iterator<Item = u32>>) = match a {
            Action::Siren(_) => (&mut self.sirens, Box::new((128..=254).chain(21..=127))),
            Action::Light(_) => (&mut self.lights, Box::new((218..=254).chain(1..=217))),
            // 1000 to 1023 fits single player and FiveM; then the gaps below; then FiveM only
            _ => (&mut self.kits, if fivem { Box::new((1000..=65534).chain(1..=999)) } else { Box::new((1000..1024).chain(1..=999)) }),
        };
        let id = order.find(|i| !used.contains(i))?;
        used.insert(id);
        Some(id)
    }
}

/// Work out the changes for the fixable findings of a run with these options.
pub fn plan_fixes(scan: &Scan, opts: &Options) -> (Report, FixPlan) {
    plan_fixes_with(scan, opts, |_| true, &Control::default()).expect("nobody cancels")
}

/// [`plan_fixes`] for the findings `pick` accepts only: `|f| f.same(&one)` repairs one finding.
/// `None` = cancelled.
pub fn plan_fixes_with(scan: &Scan, opts: &Options, pick: impl Fn(&Finding) -> bool, ctl: &Control) -> Option<(Report, FixPlan)> {
    let (report, c) = checks::run(scan, opts, ctl)?;
    let mut plan = FixPlan::default();
    let mut edits: BTreeMap<usize, Vec<Edit>> = BTreeMap::new();
    let mut free = Free::new(&c);
    let mut done: Vec<At> = Vec::new();
    let mut moved: BTreeSet<(usize, &'static str, u32)> = BTreeSet::new();
    for f in c.out.iter().filter(|f| pick(f)) {
        let Some(a) = &f.action else { continue };
        let place = format!("{} line {}", f.file, f.line);
        if let Action::Edits(i, e) = a {
            if !c.doc(*i).tree_ok() {
                plan.refused.push(format!("{place}: the file has a broken tag; repair that first ({}).", f.check));
                continue;
            }
            edits.entry(*i).or_default().extend(e.iter().cloned());
            plan.changes.push(format!("{place}: {} ({})", f.hint, f.check));
            continue;
        }
        let Some((at, id, what, user)) = setting(&c, a) else { continue };
        if done.contains(&at) {
            continue; // clashes with the game and with a pack: one new id settles both
        }
        let pack = c.files[at.file].pack;
        let users: Vec<At> = match user {
            Some(u) => c.ix.variations.iter().filter(|v| c.files[v.at.file].pack == pack && (if u == "sirenSettings" { v.siren } else { v.light }) == Some(id)).map(|v| v.at).collect(),
            None => Vec::new(),
        };
        let same = |s: &checks::Setting| c.files[s.at.file].pack == pack && s.id == Some(id);
        let twice = user.is_some() && (if what == "siren id" { &c.ix.sirens } else { &c.ix.lights }).iter().filter(|s| same(s)).count() > 1;
        // a car in another pack that relies on this setting would lose it (with one of the
        // game's ids it relies on the game's setting, not on this one)
        let elsewhere = user.is_some()
            && !(if what == "siren id" { &game::SIRENS } else { &game::LIGHTS }).contains_key(&id)
            && c.ix.variations.iter().any(|v| {
                let p = c.files[v.at.file].pack;
                let uses = (if what == "siren id" { v.siren } else { v.light }) == Some(id);
                let own = |s: &checks::Setting| c.files[s.at.file].pack == p && s.id == Some(id);
                p != pack && uses && !(if what == "siren id" { &c.ix.sirens } else { &c.ix.lights }).iter().any(own)
            });
        let unread = c.files.iter().any(|l| l.pack == pack && matches!(l.kind, FileKind::Carcols | FileKind::Carvariations) && l.doc.as_ref().is_some_and(|d| !d.tree_ok()));
        let packed = users.iter().any(|u| matches!(c.scan.entries[c.files[u.file].entry].body, Body::Packed(..)));
        let reason = if packed {
            Some("a car inside a packed archive uses this setting, and Upfit does not write into archives")
        } else if unread {
            Some("a carcols or carvariations file of the pack has a broken tag; repair that first")
        } else if twice {
            Some("the pack defines this id more than once, so it is not clear which car wants which")
        } else if elsewhere {
            Some("a car in another scanned pack uses this setting too")
        } else {
            None
        };
        if let Some(r) = reason {
            plan.refused.push(format!("{place}: {r} ({}).", f.check));
            continue;
        }
        let Some(new) = free.take(a, c.packs[pack].platform == Platform::Fivem) else {
            plan.refused.push(format!("{place}: no free {what} is left ({}).", f.check));
            continue;
        };
        done.push(at);
        let mut set = |file: usize, node, key: &str| {
            if let Some(s) = c.doc(file).child(node, key).and_then(|e| c.doc(file).attr_span(e, "value")) {
                edits.entry(file).or_default().push(Edit { start: s.start, end: s.end, new: new.to_string() });
            }
        };
        set(at.file, at.node, "id");
        for u in &users {
            set(u.file, u.node, user.unwrap_or_default());
        }
        moved.insert((pack, what, id));
        let who = match users.len() {
            0 => String::new(),
            n => format!(", also for {} in carvariations", checks::plural(n, "car", "cars")),
        };
        plan.changes.push(format!("{place}: {what} {id} becomes {new}{who} ({})", f.check));
    }
    for (i, mut e) in edits {
        let l = &c.files[i];
        let d = c.doc(i);
        e.sort_by_key(|e| (e.start, e.end));
        e.dedup();
        let mut new = String::with_capacity(d.src.len() + 64);
        let mut pos = 0usize;
        for x in &e {
            if (x.start as usize) < pos {
                continue; // the next pass sees the changed file and takes care of it
            }
            new.push_str(&d.src[pos..x.start as usize]);
            new.push_str(&x.new);
            pos = x.end as usize;
        }
        new.push_str(&d.src[pos..]);
        let (Some(old), Some(bytes)) = (encode(&d.src, &l.enc), encode(&new, &l.enc)) else {
            plan.refused.push(format!("{}: its text encoding is damaged, so it is not rewritten.", l.path));
            continue;
        };
        let disk = match &c.scan.entries[l.entry].body {
            Body::Disk(p) => Some(p.clone()),
            _ => None,
        };
        plan.files.push(FileFix { file: l.path.clone(), disk, diff: diff(&d.src, &new), old, new: bytes });
    }
    drop(c);
    Some((report, plan))
}

/// Changed lines (common head and tail left out per block).
fn diff(old: &str, new: &str) -> Vec<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        // the nearest place where both run on together again
        let near = (1..200usize).find_map(|s| (0..=s).map(|k| (k, s - k)).find(|(x, y)| (i + x == a.len() && j + y == b.len()) || (i + x < a.len() && j + y < b.len() && a[i + x] == b[j + y] && !a[i + x].trim().is_empty())));
        let (x, y) = near.unwrap_or((a.len() - i, b.len() - j));
        a[i..i + x].iter().enumerate().for_each(|(k, l)| out.push(format!("-{:>5} {l}", i + k + 1)));
        b[j..j + y].iter().enumerate().for_each(|(k, l)| out.push(format!("+{:>5} {l}", j + k + 1)));
        i += x;
        j += y;
        if out.len() > 400 {
            out.push("... more changes".into());
            break;
        }
    }
    out
}

/// `20261222-231500` (UTC).
fn stamp() -> String {
    let s = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, t) = ((s / 86400) as i64, s % 86400);
    // civil date from days since 1970 (Howard Hinnant's public-domain algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", t / 3600, t / 60 % 60, t % 60)
}

fn new_dir(base: &Path) -> std::io::Result<PathBuf> {
    let name = format!("{BACKUP_PREFIX}{}", stamp());
    std::fs::create_dir_all(base)?;
    for n in 0..1000 {
        let d = base.join(if n == 0 { name.clone() } else { format!("{name}-{n}") });
        match std::fs::create_dir(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("could not make a new backup folder"))
}

fn copy_checked(from: &Path, to: &Path, want: &[u8]) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(to)?.write_all(want)?;
    if std::fs::read(to)? != want || std::fs::read(from)? != want {
        return Err(std::io::Error::other(format!("{}: the copy differs or the file changed meanwhile; nothing was written", from.display())));
    }
    Ok(())
}

/// Write a plan: copy every original first (checked byte for byte), then swap the new file in.
/// The copies end in `.bak`, so no manifest pattern or game loader picks them up. `kept` holds
/// the files whose original an earlier pass already saved.
pub fn apply_fixes(plan: &FixPlan, o: &FixOptions, result: &mut FixResult) -> std::io::Result<()> {
    let todo: Vec<(&FileFix, &PathBuf)> = plan.files.iter().filter(|f| f.old != f.new).filter_map(|f| f.disk.as_ref().map(|d| (f, d))).collect();
    let mut dirs: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    for (_, disk) in &todo {
        refuse_link(disk)?; // before the first copy is made
    }
    for (f, disk) in &todo {
        // an earlier pass already kept this file's original
        if result.saved.iter().any(|s| s.disk == **disk) {
            continue;
        }
        let base = o.backup_dir.clone().unwrap_or_else(|| disk.parent().map(Path::to_path_buf).unwrap_or_default());
        let dir = match dirs.get(&base) {
            Some(d) => d.clone(),
            None => {
                let d = new_dir(&base)?;
                dirs.insert(base, d.clone());
                d
            }
        };
        let to = if o.backup_dir.is_some() {
            // keep the folders apart: two packs both have a carcols.meta. Scan paths never hold
            // `..`, a drive or a root (they are built from folder entries).
            let rel: PathBuf = f.file.split('/').filter(|p| !matches!(*p, "" | "." | "..") && !p.contains(':')).collect();
            dir.join(rel)
        } else {
            dir.join(disk.file_name().unwrap_or_default())
        };
        let to = to.with_file_name(format!("{}.bak", to.file_name().unwrap_or_default().to_string_lossy()));
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p)?;
        }
        copy_checked(disk, &to, &f.old)?;
        result.backups.push((f.file.clone(), to.clone()));
        result.saved.push(Saved { file: f.file.clone(), disk: disk.to_path_buf(), copy: to, old: f.old.clone(), new: f.old.clone() });
    }
    for (f, disk) in &todo {
        swap_in(disk, &f.new)?;
        if let Some(s) = result.saved.iter_mut().find(|s| s.disk == **disk) {
            s.new = f.new.clone();
        }
        if !result.written.contains(&f.file) {
            result.written.push(f.file.clone());
        }
    }
    result.changes.extend(plan.changes.iter().cloned());
    Ok(())
}

/// Write beside the file, then put it in its place: a full disk leaves the old file whole. The file
/// beside it is always a new one: a file, or a hard link, that already has the name is not touched.
fn swap_in(disk: &Path, bytes: &[u8]) -> std::io::Result<()> {
    refuse_link(disk)?;
    let name = disk.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for n in 0..1000 {
        let tmp = disk.with_file_name(if n == 0 { format!("{name}.upfit-new") } else { format!("{name}.upfit-new{n}") });
        let mut f = match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let r = f.write_all(bytes).and_then(|_| f.sync_all());
        drop(f);
        return r.and_then(|_| std::fs::rename(&tmp, disk)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        });
    }
    Err(std::io::Error::other(format!("{}: no free name for the new file beside it", disk.display())))
}

/// The scan skips links, so one at this place was put there since, or was named by the user: writing
/// would replace the link, not the file it leads to.
fn refuse_link(disk: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(disk).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(std::io::Error::other(format!("{} is a link: repair the file it leads to instead", disk.display())));
    }
    Ok(())
}

/// What [`undo_fixes`] did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UndoResult {
    /// Files that are the original again.
    pub restored: Vec<String>,
    /// Files left alone, and why.
    pub refused: Vec<String>,
    #[serde(skip)]
    done: Vec<PathBuf>,
}

impl UndoResult {
    pub fn is_restored(&self, s: &Saved) -> bool {
        self.done.contains(&s.disk)
    }
}

/// Put the originals back from their copies. A file that somebody changed after the repair, or whose
/// copy is not the original any more, is left alone. The copies stay where they are.
pub fn undo_fixes(saved: &[Saved]) -> UndoResult {
    let mut r = UndoResult::default();
    for s in saved {
        let copy = match std::fs::read(&s.copy) {
            Ok(b) if b == s.old => b,
            Ok(_) => {
                r.refused.push(format!("{}: the copy {} was changed, it is not the original any more.", s.file, s.copy.display()));
                continue;
            }
            Err(e) => {
                r.refused.push(format!("{}: the copy {} cannot be read ({e}).", s.file, s.copy.display()));
                continue;
            }
        };
        match std::fs::read(&s.disk) {
            Ok(b) if b == s.new || b == s.old => {}
            Ok(_) => {
                r.refused.push(format!("{}: it was changed after the repair. The original is {}.", s.file, s.copy.display()));
                continue;
            }
            // deleted meanwhile: bringing it back loses nothing
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                r.refused.push(format!("{}: it cannot be read ({e}).", s.file));
                continue;
            }
        }
        match swap_in(&s.disk, &copy) {
            Ok(()) => {
                r.restored.push(s.file.clone());
                r.done.push(s.disk.clone());
            }
            Err(e) => r.refused.push(format!("{}: it cannot be written ({e}). The original is {}.", s.file, s.copy.display())),
        }
    }
    r
}

/// Check, fix, and check again until nothing fixable is left (at most four passes).
/// Returns the report of the final state.
pub fn fix(paths: &[PathBuf], opts: &Options, o: &FixOptions) -> std::io::Result<(Report, FixResult)> {
    let mut result = FixResult::default();
    for _ in 0..4 {
        let (report, plan) = plan_fixes(&Scan::from_paths_and_key(paths, opts.key.as_ref(), &Control::default())?.expect("nobody cancels"), opts);
        result.refused = plan.refused.clone();
        if plan.files.is_empty() {
            return Ok((report, result));
        }
        apply_fixes(&plan, o, &mut result)?;
    }
    Ok((crate::verify(paths, opts)?, result))
}
