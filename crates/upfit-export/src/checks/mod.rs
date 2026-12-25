//! Check registry + runner: every preflight / health check Upfit knows, listed in
//! one place so the app can show, switch off and re-grade each one.
//!
//! # API (stable)
//!
//! | step | call |
//! |---|---|
//! | list every check (new ones and the older health / rig / collision / kit / preflight rules) | [`registry`] -> `&[CheckInfo]`, [`info`] (`id` or a finding id) |
//! | per-project switches | [`CheckSettings`] (serde; scene prop [`PROP_SETTINGS`] via [`CheckSettings::from_scene`] / [`CheckSettings::edit`] = one `SetSceneProp` undo step) |
//! | run | [`run_checks`] (`&Scene`, `&CheckSettings`) / [`run_checks_with`] (+ [`CheckContext`]: folder scan, package folders) -> `Vec<CheckFinding>` |
//! | add-on checks | [`register_external`] / [`unregister_external`] list them here; the add-on host runs them (`upfit_addons::AddonManager::addon_findings`) |
//! | one-click fix | [`fix_for`] (`&Scene`, `&CheckFinding`, `&CheckContext`) -> `Option<Fix>` (label + one `SceneEdit`); [`fix_all`] = every fix of one check as one undo step |
//! | older finding types into the same shape | [`from_health`], [`from_rig`], [`from_collision`] (kit findings: `upfit_kits::checks`) |
//!
//! Every [`CheckFinding`] reuses the health report's [`Finding`] (id, severity, message,
//! measured / reference, source, subject) and [`FindingTargets`] (nodes, materials, textures),
//! and adds a fix hint and meta-field targets. Severities: [`Severity::Severe`] is the
//! "error" level and is only used where the game demonstrably breaks or the export is invalid.
//!
//! Cost: a scene-only run walks the scene once per check (no export, no texture decode); the
//! sample car takes a few milliseconds, cheap enough for the UI thread after a fix.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

pub use crate::health::{Finding, FindingTargets, Severity, TargetNode};

mod external;
mod fixes;
#[cfg(test)]
mod measure;
mod pixels;
mod registry;
mod run;
mod scene;

pub use external::{register_external, replaced_by, unregister_external, ExternalCheck};
pub use fixes::pick_siren_id;
pub use scene::{colour_presets, rotator_presets};

pub use registry::registry_table;
pub use run::{fix_all, fix_for, from_collision, from_health, from_rig, run_checks, run_checks_with};

/// Scene prop holding the project's [`CheckSettings`] (JSON).
pub const PROP_SETTINGS: &str = "upfit.checks.settings";

/// Grouping the app shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Textures,
    Materials,
    Lods,
    Glass,
    Lights,
    Sirens,
    Ids,
    Rig,
    Joints,
    Collision,
    Meta,
    Package,
    Budget,
    Kits,
    Files,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Textures => "Textures",
            Category::Materials => "Materials",
            Category::Lods => "Detail levels (LODs)",
            Category::Glass => "Glass and tint",
            Category::Lights => "Lights",
            Category::Sirens => "Sirens (carcols)",
            Category::Ids => "Ids",
            Category::Rig => "Bones",
            Category::Joints => "Doors and moving parts",
            Category::Collision => "Collision",
            Category::Meta => "Meta files",
            Category::Package => "Package",
            Category::Budget => "Size and budget",
            Category::Kits => "Mod kits",
            Category::Files => "Exported files (preflight)",
        }
    }
}

/// Where a check's rule is grounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verified {
    /// Measured on the vanilla game files (or proven in game); the evidence says how.
    Verified,
    /// Community convention / tutorial advice not confirmed by game data.
    Unverified,
}

/// Which code produces the check's findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// This module ([`run_checks`]).
    Checks,
    /// [`crate::health`] (Model health panel).
    Health,
    /// [`crate::rig_check`] (Rig panel).
    Rig,
    /// [`crate::collision_edit::findings`] (Collision panel).
    Collision,
    /// `upfit_kits::validate` (Mod kits panel; `upfit_kits::checks` converts).
    Kits,
    /// `upfit_rage::validate` over exported files (Preflight).
    Preflight,
    /// [`crate::package::check_texts`] (package build warnings, plain text).
    Package,
    /// An add-on: [`register_external`]; the id is `<add-on id>/<check id>`.
    Addon,
}

