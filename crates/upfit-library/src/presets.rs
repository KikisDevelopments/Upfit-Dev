//! Templates / presets: named, reusable setups stored in the Asset Library and
//! applied to any project as ONE undo step.
//!
//! # On disk
//!
//! ```text
//! <library>/presets/<kind>/<id>/preset.json     Preset (format 1, pretty JSON, human-editable)
//! <library>/presets/textures/<hash>.dds         material preset textures, content-addressed
//!                                               (XXH3-128 of the DDS bytes; shared = deduped)
//! <library>/presets/parked/                     presets moved aside (never deleted)
//! ```
//!
//! Kinds: `material`, `lighting`, `extras`, `rig`, `meta` ([`PresetKind`]). Writes are atomic
//! (temp folder -> verify -> rename). A preset zip (`<id>/preset.json` + `<id>/textures/*.dds`)
//! shares one preset with its textures.
//!
//! # API (stable; the app's Presets UI builds on it)
//!
//! | UI action | call |
//! |---|---|
//! | list / search | [`Library::list_presets`] (`Option<PresetKind>`), [`Library::search_presets`] ([`PresetQuery`]) |
//! | open | [`Library::get_preset`] / [`Library::find_preset`] (id or unique name) -> [`PresetEntry`] |
//! | save from project | [`Library::save_preset_from_project`] (`project`, kind, [`PresetSelection`], [`PresetDraft`]) -> [`PresetMeta`] |
//! | preview (dry run) | [`Library::preview_apply`] (`project`, `&Preset`, [`ApplyOptions`]) -> [`ApplyPreview`] |
//! | apply | [`Library::apply_preset`] -> [`ApplyResult`] (one journaled `Op::Batch`; `undo_depth_before` lets the caller undo exactly) |
//! | edit name / credits / tags | [`Library::update_preset_meta`] |
//! | share | [`Library::export_preset_zip`], [`Library::import_preset_zip`] |
//! | remove | [`Library::park_preset`] |
//!
//! Apply never renumbers sirens and never changes node ids; things the project cannot take
//! (bones it lacks, sirens above its limit) are reported as conflicts / skipped with a warning,
//! never a panic. [`Library::preview_apply`] lists exactly the changes [`Library::apply_preset`]
//! makes (test `presets_dry_run_equals_apply`).

use crate::asset::Credits;
use crate::error::Result;
use crate::library::Library;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use upfit_project::Project;

/// `preset.json` format version.
pub const PRESET_FORMAT: u32 = 1;
pub const PRESET_FILE: &str = "preset.json";
/// Shared content-addressed textures below `<library>/presets/`.
pub const PRESET_TEXTURES_DIR: &str = "textures";

/// Preset kinds (folder names under `presets/`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetKind {
    /// One or more materials (shader + params + texture refs).
    Material,
    /// Siren setting (rows, BPM, ...) + optional siren grid layout + light setting.
    Lighting,
    /// Extras plan: `upfit.extra_flags` per `extra_N` bone + vehicles.meta extras flags / requiredExtras.
    Extras,
    /// Rig / joints: bone properties (`upfit.joint`, `upfit.bone_flags`, ...) by bone name.
    Rig,
    /// Metadata field sets (vehicles.meta / handling.meta / carvariations.meta fields).
    Meta,
}

impl PresetKind {
    pub const ALL: [PresetKind; 5] = [PresetKind::Material, PresetKind::Lighting, PresetKind::Extras, PresetKind::Rig, PresetKind::Meta];
    pub fn dir_name(self) -> &'static str {
        match self {
            PresetKind::Material => "material",
            PresetKind::Lighting => "lighting",
            PresetKind::Extras => "extras",
            PresetKind::Rig => "rig",
            PresetKind::Meta => "meta",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            PresetKind::Material => "Material",
            PresetKind::Lighting => "Lighting",
            PresetKind::Extras => "Extras plan",
            PresetKind::Rig => "Rig / joints",
            PresetKind::Meta => "Metadata",
        }
    }
    pub fn parse(s: &str) -> Option<PresetKind> {
        let s = s.trim().to_ascii_lowercase();
        PresetKind::ALL.into_iter().find(|k| k.dir_name() == s || (s == "materials" && *k == PresetKind::Material) || (s == "joints" && *k == PresetKind::Rig) || (s == "metadata" && *k == PresetKind::Meta))
    }
}

