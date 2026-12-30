//! Game-side integration: "Install to game" (one Upfit test package in
//! `lml/` at a time, earlier Upfit test packages parked, `mods.xml` registration,
//! uninstall + restore, list of what is installed), "Launch game" (RAGEPluginHook or
//! Steam), the log verdict (OpenIV.log `openBulk` tail of our files, RPH log crash lines,
//! crash-dialog window titles) and the optional, off-by-default auto-spawn through
//! `tools/gta_run_test.sh` (Simple Trainer).
//!
//! Every action has a dry-run form that returns the steps instead of doing them. Nothing
//! is ever deleted: replaced/uninstalled folders are moved to the park directory, and
//! the install state (what was parked by which install) lets Uninstall restore them.

use std::path::{Path, PathBuf};
use std::process::Command;

use upfit_library::safe_path::{contained_join, safe_file_name};
use upfit_meta::xml::{Document, Element, Node};

pub use crate::user_dir::*;

pub const STATE_FILE: &str = "upfit_install_state.json";
pub const GTA_STEAM_APPID: u32 = 271590;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GameSettings {
    pub gta_dir: PathBuf,
    /// RAGEPluginHook.exe (default `<gta>/RAGEPluginHook.exe`); None/missing = Steam launch.
    pub rph_exe: Option<PathBuf>,
    /// Where replaced/uninstalled packages go (never inside lml/).
    pub park_dir: PathBuf,
    pub spawn_name: String,
}

impl GameSettings {
    pub fn lml(&self) -> PathBuf {
        self.gta_dir.join("lml")
    }
    pub fn rph(&self) -> PathBuf {
        self.rph_exe.clone().unwrap_or_else(|| self.gta_dir.join("RAGEPluginHook.exe"))
    }

    /// `%LOCALAPPDATA%/upfit/game_settings.json` (shared by the app and the CLI).
    pub fn path() -> PathBuf {
        config_dir().join("game_settings.json")
    }

    /// Saved settings, else detected defaults (GTA from Steam, park dir under the Upfit
    /// config dir, spawn name empty).
    pub fn load_or_detect() -> GameSettings {
        if let Some(s) = std::fs::read_to_string(Self::path()).ok().and_then(|t| serde_json::from_str::<GameSettings>(&t).ok()) {
            return s;
        }
        GameSettings { gta_dir: detect_gta_dir().unwrap_or_default(), rph_exe: None, park_dir: config_dir().join("parked"), spawn_name: String::new() }
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(config_dir())?;
        std::fs::write(Self::path(), serde_json::to_string_pretty(self).unwrap())
    }
}

// ------------------------------------------------------------------ detection --

/// Steam library roots from `libraryfolders.vdf` (`"path"  "D:\\SteamLibrary"` lines).
pub fn steam_libraries(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| {
            let t = l.trim();
            let rest = t.strip_prefix("\"path\"")?;
            let v = rest.trim().trim_matches('"');
            Some(PathBuf::from(v.replace("\\\\", "\\")))
        })
        .collect()
}

/// A Windows tool whose output is read. The app has no console, so without the flag each call opens a console window of
/// its own: it flashes and takes a moment (reg.exe: 0.2 s, and 0.015 s without), all of it on the window thread.
fn tool(name: &str) -> Command {
    let mut c = Command::new(name);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    c
}

fn steam_roots() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Ok(o) = tool("reg").args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"]).output() {
        let s = String::from_utf8_lossy(&o.stdout).to_string();
        if let Some(l) = s.lines().find(|l| l.contains("SteamPath")) {
            if let Some(p) = l.split("REG_SZ").nth(1) {
                v.push(PathBuf::from(p.trim()));
            }
        }
    }
    for e in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(p) = std::env::var_os(e) {
            v.push(PathBuf::from(p).join("Steam"));
        }
    }
    v.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    v
}

/// GTA V folder: Steam libraries (libraryfolders.vdf), then common Rockstar/Epic paths.
pub fn detect_gta_dir() -> Option<PathBuf> {
    let mut cands = vec![];
    for root in steam_roots() {
        if let Ok(t) = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
            for lib in steam_libraries(&t) {
                cands.push(lib.join("steamapps").join("common").join("Grand Theft Auto V"));
            }
        }
        cands.push(root.join("steamapps").join("common").join("Grand Theft Auto V"));
    }
    cands.push(PathBuf::from(r"C:\Program Files\Rockstar Games\Grand Theft Auto V"));
    cands.push(PathBuf::from(r"C:\Program Files\Epic Games\GTAV"));
    cands.into_iter().find(|c| c.join("GTA5.exe").is_file())
}

