//! Add-on manager: discovery, install / uninstall (park), enable / disable, loading.
//!
//! Folder layout under the add-ons root (default `%LOCALAPPDATA%/upfit/addons`, env
//! `UPFIT_ADDONS_DIR`, or any root passed to [`AddonManager::open`]):
//!
//! ```text
//! <root>/addons.json          user settings: {"enabled": {"<id>": bool}, "edit_consent": ["<id>"], "script_consent": ["<id>"]}
//! <root>/<id>/addon.toml ...  installed user add-ons (text files only)
//! <root>/parked/<id>_<n>/     uninstalled / replaced add-ons (never deleted)
//! <root>/.staging/            install scratch (renamed into place = atomic)
//! ```
//!
//! A user add-on with a built-in's id overrides the built-in (`AddonInfo::shadows_builtin`).
//! Enabling: built-ins (except the optional ELS / DLS ones) and fresh installs are enabled; a project can override per add-on
//! with scene prop `upfit.addons.enabled` (`{"ulc": false}`) via [`project_enable_edit`].
//! An enabled add-on contributes to a package only when the project carries its data
//! (`upfit.addon.<id>`), so existing projects keep byte-identical packages.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use upfit_export::checks::{self, CheckFinding, CheckSettings};
use upfit_export::package::{ContributedFile, Contribution, PackageContributor, PackageLayout, PackageOptions};
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;
use upfit_sdk::{data_prop_key, ActionSpec, Capability, CheckSpec, CommandSpec, FormSpec, ImporterSpec, Layout, Manifest, PanelSpec, Severity, VehicleContext, PROJECT_ENABLE_PROP};

use crate::error::{AddonError, Result};
use crate::runtime::{manifest_of, read_dir_files, Limits, LoadedAddon};
use crate::scene_api::DocView;
use upfit_library::safe_path::{safe_file_name, safe_relative_path, same_file_key};

/// Folders of the add-ons root that are not add-ons.
const RESERVED_IDS: [&str; 2] = ["parked", "staging"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Embedded in the Upfit binary (repo `addons/<id>/`).
    BuiltIn,
    /// Installed under the add-ons root.
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "message", rename_all = "lowercase")]
pub enum Status {
    Ok,
    /// Manifest names another host API major.
    Incompatible(String),
    /// Manifest missing / malformed.
    Broken(String),
}

/// One discovered add-on (manifest-level; scripts are not run by discovery).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddonInfo {
    /// Parsed manifest; for a `Broken` add-on a stub with `id` = folder name.
    pub manifest: Manifest,
    pub source: Source,
    /// Folder of a user add-on.
    pub dir: Option<PathBuf>,
    /// User-level enable flag.
    pub enabled: bool,
    pub status: Status,
    /// A user add-on replacing the built-in of the same id.
    pub shadows_builtin: bool,
    /// Native built-in: Rust code inside Upfit, no script ([`crate::native`]).
    #[serde(default)]
    pub native: bool,
}

impl AddonInfo {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }
    pub fn is_ok(&self) -> bool {
        self.status == Status::Ok
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InstallOptions {
    /// Replace (park) an installed add-on with the same id. Without it a same-id install fails.
    pub replace: bool,
    /// Allow installing an older version over a newer one (with `replace`).
    pub allow_downgrade: bool,
}

/// Forms of one enabled add-on for a project (what the app's form renderer needs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddonForms {
    pub id: String,
    pub name: String,
    pub forms: Vec<FormSpec>,
    pub actions: Vec<ActionSpec>,
    pub importers: Vec<ImporterSpec>,
    /// Current data (stored + defaults).
    pub data: Value,
    /// Texts of the `readonly` fields: `form id/field id`, inside a list `form id/list id/field id`.
    #[serde(default)]
    pub read_only: BTreeMap<String, String>,
    /// Load failure (forms empty then).
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    enabled: BTreeMap<String, bool>,
    /// User add-ons the user allowed to change the model (`scene.edit`, asked once).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    edit_consent: BTreeSet<String>,
    /// User add-ons the user allowed to put scripts into packages (`export.scripts`, asked once).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    script_consent: BTreeSet<String>,
}

