//! Auto-LOD for Upfit vehicle projects.
//!
//! Generates L1..L4 from L0 for every part of a vehicle scene, stored as ordinary LOD nodes in
//! the project's existing LOD convention, so the exporter and model health pick them up exactly
//! like hand-made LODs.
//!
//! # How LODs look in a scene (unchanged convention)
//! * ZModeler compound: a [`NodeKind::Compound`](upfit_scene::NodeKind) node (= bone) whose
//!   slot children carry [`LodSlot`](upfit_scene::LodSlot) masks 1/2/4/8/16 = L0..L4
//!   (`bodyshell_L0`, `bodyshell_L1`, ...). An auto LOD is a new slot child of the same compound
//!   with mask `1 << level`, named `<base>_L<level>`.
//! * Free mesh nodes: level from the name suffix (` L1` / `_L1`); an auto LOD is a sibling mesh
//!   node `<base>_L<level>` under the same parent (same bone after `clean_name`).
//! * Every auto LOD node carries the node property [`PROP_AUTO`] (JSON [`AutoLodInfo`]: level,
//!   source L0 name, L0 content hash, action, accepted flag). Nodes without it are *manual* and
//!   are never touched unless [`LodOptions::overwrite_manual`] is set.
//! * Rules and per-part overrides live in the scene property [`PROP_RULES`] (JSON
//!   [`LodRules`]), edited through the journaled `SetSceneProp` op ([`rules_edit`]).
//!
//! # Workflow (all pure except the `Project` wrappers)
//! ```text
//! let opts  = LodOptions::preset(Preset::VanillaLike);
//! let plan  = plan_lods(scene, &opts)?;                    // per part x level: action, target, estimate
//! let gen   = compute_lods(scene, &plan, &Control::none())?; // worker thread; progress + cancel
//! //   gen.edit   : one SceneEdit (apply to the app document / History = ONE undo step)
//! //   gen.result : LodResult (per-LOD numbers vs target vs vanilla median, error, cracks)
//! project.execute_scene_edit(&gen.edit)?;                  // journal it (or: generate_lods(project, &plan, ctl))
//! stale_lods(project.scene());                             // auto LODs whose L0 changed since
//! accept_edit(scene, &LodSelection::PartLevel { l0: n, level: 2 }); // mark reviewed (one step)
//! reject_edit(scene, &LodSelection::Level(4));             // remove those auto LODs (one step)
//! ```
//! Generation replaces only auto LODs (accepted ones only when stale or
//! [`LodOptions::replace_accepted`]); undo restores a byte-identical scene document.
//!
//! # Modules
//! * [`classify`] part categories from node/bone names, materials/shaders and size.
//! * [`rules`] default per-category x level rules (vanilla-derived), overrides, JSON prop.
//! * [`targets`] vanilla per-class LOD ratios (`data/lod_vanilla.json`, `examples/lod_corpus`).
//! * [`simplify`] attribute-aware, seam/paint/skin-preserving decimation of one part.
//! * [`far`] L2 to L4: the whole car reduced as one surface, then handed back to its parts.
//! * [`metrics`] geometric error, crack metric, degenerate checks.
#![forbid(unsafe_code)]

pub mod classify;
pub mod far;
pub mod metrics;
pub mod rules;
pub mod seams;
pub mod simplify;
pub mod targets;
pub mod workflow;

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

pub use classify::{classify_part, PartCategory};
pub use rules::{CategoryRule, LevelRule, LodAction, LodRules, PartOverride};
pub use workflow::{
    accept_edit, accept_lods, auto_lods, compute_lods, generate_lods, is_noop, keep_fresh_after_axis_edit, keep_fresh_after_copy, lod_name, plan_lods, PROP_DROPPED, reject_edit, reject_lods, rules_edit, stale_lods, AutoLod,
};

/// Node property marking an auto-generated LOD (JSON [`AutoLodInfo`]).
pub const PROP_AUTO: &str = "upfit.lod.auto";
/// Scene property holding the project's LOD rules + per-part overrides (JSON [`LodRules`]).
pub const PROP_RULES: &str = "upfit.lod.rules";
/// Generator version written into [`AutoLodInfo::generator`].
pub const GENERATOR_VERSION: u32 = 3;