/// Stable preset id (slug + 8 hex, like asset ids); also the folder name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct PresetId(pub String);

impl PresetId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for PresetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Header of every preset.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetMeta {
    pub format: u32,
    pub id: PresetId,
    pub kind: PresetKind,
    pub name: String,
    /// 1 on first save, +1 per re-save under the same id with other content.
    pub version: u32,
    /// XXH3-128 hex over the canonical JSON of the body.
    pub content_hash: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub credits: Credits,
    /// Project / model the preset was saved from (free text).
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub modified: String,
}

/// A texture a material preset carries (pixels in `presets/textures/<blob>.dds`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetTexture {
    pub name: String,
    /// XXH3-128 hex of the DDS bytes; None = the source had no pixel data (name-only ref).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub format: String,
    #[serde(default)]
    pub dictionary: String,
}

/// One texture slot of a preset material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetTextureRef {
    /// `upfit_project::doc::SlotDoc` as JSON (`"diffuse"`, `"normal"`, ...).
    pub slot: serde_json::Value,
    /// Index into [`MaterialPreset::textures`]; None = name-only reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<usize>,
    pub name: String,
}

/// A material in a preset (the project's `MaterialDoc` minus texture indices into the project).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetMaterial {
    /// `upfit_project::doc::MaterialDoc` as JSON with `textures` replaced by [`PresetTextureRef`]s.
    pub material: serde_json::Value,
    pub textures: Vec<PresetTextureRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MaterialPreset {
    pub materials: Vec<PresetMaterial>,
    pub textures: Vec<PresetTexture>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LightingPreset {
    /// `upfit_meta::carcols::SirenSetting` JSON (as in `upfit.carcols.sirens`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sirens: Option<serde_json::Value>,
    /// `upfit_meta::carcols::LightSetting` JSON (as in `upfit.carcols.lights`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lights: Option<serde_json::Value>,
    /// `upfit.siren_grid.layout` text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siren_grid_layout: Option<String>,
    /// `upfit.siren_limit` the preset was made for (20 | 32); informative, never applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siren_limit: Option<u32>,
}

/// Bone properties by bone name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BoneProps {
    pub bone: String,
    /// `upfit.*` node properties (`upfit.joint`, `upfit.bone_flags`, `upfit.bone_tag`, `upfit.light_id`, `upfit.extra_flags`).
    pub props: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RigPreset {
    pub bones: Vec<BoneProps>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ExtrasPreset {
    /// `upfit.extra_flags` per extra bone (`extra_1`, ..., `extra_ten`).
    pub bones: Vec<BoneProps>,
    /// vehicles.meta `flags` tokens that are extras flags (`FLAG_EXTRAS_*`).
    #[serde(default)]
    pub flags: Vec<String>,
    /// vehicles.meta `requiredExtras` tokens.
    #[serde(default)]
    pub required_extras: Vec<String>,
}

/// One metadata field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetaField {
    /// `vehicles.meta` | `handling.meta` | `carvariations.meta`.
    pub file: String,
    /// Field (element) name, e.g. `fMass`, `lodDistances`, `vehicleClass`.
    pub field: String,
    /// Field value as the meta crate's `get` returns it.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MetaPreset {
    pub fields: Vec<MetaField>,
}

/// Kind-specific body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind_data", rename_all = "snake_case")]
pub enum PresetBody {
    Material(MaterialPreset),
    Lighting(LightingPreset),
    Extras(ExtrasPreset),
    Rig(RigPreset),
    Meta(MetaPreset),
}

/// `preset.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    #[serde(flatten)]
    pub meta: PresetMeta,
    pub body: PresetBody,
}

