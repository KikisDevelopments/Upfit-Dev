//! Finds the files and sorts them into packs. Knows nothing about the checks.
//!
//! A pack is the nearest folder above a file that has a manifest (`fxmanifest.lua`,
//! `__resource.lua`), a `setup2.xml` / `content.xml` pair, or an LML `install.xml`. Files with
//! none of these above them are grouped by folder, with the usual inner folders (`data`,
//! `stream`, `common/data/levels/gta5` ...) taken as part of the pack.
//!
//! A packed archive (`.rpf`) counts as a folder with its name, and so do the archives in it. Only its
//! table is read here; a file in it is read when it is checked.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use upfit_rpf::{Archive, Encryption, Error, KeySource, Kind};

use crate::control::Stage;
use crate::{Control, Platform};

/// Why an archive stayed closed. All of them start the same way.
pub const AES_CLOSED: &str = "packed archives (.rpf) encrypted with AES: not read, Upfit needs the key from your own game for them";
const AES_WRONG: &str = "packed archives (.rpf) encrypted with AES: not read, the key from your game does not open them";
const NG_CLOSED: &str = "packed archives (.rpf) encrypted like the game's own (NG): not read, Upfit cannot open them";
const DAMAGED: &str = "packed archives (.rpf) that are damaged, or no GTA V archives: not read";
const PARTLY: &str = "packed archives (.rpf) that are damaged in part: only the rest was read";
const INSIDE: &str = "packed archives (.rpf) stored compressed or encrypted in another one: not read";
const OWN: &str = "packed archives (.rpf) of the game itself: not read in a folder, give one by itself to check it";

fn closed_because(e: &Error) -> &'static str {
    match e {
        Error::Encrypted(Encryption::Aes) => AES_CLOSED,
        Error::WrongKey => AES_WRONG,
        Error::Encrypted(Encryption::Ng) => NG_CLOSED,
        Error::PackedArchive => INSIDE,
        _ => DAMAGED,
    }
}

/// Has the name of an archive that comes with the game (its copy in a `mods` folder may be open): its files are not the
/// user's, and their ids are the game's.
fn games_own(path: &str) -> bool {
    let p = path.to_lowercase();
    let (dir, name) = p.rsplit_once('/').unwrap_or(("", &p));
    let base = matches!(name, "update.rpf" | "update2.rpf" | "common.rpf") || name.strip_prefix("x64").and_then(|n| n.strip_suffix(".rpf")).is_some_and(|n| n.len() == 1);
    base || dir.rsplit_once("dlcpacks/").is_some_and(|(_, pack)| crate::game::own_pack(pack))
}

/// Files looked at in one run.
pub const MAX_FILES: usize = 500_000;
const MAX_DIR_DEPTH: usize = 40;

/// Folders the fixer keeps originals in; never scanned.
pub const BACKUP_PREFIX: &str = "upfit-backup-";

#[derive(Debug, Clone)]
pub enum Body {
    Disk(PathBuf),
    Mem(Arc<[u8]>),
    /// Only the name is known (it exists, but cannot be read here).
    Name,
    /// A file in an archive (index into its entries): it can be read, but never repaired.
    Packed(Arc<Archive>, usize),
    /// An archive whose files are entries of their own.
    Archive,
    /// An archive that was not opened, and why.
    Closed(&'static str),
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// Display path, `/` separated, starting with the name of the folder that was given.
    pub path: String,
    pub body: Body,
    pub size: u64,
}

impl Entry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
    /// Lower-case extension.
    pub fn ext(&self) -> String {
        self.name().rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackKind {
    FivemResource,
    /// A single-player add-on pack (`dlc.rpf` content, unpacked).
    DlcPack,
    LmlPackage,
    /// Loose files with nothing that says what they belong to.
    Loose,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pack {
    pub name: String,
    /// Folder, as in [`Entry::path`].
    pub path: String,
    pub kind: PackKind,
    pub platform: Platform,
    pub files: usize,
}

/// A file list. Entries may come from disk or from memory.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub entries: Vec<Entry>,
    /// Every path given was a file: links to files that were not given cannot be judged.
    pub files_only: bool,
    /// The file limit was reached.
    pub truncated: bool,
    /// Folders that could not be opened.
    pub unreadable: Vec<String>,
    /// `parked` folders beside an `lml` or `fivem` folder: earlier builds, left out.
    pub parked: Vec<String>,
}

fn base_name(p: &Path) -> String {
    let full = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "files".into())
}

impl Scan {
    /// Add a file held in memory.
    pub fn add(&mut self, path: &str, bytes: impl Into<Arc<[u8]>>) -> &mut Self {
        let b = bytes.into();
        self.entries.push(Entry { path: path.replace('\\', "/"), size: b.len() as u64, body: Body::Mem(b) });
        self
    }
    /// Add a file that is known by name only.
    pub fn add_name(&mut self, path: &str) -> &mut Self {
        self.entries.push(Entry { path: path.replace('\\', "/"), size: 0, body: Body::Name });
        self
    }