// --------------------------------------------------------------------- mods.xml --

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledMod {
    pub folder: String,
    pub name: String,
    pub enabled: bool,
    pub in_mods_xml: bool,
    pub exists: bool,
    /// Has the Upfit marker (an Upfit test package).
    pub upfit: bool,
}

fn mods_xml_path(s: &GameSettings) -> PathBuf {
    s.lml().join("mods.xml")
}

fn read_mods_xml(s: &GameSettings) -> Option<Document> {
    let b = std::fs::read(mods_xml_path(s)).ok()?;
    Document::parse_bytes(&b).ok()
}

fn mods_list(d: &Document) -> Vec<&Element> {
    d.root().child("Mods").map(|m| m.children_named("Mod").collect()).unwrap_or_default()
}

fn skip_folder(n: &str) -> bool {
    n == "downloader" || n.starts_with("_MODS") || n.starts_with('.')
}

/// Everything in `lml/` and `mods.xml`. A folder name in `mods.xml` that is not one plain name
/// (`..`, a path, an empty text = `lml/` itself) counts as missing, so nothing is ever moved on
/// its word.
pub fn installed(s: &GameSettings) -> Vec<InstalledMod> {
    let mut out: Vec<InstalledMod> = vec![];
    if let Some(d) = read_mods_xml(s) {
        for m in mods_list(&d) {
            let folder = m.attr("folder").unwrap_or("").to_string();
            let dir = safe_file_name(&folder).ok().map(|f| s.lml().join(f)).filter(|d| d.is_dir());
            out.push(InstalledMod {
                name: m.child("Name").map(|e| e.text_trim()).unwrap_or_default(),
                enabled: m.child("Enabled").map(|e| e.text_trim() == "true").unwrap_or(true),
                in_mods_xml: true,
                exists: dir.is_some(),
                upfit: dir.is_some_and(|d| d.join(MARKER).is_file()),
                folder,
            });
        }
    }
    if let Ok(rd) = std::fs::read_dir(s.lml()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !e.path().is_dir() || skip_folder(&n) || out.iter().any(|m| m.exists && m.folder.eq_ignore_ascii_case(&n)) {
                continue;
            }
            out.push(InstalledMod { upfit: e.path().join(MARKER).is_file(), folder: n, name: String::new(), enabled: true, in_mods_xml: false, exists: true });
        }
    }
    out
}

/// Remove the `<Mod folder=...>` entry; returns its XML (for restore).
fn mods_remove(d: &mut Document, folder: &str) -> Option<String> {
    let mods = d.root_mut().child_mut("Mods")?;
    let i = mods.children.iter().position(|n| matches!(n, Node::Element(e) if e.name == "Mod" && e.attr("folder").map(|f| f.eq_ignore_ascii_case(folder)) == Some(true)))?;
    let Node::Element(e) = mods.children.remove(i) else { unreachable!() };
    if i > 0 && matches!(&mods.children[i - 1], Node::Text(t) if t.trim().is_empty()) {
        mods.children.remove(i - 1);
    }
    Some(e.to_xml())
}

/// Add (or enable) `<Mod folder=...>`.
fn mods_add(d: &mut Document, folder: &str, name: &str, raw: Option<&str>) {
    let nl = d.newline();
    let root = d.root_mut();
    if root.child("Mods").is_none() {
        root.insert_element_after(None, Element::empty("Mods"), nl);
    }
    let mods = root.child_mut("Mods").unwrap();
    if let Some(m) = mods.elements_mut().find(|e| e.name == "Mod" && e.attr("folder").map(|f| f.eq_ignore_ascii_case(folder)) == Some(true)) {
        if let Some(en) = m.child_mut("Enabled") {
            en.set_text("true");
        }
        return;
    }
    let el = match raw.and_then(|r| Document::parse(r).ok()) {
        Some(doc) => doc.root().clone(),
        None => {
            let mut m = Element::new("Mod");
            m.set_attr("folder", folder);
            let ind = mods.child_indent().unwrap_or_else(|| "    ".into());
            m.set_element_children(
                vec![Element::with_text("Name", name), Element::with_text("Enabled", "true"), Element::with_text("Overwrite", "false"), Element::empty("DisabledGroups")],
                &ind,
                &format!("{ind}  "),
                nl,
            );
            m
        }
    };
    if mods.self_closing || mods.children.is_empty() {
        let own = "  ".to_string();
        mods.set_element_children(vec![el], &own, "    ", nl);
    } else {
        mods.insert_element_after(None, el, nl);
    }
}

fn empty_mods_xml() -> String {
    "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ModsManager>\r\n  <Mods />\r\n</ModsManager>".into()
}