/// A preset on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetEntry {
    pub preset: Preset,
    pub dir: PathBuf,
}

/// What to save (fields that do not apply to the kind are ignored).
#[derive(Debug, Clone, Default)]
pub struct PresetSelection {
    /// Material: material indices (empty = every material).
    pub materials: Vec<usize>,
    /// Rig / extras: bone names (empty = every bone that carries `upfit.*` rig props /
    /// every extra bone).
    pub bones: Vec<String>,
    /// Lighting: include the siren setting / light setting / grid layout.
    pub sirens: bool,
    pub lights: bool,
    pub grid_layout: bool,
    /// Meta: `(file, field)` pairs (empty = a default set: handling physics + vehicles.meta LOD distances / class).
    pub meta_fields: Vec<(String, String)>,
}

impl PresetSelection {
    /// Everything of the kind.
    pub fn all() -> Self {
        PresetSelection { sirens: true, lights: true, grid_layout: true, ..Default::default() }
    }
}

/// Name, description, tags, credits of a new preset.
#[derive(Debug, Clone, Default)]
pub struct PresetDraft {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub credits: Credits,
    pub source: String,
    /// Re-save over this preset (same id, version + 1).
    pub replace: Option<PresetId>,
}

/// How a material preset lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialMode {
    /// Replace project materials with the same name (case-insensitive); add the rest.
    #[default]
    ReplaceByName,
    /// Always add as new materials (names made unique).
    AddNew,
}

/// Apply options.
#[derive(Debug, Clone, Default)]
pub struct ApplyOptions {
    pub material_mode: MaterialMode,
    /// Explicit targets: preset material name -> project material index (wins over the mode).
    pub material_targets: Vec<(String, usize)>,
    /// Lighting: apply even when the preset has more sirens than the project's limit
    /// (rows above the limit are dropped with a warning instead of refusing).
    pub allow_over_limit: bool,
    /// Lighting: only these parts (all three when everything is false).
    pub sirens_only: bool,
    pub lights_only: bool,
}

/// One change apply makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetChange {
    /// `material` | `texture` | `scene_prop` | `node_prop` | `meta_field`.
    pub target_kind: String,
    /// Human target (`material body_paint`, `node door_dside_f upfit.joint`, `handling.meta fMass`).
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Something the preset cannot do as-is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetConflict {
    /// `siren_limit` | `missing_bone` | `missing_meta` | `missing_material` | `bad_preset`.
    pub kind: String,
    pub message: String,
    /// true = apply refuses (unless the matching option is set), false = skipped with a warning.
    pub blocking: bool,
}

/// Dry-run result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ApplyPreview {
    pub label: String,
    pub changes: Vec<PresetChange>,
    pub conflicts: Vec<PresetConflict>,
    pub warnings: Vec<String>,
}

impl ApplyPreview {
    pub fn is_blocked(&self) -> bool {
        self.conflicts.iter().any(|c| c.blocking)
    }
}

/// Apply result.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ApplyResult {
    /// What changed (== the preview's changes).
    pub preview: ApplyPreview,
    /// Undo label of the single journal step ("" when nothing changed: no step recorded).
    pub label: String,
    /// `project.undo_depth()` before / after (undo exactly: undo while depth > before).
    pub undo_depth_before: usize,
    pub undo_depth_after: usize,
}

/// Search filter.
#[derive(Debug, Clone, Default)]
pub struct PresetQuery {
    pub kind: Option<PresetKind>,
    /// Case-insensitive words over name, description, tags, author, id.
    pub text: String,
    pub tags: Vec<String>,
}