    /// Walk files and folders. Links and junctions are not followed.
    pub fn from_paths(paths: &[PathBuf]) -> std::io::Result<Scan> {
        Ok(Self::from_paths_with(paths, &Control::default())?.expect("nobody cancels"))
    }

    /// [`Scan::from_paths`] with progress; `None` = cancelled.
    pub fn from_paths_with(paths: &[PathBuf], ctl: &Control) -> std::io::Result<Option<Scan>> {
        Self::from_paths_and_key(paths, None, ctl)
    }

    /// [`Scan::from_paths_with`]; archives with AES encryption open too when there is a key.
    pub fn from_paths_and_key(paths: &[PathBuf], key: Option<&KeySource>, ctl: &Control) -> std::io::Result<Option<Scan>> {
        let mut s = Scan { files_only: true, ..Default::default() };
        ctl.start(Stage::Finding, 0);
        // two folders of the same name (`a/data`, `b/data`) are shown, repaired and backed up apart
        let mut roots: HashMap<PathBuf, String> = HashMap::new();
        let mut shown: HashSet<String> = HashSet::new();
        let mut root = |dir: &Path| {
            let full = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
            roots
                .entry(full)
                .or_insert_with(|| {
                    let base = base_name(dir);
                    let name = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} ({n})") }).find(|n| !shown.contains(&n.to_lowercase())).unwrap_or_default();
                    shown.insert(name.to_lowercase());
                    name
                })
                .clone()
        };
        for p in paths {
            let md = std::fs::metadata(p).map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", p.display())))?;
            if md.is_dir() {
                s.files_only = false;
                s.walk(p, &root(p), 0, ctl);
            } else {
                let full = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                let dir = full.parent().map(&mut root).unwrap_or_default();
                s.entries.push(Entry { path: format!("{dir}/{}", base_name(p)), size: md.len(), body: Body::Disk(p.clone()) });
            }
        }
        if ctl.cancelled() {
            return Ok(None);
        }
        // the same file given twice (a folder and a file in it) is checked once
        let mut seen = HashSet::new();
        s.entries.retain(|e| match &e.body {
            Body::Disk(p) => seen.insert(p.clone()),
            _ => true,
        });
        if !s.open_archives(paths, key, ctl) {
            return Ok(None);
        }
        s.entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Some(s))
    }

    /// Put the files of every archive into the list. False = cancelled.
    fn open_archives(&mut self, given: &[PathBuf], key: Option<&KeySource>, ctl: &Control) -> bool {
        for i in 0..self.entries.len() {
            let Body::Disk(disk) = &self.entries[i].body else { continue };
            if self.entries[i].ext() != "rpf" {
                continue;
            }
            if !ctl.step() {
                return false;
            }
            if !given.contains(disk) && games_own(&self.entries[i].path) {
                self.entries[i].body = Body::Closed(OWN);
                continue;
            }
            let archive = match key.map_or_else(|| Archive::open(disk), |k| Archive::open_with(disk, k)) {
                Ok(a) => Arc::new(a),
                Err(e) => {
                    self.entries[i].body = Body::Closed(closed_because(&e));
                    continue;
                }
            };
            let closed: HashMap<&str, &'static str> = archive.problems().iter().map(|p| (p.path.as_str(), closed_because(&p.error))).collect();
            self.entries[i].body = if closed.contains_key("") { Body::Closed(PARTLY) } else { Body::Archive };
            self.files_only = false;
            let at = self.entries[i].path.clone();
            for (n, e) in archive.entries().iter().enumerate().filter(|(_, e)| e.is_file()) {
                if self.entries.len() >= MAX_FILES {
                    self.truncated = true;
                    break;
                }
                let body = match e.kind {
                    Kind::Archive => Body::Archive,
                    _ if e.name().to_ascii_lowercase().ends_with(".rpf") => Body::Closed(closed.get(e.path.as_str()).copied().unwrap_or(DAMAGED)),
                    _ => Body::Packed(archive.clone(), n),
                };
                // the names come from the archive and are printed
                let inner: String = e.path.chars().map(|c| if c.is_control() { '_' } else { c }).collect();
                self.entries.push(Entry { path: format!("{at}/{inner}"), size: e.size, body });
            }
        }
        true
    }

    /// Where a file of this scan lies on disk.
    pub fn disk(&self, shown: &str) -> Option<&Path> {
        self.entries.iter().find(|e| e.path == shown).and_then(|e| match &e.body {
            Body::Disk(p) => Some(p.as_path()),
            _ => None,
        })
    }

    fn walk(&mut self, dir: &Path, shown: &str, depth: usize, ctl: &Control) {
        if depth > MAX_DIR_DEPTH {
            self.unreadable.push(shown.to_string());
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            self.unreadable.push(shown.to_string());
            return;
        };
        for e in rd.flatten() {
            if ctl.cancelled() {
                return;
            }
            if self.entries.len() >= MAX_FILES {
                self.truncated = true;
                return;
            }
            let Ok(t) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let path = format!("{shown}/{name}");
            if t.is_symlink() {
                continue;
            }
            if t.is_dir() {
                if name == ".git" || name == "node_modules" || name.starts_with(BACKUP_PREFIX) {
                    continue;
                }
                if name == "parked" && (dir.join("lml").is_dir() || dir.join("fivem").is_dir()) {
                    self.parked.push(path);
                    continue;
                }
                self.walk(&e.path(), &path, depth + 1, ctl);
            } else {
                if !ctl.step() {
                    return;
                }
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                self.entries.push(Entry { path, size, body: Body::Disk(e.path()) });
            }
        }
    }

    /// Packs, and the pack index of every entry.
    pub fn packs(&self) -> (Vec<Pack>, Vec<usize>) {
        let mut marks: HashMap<&str, PackKind> = HashMap::new();
        for e in &self.entries {
            let Some((dir, name)) = e.path.rsplit_once('/') else { continue };
            let k = match name.to_ascii_lowercase().as_str() {
                "fxmanifest.lua" | "__resource.lua" => PackKind::FivemResource,
                "setup2.xml" | "content.xml" => PackKind::DlcPack,
                "install.xml" => PackKind::LmlPackage,
                _ => continue,
            };
            let m = marks.entry(dir).or_insert(k);
            if k == PackKind::FivemResource || (k == PackKind::DlcPack && *m == PackKind::LmlPackage) {
                *m = k;
            }
        }
        let mut packs: Vec<Pack> = Vec::new();
        let mut by_dir: HashMap<String, usize> = HashMap::new();
        let mut of = Vec::with_capacity(self.entries.len());
        for e in &self.entries {
            // an archive is a folder of its own pack, not a file in the folder it lies in
            let dir = if matches!(e.body, Body::Archive) { e.path.as_str() } else { e.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("") };
            let mut d = dir;
            let (root, kind) = loop {
                if let Some(k) = marks.get(d) {
                    break (d, *k);
                }
                match d.rsplit_once('/') {
                    Some((up, _)) => d = up,
                    None => break (loose_root(dir), PackKind::Loose),
                }
            };
            let i = *by_dir.entry(root.to_string()).or_insert_with(|| {
                packs.push(Pack { name: pack_name(root), path: root.to_string(), kind, platform: platform_of(kind, root), files: 0 });
                packs.len() - 1
            });
            packs[i].files += 1;
            of.push(i);
        }
        (packs, of)
    }
}