/// Errors of the auto-LOD API.
#[derive(Debug, thiserror::Error)]
pub enum LodError {
    /// API landed, body not built yet (only during the first commits of batch 40).
    #[error("auto-LOD: not implemented yet")]
    NotImplemented,
    /// The cancel flag was raised; nothing was changed.
    #[error("auto-LOD cancelled")]
    Cancelled,
    /// The scene has no L0 meshes to build from.
    #[error("no L0 meshes found")]
    NoL0,
    /// Bad rules JSON / options.
    #[error("invalid LOD settings: {0}")]
    Invalid(String),
    /// Applying the edit failed (scene unchanged).
    #[error("scene edit failed: {0}")]
    Edit(String),
    /// Project journal / blob error (project unchanged).
    #[error("project: {0}")]
    Project(#[from] upfit_project::Error),
}

/// Target preset: how far each LOD is reduced relative to the vanilla class ratio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Vanilla class median ratio LN/L0 (measured on the vanilla corpus).
    #[default]
    VanillaLike,
    /// Fewer triangles: [`Preset::factor`] x the vanilla ratio.
    Lighter,
    /// More triangles: [`Preset::factor`] x the vanilla ratio (capped at L0).
    Heavier,
}

impl Preset {
    /// Multiplier applied to the vanilla LN/L0 ratio (Lighter 0.6, Vanilla-like 1.0, Heavier 1.6).
    pub fn factor(self) -> f32 {
        match self {
            Preset::VanillaLike => 1.0,
            Preset::Lighter => 0.6,
            Preset::Heavier => 1.6,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Preset::VanillaLike => "Vanilla-like",
            Preset::Lighter => "Lighter",
            Preset::Heavier => "Heavier",
        }
    }
    pub const ALL: [Preset; 3] = [Preset::VanillaLike, Preset::Lighter, Preset::Heavier];
}

/// Explicit per-level budget (overrides the preset for that level).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Budget {
    /// Whole-vehicle triangle count at this level.
    Triangles(u32),
    /// Ratio of the L0 triangle count (0..1].
    Ratio(f32),
}

/// Options of [`plan_lods`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LodOptions {
    pub preset: Preset,
    /// Levels to generate (subset of 1..=4). Default all four.
    pub levels: Vec<u8>,
    /// Vanilla class whose ratios/medians are the targets (`"emergency"`, `"sedan"`, ...).
    /// `None` = from the project's vehicles.meta prop (`vehicleClass`), else `"emergency"` when
    /// the model has siren bones, else the all-car median (`"all"`).
    pub class: Option<String>,
    /// Explicit budgets, index = level (0 unused).
    pub budgets: [Option<Budget>; 5],
    /// Rules to use. `None` = the scene's [`PROP_RULES`] prop, else [`LodRules::default`].
    pub rules: Option<LodRules>,
    /// Also replace hand-made (non-auto) LOD nodes of the levels being generated.
    pub overwrite_manual: bool,
    /// Also replace accepted auto LODs whose L0 is unchanged.
    pub replace_accepted: bool,
    /// L4 as ONE closed hull (vanilla VLow): the body shell, panels, bumpers and glass
    /// are merged into a single mesh on the largest body-shell part and decimated together, so
    /// dropping doors / bumpers / glass at L4 leaves no see-through openings or cracked seams.
    /// Off = every part decimated on its own.
    #[serde(default = "yes")]
    pub l4_hull: bool,
    /// L3 without the interior: what cannot be seen from outside the closed car (windows count as
    /// walls) is left out, as most of the game's own cars do, the rest is reduced as one surface
    /// ([`far`]) and a dark filling stands behind the windows. On by default. Off = every part on
    /// its own with its interior, which ends far above the target.
    #[serde(default = "yes")]
    pub l3_no_interior: bool,
    /// Convert a plain mesh part to a compound first, so its LODs become slots of one part
    /// instead of separate parts named `_L1`... Same undo step.
    #[serde(default)]
    pub compound: bool,
}

fn yes() -> bool {
    true
}

impl Default for LodOptions {
    fn default() -> Self {
        LodOptions { preset: Preset::VanillaLike, levels: vec![1, 2, 3, 4], class: None, budgets: [None; 5], rules: None, overwrite_manual: false, replace_accepted: false, l4_hull: true, l3_no_interior: true, compound: false }
    }
}

impl LodOptions {
    pub fn preset(p: Preset) -> Self {
        LodOptions { preset: p, ..Default::default() }
    }
}

/// What exists today in a part's LOD slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Existing {
    None,
    /// Hand-made LOD node (scene index).
    Manual { node: usize, triangles: usize },
    /// Auto LOD node (scene index).
    Auto { node: usize, triangles: usize, stale: bool, accepted: bool },
}

