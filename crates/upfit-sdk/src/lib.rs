//! # Upfit add-on SDK
//!
//! The stable, dependency-light contract between the Upfit host and its add-ons. An add-on
//! is a folder with a manifest (`addon.toml`, or `addon.json`) and one sandboxed Lua 5.4
//! entry script (default `main.lua`). Add-ons **never draw widgets**: they *declare*
//!
//! * **forms** ([`form::FormSpec`]: sections, typed fields with range / enum / default / help,
//!   lists = tables of sub-fields) that the host renders and stores,
//! * **actions** ([`form::ActionSpec`], buttons),
//! * **validators** (return [`Finding`]s),
//! * **exporters** (return [`ExportFile`]s: package-relative path + text; the host writes them),
//! * **importers** ([`form::ImporterSpec`]: receive file text the user picked, return form data),
//! * **preview states** ([`PreviewState`]: which extras are on/off and which sirens are
//!   lit/steady, so the host can show e.g. "Stage 2" on the model; v1.1 adds a time-varying
//!   [`PreviewPattern`] the host plays on the model).
//!
//! The host gives scripts a read-only [`host::VehicleContext`] (host API v1) and stores each
//! add-on's form data as JSON in the project scene property `upfit.addon.<id>` through the
//! journaled prop ops (undo/redo, autosave, crash replay). Scripts have no filesystem,
//! network, `os`, `io`, `debug` or C-module access.
//!
//! This crate holds only data types (serde, versioned by [`API_VERSION`]); the runtime and the
//! manager live in `upfit-addons`.
//!
//! Host API v2 adds, for manifests with `upfit_api = 2`: scene read / edit,
//! commands, panels and dialogs ([`ui`]), viewport requests ([`viewport`]) and checks with
//! findings ([`check`]), each behind its own [`Capability`].
//!
//! Versioning rule: a host runs add-ons of every major up to [`API_VERSION`]; v1 add-ons see
//! exactly the v1 surface. New optional fields are added with `#[serde(default)]`.

pub mod check;
pub mod form;
pub mod host;
pub mod limits;
pub mod manifest;
pub mod parts;
pub mod permission;
pub mod ui;
pub mod version;
pub mod viewport;

pub use check::{AddonFinding, CheckSpec, FixSpec};
pub use form::{ActionSpec, EnumOption, Field, FieldKind, FormSpec, ImporterSpec, Scope, Section};
pub use host::{ExtraInfo, MaterialInfo, NameProblem, NodeInfo, PackageInfo, SirenInfo, SirenSummary, VehicleContext, VehicleIdentity};
pub use manifest::{Capability, Manifest, ManifestError};
pub use parts::{MergeNote, MergeResult, Moved, MovedNode, FleetExport, FleetInfo, PackExport, PackFile, PackInfo, PartContents, PartInsert};
pub use permission::{PermissionCheck, PermissionFile, PermissionVerdict};
pub use ui::{CommandPlace, CommandSpec, LabelStyle, ListItem, NodeFilter, PanelKind, PanelSpec, PanelTree, UiEvent, Widget};
pub use version::Version;
pub use viewport::{Anchor, NodeDisplay, Overlay, PickKind, PickRequest, ViewportRequest};

use serde::{Deserialize, Serialize};

/// Newest host API major this build implements. A manifest's `upfit_api` names the major it
/// targets: 2, or 1 for the unchanged v1 surface.
pub const API_VERSION: u32 = 2;

/// Minor version of host API v2. Calls added later did not raise it: a script tests for
/// a call (`if upfit.scene.add_collision then`).
pub const API_V2_MINOR: u32 = 0;

/// Minor version of host API v1 (additive features). v1.1 added: XML helpers, the full
/// siren setting in `ctx`, siren-block rendering / reading, per-extra metadata, preview states
/// with a time-varying [`PreviewPattern`], `node` fields, fixed-row `list` tables and the LML
/// game-folder convention ([`LML_GAME_FOLDER`]). A manifest asking for `"1.1"` will not load on
/// a 1.0 host; `"1"` add-ons load everywhere.
pub const API_MINOR: u32 = 1;

/// LML packages: exported files under `gamefiles/` (layout `lml`) are copied by Lenny's Mod
/// Loader into the GTA V folder when the user installs the package (install.xml
/// `<ResourceFolders><GameFolder>gamefiles</GameFolder></ResourceFolders>`, written by the host
/// only when such a file exists). Use it for single-player plugin configs (DLS `plugins/DLS/`,
/// ELS `ELS/pack_default/`).
pub const LML_GAME_FOLDER: &str = "gamefiles";

/// Scene property prefix for add-on data: `upfit.addon.<id>`.
pub const DATA_PROP_PREFIX: &str = "upfit.addon.";

/// Scene property holding per-project enable overrides: JSON `{"<id>": true|false}`.
pub const PROJECT_ENABLE_PROP: &str = "upfit.addons.enabled";

/// Scene property key of an add-on's data.
pub fn data_prop_key(addon_id: &str) -> String {
    format!("{DATA_PROP_PREFIX}{addon_id}")
}