/// v2 declarations of one enabled add-on ([`AddonManager::tools_for`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AddonTools {
    pub id: String,
    pub name: String,
    pub commands: Vec<CommandSpec>,
    pub panels: Vec<PanelSpec>,
    pub checks: Vec<CheckSpec>,
    /// Load failure (lists empty then).
    pub error: Option<String>,
}

/// Findings of every enabled add-on ([`AddonManager::addon_findings`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AddonFindings {
    pub findings: Vec<CheckFinding>,
    /// (add-on id, what went wrong): shown next to the findings, never dropped.
    pub errors: Vec<(String, String)>,
}

pub struct AddonManager {
    root: PathBuf,
    builtins: bool,
    limits: Limits,
    settings: Settings,
    entries: Vec<AddonInfo>,
    textures: crate::TextureBook,
}

fn stub_manifest(id: &str) -> Manifest {
    Manifest { id: id.into(), name: id.into(), version: "0.0.0".into(), authors: vec![], licence: String::new(), description: String::new(), upfit_api: String::new(), entry: "main.lua".into(), capabilities: vec![], homepage: None }
}

fn status_of(r: &Result<Manifest>) -> Status {
    match r {
        Ok(_) => Status::Ok,
        Err(AddonError::Manifest(e @ upfit_sdk::ManifestError::Incompatible { .. })) => Status::Incompatible(e.to_string()),
        Err(e) => Status::Broken(e.to_string()),
    }
}

/// Atomic text write (tmp + rename).
fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

