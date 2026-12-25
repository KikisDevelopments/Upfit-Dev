//! Model health report: how heavy is this car compared with vanilla, and what will
//! hurt in game. A pure function of the scene (+ optionally the exported files); the app shows
//! it as the "Model health" panel next to Preflight, the CLI as `upfit-cli health`.
//!
//! # API (stable)
//!
//! | step | call |
//! |---|---|
//! | from a scene (no export) | [`health_report`] (`&Scene`, [`HealthOptions`]) -> [`HealthReport`] |
//! | from a scene + its export (adds file sizes, real geometry / vertex-buffer sizes) | [`health_report_with_export`] |
//! | from exported files only (author / vanilla `.yft` + `.ytd`) | [`health_report_files`] |
//! | thresholds | [`Thresholds::default`] (every number + its source), [`Thresholds::load_json`] / [`Thresholds::merge_json`] (override file, partial) |
//! | output | [`HealthReport::to_json`], [`HealthReport::text`] |
//!
//! Every [`Finding`] carries the measured number, the reference number and where the reference
//! comes from (a vanilla corpus measurement, a report, an in-game proof). The overall
//! [`Grade`] is the worst finding; [`StutterHeuristic`] is explicitly a heuristic.

use std::path::Path;

pub mod measure;

use serde::{Deserialize, Serialize};
use upfit_scene::Scene;

/// Finding severity (ordered).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Severe,
}

/// Overall grade = worst finding (A = only info, B = warnings, C = 3+ warnings, D = severe).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Grade {
    A,
    B,
    C,
    D,
}

/// One graded finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// Stable id (`lod.l0.triangles`, `vb.size`, `tex.npot`, ...).
    pub id: String,
    pub severity: Severity,
    /// One-line plain-language explanation.
    pub message: String,
    /// What was measured (number).
    pub measured: f64,
    /// The reference it was compared with.
    pub reference: f64,
    /// Unit of both numbers (`triangles`, `bytes`, `count`, ...).
    pub unit: String,
    /// Where the reference comes from (report / corpus measurement / in-game proof).
    pub source: String,
    /// Optional subject (texture / geometry / bone name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
}

/// Reference number + its source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub value: f64,
    pub source: String,
}

/// Vanilla per-LOD medians for one vehicle class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassMedians {
    /// Vehicle class (`VC_EMERGENCY`, `VC_SEDAN`, ... or `all`).
    pub class: String,
    /// Cars measured.
    pub samples: usize,
    /// Triangles per LOD slot L0 (`_hi` High), L1 (High), L2 (Med), L3 (Low), L4 (VLow).
    pub triangles: [f64; 5],
    pub vertices: [f64; 5],
    /// Corpus maxima (for the severe threshold).
    pub triangles_max: [f64; 5],
}

/// Every threshold the report uses (one table; serde, overridable from JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    /// Where the per-class medians come from.
    pub lod_source: String,
    pub classes: Vec<ClassMedians>,
    /// Per LOD: Info above `median * lod_warn_ratio`, Warning above the class's corpus maximum,
    /// Severe above `corpus maximum * lod_severe_ratio`.
    pub lod_warn_ratio: f64,
    pub lod_severe_ratio: f64,
    /// Vertex buffer bytes per geometry (severe above).
    pub vertex_buffer_bytes: Reference,
    /// Index buffer bytes per geometry (warning above).
    pub index_buffer_bytes: Reference,
    /// Shaders per drawable: warning above the vanilla max, severe above the proven-safe max.
    pub shaders_vanilla_max: Reference,
    pub shaders_proven_max: Reference,
    /// Geometries per drawable (warning above).
    pub geometries_max: Reference,
    /// Bones (warning above).
    pub bones_max: Reference,
    /// Extras (`extra_1..12` + `extra_ten`).
    pub extras_max: Reference,
    /// Siren limit when the project sets none.
    pub sirens_default_limit: Reference,
    /// Total texture bytes of the base `.ytd` (warning above).
    pub ytd_bytes: Reference,
    /// Total texture memory (all textures, `.ytd` + `+hi.ytd`): Warning above / Severe above.
    pub texture_bytes_warn: Reference,
    pub texture_bytes_severe: Reference,
    /// Largest texture edge (warning above).
    pub texture_max_dim: Reference,
    /// Collision polygons (warning above).
    pub collision_polys_max: Reference,
    /// Stutter heuristic weights (see [`StutterHeuristic`]).
    pub stutter_l0_triangles: f64,
    pub stutter_texture_bytes: f64,
    pub stutter_shaders: f64,
    /// Heuristic score above which `StutterHeuristic::likely` is set.
    pub stutter_limit: f64,
}

/// Options.
#[derive(Debug, Clone, Default)]
pub struct HealthOptions {
    /// Vehicle class for the LOD medians (None = from the project's vehicles.meta, else `all`).
    pub class: Option<String>,
    /// Thresholds (None = [`Thresholds::default`]).
    pub thresholds: Option<Thresholds>,
}

/// Per-LOD numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LodHealth {
    /// 0..4 (L0 = `_hi`).
    pub level: u8,
    pub present: bool,
    pub meshes: usize,
    pub triangles: usize,
    pub vertices: usize,
    /// Exported geometries (only with an export).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometries: Option<usize>,
    /// Vanilla median for the class.
    pub median_triangles: f64,
    pub median_vertices: f64,
}