// ------------------------------------------------------------------ install state --

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ParkedEntry {
    pub folder: String,
    pub parked_to: PathBuf,
    /// The `<Mod>` XML removed from mods.xml (re-added on restore).
    pub mods_xml_entry: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InstallState {
    pub installed: Option<String>,
    pub source: Option<PathBuf>,
    pub at: String,
    pub parked: Vec<ParkedEntry>,
}

pub fn load_state(s: &GameSettings) -> InstallState {
    std::fs::read_to_string(s.park_dir.join(STATE_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_state(s: &GameSettings, st: &InstallState) -> std::io::Result<()> {
    std::fs::create_dir_all(&s.park_dir)?;
    std::fs::write(s.park_dir.join(STATE_FILE), serde_json::to_string_pretty(st).unwrap())
}

fn stamp() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<u64> {
    std::fs::create_dir_all(dst)?;
    let mut n = 0;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let p = e.path();
        // a link would copy files from outside the package into the game
        if e.file_type()?.is_symlink() {
            return Err(std::io::Error::other(format!("{} is a link: a package holds plain files and folders only", p.display())));
        }
        if p.is_dir() {
            n += copy_dir(&p, &dst.join(e.file_name()))?;
        } else {
            n += std::fs::copy(&p, dst.join(e.file_name()))?;
        }
    }
    Ok(n)
}

/// Is a process with this image name running (`tasklist`)?
pub fn process_running(image: &str) -> bool {
    tool("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {image}"), "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(&image.to_ascii_lowercase()))
        .unwrap_or(false)
}

#[derive(Debug, Clone, Default)]
pub struct ActionReport {
    /// Steps done (or, in a dry run, that would be done).
    pub steps: Vec<String>,
    pub warnings: Vec<String>,
    pub dry_run: bool,
}

/// Install `pkg_dir` (an LML package folder) into `<gta>/lml/<folder>`:
/// earlier Upfit test packages (marker) are parked (+ their mods.xml entries removed and
/// remembered); `park_others` parks every other package too (the one-add-on-per-launch
/// rule for crash tests); a stale copy of the same folder is parked; the new
/// copy is registered in mods.xml. `game_running` refuses (files are locked while the
/// game streams them) unless dry-run.
pub fn install(s: &GameSettings, pkg_dir: &Path, park_others: bool, dry_run: bool) -> Result<ActionReport, String> {
    let mut rep = ActionReport { dry_run, ..Default::default() };
    let lml = s.lml();
    if !s.gta_dir.join("GTA5.exe").is_file() && !dry_run {
        return Err(format!("{} has no GTA5.exe (set the GTA path)", s.gta_dir.display()));
    }
    if !pkg_dir.join("install.xml").is_file() {
        return Err(format!("{} is not an LML package (no install.xml)", pkg_dir.display()));
    }
    if !dry_run && process_running("GTA5.exe") {
        return Err("GTA V is running. Close it first, or press \"Force the game to close\".".into());
    }
    let folder = pkg_dir.file_name().map(|n| n.to_string_lossy().to_string()).ok_or("bad package path")?;
    let target = contained_join(&lml, &folder).map_err(|e| format!("package folder name: {e}"))?;
    if skip_folder(&folder) {
        return Err(format!("package folder name: {folder} belongs to Lenny's Mod Loader"));
    }
    let title = std::fs::read_to_string(pkg_dir.join("install.xml"))
        .ok()
        .and_then(|t| Document::parse(&t).ok())
        .and_then(|d| d.root().child("Name").map(|e| e.text_trim()))
        .unwrap_or_else(|| folder.clone());
    let mut doc = read_mods_xml(s);
    if doc.is_none() {
        rep.steps.push(format!("create {}", mods_xml_path(s).display()));
        doc = Some(Document::parse(&empty_mods_xml()).unwrap());
    }
    let mut doc = doc.unwrap();
    let mut st = load_state(s);
    let mut new_parked = vec![];
    // the car Upfit installed last, if this is another one; other packages with our marker were put
    // there by hand
    let mut previous = None;
    let mut by_hand = vec![];
    let ts = stamp();
    refuse_links(pkg_dir)?;
    let mut parked_now: Vec<String> = vec![];
    for m in installed(s) {
        // a folder can stand in mods.xml twice; the mod loader's own folders are never packages
        if !m.exists || skip_folder(&m.folder.to_ascii_lowercase()) || parked_now.contains(&m.folder.to_ascii_lowercase()) {
            continue;
        }
        let same = m.folder.eq_ignore_ascii_case(&folder);
        if !(same || m.upfit || park_others) {
            continue;
        }
        parked_now.push(m.folder.to_ascii_lowercase());
        let to = free_path(s.park_dir.join(format!("{}_{ts}", m.folder)));
        let why = if same { "older copy of this package" } else if m.upfit { "earlier Upfit test package" } else { "other package (one add-on per test launch)" };
        rep.steps.push(format!("move out lml/{} -> {} ({why})", m.folder, to.display()));
        let entry = if same { None } else { mods_remove(&mut doc, &m.folder) };
        if !dry_run {
            std::fs::create_dir_all(&s.park_dir).map_err(|e| e.to_string())?;
            std::fs::rename(lml.join(&m.folder), &to).map_err(|e| format!("could not move {} out: {e}", m.folder))?;
        }
        if m.upfit && !same {
            let now = if dry_run { lml.join(&m.folder) } else { to.clone() };
            if st.installed.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(&m.folder)) {
                previous = Some(now);
            } else {
                by_hand.push((m.folder.clone(), now));
            }
        }
        // a chain of Upfit installs restores what was there before the first one, not the
        // intermediate Upfit test packages
        if !same && !(m.upfit && st.installed.is_some()) {
            new_parked.push(ParkedEntry { folder: m.folder.clone(), parked_to: to, mods_xml_entry: entry });
        }
    }
    rep.steps.push(format!("copy {} -> {}", pkg_dir.display(), target.display()));
    mods_add(&mut doc, &folder, &title, None);
    rep.steps.push(format!("mods.xml: register <Mod folder=\"{folder}\"> enabled"));
    if !dry_run {
        let n = copy_dir(pkg_dir, &target).map_err(|e| format!("copy: {e}"))?;
        rep.steps.push(format!("copied {n} bytes"));
        std::fs::write(mods_xml_path(s), doc.to_string()).map_err(|e| e.to_string())?;
        // a reinstall over an earlier Upfit install keeps the original restore list
        if st.installed.is_none() {
            st.parked.clear();
        }
        st.parked.extend(new_parked);
        st.installed = Some(folder.clone());
        st.source = Some(pkg_dir.to_path_buf());
        st.at = ts.to_string();
        save_state(s, &st).map_err(|e| e.to_string())?;
    }
    park_stale_backup_files(s, pkg_dir, &[], &mut rep);
    if let Some(old) = &previous {
        // files that this package or a package put there by hand has too are not only the old car's
        let keep: Vec<&Path> = std::iter::once(pkg_dir).chain(by_hand.iter().map(|x| x.1.as_path())).collect();
        park_previous_files(s, old, &keep, &mut rep);
        park_stale_backup_files(s, old, &keep, &mut rep);
    }
    for (folder, dir) in &by_hand {
        if package_game_files(dir).iter().any(|(_, rel)| s.gta_dir.join(rel).is_file()) {
            rep.warnings.push(format!("lml/{folder} was not put there by Install to game: its add-on files stay in the game folder"));
        }
    }
    let others = installed(s).into_iter().filter(|m| m.exists && !m.folder.eq_ignore_ascii_case(&folder) && !(m.upfit || park_others)).count();
    if others > 0 {
        rep.warnings.push(format!("{others} other package(s) stay installed: if the game says \"Bad file or game config\", test with one add-on only (move the others out)"));
    }
    Ok(rep)
}

/// Files of an add-on (`gamefiles/`, for example `plugins/DLS/<model>.xml`) that Lenny's Mod Loader
/// copied into the game folder. LML does not take them back. A file that is still
/// exactly the package's is moved next to the parked package; a changed one stays and is named.
fn park_game_files(s: &GameSettings, pkg: &Path, parked: &Path, rep: &mut ActionReport) -> Result<(), String> {
    for (f, rel) in package_game_files(pkg) {
        let there = s.gta_dir.join(&rel);
        let Ok(have) = std::fs::read(&there) else { continue };
        if !plain_file_inside(&s.gta_dir, &there) {
            rep.warnings.push(format!("{} lies behind a link that leads out of the game folder: left there", rel.display()));
            continue;
        }
        if std::fs::read(&f).ok().as_ref() != Some(&have) {
            rep.warnings.push(format!("{} was changed since the install: left in the game folder", rel.display()));
            continue;
        }
        let to = PathBuf::from(format!("{}_gamefiles", parked.display())).join(&rel);
        rep.steps.push(format!("move out {} -> {}", rel.display(), to.display()));
        if !rep.dry_run {
            move_file(&there, &to).map_err(|e| format!("could not move {} out: {e}", rel.display()))?;
        }
    }
    Ok(())
}

/// Move one file and return where it went; the park folder may be on another drive. A file that is
/// already there stays: the moved one gets a number.
fn move_file(from: &Path, to: &Path) -> std::io::Result<PathBuf> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let to = free_path(to.to_path_buf());
    std::fs::rename(from, &to).or_else(|_| std::fs::copy(from, &to).and_then(|_| std::fs::remove_file(from)))?;
    Ok(to)
}

/// `p`, or `p` with the first free number behind it.
fn free_path(p: PathBuf) -> PathBuf {
    let taken = |q: &Path| std::fs::symlink_metadata(q).is_ok();
    if !taken(&p) {
        return p;
    }
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    (2..).map(|n| p.with_file_name(format!("{name}_{n}"))).find(|q| !taken(q)).expect("unbounded")
}

/// A link in a package would copy files from outside it into the game.
fn refuse_links(dir: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let t = e.file_type().map_err(|e| e.to_string())?;
        if t.is_symlink() {
            return Err(format!("{} is a link: a package holds plain files and folders only", e.path().display()));
        }
        if t.is_dir() {
            refuse_links(&e.path())?;
        }
    }
    Ok(())
}

