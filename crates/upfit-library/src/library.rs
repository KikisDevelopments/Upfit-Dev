//! The library folder: open/create, settings, list/search, save, insert, zip.

use crate::asset::*;
use crate::credits::UsedAsset;
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use upfit_project::{ImportReport, NodeId, Project};
use upfit_scene::Scene;

/// `library.json` at the library root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryManifest {
    pub format: u32,
    pub name: String,
    pub created: String,
}

/// Persisted user settings: `%LOCALAPPDATA%/upfit/library_settings.json`
/// (next to `game_settings.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrarySettings {
    /// Library folder (may be a NAS / UNC path).
    pub library_dir: PathBuf,
    /// Opt-in "newer version in library" check.
    pub check_updates: bool,
    /// Default for "merge identical materials" on insert.
    pub merge_materials: bool,
    /// Recently used asset ids (most recent first, max 20).
    pub recent: Vec<AssetId>,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        LibrarySettings { library_dir: default_library_dir(), check_updates: false, merge_materials: true, recent: vec![] }
    }
}

impl LibrarySettings {
    /// `%LOCALAPPDATA%/upfit/library_settings.json` (None if LOCALAPPDATA is unset).
    pub fn path() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("upfit").join("library_settings.json"))
    }
    /// Load from [`LibrarySettings::path`]; defaults when missing/unreadable.
    pub fn load() -> LibrarySettings {
        Self::path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }
    pub fn load_from(path: &Path) -> LibrarySettings {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn save(&self) -> Result<()> {
        let p = Self::path().ok_or_else(|| Error::Other("LOCALAPPDATA is not set".into()))?;
        self.save_to(&p)
    }
    pub fn save_to(&self, path: &Path) -> Result<()> {
        crate::store::write_json_atomic(path, self)
    }
    /// Remember `id` as recently used.
    pub fn touch_recent(&mut self, id: &AssetId) {
        self.recent.retain(|x| x != id);
        self.recent.insert(0, id.clone());
        self.recent.truncate(20);
    }
}

/// `%USERPROFILE%/Documents/Upfit Library`.
pub fn default_library_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
    home.join("Documents").join("Upfit Library")
}

/// Search / filter. Empty fields match everything; all given fields must match.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Case-insensitive substring over name, category, tags, author, description, id.
    pub text: String,
    pub section: Option<Section>,
    pub category: Option<String>,
    /// Every tag must be present (case-insensitive).
    pub tags: Vec<String>,
    /// Vehicle parts fitting this base (asset id or name, case-insensitive).
    pub fits_base: Option<String>,
    /// Author substring (case-insensitive).
    pub author: Option<String>,
}

impl Query {
    /// Does `meta` match (the filter [`Library::search`] applies)?
    pub fn matches(&self, meta: &AssetMeta) -> bool {
        crate::store::matches(meta, self)
    }
}

/// One library entry (meta + where it lives).
#[derive(Debug, Clone, PartialEq)]
pub struct AssetEntry {
    pub meta: AssetMeta,
    pub dir: PathBuf,
    /// `thumb.png` if present.
    pub thumbnail: Option<PathBuf>,
}

/// Insert options.
#[derive(Debug, Clone)]
pub struct InsertOptions {
    /// Put the part under this node, so that it moves with it (`Some("")` = the scene root).
    /// None = the top level, like a merge: the asset's stored bone then only says where the part
    /// sits, not what it hangs under.
    /// `roof` without a `roof` node = virtual point on the roof surface (see [`crate::attach`]).
    pub attach_bone: Option<String>,
    /// The node that counts as the top level: the root node of a file's scene layer, as for a merge
    /// in the app. None = no parent at all. Used only when nothing else names a parent.
    pub top: Option<usize>,
    /// Override the stored offset (metres, bone-local).
    pub offset: Option<[f32; 3]>,
    /// Override the stored rotation (degrees XYZ).
    pub rotation_deg: Option<[f32; 3]>,
    /// true = reuse an identical existing material, false = keep the part's materials separate.
    pub merge_materials: bool,
    /// Renumber the part's `sirenN` bones into free slots (and move its siren rows along).
    pub shift_sirens: bool,
    /// Insert even if the shifted sirens exceed the project's siren limit (warns instead of refusing).
    pub allow_over_limit: bool,
    /// Give the part's `extra_N` bones free numbers when the project already uses theirs.
    /// Off = the import renames them (`extra_1_2`), which are no extras.
    pub shift_extras: bool,
}

impl Default for InsertOptions {
    fn default() -> Self {
        InsertOptions { attach_bone: None, top: None, offset: None, rotation_deg: None, merge_materials: true, shift_sirens: true, allow_over_limit: false, shift_extras: false }
    }
}