/// One registry entry.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckInfo {
    /// Stable id. Entries ending in `*` cover a family (`19/*`); `lod.lN.*` stands for any level.
    pub id: &'static str,
    pub title: &'static str,
    pub category: Category,
    pub default_severity: Severity,
    pub default_enabled: bool,
    /// Plain words: what the check looks at and why it matters.
    pub explanation: &'static str,
    /// What to do about a finding.
    pub fix_hint: &'static str,
    /// Where the rule comes from (report + guide).
    pub source: &'static str,
    pub verified: Verified,
    /// How it was verified, or why it could not be (vanilla hit rate where measured).
    pub evidence: &'static str,
    pub origin: Origin,
    /// [`fix_for`] can return a one-click edit for (some of) its findings.
    pub one_click_fix: bool,
    /// Pages that explain it. Upfit never fetches them: the app hands the address to the browser.
    pub learn: &'static [Learn],
}

/// A page a check links to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Learn {
    pub title: &'static str,
    pub url: &'static str,
}

/// Every check (new and existing, then those add-ons registered), in display order.
pub fn registry() -> &'static [CheckInfo] {
    external::merged()
}

/// Registry entry of a check id or of a finding id produced by one (family / LOD patterns).
pub fn info(id: &str) -> Option<&'static CheckInfo> {
    let reg = registry();
    if let Some(c) = reg.iter().find(|c| c.id == id) {
        return Some(c);
    }
    // lod.l3.triangles -> lod.lN.triangles
    if let Some(rest) = id.strip_prefix("lod.l") {
        let mut ch = rest.chars();
        if ch.next().is_some_and(|c| c.is_ascii_digit()) {
            let pat = format!("lod.lN{}", ch.as_str());
            if let Some(c) = reg.iter().find(|c| c.id == pat) {
                return Some(c);
            }
        }
    }
    // families: longest matching prefix wins
    reg.iter().filter(|c| c.id.ends_with('*') && id.starts_with(&c.id[..c.id.len() - 1])).max_by_key(|c| c.id.len())
}

/// Per-check switch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSetting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
}

/// Per-project check settings: only the overrides are stored (missing = the registry default).
/// Plain serde; stored as scene prop [`PROP_SETTINGS`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSettings {
    /// Registry id -> override.
    #[serde(default)]
    pub checks: BTreeMap<String, CheckSetting>,
}