/// Is `file` a plain file whose real folder lies inside `root`? A junction or link that leads out of
/// the game folder is not followed.
fn plain_file_inside(root: &Path, file: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().ok();
    let inside = matches!((real(root), file.parent().and_then(real)), (Some(r), Some(d)) if d.starts_with(&r));
    inside && std::fs::symlink_metadata(file).is_ok_and(|m| m.is_file())
}

/// (file in the package, its path in the game folder) of a package's `gamefiles/`.
fn package_game_files(pkg: &Path) -> Vec<(PathBuf, PathBuf)> {
    let base = pkg.join(crate::package::LML_GAME_FOLDER);
    let mut todo = vec![base.clone()];
    let mut files = vec![];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => todo.push(e.path()),
                Ok(t) if t.is_file() => files.push(e.path()),
                _ => {}
            }
        }
    }
    files.sort();
    files.into_iter().filter_map(|f| f.strip_prefix(&base).ok().map(Path::to_path_buf).map(|r| (f, r))).collect()
}

/// Does the text say that one of our add-ons wrote it: "generated by Upfit", or the backup add-on's
/// id `upfit_<model>` as the text of an element?
fn has_our_mark(b: &[u8], models: &[String]) -> bool {
    let text = String::from_utf8_lossy(b).to_ascii_lowercase();
    text.contains("generated by upfit") || models.iter().any(|m| has_id(&text, m))
}