/// Result of [`Library::insert_asset`].
#[derive(Debug, Clone, Default)]
pub struct InsertResult {
    /// Top-level nodes created (select these in the app).
    pub roots: Vec<NodeId>,
    /// Every node created (pre-order per root).
    pub nodes: Vec<NodeId>,
    /// Node the part is under and moves with (None = top level: fixed to the car's body).
    pub attached_to: Option<String>,
    /// Node the offset was measured from: `attached_to`, or for a part at the top level the bone
    /// that says where it sits (None = the scene origin).
    pub placed_at: Option<String>,
    /// Siren renames `(from, to)`, e.g. `("siren1", "siren5")`.
    pub siren_map: Vec<(String, String)>,
    pub warnings: Vec<String>,
    pub import: ImportReport,
    /// Undo label of the single journal step.
    pub label: String,
    /// `project.undo_depth()` before / after the insert: undo exactly this insert
    /// with `while project.undo_depth() > undo_depth_before { project.undo()? }`.
    pub undo_depth_before: usize,
    pub undo_depth_after: usize,
    /// Virtual attach point used (`roof`), when the bone was not a real node.
    pub virtual_point: Option<String>,
    /// Where every siren, extra and node of the part went.
    pub map: crate::PartMap,
}

/// "Newer version in library" finding.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateInfo {
    pub asset_id: AssetId,
    pub name: String,
    /// true = the project's base, false = an inserted part.
    pub is_base: bool,
    pub project_version: u32,
    pub project_hash: String,
    pub library_version: u32,
    pub library_hash: String,
}

/// An open library folder.
#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
    manifest: LibraryManifest,
}