/// One texture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TextureHealth {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub mips: u32,
    /// Memory incl. mips (bytes).
    pub bytes: u64,
    pub oversized: bool,
    pub non_power_of_two: bool,
    pub no_mips: bool,
}

/// One exported geometry's buffers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BufferHealth {
    /// `<file> <slot> #<geometry> <shader>`.
    pub geometry: String,
    pub vertices: usize,
    pub vertex_stride: usize,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
}

/// Collision numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CollisionHealth {
    /// `[COL]` / collision mesh nodes (scene) or physics children (export).
    pub bounds: usize,
    pub polygons: usize,
}

/// "Will stutter on low-end hardware" — a HEURISTIC, not a measurement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StutterHeuristic {
    /// Weighted load score (1.0 = a heavy vanilla car).
    pub score: f64,
    pub likely: bool,
    /// Always starts with "heuristic:".
    pub explanation: String,
}

/// The report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HealthReport {
    pub name: String,
    pub class: String,
    pub lods: Vec<LodHealth>,
    pub materials: usize,
    /// Distinct shaders (scene) / per drawable max (export).
    pub shaders: usize,
    pub geometries: usize,
    pub bones: usize,
    pub extras: Vec<String>,
    pub sirens: usize,
    pub siren_limit: usize,
    pub collision: CollisionHealth,
    pub textures: Vec<TextureHealth>,
    pub texture_bytes: u64,
    #[serde(default)]
    pub buffers: Vec<BufferHealth>,
    /// (file, bytes) after export.
    #[serde(default)]
    pub files: Vec<(String, u64)>,
    pub findings: Vec<Finding>,
    pub grade: Grade,
    pub stutter: StutterHeuristic,
    /// Structured culprits of findings, parallel to `findings` by index: which
    /// nodes / materials / textures / LOD the app should select. Additive; empty for findings
    /// without a target and for file-only reports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<FindingTargets>,
}

/// One scene node named by a finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TargetNode {
    /// Scene node index (the mesh node; for a missing LOD: the part's L0 node).
    pub node: usize,
    pub name: String,
    pub triangles: usize,
    /// Share of the finding's total (0..1), e.g. of the level's triangles.
    pub share: f64,
}

/// Structured targets of the finding `findings[finding]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FindingTargets {
    /// Index into [`HealthReport::findings`].
    pub finding: usize,
    /// The finding's id (redundant, for lookups).
    pub id: String,
    /// LOD level the finding is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// Culprit meshes, heaviest first (per-LOD triangle findings: top meshes by triangles).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<TargetNode>,
    /// Scene material indices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<usize>,
    /// Texture names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<String>,
}

impl Default for Grade {
    fn default() -> Self {
        Grade::A
    }
}

/// Health of a scene (nothing exported; buffer sizes need an export, see [`health_report_with_export`]).
pub fn health_report(scene: &Scene, opts: &HealthOptions) -> HealthReport {
    imp::from_scene(scene, None, opts)
}

/// Health of a scene with its export (`upfit_export::export_vehicle` output): adds real
/// geometry counts, vertex / index buffer sizes, shader counts per drawable and file sizes.
pub fn health_report_with_export(scene: &Scene, export: &crate::ExportOutput, opts: &HealthOptions) -> HealthReport {
    imp::from_scene(scene, Some(export), opts)
}

/// Health of exported files only (`<dir>/<name>.yft`, `_hi.yft`, `.ytd`, `+hi.ytd`), e.g. an
/// author's working export. `<name>.yft` must exist; the others are optional.
pub fn health_report_files(dir: &Path, name: &str, opts: &HealthOptions) -> Result<HealthReport, String> {
    imp::from_files(dir, name, opts)
}

mod imp;

impl Thresholds {
    /// Read a full or partial thresholds JSON (missing keys keep the defaults).
    pub fn load_json(path: &Path) -> Result<Thresholds, String> {
        let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Thresholds::default().merge_json(&t)
    }
    /// Overlay a (partial) JSON object onto these thresholds.
    pub fn merge_json(&self, json: &str) -> Result<Thresholds, String> {
        let over: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut base = serde_json::to_value(self).map_err(|e| e.to_string())?;
        merge(&mut base, over);
        serde_json::from_value(base).map_err(|e| e.to_string())
    }
    /// Medians for a class (falls back to `all`).
    pub fn class(&self, class: &str) -> Option<&ClassMedians> {
        self.classes.iter().find(|c| c.class.eq_ignore_ascii_case(class)).or_else(|| self.classes.iter().find(|c| c.class == "all"))
    }
}

fn merge(a: &mut serde_json::Value, b: serde_json::Value) {
    match (a, b) {
        (serde_json::Value::Object(x), serde_json::Value::Object(y)) => {
            for (k, v) in y {
                merge(x.entry(k).or_insert(serde_json::Value::Null), v);
            }
        }
        (a, b) => *a = b,
    }
}

/// The measured vanilla table (`examples/health_corpus`, committed).
pub const VANILLA_TABLE: &str = include_str!("../data/health_vanilla.json");

impl Default for Thresholds {
    fn default() -> Self {
        imp::default_thresholds()
    }
}

impl HealthReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    /// Plain-text report (CLI).
    pub fn text(&self) -> String {
        imp::text(self)
    }
    pub fn count(&self, s: Severity) -> usize {
        self.findings.iter().filter(|f| f.severity == s).count()
    }
    /// Structured targets of `findings[index]`.
    pub fn targets_for(&self, index: usize) -> Option<&FindingTargets> {
        self.targets.iter().find(|t| t.finding == index)
    }
}