/// Plan of one part at one level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartLevelPlan {
    pub level: u8,
    pub action: LodAction,
    pub existing: Existing,
    /// True when generation writes (adds or replaces) this LOD.
    pub write: bool,
    /// Triangle target for this part at this level (0 for Drop).
    pub target: usize,
    /// Expected triangles after generation (target clamped by the part's simplification floor;
    /// for kept existing LODs: their count).
    pub estimate: usize,
    /// Why (`"auto: missing"`, `"manual LOD kept"`, `"rule drop"`, ...).
    pub reason: String,
    /// L4 hull: on the hull's owner, the plan part indices merged into its L4 mesh
    /// (owner first); empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hull: Vec<usize>,
}

/// Plan of one part (one L0 mesh node).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartPlan {
    /// Scene index of the L0 mesh node.
    pub l0_node: usize,
    pub name: String,
    /// Bone the part is skinned to (exporter `clean_name`).
    pub bone: String,
    pub category: PartCategory,
    /// Human-readable reason of the classification (`"name: door_dside_f"`, `"shader: glass"`).
    pub category_source: String,
    pub l0_triangles: usize,
    pub l0_vertices: usize,
    /// Content hash of the L0 (geometry + materials + vertex IDs) the plan was made from.
    pub l0_hash: String,
    /// Levels 1..=4 in order (only the levels in [`LodOptions::levels`]).
    pub lods: Vec<PartLevelPlan>,
}

/// Whole-vehicle numbers of one level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelPlan {
    pub level: u8,
    pub l0_triangles: usize,
    /// Whole-vehicle triangle target at this level.
    pub target: usize,
    /// Vanilla class median triangles at this level (health_vanilla.json / lod_vanilla.json).
    pub vanilla_median: Option<usize>,
    /// Vanilla class median ratio LN/L0 the target was derived from.
    pub vanilla_ratio: Option<f32>,
    /// Sum of the parts' estimates.
    pub estimate: usize,
    /// Triangles in kept manual / accepted LODs at this level.
    pub kept: usize,
}

/// Result of [`plan_lods`]: what [`compute_lods`] will do. Serialisable for the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LodPlan {
    pub class: String,
    pub preset: Preset,
    pub options: LodOptions,
    pub rules: LodRules,
    pub levels: Vec<LevelPlan>,
    pub parts: Vec<PartPlan>,
    pub warnings: Vec<String>,
}

/// Crack metric. Cracks between separately simplified parts can only open where two parts
/// touch: `shared_*` counts those vertices (locked; `shared_moved` must be 0). `moved` /
/// `max_gap` describe how much the part's own open outline was simplified (model units).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct CrackMetric {
    /// Open-border vertices of the source.
    pub border_vertices: usize,
    /// Open-border vertices whose position no longer exists in the result (outline change).
    pub moved: usize,
    /// Largest distance of such a vertex to the result's border.
    pub max_gap: f32,
    /// Source vertices that coincide (within 0.5 mm, world space) with a vertex of ANOTHER part:
    /// the joins where a crack could open. They are locked.
    #[serde(default)]
    pub shared_vertices: usize,
    /// Shared vertices missing from the result (0 = no crack between parts; only an L4 rule
    /// that allows sloppy clustering may trade joins for budget).
    #[serde(default)]
    pub shared_moved: usize,
    /// Largest distance of a missing shared vertex to the result (model units).
    #[serde(default)]
    pub shared_max_gap: f32,
}

/// Per-part outcome at one level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartReport {
    pub name: String,
    pub level: u8,
    pub category: PartCategory,
    pub action: LodAction,
    pub source_triangles: usize,
    pub target: usize,
    pub triangles: usize,
    pub vertices: usize,
    /// Max geometric deviation (model units, one-sided Hausdorff estimate result -> source).
    pub max_error: f32,
    pub crack: CrackMetric,
    /// Scene index of the written node (None for drop / kept).
    pub node: Option<usize>,
    pub warnings: Vec<String>,
    /// Why this part stopped above its target (None = within 25 %), in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<String>,
}

/// One part that keeps its level above target, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FloorPart {
    pub name: String,
    pub triangles: usize,
    pub target: usize,
    pub why: String,
}