impl AddonManager {
    /// `UPFIT_ADDONS_DIR`, else `%LOCALAPPDATA%/upfit/addons` (or `$HOME/.local/share/upfit/addons`).
    pub fn default_root() -> PathBuf {
        if let Some(d) = std::env::var_os("UPFIT_ADDONS_DIR").filter(|d| !d.is_empty()) {
            return PathBuf::from(d);
        }
        if let Some(d) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(d).join("upfit").join("addons");
        }
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/upfit/addons")
    }

    /// Open (create) the add-ons root and scan it. Built-ins included.
    pub fn open(root: impl Into<PathBuf>) -> Result<AddonManager> {
        Self::open_with(root, true)
    }

    /// [`AddonManager::open`] for somebody who only looks: a root that does not exist is not
    /// created and counts as empty. The built-in add-ons are there all the same: a fresh
    /// installation has no such folder.
    pub fn open_read(root: impl Into<PathBuf>) -> Result<AddonManager> {
        Self::scan(root.into(), true)
    }

    /// `builtins = false` hides the embedded add-ons (tests of the plain user path).
    pub fn open_with(root: impl Into<PathBuf>, builtins: bool) -> Result<AddonManager> {
        let root = root.into();
        std::fs::create_dir_all(&root)?;
        Self::scan(root, builtins)
    }

    fn scan(root: PathBuf, builtins: bool) -> Result<AddonManager> {
        let settings = std::fs::read_to_string(root.join("addons.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut m = AddonManager { root, builtins, limits: Limits::default(), settings, entries: vec![], textures: Default::default() };
        m.rescan()?;
        Ok(m)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn limits(&self) -> Limits {
        self.limits
    }
    pub fn set_limits(&mut self, l: Limits) {
        self.limits = l;
    }

    /// Re-read the root (after external changes).
    pub fn rescan(&mut self) -> Result<()> {
        let mut out: Vec<AddonInfo> = vec![];
        let found = match std::fs::read_dir(&self.root) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            r => Some(r?),
        };
        let mut dirs: Vec<PathBuf> = found.into_iter().flatten().filter_map(|e| e.ok()).filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs {
            let name = d.file_name().unwrap().to_string_lossy().to_string();
            if name == "parked" || name.starts_with('.') {
                continue;
            }
            let r = read_dir_files(&d).and_then(|f| manifest_of(&f));
            let status = status_of(&r);
            let mut manifest = match r {
                Ok(m) => m,
                Err(_) => {
                    // keep the declared id when the manifest parses but is incompatible
                    let files = read_dir_files(&d).unwrap_or_default();
                    files.get("addon.toml").and_then(|t| Manifest::from_toml(t).ok()).or_else(|| files.get("addon.json").and_then(|t| Manifest::from_json(t).ok())).unwrap_or_else(|| stub_manifest(&name))
                }
            };
            if manifest.id != name && status == Status::Ok {
                // folder name is the identity on disk; a mismatch is a broken install
                let st = Status::Broken(format!("folder `{name}` holds add-on id `{}`", manifest.id));
                manifest.id = name.clone();
                out.push(AddonInfo { enabled: false, source: Source::User, dir: Some(d), status: st, shadows_builtin: false, native: false, manifest });
                continue;
            }
            let id = manifest.id.clone();
            out.push(AddonInfo { enabled: self.settings.enabled.get(&id).copied().unwrap_or(true), source: Source::User, dir: Some(d), status, shadows_builtin: false, native: false, manifest });
        }
        if self.builtins {
            for b in crate::builtin::BUILTINS {
                let r = manifest_of(&b.file_map());
                let status = status_of(&r);
                let manifest = r.unwrap_or_else(|_| stub_manifest(b.id));
                if let Some(u) = out.iter_mut().find(|e| e.manifest.id == manifest.id) {
                    u.shadows_builtin = true;
                    continue;
                }
                out.push(AddonInfo { enabled: self.settings.enabled.get(b.id).copied().unwrap_or(b.default_enabled), source: Source::BuiltIn, dir: None, status, shadows_builtin: false, native: false, manifest });
            }
            // native built-ins (mod kits). They cannot be replaced: a user folder
            // with the same id is left out of the list.
            for n in crate::native::NATIVE_BUILTINS {
                out.retain(|e| e.manifest.id != n.id);
                out.push(AddonInfo { enabled: self.settings.enabled.get(n.id).copied().unwrap_or(n.default_enabled), source: Source::BuiltIn, dir: None, status: Status::Ok, shadows_builtin: false, native: true, manifest: crate::native::manifest(n) });
            }
        }
        // by id; optional built-ins (ELS, DLS: off until enabled) after the others
        let optional = |e: &AddonInfo| e.source == Source::BuiltIn && crate::builtin::is_optional(&e.manifest.id);
        out.sort_by(|a, b| (optional(a), &a.manifest.id).cmp(&(optional(b), &b.manifest.id)));
        self.entries = out;
        Ok(())
    }

    /// Every discovered add-on, sorted by id (optional built-ins ELS / DLS last).
    pub fn list(&self) -> &[AddonInfo] {
        &self.entries
    }

    pub fn get(&self, id: &str) -> Option<&AddonInfo> {
        self.entries.iter().find(|e| e.manifest.id == id)
    }

    /// Text files of an add-on (built-in or user).
    pub fn files(&self, id: &str) -> Result<BTreeMap<String, String>> {
        let e = self.get(id).ok_or_else(|| AddonError::NotFound(id.into()))?;
        if e.native {
            return Err(AddonError::Install(format!("`{id}` is built into Upfit (Rust code, no script files)")));
        }
        match (&e.source, &e.dir) {
            (Source::User, Some(d)) => read_dir_files(d),
            _ => crate::builtin::get(id).map(|b| b.file_map()).ok_or_else(|| AddonError::NotFound(id.into())),
        }
    }

    /// Install from a folder or a `.zip`. The add-on is fully loaded (manifest, API version,
    /// entry script runs in the sandbox) before anything lands in the root; the final step is
    /// one directory rename. Same id already installed: needs `replace` (old one parked).
    pub fn install(&mut self, src: &Path, opts: InstallOptions) -> Result<AddonInfo> {
        self.install_with(src, opts).map(|r| r.0)
    }

    /// [`AddonManager::install`], and the names of the files of a `.zip` that were not installed:
    /// an add-on is text files, anything else in the zip is left behind.
    pub fn install_with(&mut self, src: &Path, opts: InstallOptions) -> Result<(AddonInfo, Vec<String>)> {
        let (files, skipped) = if src.is_dir() {
            (read_dir_files(src)?, vec![])
        } else if src.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            crate::zipio::read_zip_with(src)?
        } else {
            return Err(AddonError::Install(format!("{} is neither a folder nor a .zip", src.display())));
        };
        Ok((self.install_files(files, opts)?, skipped))
    }

    /// Install from an in-memory file map (shared by folder / zip installs).
    pub fn install_files(&mut self, files: BTreeMap<String, String>, opts: InstallOptions) -> Result<AddonInfo> {
        // names first: nothing is loaded or written for an add-on with an unsafe one
        let mut keys = BTreeSet::new();
        for rel in files.keys() {
            safe_relative_path(rel).map_err(|e| AddonError::Install(format!("file {e}")))?;
            if !keys.insert(same_file_key(rel)) {
                return Err(AddonError::Install(format!("two files are the same file on Windows: {rel}")));
            }
        }
        let loaded = LoadedAddon::from_files(files.clone(), self.limits)?;
        let m = loaded.manifest().clone();
        drop(loaded);
        // the id becomes a folder name
        safe_file_name(&m.id).map_err(|e| AddonError::Install(format!("add-on id {e}")))?;
        if RESERVED_IDS.contains(&m.id.as_str()) {
            return Err(AddonError::Install(format!("`{}` is a folder name Upfit uses itself: give the add-on another id", m.id)));
        }
        if crate::native::is_native(&m.id) {
            return Err(AddonError::Install(format!("`{}` is the id of a tool built into Upfit: give the add-on another id", m.id)));
        }
        let dst = self.root.join(&m.id);
        if dst.exists() {
            if !opts.replace {
                return Err(AddonError::Install(format!("`{}` is already installed: to update it, install it as a replacement (command line: --replace)", m.id)));
            }
            if let Some(old) = self.get(&m.id).filter(|e| e.source == Source::User).and_then(|e| e.manifest.parsed_version()) {
                if m.parsed_version().is_some_and(|v| v < old) && !opts.allow_downgrade {
                    return Err(AddonError::Install(format!("installed `{}` {old} is newer than {} (allow downgrade to proceed)", m.id, m.version)));
                }
            }
        }
        let staging = self.root.join(".staging");
        std::fs::create_dir_all(&staging)?;
        let mut n = 0;
        let tmp = loop {
            let t = staging.join(format!("{}_{}_{n}", m.id, std::process::id()));
            if !t.exists() {
                break t;
            }
            n += 1;
        };
        let stage = || -> Result<()> {
            for (rel, text) in &files {
                let p = tmp.join(rel);
                std::fs::create_dir_all(p.parent().unwrap())?;
                std::fs::write(p, text)?;
            }
            Ok(())
        };
        if let Err(e) = stage() {
            // only the copies made just now
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
        if dst.exists() {
            self.park(&m.id)?;
        }
        // new code: ask again before it may change a model
        self.settings.edit_consent.remove(&m.id);
        self.settings.script_consent.remove(&m.id);
        std::fs::rename(&tmp, &dst)?;
        self.settings.enabled.insert(m.id.clone(), true);
        self.save_settings()?;
        self.rescan()?;
        self.get(&m.id).cloned().ok_or_else(|| AddonError::NotFound(m.id))
    }

    fn park(&self, id: &str) -> Result<PathBuf> {
        let src = self.root.join(id);
        let parked = self.root.join("parked");
        std::fs::create_dir_all(&parked)?;
        let mut n = 1;
        loop {
            let d = parked.join(format!("{id}_{n}"));
            if !d.exists() {
                std::fs::rename(&src, &d)?;
                return Ok(d);
            }
            n += 1;
        }
    }

    /// Uninstall a user add-on: its folder moves to `<root>/parked/<id>_<n>` (never deleted).
    /// Built-ins cannot be uninstalled (disable them).
    pub fn uninstall(&mut self, id: &str) -> Result<PathBuf> {
        let e = self.get(id).ok_or_else(|| AddonError::NotFound(id.into()))?;
        if e.source == Source::BuiltIn {
            return Err(AddonError::Install(format!("`{id}` is built in and cannot be uninstalled: switch it off instead")));
        }
        let p = self.park(id)?;
        if self.settings.edit_consent.remove(id) | self.settings.script_consent.remove(id) {
            self.save_settings()?;
        }
        self.rescan()?;
        Ok(p)
    }

    /// User-level enable / disable (`<root>/addons.json`).
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<()> {
        if self.get(id).is_none() {
            return Err(AddonError::NotFound(id.into()));
        }
        self.settings.enabled.insert(id.into(), enabled);
        self.save_settings()?;
        for e in self.entries.iter_mut().filter(|e| e.manifest.id == id) {
            e.enabled = enabled;
        }
        Ok(())
    }

    fn save_settings(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        write_atomic(&self.root.join("addons.json"), &(serde_json::to_string_pretty(&self.settings).unwrap() + "\n"))
    }

    /// Effective enable state for a project. An add-on the user switched off stays off: a project
    /// is a file from somebody else and can only switch add-ons OFF for itself
    /// ([`AddonManager::kept_off`] names the ones it asks for in vain). Then the project's
    /// override, then the user flag. An optional built-in (ELS, DLS) the user never switched is
    /// enabled for projects that carry its data. Add-ons that are not `Ok` are never enabled.
    pub fn is_enabled_for(&self, id: &str, scene: &Scene) -> bool {
        let Some(e) = self.get(id) else { return false };
        if !e.is_ok() || self.settings.enabled.get(id) == Some(&false) {
            return false;
        }
        if let Some(v) = project_overrides(scene).get(id) {
            return *v;
        }
        if e.source == Source::BuiltIn && crate::builtin::is_optional(id) && !self.settings.enabled.contains_key(id) && scene.prop(&data_prop_key(id)).is_some() {
            return true;
        }
        e.enabled
    }

    /// Add-ons this project switches on although the user switched them off: they stay off, and the
    /// user should read so.
    pub fn kept_off(&self, scene: &Scene) -> Vec<String> {
        project_overrides(scene).into_iter().filter(|(id, on)| *on && self.settings.enabled.get(id) == Some(&false) && self.get(id).is_some()).map(|x| x.0).collect()
    }

    /// Enabled, healthy add-ons for a project.
    pub fn enabled_for(&self, scene: &Scene) -> Vec<&AddonInfo> {
        self.entries.iter().filter(|e| self.is_enabled_for(&e.manifest.id, scene)).collect()
    }

    /// Import permission checks of the add-ons that have the `permission` capability
    /// and are switched on for the user (an import has no project whose overrides could apply).
    /// The host registers them with `upfit_import::register_permission_check`.
    pub fn permission_checks(&self) -> Vec<Arc<dyn upfit_sdk::PermissionCheck>> {
        let on = |e: &&AddonInfo| e.is_ok() && e.enabled && e.manifest.has(Capability::Permission);
        self.entries
            .iter()
            .filter(on)
            .map(|e| {
                let id = e.manifest.id.clone();
                let addon = self.load(&id).map(Mutex::new).map_err(|e| e.to_string());
                Arc::new(AddonPermissionCheck { id, addon }) as Arc<dyn upfit_sdk::PermissionCheck>
            })
            .collect()
    }

    /// Texture bytes for add-ons loaded from now on ([`LoadedAddon::set_textures`]).
    pub fn set_textures(&mut self, book: crate::TextureBook) {
        self.textures = book;
    }

    /// Load (run) an add-on through the common loader.
    pub fn load(&self, id: &str) -> Result<LoadedAddon> {
        let e = self.get(id).ok_or_else(|| AddonError::NotFound(id.into()))?;
        if e.native {
            return Err(AddonError::Install(format!("`{id}` is built into Upfit (Rust code): there is no script to load")));
        }
        if let Status::Incompatible(m) | Status::Broken(m) = &e.status {
            return Err(AddonError::Install(m.clone()));
        }
        let mut a = LoadedAddon::from_files(self.files(id)?, self.limits)?;
        a.set_edit_allowed(self.edit_allowed(id));
        a.set_textures(self.textures.clone());
        Ok(a)
    }

    // ------------------------------------------------------------------ host API v2 (76) --

    /// This add-on is not built in, wants to change models and was never allowed to: ask the
    /// user once when it is switched on (or first used), then [`AddonManager::set_edit_consent`].
    pub fn needs_edit_consent(&self, id: &str) -> bool {
        self.get(id).is_some_and(|e| e.is_ok() && e.source == Source::User && e.manifest.has(Capability::SceneEdit) && !self.settings.edit_consent.contains(id))
    }

    /// Its `scene.edit` actions may run (built in, or allowed by the user).
    pub fn edit_allowed(&self, id: &str) -> bool {
        self.get(id).is_some_and(|e| e.is_ok() && e.manifest.has(Capability::SceneEdit)) && !self.needs_edit_consent(id)
    }

    /// Store the user's answer in `<root>/addons.json`. Installing or replacing the add-on asks
    /// again.
    pub fn set_edit_consent(&mut self, id: &str, yes: bool) -> Result<()> {
        if self.get(id).is_none() {
            return Err(AddonError::NotFound(id.into()));
        }
        let changed = if yes { self.settings.edit_consent.insert(id.into()) } else { self.settings.edit_consent.remove(id) };
        if changed {
            self.save_settings()?;
        }
        Ok(())
    }

    /// This add-on is not built in, wants to put scripts into packages (`export.scripts`) and was
    /// never allowed to: ask the user once, then [`AddonManager::set_script_consent`].
    pub fn needs_script_consent(&self, id: &str) -> bool {
        self.get(id).is_some_and(|e| e.is_ok() && e.source == Source::User && e.manifest.has(Capability::ExportScripts) && !self.settings.script_consent.contains(id))
    }

    /// Its package files may be scripts: the manifest names `export.scripts` and the add-on is
    /// built in or allowed by the user.
    pub fn may_ship_scripts(&self, id: &str) -> bool {
        self.get(id).is_some_and(|e| e.is_ok() && e.manifest.has(Capability::ExportScripts)) && !self.needs_script_consent(id)
    }

    /// Store (`false`: take back) the user's answer in `<root>/addons.json`. Installing or
    /// replacing the add-on asks again.
    pub fn set_script_consent(&mut self, id: &str, yes: bool) -> Result<()> {
        if self.get(id).is_none() {
            return Err(AddonError::NotFound(id.into()));
        }
        let changed = if yes { self.settings.script_consent.insert(id.into()) } else { self.settings.script_consent.remove(id) };
        if changed {
            self.save_settings()?;
        }
        Ok(())
    }

    fn v2_for(&self, scene: &Scene) -> impl Iterator<Item = &AddonInfo> {
        self.enabled_for(scene).into_iter().filter(|e| !e.native && e.manifest.api_major() >= 2)
    }

    /// Commands, panels and checks of every enabled v2 add-on.
    pub fn tools_for(&self, scene: &Scene) -> Vec<AddonTools> {
        self.v2_for(scene)
            .map(|e| {
                let base = AddonTools { id: e.manifest.id.clone(), name: e.manifest.name.clone(), commands: vec![], panels: vec![], checks: vec![], error: None };
                match self.load(&e.manifest.id) {
                    Ok(a) => AddonTools { commands: a.commands().to_vec(), panels: a.panels().to_vec(), checks: a.checks().to_vec(), ..base },
                    Err(err) => AddonTools { error: Some(err.to_string()), ..base },
                }
            })
            .collect()
    }

    /// Bring the shared check registry in line with the add-ons enabled for `scene`: call it when
    /// a project opens and whenever an add-on is switched, installed or removed. Returns add-ons
    /// whose checks could not be listed.
    pub fn sync_checks(&self, scene: &Scene) -> Vec<(String, String)> {
        let on: BTreeSet<String> = self.v2_for(scene).filter(|e| e.manifest.has(Capability::Findings)).map(|e| e.manifest.id.clone()).collect();
        let mut errors = vec![];
        for e in &self.entries {
            let id = &e.manifest.id;
            let r = if on.contains(id) { self.load(id).map_err(|e| e.to_string()).and_then(|a| checks::register_external(id, a.external_checks())) } else { Err(String::new()) };
            if let Err(m) = r {
                checks::unregister_external(id);
                if !m.is_empty() {
                    errors.push((id.clone(), m));
                }
            }
        }
        errors
    }

    /// Run the checks of every enabled add-on and apply the project's switches (call
    /// [`AddonManager::sync_checks`] first). Add these to `checks::run_checks`'s list.
    pub fn addon_findings(&self, doc: DocView<'_>, settings: &CheckSettings) -> AddonFindings {
        let mut out = AddonFindings::default();
        for e in self.v2_for(doc.scene).filter(|e| e.manifest.has(Capability::Findings)) {
            match self.load(&e.manifest.id).and_then(|a| a.check_findings(doc)) {
                Ok(f) => out.findings.extend(settings.apply(f)),
                Err(x) => out.errors.push((e.manifest.id.clone(), x.to_string())),
            }
        }
        out
    }

    /// Fix everything the enabled add-ons can fix (`addon` / `check`: only that one), as ONE undo
    /// step: [`crate::host2::fix_all`]. Checks the project switched off are left alone.
    pub fn fix_all(&self, doc: DocView<'_>, settings: &CheckSettings, addon: Option<&str>, check: Option<&str>, time: std::time::Duration) -> Result<crate::FixAll> {
        let mut loaded = vec![];
        let mut failed = vec![];
        for e in self.v2_for(doc.scene).filter(|e| e.manifest.has(Capability::Findings) && addon.is_none_or(|a| a == e.manifest.id)) {
            match self.load(&e.manifest.id) {
                Ok(a) => loaded.push(a),
                Err(x) => failed.push(x.to_string()),
            }
        }
        if let (Some(id), true) = (addon, loaded.is_empty()) {
            return Err(AddonError::NotFound(id.into()));
        }
        let keep = |a: &LoadedAddon, d: DocView<'_>, f: &upfit_sdk::AddonFinding| check.is_none_or(|c| c == f.check || c == a.check_id(&f.check)) && !settings.apply(vec![a.shared(d, f)]).is_empty();
        let mut r = crate::host2::fix_all(&loaded.iter().collect::<Vec<_>>(), doc, &keep, time)?;
        r.failed.splice(0..0, failed);
        Ok(r)
    }

    /// Forms + current data of every enabled add-on with the `forms` capability.
    pub fn forms_for(&self, scene: &Scene) -> Vec<AddonForms> {
        let mut out = vec![];
        let mut ctx = None;
        for e in self.enabled_for(scene) {
            if !e.manifest.has(Capability::Forms) {
                continue;
            }
            let base = AddonForms { id: e.manifest.id.clone(), name: e.manifest.name.clone(), forms: vec![], actions: vec![], importers: vec![], data: Value::Null, read_only: Default::default(), error: None };
            out.push(match self.load(&e.manifest.id) {
                Ok(a) => AddonForms { forms: a.forms().to_vec(), actions: a.spec().actions.clone(), importers: a.spec().importers.clone(), data: a.data(scene), read_only: a.read_only_values(ctx.get_or_insert_with(|| crate::context::build(scene))), ..base },
                Err(err) => AddonForms { error: Some(err.to_string()), ..base },
            });
        }
        out
    }

    /// Package hook for a project: enabled add-ons that have data in the project contribute
    /// their exporter files and validator findings. Snapshot of the scene's context + data
    /// (the scene itself is not kept). Empty when nothing applies.
    pub fn contributor(&self, scene: &Scene) -> Vec<Arc<dyn PackageContributor>> {
        self.contributors(scene).into_iter().map(|c| c as Arc<dyn PackageContributor>).collect()
    }

    pub(crate) fn contributors(&self, scene: &Scene) -> Vec<Arc<AddonContributor>> {
        let ctx = crate::context::build(scene);
        // names and properties: what `ctx` needs to follow the final package name
        let props = Arc::new(Scene { name: scene.name.clone(), props: scene.props.clone(), ..Default::default() });
        let mut out = vec![];
        for e in self.enabled_for(scene) {
            let id = e.manifest.id.clone();
            if scene.prop(&data_prop_key(&id)).is_none() || !(e.manifest.has(Capability::Export) || e.manifest.has(Capability::Validate)) {
                continue;
            }
            let scripts = self.may_ship_scripts(&id);
            let c = match self.load(&id) {
                Ok(a) => {
                    let data = a.data(scene);
                    Arc::new(AddonContributor { id, addon: Some(Mutex::new(a)), error: None, ctx: ctx.clone(), props: props.clone(), data, scripts, fleet: Default::default() })
                }
                Err(err) => Arc::new(AddonContributor { id, addon: None, error: Some(err.to_string()), ctx: ctx.clone(), props: props.clone(), data: Value::Null, scripts, fleet: Default::default() }),
            };
            out.push(c);
        }
        out
    }
}

/// One add-on's `check_import` as an import permission check. When the add-on cannot be loaded or
/// its script fails, the answer is `Unknown`: switching the add-on off is the way past it.
struct AddonPermissionCheck {
    id: String,
    addon: std::result::Result<Mutex<LoadedAddon>, String>,
}

impl upfit_sdk::PermissionCheck for AddonPermissionCheck {
    fn id(&self) -> &str {
        &self.id
    }
    fn check(&self, file: &upfit_sdk::PermissionFile<'_>) -> upfit_sdk::PermissionVerdict {
        let r = match &self.addon {
            Ok(a) => a.lock().unwrap_or_else(|e| e.into_inner()).check_import(file).map_err(|e| e.to_string()),
            Err(e) => Err(e.clone()),
        };
        r.unwrap_or_else(|e| upfit_sdk::PermissionVerdict::Unknown { reason: format!("the add-on '{}' could not check it ({e})", self.id) })
    }
}

/// Per-project overrides (`upfit.addons.enabled`).
pub fn project_overrides(scene: &Scene) -> BTreeMap<String, bool> {
    scene.prop(PROJECT_ENABLE_PROP).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default()
}

/// Edit that sets (`Some`) or clears (`None`) a project's enable override of `id`.
/// None when nothing changes. Journal it like any SceneEdit (one undo step).
pub fn project_enable_edit(scene: &Scene, id: &str, enabled: Option<bool>) -> Option<SceneEdit> {
    let mut m = project_overrides(scene);
    let before = m.clone();
    match enabled {
        Some(v) => {
            m.insert(id.into(), v);
        }
        None => {
            m.remove(id);
        }
    }
    if m == before && scene.prop(PROJECT_ENABLE_PROP).is_some() == !before.is_empty() {
        return None;
    }
    let from = scene.prop(PROJECT_ENABLE_PROP).map(str::to_string);
    let to = if m.is_empty() { None } else { Some(serde_json::to_string(&m).unwrap()) };
    if from == to {
        return None;
    }
    Some(SceneEdit::SetSceneProp { key: PROJECT_ENABLE_PROP.into(), from, to })
}

/// [`PackageContributor`] of one add-on.
pub struct AddonContributor {
    pub(crate) id: String,
    pub(crate) addon: Option<Mutex<LoadedAddon>>,
    pub(crate) error: Option<String>,
    ctx: VehicleContext,
    props: Arc<Scene>,
    pub(crate) data: Value,
    /// [`AddonManager::may_ship_scripts`] when the contributor was made.
    pub(crate) scripts: bool,
    /// Set in a batch export when the add-on writes one set of files for all cars.
    pub(crate) fleet: std::sync::OnceLock<crate::pack::FleetShare>,
}

impl AddonContributor {
    /// `ctx` for a package built as `name`.
    pub(crate) fn ctx_as(&self, name: &str) -> VehicleContext {
        crate::context::for_package(&self.ctx, &self.props, name)
    }
}

impl PackageContributor for AddonContributor {
    fn label(&self) -> String {
        self.id.clone()
    }

    fn contribute(&self, opts: &PackageOptions) -> std::result::Result<Contribution, String> {
        let Some(a) = &self.addon else { return Err(self.error.clone().unwrap_or_default()) };
        let a = a.lock().map_err(|_| "add-on state poisoned".to_string())?;
        let ctx = self.ctx_as(&opts.name);
        let mut c = Contribution { scripts_allowed: self.scripts, ..Default::default() };
        if a.manifest().has(Capability::Validate) || !a.forms().is_empty() {
            for f in a.validate_with(&ctx, &self.data).map_err(|e| e.to_string())? {
                if f.severity != Severity::Info {
                    let sev = if f.severity == Severity::Error { "error" } else { "warning" };
                    c.warnings.push(format!("{sev} {}: {}", f.code, f.message));
                }
            }
        }
        if a.manifest().has(Capability::Export) {
            let fleet = self.fleet.get();
            c.warnings.extend(fleet.into_iter().flat_map(|s| s.warnings.iter().cloned()));
            for (layout, pl) in [(Layout::Lml, PackageLayout::Lml), (Layout::Fivem, PackageLayout::Fivem)] {
                if let (Layout::Lml, Some(s)) = (layout, fleet.filter(|s| !s.own)) {
                    c.files.extend(s.files.iter().map(|(path, t)| ContributedFile { layout: pl, path: path.clone(), contents: t.clone().into_bytes() }));
                    continue;
                }
                for f in a.export_files_with(&ctx, &self.data, layout).map_err(|e| e.to_string())? {
                    if layout == Layout::Fivem {
                        c.fxmanifest_lines.extend(f.fxmanifest.iter().cloned());
                    }
                    c.files.push(ContributedFile { layout: pl, path: f.path, contents: f.contents.into_bytes() });
                }
            }
        }
        Ok(c)
    }
}