/// Inner folders of an unpacked pack that say nothing about which pack it is.
const INNER: &[&str] = &["data", "meta", "metas", "stream", "common", "levels", "gta5", "ai", "x64", "audio", "sfx", "config", "vehicles.rpf", "vehiclemods"];

fn loose_root(dir: &str) -> &str {
    let mut d = dir;
    while let Some((up, last)) = d.rsplit_once('/') {
        if !INNER.contains(&last.to_ascii_lowercase().as_str()) {
            break;
        }
        d = up;
    }
    d
}

/// `dlcpacks/mycar/dlc.rpf` -> `mycar`.
fn pack_name(root: &str) -> String {
    let mut parts = root.rsplit('/');
    let last = parts.next().unwrap_or("");
    if last.eq_ignore_ascii_case("dlc.rpf") || last.eq_ignore_ascii_case("dlc") {
        if let Some(up) = parts.next() {
            return up.to_string();
        }
    }
    last.to_string()
}

fn platform_of(kind: PackKind, root: &str) -> Platform {
    match kind {
        PackKind::FivemResource => Platform::Fivem,
        PackKind::DlcPack | PackKind::LmlPackage => Platform::Sp,
        PackKind::Loose => {
            let r = format!("/{}/", root.to_ascii_lowercase());
            if ["/lspdfr/", "/plugins/", "/dlcpacks/", "/lml/", "/update.rpf/", "/els/"].iter().any(|s| r.contains(s)) {
                Platform::Sp
            } else {
                Platform::Both
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_packs() {
        let mut s = Scan::default();
        for p in [
            "r/[cars]/a/fxmanifest.lua",
            "r/[cars]/a/data/vehicles.meta",
            "r/[cars]/a/stream/a.yft",
            "r/dlcpacks/b/dlc.rpf/setup2.xml",
            "r/dlcpacks/b/dlc.rpf/content.xml",
            "r/dlcpacks/b/dlc.rpf/common/data/carcols.meta",
            "r/loose/data/vehicles.meta",
            "r/loose/stream/c.yft",
            "r/plugins/DLS/x.xml",
        ] {
            s.add_name(p);
        }
        let (p, of) = s.packs();
        assert_eq!(p.iter().map(|p| (p.name.as_str(), p.files)).collect::<Vec<_>>(), [("a", 3), ("b", 3), ("loose", 2), ("DLS", 1)]);
        assert_eq!(p.iter().map(|p| p.platform).collect::<Vec<_>>(), [Platform::Fivem, Platform::Sp, Platform::Both, Platform::Sp]);
        assert_eq!(of, [0, 0, 0, 1, 1, 1, 2, 2, 3]);
    }
}