/// `>upfit_mycar<`, or `>upfit_mycar_k9<` / `>upfit_mycar.1<` for further units and outfits.
/// `text` is lower case.
fn has_id(text: &str, model: &str) -> bool {
    let id = format!(">upfit_{}", model.to_ascii_lowercase());
    text.match_indices(&id).any(|(i, _)| text[i + id.len()..].starts_with(['<', '_', '.']))
}

/// Another Upfit car was installed. The add-on files the previous one (`old`, its package)
/// brought into the game folder go to `<park dir>/stale_files_<date>/`: without the car DLS, ELS and
/// LSPDFR would go on reading them. Only a file that is still exactly the package's, carries our mark,
/// lies inside the game folder and is in no package of `keep`.
fn park_previous_files(s: &GameSettings, old: &Path, keep: &[&Path], rep: &mut ActionReport) {
    let models = package_models(old);
    let to_dir = s.park_dir.join(format!("stale_files_{}", upfit_project::time::stamp(std::time::SystemTime::now())));
    for (f, rel) in package_game_files(old) {
        let from = s.gta_dir.join(&rel);
        if !plain_file_inside(&s.gta_dir, &from) || keep.iter().any(|k| k.join(crate::package::LML_GAME_FOLDER).join(&rel).exists()) {
            continue;
        }
        let name = rel.display().to_string().replace('\\', "/");
        let (Ok(have), Ok(ours)) = (std::fs::read(&from), std::fs::read(&f)) else { continue };
        if have != ours || !has_our_mark(&have, &models) {
            let why = if have != ours { "was changed since the install" } else { "carries no mark of Upfit" };
            rep.warnings.push(format!("{name} belongs to the car installed before, but {why}: left in the game folder"));
            continue;
        }
        let mut to = to_dir.join(&rel);
        if !rep.dry_run {
            if let Err(e) = move_file(&from, &to).map(|at| to = at) {
                rep.warnings.push(format!("{name} belongs to the car installed before and could not be moved ({e})"));
                continue;
            }
        }
        rep.steps.push(format!("move out {name} -> {} (from the car installed before)", to.display()));
    }
}

/// Where the LSPDFR backup add-on puts its files, and what their names start with.
const BACKUP_DIR: &str = "lspdfr/data/custom";
const BACKUP_FILES: [&str; 3] = ["agency", "backup", "outfits"];

