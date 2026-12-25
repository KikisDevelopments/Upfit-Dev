//! Library parts that carry add-on data, and packs of several cars.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `part` of the script's `part_data(ctx, data, part)`: what is being saved to the library.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PartContents {
    pub name: String,
    pub sirens: Vec<u32>,
    pub extras: Vec<u32>,
    pub nodes: Vec<String>,
}

/// `part` of the script's `merge_part(ctx, data, part)`: a part that is being inserted. Fields of
/// the types `siren`, `extra`, `extras` and `node` in `data` already carry the project's numbers
/// and names; the lists are for what a script keeps in other fields.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PartInsert {
    pub name: String,
    pub data: Value,
    pub sirens: Vec<Moved>,
    pub extras: Vec<Moved>,
    pub nodes: Vec<MovedNode>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Moved {
    pub from: u32,
    /// None = the project had no free number for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MovedNode {
    pub from: String,
    pub to: String,
}

/// One line of the merge report.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MergeNote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub message: String,
}

/// Answer of `merge_part`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MergeResult {
    /// The project's data with the part's in it; None = nothing changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// Taken from the part.
    pub filled: Vec<MergeNote>,
    /// Could not be used in this project.
    pub skipped: Vec<MergeNote>,
    /// The project has its own value; it was kept.
    pub conflicts: Vec<MergeNote>,
}

/// `ctx.pack`, and the first argument of `export_pack`: the package holds several cars.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PackInfo {
    /// Resource folder name.
    pub name: String,
    /// Package (spawn) names of every car, in pack order.
    pub cars: Vec<String>,
}

/// A file of `export_pack`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PackFile {
    pub path: String,
    pub contents: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fxmanifest: Vec<String>,
}

/// First argument of `export_fleet`: cars exported together for single player. Each
/// has a package of its own.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FleetInfo {
    /// Package (spawn) names of every car, in the order of the export.
    pub cars: Vec<String>,
}

/// Answer of `export_fleet`: files for all cars, put into the package of `car`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FleetExport {
    pub car: String,
    pub files: Vec<PackFile>,
    pub findings: Vec<crate::Finding>,
}

/// Answer of `export_pack`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PackExport {
    pub files: Vec<PackFile>,
    pub findings: Vec<crate::Finding>,
}