/// Severity of a validator finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// One validator result. `form` / `field` / `item` point the UI at the offending input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    /// Stable short code, e.g. `ULC/E1`.
    #[serde(default)]
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Index into a list field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<usize>,
}

/// Package layout an exported file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// LSPDFR / LML package (`lml/<name>/`).
    Lml,
    /// FiveM resource (`fivem/<name>/`).
    Fivem,
}

/// A file an exporter asks the host to write into a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportFile {
    pub layout: Layout,
    /// Relative path inside the layout root, `/`-separated (`ulc.lua`, `data/x.xml`). The host
    /// rejects absolute paths, `..`, drive letters and overwriting core files.
    pub path: String,
    pub contents: String,
    /// FiveM only: lines appended to the generated `fxmanifest.lua` (e.g. `file 'ulc.lua'`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fxmanifest: Vec<String>,
}

/// A named model state the host can preview: extras on/off, sirens lit/steady.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PreviewState {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub extras_on: Vec<u32>,
    #[serde(default)]
    pub extras_off: Vec<u32>,
    /// Siren numbers flashing per the siren setting.
    #[serde(default)]
    pub sirens_lit: Vec<u32>,
    /// Siren numbers on steady.
    #[serde(default)]
    pub sirens_steady: Vec<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// v1.1: a time-varying flash pattern the host plays on the model while the state is shown
    /// (absent = static on/off state, as in v1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<PreviewPattern>,
}

/// A flash pattern (v1.1) on carcols' sequencer clock: 32 steps per sequencer, stepped at
/// `bpm` x `time_multiplier` (the lighting editor's playback clock). Bit `31 - step` of a
/// sequencer is step `step` (carcols order: the first step is the highest bit).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PreviewPattern {
    /// Sequencer BPM (carcols `sequencerBpm`); 0 = the project's siren setting BPM, else 220.
    #[serde(default)]
    pub bpm: u32,
    /// carcols `timeMultiplier` (0 = 1).
    #[serde(default)]
    pub time_multiplier: f32,
    /// A complete carcols-shaped siren setting (the JSON of `upfit.siren_setting(...)`) the host
    /// plays INSTEAD of the project's while the state is shown (DLS stages embed one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siren_setting: Option<serde_json::Value>,
    /// Per-siren flash tracks, applied on top of `siren_setting` (or of the project's setting).
    /// Sirens of that setting without a track stay dark.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sirens: Vec<PatternTrack>,
    /// Per-extra tracks: the extra is shown on lit steps, hidden on dark steps (ELS switches
    /// extras, not siren rows).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<PatternTrack>,
    /// Shown next to the state (e.g. "approximation: ELS's own pattern 132 is not reproduced").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// One sequencer track: siren number or extra number + 32-bit sequencer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PatternTrack {
    /// Siren number (`sirens`) or extra number (`extras`).
    pub id: u32,
    /// 32-bit carcols sequencer (decimal in the files; first step = highest bit).
    pub sequencer: u32,
    /// Flashes per step (carcols `multiples`; 0 = 1).
    #[serde(default)]
    pub multiples: u8,
    /// Siren tracks: `#RRGGBB` override of the lamp colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// `time_multiplier` is never NaN in practice (serde input); equality is the derived field-wise
/// one, so `PreviewState` keeps its v1 `Eq`.
impl Eq for PreviewPattern {}

impl PreviewPattern {
    /// Step (0-31) at time `t` seconds on the carcols clock (one step per beat, as
    /// `upfit_meta::carcols::step_at`).
    pub fn step_at(&self, t: f32, default_bpm: u32) -> usize {
        let bpm = if self.bpm == 0 { default_bpm.max(1) } else { self.bpm };
        let tm = if self.time_multiplier <= 0.0 { 1.0 } else { self.time_multiplier };
        let steps = (t.max(0.0) * bpm as f32 / 60.0 * tm).floor() as u64;
        (steps % 32) as usize
    }
}

/// Bit of `seq` at `step` (0 = first step = bit 31).
pub fn seq_bit(seq: u32, step: usize) -> bool {
    step < 32 && (seq >> (31 - step)) & 1 == 1
}

/// Result of an action (button): optionally new form data (committed as one undo step by the
/// host) and messages to show.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ActionResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(default)]
    pub messages: Vec<Finding>,
}

/// Everything static an add-on script declares (read once at load).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AddonSpec {
    #[serde(default)]
    pub forms: Vec<FormSpec>,
    #[serde(default)]
    pub actions: Vec<ActionSpec>,
    #[serde(default)]
    pub importers: Vec<ImporterSpec>,
    /// v2, capability `commands`.
    #[serde(default)]
    pub commands: Vec<CommandSpec>,
    /// v2, capability `panel`.
    #[serde(default)]
    pub panels: Vec<PanelSpec>,
    /// v2, capability `findings`.
    #[serde(default)]
    pub checks: Vec<CheckSpec>,
}

impl AddonSpec {
    /// Ids, counts and texts of the v2 declarations.
    pub fn validate(&self) -> Result<(), String> {
        ui::check_commands(&self.commands)?;
        ui::check_ids("panel", self.panels.iter().map(|p| p.id.as_str()), limits::PANELS)?;
        check::check_checks(&self.checks)
    }
}