impl CheckSettings {
    /// Settings stored in the scene (defaults when absent or unreadable).
    pub fn from_scene(scene: &Scene) -> CheckSettings {
        scene.prop(PROP_SETTINGS).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default()
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Result<CheckSettings, String> {
        serde_json::from_str(s).map_err(|e| e.to_string())
    }
    /// One undo step that stores `self` in the scene (None when nothing changes). Default
    /// settings remove the prop.
    pub fn edit(&self, scene: &Scene) -> Option<SceneEdit> {
        let from = scene.prop(PROP_SETTINGS).map(str::to_string);
        let to = if self.checks.is_empty() { None } else { Some(self.to_json()) };
        if from == to {
            return None;
        }
        Some(SceneEdit::SetSceneProp { key: PROP_SETTINGS.into(), from, to })
    }
    /// Back to the registry defaults.
    pub fn reset(&mut self) {
        self.checks.clear();
    }
    fn key(id: &str) -> String {
        info(id).map(|c| c.id.to_string()).unwrap_or_else(|| id.to_string())
    }
    /// Is the check (registry id or finding id) switched on?
    pub fn enabled(&self, id: &str) -> bool {
        let k = Self::key(id);
        self.checks.get(&k).and_then(|s| s.enabled).unwrap_or_else(|| info(id).map(|c| c.default_enabled).unwrap_or(true))
    }
    /// Severity a finding of `id` is shown with: the override when set, else `produced`.
    pub fn severity(&self, id: &str, produced: Severity) -> Severity {
        self.checks.get(&Self::key(id)).and_then(|s| s.severity).unwrap_or(produced)
    }
    pub fn set_enabled(&mut self, id: &str, on: bool) {
        let k = Self::key(id);
        let def = info(id).map(|c| c.default_enabled).unwrap_or(true);
        let e = self.checks.entry(k.clone()).or_default();
        e.enabled = if on == def { None } else { Some(on) };
        self.tidy(&k);
    }
    /// None = the check's own severity.
    pub fn set_severity(&mut self, id: &str, sev: Option<Severity>) {
        let k = Self::key(id);
        self.checks.entry(k.clone()).or_default().severity = sev;
        self.tidy(&k);
    }
    fn tidy(&mut self, k: &str) {
        if self.checks.get(k).is_some_and(|s| s.enabled.is_none() && s.severity.is_none()) {
            self.checks.remove(k);
        }
    }
    /// The add-on check that does the work of built-in check `id` in this project: registered,
    /// and switched on here. Its findings are shown instead.
    pub fn replaced(&self, id: &str) -> Option<String> {
        replaced_by(id).into_iter().find(|c| self.enabled(c))
    }
    /// Drop switched-off and replaced findings and apply severity overrides (any finding type with an id).
    pub fn apply(&self, findings: Vec<CheckFinding>) -> Vec<CheckFinding> {
        findings
            .into_iter()
            .filter(|f| self.enabled(&f.check) && self.replaced(&f.check).is_none())
            .map(|mut f| {
                f.finding.severity = self.severity(&f.check, f.finding.severity);
                f
            })
            .collect()
    }
    /// Same for a health report (findings + their targets stay parallel).
    pub fn apply_health(&self, rep: &mut crate::health::HealthReport) {
        let mut keep = vec![];
        let mut targets = vec![];
        for (i, mut f) in std::mem::take(&mut rep.findings).into_iter().enumerate() {
            if !self.enabled(&f.id) {
                continue;
            }
            f.severity = self.severity(&f.id, f.severity);
            if let Some(t) = rep.targets.iter().find(|t| t.finding == i) {
                let mut t = t.clone();
                t.finding = keep.len();
                targets.push(t);
            }
            keep.push(f);
        }
        rep.findings = keep;
        rep.targets = targets;
    }
}

/// A meta-file field a finding points at.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MetaTarget {
    /// `carcols` / `carvariations` / `vehicles` / `handling`.
    pub file: String,
    /// Field path, e.g. `sirens[3].flashiness.delta`, `id`, `diffuseTint`, `layout`.
    pub field: String,
    /// 0-based siren row for carcols siren fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siren_row: Option<usize>,
}

/// One finding of any check, in one shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckFinding {
    /// Registry id of the check that produced it (a family / pattern id for older checks).
    pub check: String,
    /// The finding (its `id` is the specific id, e.g. `lod.l2.triangles` or `30/joint`).
    pub finding: Finding,
    /// What to do, in plain words.
    pub hint: String,
    /// Nodes / materials / textures to go to (`targets.finding` is unused here).
    #[serde(default)]
    pub targets: FindingTargets,
    /// Meta fields to go to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meta: Vec<MetaTarget>,
}

impl CheckFinding {
    pub fn severity(&self) -> Severity {
        self.finding.severity
    }
    pub fn message(&self) -> &str {
        &self.finding.message
    }
}

/// Optional inputs for [`run_checks_with`] / [`fix_for`].
#[derive(Debug, Clone, Default)]
pub struct CheckContext {
    /// Vehicle model name (default: the scene name).
    pub model: Option<String>,
    /// Siren setting ids used by other vehicles in the user's folder: (id, where). Build it from
    /// `upfit_kits::scan_ids` with `upfit_kits::checks::context_from_scan`.
    pub other_siren_ids: Option<Vec<(u32, String)>>,
    /// Mod kit ids used by other vehicles in the user's folder.
    pub other_kit_ids: Option<BTreeSet<u32>>,
    /// Built package folders (`lml/<name>`, `fivem/<name>`) for the layout parity check.
    pub package_dirs: Option<(std::path::PathBuf, std::path::PathBuf)>,
}

/// A one-click fix: a plain label and ONE undo step.
#[derive(Debug, Clone)]
pub struct Fix {
    pub label: String,
    pub edit: SceneEdit,
}

/// Map the rig panel's severities onto the shared scale.
pub fn severity_from_rig(s: crate::rig_check::Severity) -> Severity {
    match s {
        crate::rig_check::Severity::Error => Severity::Severe,
        crate::rig_check::Severity::Warn => Severity::Warning,
        crate::rig_check::Severity::Info => Severity::Info,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_checks;
