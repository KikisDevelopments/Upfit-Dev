//! `asset.json` schema (format 1) and the small value types around it.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Current `asset.json` / `library.json` format version.
pub const ASSET_FORMAT: u32 = 1;

/// Stable asset id: lowercase slug of the name + `-` + 8 hex digits
/// (e.g. `legacy-lightbar-3f2a9c1d`). Also the asset's folder name. Never reused;
/// re-saving an asset under the same id bumps [`AssetMeta::version`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct AssetId(pub String);

impl AssetId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for AssetId {
    fn from(s: &str) -> Self {
        AssetId(s.to_string())
    }
}

/// The three library sections. Folder names: `bases/`, `vehicle-parts/`, `universal-parts/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    /// Clean whole cars. Read-only: "New project from base" copies.
    Base,
    /// Parts made for one base model (`AssetMeta::fits_base`).
    Vehicle,
    /// Parts that fit anything (lightbars, antennas, spotlights, radios, consoles, plates...).
    #[default]
    Universal,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Base, Section::Vehicle, Section::Universal];
    /// Folder below the library root.
    pub fn dir_name(self) -> &'static str {
        match self {
            Section::Base => "bases",
            Section::Vehicle => "vehicle-parts",
            Section::Universal => "universal-parts",
        }
    }
    /// UI label.
    pub fn label(self) -> &'static str {
        match self {
            Section::Base => "Base models",
            Section::Vehicle => "Vehicle-specific parts",
            Section::Universal => "Universal parts",
        }
    }
    /// Parse `base|vehicle|universal` (CLI); also accepts the folder names.
    pub fn parse(s: &str) -> Option<Section> {
        match s.trim().to_ascii_lowercase().as_str() {
            "base" | "bases" => Some(Section::Base),
            "vehicle" | "vehicle-parts" | "vehicle_specific" | "vehicle-specific" => Some(Section::Vehicle),
            "universal" | "universal-parts" => Some(Section::Universal),
            _ => None,
        }
    }
}

/// Suggested categories for universal parts (free text is allowed too).
pub const CATEGORIES: &[&str] = &["lightbar", "antenna", "spotlight", "radio", "console", "plate", "pushbar", "light", "interior", "equipment", "wheel", "other"];

/// One licence / permission term. A credit can carry several (e.g. no-reupload + no-FiveM).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LicenseTerm {
    /// Free to use with credit.
    Free,
    /// Use needs the author's permission (see `Credits::permission_obtained`).
    PermissionRequired,
    /// Do not re-upload the asset itself.
    NoReupload,
    /// Not for FiveM servers (package warns when building the FiveM layout).
    #[serde(rename = "no-fivem")]
    NoFivem,
    /// Author asks for a donation (`Credits::donation_url`).
    Donation,
}

impl LicenseTerm {
    pub const ALL: [LicenseTerm; 5] = [LicenseTerm::Free, LicenseTerm::PermissionRequired, LicenseTerm::NoReupload, LicenseTerm::NoFivem, LicenseTerm::Donation];
    pub fn label(self) -> &'static str {
        match self {
            LicenseTerm::Free => "Free (credit required)",
            LicenseTerm::PermissionRequired => "Permission required",
            LicenseTerm::NoReupload => "No re-upload",
            LicenseTerm::NoFivem => "Not for FiveM",
            LicenseTerm::Donation => "Donation link",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            LicenseTerm::Free => "free",
            LicenseTerm::PermissionRequired => "permission-required",
            LicenseTerm::NoReupload => "no-reupload",
            LicenseTerm::NoFivem => "no-fivem",
            LicenseTerm::Donation => "donation",
        }
    }
    /// Parse a key (`free`, `permission-required`, `no-reupload`, `no-fivem`, `donation`).
    pub fn parse(s: &str) -> Option<LicenseTerm> {
        let k = s.trim().to_ascii_lowercase().replace('_', "-");
        LicenseTerm::ALL.into_iter().find(|t| t.key() == k || (k == "permission" && *t == LicenseTerm::PermissionRequired))
    }
}

