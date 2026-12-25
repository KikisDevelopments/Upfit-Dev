//! Credits model in a project and its aggregation into CREDITS.txt / README.md / forum
//! blocks (Asset Library).
//!
//! A project remembers every library asset it was built from in two document properties,
//! journaled like any other edit (`Op::SetSceneProp`), so they undo and survive crashes:
//!
//! * [`PROP_BASE`] `upfit.library.base` = JSON [`UsedAsset`] (set by "New project from base");
//! * [`PROP_PARTS`] `upfit.library.parts` = JSON array of [`UsedAsset`] (one per insert).
//!
//! Each entry carries the asset's credits verbatim, so the credits survive without the library.

use crate::asset::{AssetId, Credits, LicenseTerm, Provenance, Section};
use serde::{Deserialize, Serialize};

pub const PROP_BASE: &str = "upfit.library.base";
pub const PROP_PARTS: &str = "upfit.library.parts";

/// A library asset used by a project (provenance + credits snapshot).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UsedAsset {
    pub asset_id: AssetId,
    pub name: String,
    pub section: Section,
    pub version: u32,
    pub content_hash: String,
    pub category: String,
    pub credits: Credits,
    pub provenance: Provenance,
    /// RFC 3339 UTC time of the insert / project creation.
    pub used: String,
    /// Names of the top-level nodes the insert created (empty for a base).
    pub roots: Vec<String>,
}

/// Credits of one author, all their assets merged (credit lines deduped verbatim).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AuthorCredit {
    /// Display author ("Unknown author" when none was recorded).
    pub author: String,
    /// The author made the base model.
    pub base: bool,
    /// Distinct credit lines, first-seen order, verbatim.
    pub credit_lines: Vec<String>,
    /// Asset names (base first), deduped.
    pub assets: Vec<String>,
    pub urls: Vec<String>,
    pub terms: Vec<LicenseTerm>,
    pub terms_text: Vec<String>,
    pub donation_urls: Vec<String>,
    /// `(asset name, date + note)` for permission-required assets with permission recorded.
    pub permissions: Vec<(String, String)>,
}

/// Aggregated credits of a project.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CreditsReport {
    pub base: Option<UsedAsset>,
    pub parts: Vec<UsedAsset>,
    /// Grouped by author: base author first, then parts in insertion order of first appearance.
    pub authors: Vec<AuthorCredit>,
    /// Missing credit info, permission required but not obtained, unreadable props.
    pub warnings: Vec<String>,
    /// Asset names marked no-FiveM (the package builder warns when writing the FiveM layout).
    pub no_fivem: Vec<String>,
}

impl CreditsReport {
    pub fn is_empty(&self) -> bool {
        self.base.is_none() && self.parts.is_empty()
    }
    /// Warnings for the FiveM layout (one per no-FiveM asset).
    pub fn fivem_warnings(&self) -> Vec<String> {
        self.no_fivem.iter().map(|n| format!("credits: {n} is marked no-FiveM; do not ship the FiveM resource")).collect()
    }
}

/// Package header for the rendered texts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CreditsHeader {
    pub name: String,
    pub title: String,
    pub version: String,
    /// The package author (the person building the car).
    pub author: String,
    /// Extra free-text credit lines (`upfit.meta.credits`).
    pub extra: Vec<String>,
}

/// Copyable forum post block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ForumBlock {
    pub bbcode: String,
    pub plain: String,
}

/// Read the library provenance props of a document (missing = empty report).
pub fn credits_from_props(props: &[(String, String)]) -> CreditsReport {
    crate::credits_render::from_props(props)
}

/// [`credits_from_props`] of an open project.
pub fn credits_for(project: &upfit_project::Project) -> CreditsReport {
    credits_from_props(&project.scene().props)
}

/// `CREDITS.txt` (plain text).
pub fn render_credits_txt(report: &CreditsReport, header: &CreditsHeader) -> String {
    crate::credits_render::credits_txt(report, header)
}

/// `README.md` (Markdown).
pub fn render_readme_md(report: &CreditsReport, header: &CreditsHeader) -> String {
    crate::credits_render::readme_md(report, header)
}

/// Forum post block (BBCode + plain text).
pub fn render_forum_block(report: &CreditsReport, header: &CreditsHeader) -> ForumBlock {
    crate::credits_render::forum_block(report, header)
}