/// `<modelName>`s of a package.
fn package_models(pkg: &Path) -> Vec<String> {
    let Ok(b) = std::fs::read(pkg.join("data/vehicles.meta")) else { return vec![] };
    let Ok(d) = Document::parse_bytes(&b) else { return vec![] };
    let items = d.root().child("InitDatas").into_iter().flat_map(|i| i.elements());
    let ok = |m: &String| !m.is_empty() && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    items.filter_map(|i| i.child("modelName").map(|e| e.text_trim())).filter(ok).collect()
}

/// Files the LSPDFR backup add-on wrote for the models of `pkg` that the package does not hold any
/// more: an option was switched off, and LSPDFR would go on reading them. A file counts
/// only with both the add-on's file name and its id (`upfit_<model>`) as the text of an element. They
/// are moved to `<park dir>/stale_files_<date>/`, keeping their path. Files a package of `keep` has
/// stay.
fn park_stale_backup_files(s: &GameSettings, pkg: &Path, keep: &[&Path], rep: &mut ActionReport) {
    let dir = s.gta_dir.join(BACKUP_DIR);
    let mut to_dir = None;
    for model in package_models(pkg) {
        for kind in BACKUP_FILES {
            let name = format!("{kind}_upfit_{model}.xml");
            let rel = format!("{BACKUP_DIR}/{name}");
            let from = dir.join(&name);
            if std::iter::once(&pkg).chain(keep).any(|p| p.join(crate::package::LML_GAME_FOLDER).join(&rel).exists()) || !plain_file_inside(&s.gta_dir, &from) {
                continue;
            }
            let text = std::fs::read(&from).map(|b| String::from_utf8_lossy(&b).to_ascii_lowercase()).unwrap_or_default();
            if !has_id(&text, &model) {
                continue;
            }
            let to_dir = to_dir.get_or_insert_with(|| s.park_dir.join(format!("stale_files_{}", upfit_project::time::stamp(std::time::SystemTime::now()))));
            let mut to = to_dir.join(&rel);
            if !rep.dry_run {
                if let Err(e) = move_file(&from, &to).map(|at| to = at) {
                    rep.warnings.push(format!("{rel} is from an earlier install and could not be moved ({e}): LSPDFR still reads it"));
                    continue;
                }
            }
            rep.steps.push(format!("move out {rel} -> {} (from an earlier install, this package no longer has it)", to.display()));
        }
    }
}

/// Uninstall the Upfit package installed last (moved to the park dir, mods.xml entry
/// removed) and, with `restore`, put back what that install parked.
pub fn uninstall(s: &GameSettings, restore: bool, dry_run: bool) -> Result<ActionReport, String> {
    let mut rep = ActionReport { dry_run, ..Default::default() };
    let st = load_state(s);
    let Some(folder) = st.installed.clone() else { return Err("no Upfit install recorded".into()) };
    if !dry_run && process_running("GTA5.exe") {
        return Err("GTA V is running. Close it first, or press \"Force the game to close\".".into());
    }
    let mut doc = read_mods_xml(s).unwrap_or_else(|| Document::parse(&empty_mods_xml()).unwrap());
    let src = contained_join(&s.lml(), &folder).map_err(|e| format!("recorded package folder: {e}"))?;
    let bad = st.parked.iter().find_map(|p| safe_file_name(&p.folder).err()).filter(|_| restore);
    if let Some(e) = bad {
        return Err(format!("recorded package to restore: {e}"));
    }
    let to = free_path(s.park_dir.join(format!("{folder}_uninstalled_{}", stamp())));
    if src.is_dir() {
        park_game_files(s, &src, &to, &mut rep)?;
        park_stale_backup_files(s, &src, &[], &mut rep);
        rep.steps.push(format!("move out lml/{folder} -> {}", to.display()));
        if !dry_run {
            std::fs::rename(&src, &to).map_err(|e| e.to_string())?;
        }
    }
    mods_remove(&mut doc, &folder);
    rep.steps.push(format!("mods.xml: remove {folder}"));
    if restore {
        for p in &st.parked {
            let dst = s.lml().join(&p.folder);
            if dst.exists() {
                rep.warnings.push(format!("{} exists again in lml/, not restored", p.folder));
                continue;
            }
            rep.steps.push(format!("restore {} -> lml/{}", p.parked_to.display(), p.folder));
            if !dry_run {
                std::fs::rename(&p.parked_to, &dst).map_err(|e| format!("restore {}: {e}", p.folder))?;
            }
            mods_add(&mut doc, &p.folder, &p.folder, p.mods_xml_entry.as_deref());
        }
    }
    if !dry_run {
        std::fs::write(mods_xml_path(s), doc.to_string()).map_err(|e| e.to_string())?;
        save_state(s, &InstallState::default()).map_err(|e| e.to_string())?;
    }
    Ok(rep)
}