/// Credits of one asset. Everything optional except that an asset without `author`
/// and `credit_line` raises a package warning.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Credits {
    pub author: String,
    /// Credit line VERBATIM as the author wants it (never reformatted).
    pub credit_line: String,
    pub source_url: String,
    pub terms: Vec<LicenseTerm>,
    /// Free-text licence / permission terms (copied verbatim).
    pub terms_text: String,
    pub donation_url: String,
    /// Date permission was obtained (`YYYY-MM-DD`, free text accepted); empty = not obtained.
    pub permission_obtained: String,
    /// How / from whom (e.g. "Discord DM").
    pub permission_note: String,
}

impl Credits {
    pub fn is_empty(&self) -> bool {
        self.author.trim().is_empty() && self.credit_line.trim().is_empty() && self.source_url.trim().is_empty()
    }
    pub fn has(&self, t: LicenseTerm) -> bool {
        self.terms.contains(&t)
    }
    /// THE "missing credit" rule (the app's MISSING CREDIT chip and the package
    /// warnings use it): an asset needs both an author and a credit line. A credit line is
    /// required even when the author is set, because the credit line is what CREDITS.txt quotes.
    pub fn credit_missing(&self) -> bool {
        self.author.trim().is_empty() || self.credit_line.trim().is_empty()
    }
    /// Permission-required and no permission date recorded.
    pub fn permission_missing(&self) -> bool {
        self.has(LicenseTerm::PermissionRequired) && self.permission_obtained.trim().is_empty()
    }
}

/// Where an asset came from (whole-file provenance for bases, also kept for parts).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Provenance {
    /// Source file name (`car.z3d`, `Foo.upfit`), no directory.
    pub source_file: String,
    /// XXH3-128 hex of the source file bytes (z3d) or of its scene.json (project); may be empty.
    pub source_hash: String,
    /// RFC 3339 UTC time the asset was saved into the library.
    pub added: String,
    /// Who saved it (library user), free text.
    pub added_by: String,
}

/// Where a part sits: a bone (node) name in the target project + a local offset. An insert goes
/// under that bone only when the caller names it (`InsertOptions::attach_bone`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Attach {
    /// Bone / node name, e.g. `roof`, `bumper_f`, `chassis`. Empty = scene root.
    pub bone: String,
    /// Offset (metres) of the part root relative to the bone.
    pub offset: [f32; 3],
    /// Rotation (degrees, XYZ Euler) relative to the bone.
    pub rotation_deg: [f32; 3],
}

/// `asset.json` (format 1). Human-readable, pretty-printed, field order fixed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetMeta {
    pub format: u32,
    pub id: AssetId,
    pub name: String,
    pub section: Section,
    /// Version, 1 on first save, +1 each time the asset's content is re-saved under the same id.
    pub version: u32,
    /// XXH3-128 hex over the asset's scene content (geometry, materials, textures, nodes).
    pub content_hash: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Vehicle-specific parts: the base they fit (asset id or free model name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fits_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<Attach>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub credits: Credits,
    #[serde(default)]
    pub provenance: Provenance,
    /// RFC 3339 UTC.
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub modified: String,
    /// Statistics for the browser (filled on save).
    #[serde(default)]
    pub stats: AssetStats,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetStats {
    pub nodes: usize,
    pub meshes: usize,
    pub triangles: usize,
    pub materials: usize,
    pub textures: usize,
    /// Siren bones (`sirenN`) in the asset, sorted.
    pub sirens: Vec<u32>,
    /// World-space AABB of the asset's meshes (metres, scene space) at save time; None for
    /// assets saved in older versions or without geometry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<PartBounds>,
}

/// Axis-aligned bounds `[min, max]` (metres).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PartBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

// bounds are finite (computed from mesh positions), so equality is total
impl Eq for PartBounds {}

impl PartBounds {
    pub fn size(&self) -> [f32; 3] {
        [self.max[0] - self.min[0], self.max[1] - self.min[1], self.max[2] - self.min[2]]
    }
}

/// What the caller supplies when saving an asset (everything else is computed).
#[derive(Debug, Clone, Default)]
pub struct AssetDraft {
    pub name: String,
    /// Ignored by `save_base` (always `Base`).
    pub section: Section,
    pub category: String,
    pub tags: Vec<String>,
    pub fits_base: Option<String>,
    pub attach: Option<Attach>,
    pub description: String,
    pub credits: Credits,
    pub provenance: Provenance,
    /// Re-save over an existing asset (same id, version + 1). None = new asset.
    pub replace: Option<AssetId>,
}