impl Library {
    /// Open an existing library (needs `library.json`).
    pub fn open(root: impl AsRef<Path>) -> Result<Library> {
        crate::store::open(root.as_ref())
    }
    /// Create a library folder (creates the section folders; Ok if it already is a library).
    pub fn create(root: impl AsRef<Path>, name: &str) -> Result<Library> {
        crate::store::create(root.as_ref(), name)
    }
    /// Open, or create when the folder has no `library.json`.
    pub fn open_or_create(root: impl AsRef<Path>) -> Result<Library> {
        let r = root.as_ref();
        if r.join(crate::store::LIBRARY_FILE).is_file() {
            Self::open(r)
        } else {
            Self::create(r, "Upfit Library")
        }
    }
    pub(crate) fn from_parts(root: PathBuf, manifest: LibraryManifest) -> Library {
        Library { root, manifest }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn manifest(&self) -> &LibraryManifest {
        &self.manifest
    }

    // --------------------------------------------------------------- browse --

    /// Every asset (scans the section folders; unreadable assets are skipped, see [`Library::scan`]).
    pub fn list(&self) -> Vec<AssetEntry> {
        self.scan().0
    }
    /// Every asset plus problems (`(folder, message)`) for folders that are not valid assets.
    pub fn scan(&self) -> (Vec<AssetEntry>, Vec<(PathBuf, String)>) {
        crate::store::scan(self)
    }
    /// Filtered list, sorted by section, then name.
    pub fn search(&self, q: &Query) -> Vec<AssetEntry> {
        crate::store::search(self, q)
    }
    /// Find by id (exact) or, failing that, by unique case-insensitive name.
    pub fn find(&self, id_or_name: &str) -> Result<AssetEntry> {
        crate::store::find(self, id_or_name)
    }
    pub fn get(&self, id: &AssetId) -> Result<AssetEntry> {
        crate::store::get(self, id)
    }
    /// The asset's scene (read-only load: nothing in the asset folder is written).
    pub fn load_scene(&self, id: &AssetId) -> Result<Scene> {
        crate::store::load_scene(self, id)
    }
    /// Folder of an asset (`<root>/<section dir>/<id>`).
    pub fn asset_dir(&self, section: Section, id: &AssetId) -> PathBuf {
        self.root.join(section.dir_name()).join(id.as_str())
    }

    // ----------------------------------------------------------------- save --

    /// "Save selection as part": the given node subtrees (scene indices) with their
    /// meshes/materials/textures. Siren rows of `scene` (`upfit.carcols.sirens`) for the part's
    /// `sirenN` bones travel with it.
    pub fn save_part(&self, scene: &Scene, nodes: &[usize], draft: AssetDraft) -> Result<AssetMeta> {
        crate::save::save_part(self, scene, nodes, draft, None)
    }
    /// [`Library::save_part`] from an open project, nodes by [`NodeId`].
    pub fn save_part_from_project(&self, project: &Project, nodes: &[NodeId], draft: AssetDraft) -> Result<AssetMeta> {
        let idx: Result<Vec<usize>> = nodes.iter().map(|id| project.node_index(*id).ok_or_else(|| Error::Other(format!("node {id} does not exist")))).collect();
        self.save_part(project.scene(), &idx?, draft)
    }
    /// [`Library::save_part`] with add-on data (`upfit_addons::AddonManager::part_data`
    /// collects it). Re-saving with plain `save_part` keeps the asset's add-on data.
    pub fn save_part_with(&self, scene: &Scene, nodes: &[usize], draft: AssetDraft, addons: &crate::AddonFragments) -> Result<AssetMeta> {
        crate::save::save_part(self, scene, nodes, draft, Some(addons))
    }
    /// Add-on data an asset carries; empty for most (and every older) asset.
    pub fn addon_data(&self, id: &AssetId) -> Result<crate::AddonFragments> {
        crate::addon_data::read(&self.get(id)?.dir)
    }
    /// "Save as base": the whole scene (library provenance props are stripped).
    pub fn save_base(&self, scene: &Scene, draft: AssetDraft) -> Result<AssetMeta> {
        crate::save::save_base(self, scene, draft)
    }
    /// Replace an asset's editable metadata (name, category, tags, fits, attach, credits,
    /// description). id, section, version, content hash, created are kept; `modified` is set.
    pub fn update_meta(&self, meta: &AssetMeta) -> Result<AssetMeta> {
        crate::save::update_meta(self, meta)
    }
    /// Set `thumb.png` from PNG bytes (checked for the PNG signature; written atomically).
    pub fn set_thumbnail(&self, id: &AssetId, png: &[u8]) -> Result<PathBuf> {
        crate::save::set_thumbnail(self, id, png)
    }
    /// Move an asset folder to `<root>/parked/<id>_<n>` (never deleted).
    pub fn park_asset(&self, id: &AssetId) -> Result<PathBuf> {
        crate::save::park_asset(self, id)
    }

    // ------------------------------------------------------------- projects --

    /// "New project from base": COPIES the base's scene into a new project at `out_dir`
    /// (conventionally `<name>.upfit`) and records [`crate::credits::PROP_BASE`] (journaled).
    /// The base folder is never written.
    pub fn new_project_from_base(&self, id: &AssetId, out_dir: impl AsRef<Path>) -> Result<Project> {
        crate::insert::new_project_from_base(self, id, out_dir.as_ref())
    }
    /// "Insert asset into project": ONE undo step (import + placement + siren shift + siren rows +
    /// provenance). Base models can be inserted too (as a part).
    pub fn insert_asset(&self, project: &mut Project, id: &AssetId, opts: &InsertOptions) -> Result<InsertResult> {
        crate::insert::insert_asset(self, project, id, opts, &mut |_, _| vec![])
    }
    /// [`Library::insert_asset`] with more scene properties in the same undo step:
    /// `props` gets the scene before the insert and what the insert renames, and returns
    /// `(key, new value)`. Not for the siren setting or the credits: the insert writes those.
    pub fn insert_asset_with(&self, project: &mut Project, id: &AssetId, opts: &InsertOptions, props: &mut dyn FnMut(&Scene, &crate::PartMap) -> Vec<(String, String)>) -> Result<InsertResult> {
        crate::insert::insert_asset(self, project, id, opts, props)
    }
    /// [`Library::insert_asset`] as a [`upfit_scene::edit::SceneEdit`] for `scene` instead of a
    /// project op: same attach point, siren and credit rules. Nothing is applied and
    /// nothing is written; the caller applies `edit` through its own undo stack and journal.
    pub fn insert_edit(&self, scene: &Scene, id: &AssetId, opts: &InsertOptions, at: crate::InsertAt) -> Result<crate::InsertEdit> {
        crate::insert_edit::insert_edit(self, scene, id, opts, at, &|_| None)
    }
    /// [`Library::insert_edit`] for a scene without texture bytes: `known` gives the
    /// content hash of texture `i`, so textures the model already has are not added again.
    pub fn insert_edit_known(&self, scene: &Scene, id: &AssetId, opts: &InsertOptions, at: crate::InsertAt, known: &dyn Fn(usize) -> Option<upfit_project::BlobHash>) -> Result<crate::InsertEdit> {
        crate::insert_edit::insert_edit(self, scene, id, opts, at, known)
    }
    /// Opt-in update check: assets used by `project` whose library copy has another content hash.
    pub fn check_updates(&self, project: &Project) -> Vec<UpdateInfo> {
        crate::insert::check_updates(self, project)
    }
    /// The [`UsedAsset`] record an insert of `entry` would store.
    pub fn used_asset(entry: &AssetMeta, roots: Vec<String>) -> UsedAsset {
        crate::insert::used_asset(entry, roots)
    }

    // ------------------------------------------------------------------ zip --

    /// Export one asset as a single `.zip` (`<id>/asset.json`, `<id>/thumb.png`, `<id>/scene.upfit/...`).
    pub fn export_zip(&self, id: &AssetId, zip_path: impl AsRef<Path>) -> Result<PathBuf> {
        crate::zipio::export_zip(self, id, zip_path.as_ref())
    }
    /// Import an asset zip. An asset with the same id + content hash already present = no-op
    /// (returns it); same id, different content = imported under a fresh id unless `replace`.
    pub fn import_zip(&self, zip_path: impl AsRef<Path>, replace: bool) -> Result<AssetMeta> {
        self.import_zip_with(zip_path, replace).map(|r| r.0)
    }
    /// [`Library::import_zip`], and one line for every file of the zip that was not taken because
    /// it is no part of an asset.
    pub fn import_zip_with(&self, zip_path: impl AsRef<Path>, replace: bool) -> Result<(AssetMeta, Vec<String>)> {
        crate::zipio::import_zip(self, zip_path.as_ref(), replace)
    }
}