/// Per-level outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelReport {
    pub level: u8,
    /// Triangles / vertices at this level before / after generation (whole vehicle, the level
    /// the exporter would emit: missing parts counted as absent).
    pub triangles_before: usize,
    pub triangles_after: usize,
    pub vertices_before: usize,
    pub vertices_after: usize,
    pub target: usize,
    pub vanilla_median: Option<usize>,
    pub max_error: f32,
    pub crack: CrackMetric,
    /// Between-part seam gaps as the eye sees them ([`seams`]): seam vertices of the
    /// parts generated at this level.
    #[serde(default)]
    pub seams: seams::SeamGap,
    /// The same for parts whose LOD at this level is kept (hand-made): gaps there are in the
    /// author's LODs, not caused by generation.
    #[serde(default)]
    pub seams_kept: seams::SeamGap,
    /// The parts that keep this level above its target (largest excess first; kept
    /// hand-made LODs included), so the user sees what sets the floor.
    #[serde(default)]
    pub floors: Vec<FloorPart>,
    /// Parts dropped at this level by rule.
    pub dropped_parts: Vec<String>,
    pub warnings: Vec<String>,
}

/// Wall-clock timings (milliseconds).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Timings {
    pub plan_ms: f64,
    pub simplify_ms: f64,
    pub build_edit_ms: f64,
    pub apply_ms: f64,
    pub total_ms: f64,
}

/// What a generation did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LodResult {
    pub levels: Vec<LevelReport>,
    pub parts: Vec<PartReport>,
    /// Auto LOD nodes added / replaced (old auto nodes removed) / manual nodes replaced.
    pub added: usize,
    pub replaced: usize,
    pub manual_replaced: usize,
    pub warnings: Vec<String>,
    pub timings: Timings,
    /// Parts turned into a compound first ([`LodOptions::compound`]).
    #[serde(default)]
    pub compounds: Vec<String>,
}

/// [`compute_lods`] output: the edit (apply as ONE undo step) + its report.
#[derive(Debug, Clone)]
pub struct LodGeneration {
    pub edit: upfit_scene::edit::SceneEdit,
    pub result: LodResult,
}

/// Contents of [`PROP_AUTO`] on an auto LOD node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoLodInfo {
    pub generator: u32,
    pub level: u8,
    /// Name of the L0 node it was generated from (sibling under the same parent).
    pub source: String,
    /// [`l0_hash`] of that L0 at generation time.
    pub l0_hash: String,
    pub action: LodAction,
    /// Triangle target of the plan that produced it (a re-run with the same L0, action and
    /// target leaves the node alone: idempotent).
    #[serde(default)]
    pub target: usize,
    #[serde(default)]
    pub accepted: bool,
    /// Max geometric error at generation (model units).
    #[serde(default)]
    pub error: f32,
    /// Made with [`LodOptions::l3_no_interior`] (switching it makes L3 out of date).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_interior: bool,
}

impl AutoLodInfo {
    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }
    pub fn to_prop(&self) -> String {
        serde_json::to_string(self).expect("serialisable")
    }
}

/// Which auto LODs an accept / reject applies to (scene indices).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LodSelection {
    All,
    /// One auto LOD node.
    Node(usize),
    /// Every auto LOD of the part whose L0 node is `l0`.
    Part { l0: usize },
    /// Every auto LOD at `level`.
    Level(u8),
    PartLevel { l0: usize, level: u8 },
}

/// An auto LOD whose L0 changed since generation (or whose L0 is gone).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StaleLod {
    pub node: usize,
    pub name: String,
    pub level: u8,
    pub source: String,
    /// Current L0 node (None = no L0 with that name any more).
    pub l0_node: Option<usize>,
    pub recorded_hash: String,
    pub current_hash: Option<String>,
}

/// Progress report of [`compute_lods`].
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    /// Work items finished / total (one item = one part x level).
    pub done: usize,
    pub total: usize,
    /// Current part name.
    pub stage: String,
}

/// Progress callback + cancel flag for [`compute_lods`] / [`generate_lods`] (run them on a worker
/// thread; both are checked between work items).
#[derive(Clone, Copy, Default)]
pub struct Control<'a> {
    pub progress: Option<&'a (dyn Fn(&Progress) + Sync)>,
    pub cancel: Option<&'a AtomicBool>,
}

impl<'a> Control<'a> {
    pub fn none() -> Self {
        Control::default()
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    }
    pub fn report(&self, p: &Progress) {
        if let Some(f) = self.progress {
            f(p)
        }
    }
}

/// Content hash of an L0 part: positions, normals, UVs, colours, indices, sub-mesh materials,
/// tangents, the node's world-space placement and its `upfit.vertex_ids`. Hex string.
pub fn l0_hash(scene: &upfit_scene::Scene, node: usize) -> String {
    workflow::part_hash(scene, node)
}