// ------------------------------------------------------------------------ launch --

/// Launch commands: RAGEPluginHook (LSPDFR) when present and wanted, else Steam.
pub fn launch_commands(s: &GameSettings, use_rph: bool) -> Vec<Vec<String>> {
    let mut v = vec![];
    let rph = s.rph();
    if use_rph && rph.is_file() {
        v.push(vec![rph.display().to_string()]);
    }
    v.push(vec!["cmd".into(), "/c".into(), "start".into(), "".into(), format!("steam://rungameid/{GTA_STEAM_APPID}")]);
    v
}

pub fn launch(s: &GameSettings, use_rph: bool, dry_run: bool) -> Result<ActionReport, String> {
    let mut rep = ActionReport { dry_run, ..Default::default() };
    if !dry_run && process_running("GTA5.exe") {
        return Err("GTA5.exe is already running".into());
    }
    for c in launch_commands(s, use_rph) {
        rep.steps.push(format!("run {:?} (in {})", c, s.gta_dir.display()));
        if !dry_run {
            Command::new(&c[0]).args(&c[1..]).current_dir(&s.gta_dir).spawn().map_err(|e| format!("{}: {e}", c[0]))?;
            if c.len() == 1 {
                std::thread::sleep(std::time::Duration::from_secs(6)); // RPH opens its launcher first
            }
        }
    }
    if use_rph && !s.rph().is_file() {
        rep.warnings.push(format!("{} not found: launched through Steam only", s.rph().display()));
    }
    rep.warnings.push("Steam may show \"Launch with custom arguments\" for RPH: press Continue".into());
    Ok(rep)
}

pub fn kill_commands() -> Vec<Vec<String>> {
    ["GTA5.exe", "RAGEPluginHook.exe"].iter().map(|p| vec!["taskkill".to_string(), "/IM".into(), p.to_string(), "/F".into()]).collect()
}

pub fn kill_game(dry_run: bool) -> ActionReport {
    let mut rep = ActionReport { dry_run, ..Default::default() };
    for c in kill_commands() {
        rep.steps.push(c.join(" "));
        if !dry_run {
            let _ = Command::new(&c[0]).args(&c[1..]).output();
        }
    }
    rep
}

/// The optional Simple-Trainer auto-spawn: the full scripted cycle of
/// `tools/gta_run_test.sh` (it kills the game, parks EVERY other lml package to
/// out/car/parked, installs, launches, clicks Story Mode, spawns, watches ~70 s).
pub fn auto_spawn_command(repo: &Path, pkg_dir: &Path, spawn: &str, label: &str) -> Vec<String> {
    vec!["bash".into(), repo.join("tools").join("gta_run_test.sh").display().to_string().replace('\\', "/"), pkg_dir.display().to_string().replace('\\', "/"), spawn.into(), label.into()]
}

// ----------------------------------------------------------------------- verdict --

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogVerdict {
    pub game_running: bool,
    pub rph_running: bool,
    /// Last `openBulk` lines of `lml/` files (ours marked by the caller's name filter).
    pub open_bulk: Vec<String>,
    /// Whether any of them is ours.
    pub ours_streamed: bool,
    pub last_line: String,
    /// RPH log crash lines / crash-dialog window titles.
    pub crash_hints: Vec<String>,
    pub verdict: String,
}

fn tail(path: &Path, max: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(max)));
    let mut b = vec![];
    let _ = f.read_to_end(&mut b);
    String::from_utf8_lossy(&b).to_string()
}

impl LogVerdict {
    /// The verdict in the words of the Export tab. `verdict` itself stays as it is: `upfit-cli verdict --json` hands it out.
    pub fn plain(&self) -> String {
        match self.verdict.as_str() {
            "CRASHED (crash dialog open)" => "CRASHED: a crash message is open".into(),
            v if v.starts_with("ALIVE") => "RUNNING: the game has loaded this car's files".into(),
            v if v.starts_with("RUNNING") => "RUNNING: this car's files are not loaded yet. Spawn the car.".into(),
            v if v.starts_with("CRASHED") => "CRASHED OR CLOSED after it had loaded this car's files".into(),
            v if v.starts_with("NO LOG") => "NO LOG: OpenIV.asi may not be installed".into(),
            _ => "NOT RUNNING".into(),
        }
    }
}