impl Library {
    /// `<library>/presets`.
    pub fn presets_dir(&self) -> PathBuf {
        self.root().join(crate::store::PRESETS_DIR)
    }
    /// Every preset (of a kind), sorted by kind then name.
    pub fn list_presets(&self, kind: Option<PresetKind>) -> Vec<PresetEntry> {
        self.search_presets(&PresetQuery { kind, ..Default::default() })
    }
    pub fn search_presets(&self, q: &PresetQuery) -> Vec<PresetEntry> {
        imp::search(self, q)
    }
    pub fn get_preset(&self, id: &PresetId) -> Result<PresetEntry> {
        imp::get(self, id)
    }
    /// By id, else by unique case-insensitive name.
    pub fn find_preset(&self, id_or_name: &str) -> Result<PresetEntry> {
        imp::find(self, id_or_name)
    }
    pub fn save_preset_from_project(&self, project: &Project, kind: PresetKind, sel: &PresetSelection, draft: PresetDraft) -> Result<PresetMeta> {
        imp::save_from_project(self, project, kind, sel, draft)
    }
    /// Dry run: the changes / conflicts `apply_preset` would produce. Writes nothing.
    pub fn preview_apply(&self, project: &Project, preset: &Preset, opts: &ApplyOptions) -> Result<ApplyPreview> {
        imp::plan(Some(self), project, preset, opts).map(|p| p.preview)
    }
    /// Apply as ONE undo step. Blocking conflicts -> `Error::Refused` and nothing changes.
    pub fn apply_preset(&self, project: &mut Project, preset: &Preset, opts: &ApplyOptions) -> Result<ApplyResult> {
        imp::apply(Some(self), project, preset, opts)
    }
    pub fn update_preset_meta(&self, meta: &PresetMeta) -> Result<PresetMeta> {
        imp::update_meta(self, meta)
    }
    pub fn export_preset_zip(&self, id: &PresetId, zip_path: impl AsRef<Path>) -> Result<PathBuf> {
        imp::export_zip(self, id, zip_path.as_ref())
    }
    /// Same id + content = no-op; same id, other content = fresh id unless `replace`.
    pub fn import_preset_zip(&self, zip_path: impl AsRef<Path>, replace: bool) -> Result<PresetMeta> {
        imp::import_zip(self, zip_path.as_ref(), replace)
    }
    /// Move a preset to `<library>/presets/parked/<id>_<n>`.
    pub fn park_preset(&self, id: &PresetId) -> Result<PathBuf> {
        imp::park(self, id)
    }
}

/// [`Library::preview_apply`] for presets that need no library files (every kind but material):
/// `upfit-cli meta set` / `lighting import-carcols` build a one-off preset and go through here.
pub fn preview_detached(project: &Project, preset: &Preset, opts: &ApplyOptions) -> Result<ApplyPreview> {
    imp::plan(None, project, preset, opts).map(|p| p.preview)
}

/// [`Library::apply_preset`] without a library (material presets are refused: their textures
/// live in the library).
pub fn apply_detached(project: &mut Project, preset: &Preset, opts: &ApplyOptions) -> Result<ApplyResult> {
    imp::apply(None, project, preset, opts)
}

/// Value of `field` in the project's `file` (`vehicles.meta` / `handling.meta` /
/// `carvariations.meta`) for its model; the same lookup meta presets use.
pub fn meta_field(scene: &upfit_scene::Scene, file: &str, field: &str) -> std::result::Result<Option<String>, String> {
    imp::meta_get(scene, file, field)
}

/// A preset that is not stored anywhere (CLI one-offs): fills the header for `body`.
pub fn detached_preset(name: &str, body: PresetBody) -> Preset {
    let kind = match &body {
        PresetBody::Material(_) => PresetKind::Material,
        PresetBody::Lighting(_) => PresetKind::Lighting,
        PresetBody::Extras(_) => PresetKind::Extras,
        PresetBody::Rig(_) => PresetKind::Rig,
        PresetBody::Meta(_) => PresetKind::Meta,
    };
    let now = upfit_project::time::now_rfc3339();
    Preset {
        meta: PresetMeta {
            format: PRESET_FORMAT,
            id: PresetId(String::new()),
            kind,
            name: name.into(),
            version: 1,
            content_hash: imp::body_hash(&body),
            description: String::new(),
            tags: vec![],
            credits: Credits::default(),
            source: String::new(),
            created: now.clone(),
            modified: now,
        },
        body,
    }
}

mod imp;