/// Judge from logs + process list (no trainer needed).
pub fn verdict_from(openiv_log: &str, rph_log: &str, name: &str, game_running: bool, rph_running: bool, window_titles: &[String]) -> LogVerdict {
    let mut v = LogVerdict { game_running, rph_running, ..Default::default() };
    let lname = name.to_ascii_lowercase();
    let bulk: Vec<&str> = openiv_log.lines().filter(|l| l.contains("openBulk") && l.to_ascii_lowercase().contains("/lml/")).collect();
    v.open_bulk = bulk.iter().rev().take(8).rev().map(|l| l.split("openBulk] ").nth(1).unwrap_or(l).chars().take(160).collect()).collect();
    v.ours_streamed = bulk.iter().any(|l| l.to_ascii_lowercase().contains(&lname));
    v.last_line = openiv_log.lines().last().unwrap_or("").chars().take(200).collect();
    for l in rph_log.lines() {
        let low = l.to_ascii_lowercase();
        if low.contains("crash") || low.contains("unhandled exception") || low.contains("fatal error") || low.contains("has stopped working") {
            v.crash_hints.push(l.trim().chars().take(200).collect());
        }
    }
    v.crash_hints = v.crash_hints.split_off(v.crash_hints.len().saturating_sub(5));
    for t in window_titles {
        let low = t.to_ascii_lowercase();
        if low.contains("crash") || low.contains("error") && (low.contains("gta") || low.contains("rage")) {
            v.crash_hints.push(format!("window: {t}"));
        }
    }
    v.verdict = if game_running && v.crash_hints.iter().any(|h| h.starts_with("window:")) {
        "CRASHED (crash dialog open)".into()
    } else if game_running {
        if v.ours_streamed { "ALIVE (running, our files streamed)".into() } else { "RUNNING (our files not streamed yet: spawn the car)".into() }
    } else if v.ours_streamed {
        "CRASHED or closed after streaming our files (see the last openBulk)".into()
    } else if openiv_log.is_empty() {
        "NO LOG (OpenIV.asi not installed?)".into()
    } else {
        "NOT RUNNING".into()
    };
    v
}

fn window_titles() -> Vec<String> {
    tool("tasklist")
        .args(["/V", "/FO", "CSV", "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.rsplit("\",\"").next().map(|t| t.trim_matches('"').to_string())).filter(|t| t != "N/A").collect())
        .unwrap_or_default()
}

pub fn verdict(s: &GameSettings, name: &str) -> LogVerdict {
    let oiv = tail(&s.gta_dir.join("OpenIV.log"), 4 << 20);
    let rph = tail(&s.gta_dir.join("RagePluginHook.log"), 1 << 20);
    verdict_from(&oiv, &rph, name, process_running("GTA5.exe"), process_running("RAGEPluginHook.exe"), &window_titles())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vdf() {
        let t = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}";
        assert_eq!(steam_libraries(t), vec![PathBuf::from(r"C:\Program Files (x86)\Steam"), PathBuf::from(r"D:\SteamLibrary")]);
    }

    #[test]
    fn verdicts() {
        let log = "x TRACE: [fiDeviceLocal::openBulk] 'D:/g/lml/vsint/stream/vsint.yft', RPF = false\nlast";
        let v = verdict_from(log, "", "vsint", true, true, &[]);
        assert!(v.ours_streamed && v.verdict.starts_with("ALIVE"));
        assert_eq!(v.plain(), "RUNNING: the game has loaded this car's files");
        let v = verdict_from(log, "[12:00] Game crashed", "vsint", false, false, &[]);
        assert!(v.verdict.starts_with("CRASHED") && v.crash_hints.len() == 1);
        let v = verdict_from(log, "", "other", true, true, &["RAGE Plugin Hook Crash Report".into()]);
        assert!(v.verdict.starts_with("CRASHED (crash dialog"));
    }

    #[test]
    fn mods_xml_edit() {
        let src = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ModsManager>\r\n  <Mods>\r\n    <Mod folder=\"a\">\r\n      <Name>A</Name>\r\n      <Enabled>true</Enabled>\r\n      <Overwrite>false</Overwrite>\r\n      <DisabledGroups />\r\n    </Mod>\r\n  </Mods>\r\n</ModsManager>";
        let mut d = Document::parse(src).unwrap();
        mods_add(&mut d, "b", "Upfit b", None);
        let s = d.to_string();
        assert!(s.contains("    <Mod folder=\"b\">\r\n      <Name>Upfit b</Name>\r\n      <Enabled>true</Enabled>"), "{s}");
        let raw = mods_remove(&mut d, "a").unwrap();
        mods_remove(&mut d, "b").unwrap();
        mods_add(&mut d, "a", "A", Some(&raw));
        assert_eq!(d.to_string(), src);
        let mut e = Document::parse(&empty_mods_xml()).unwrap();
        mods_add(&mut e, "x", "X", None);
        assert!(e.to_string().contains("<Mods>\r\n    <Mod folder=\"x\">"), "{}", e);
    }
}
