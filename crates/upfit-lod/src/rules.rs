//! Per-category x per-level LOD rules, per-part overrides, and their JSON scene property
//! ([`crate::PROP_RULES`]).

use crate::classify::PartCategory;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What happens to a part at one LOD level.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum LodAction {
    /// Decimate to a share of the level budget: the level target (vanilla ratio x preset) is
    /// distributed over all `Auto` parts proportionally to `weight x L0 triangles`
    /// (weight 1 = average reduction, 2 = keeps twice the share).
    Auto { weight: f32 },
    /// Decimate to a fixed ratio of the part's L0 triangles (independent of the budget).
    Ratio { ratio: f32 },
    /// Copy L0 unchanged (tiny parts, lenses, emissive IDs that must not move).
    Keep,
    /// No mesh at this level (the part disappears at this distance; nothing replaces it).
    Drop,
    /// Like `Auto`, and all non-glass / non-emissive sub-meshes are merged into the part's
    /// dominant material first (fewer draw calls; lets material borders collapse).
    Merge { weight: f32 },
    /// Topology-free "sloppy" clustering to a ratio (lowest LODs only; may change silhouette).
    Sloppy { ratio: f32 },
}

impl LodAction {
    pub fn label(&self) -> String {
        match self {
            LodAction::Auto { weight } => format!("auto x{weight}"),
            LodAction::Ratio { ratio } => format!("ratio {:.0} %", ratio * 100.0),
            LodAction::Keep => "keep".into(),
            LodAction::Drop => "drop".into(),
            LodAction::Merge { weight } => format!("merge x{weight}"),
            LodAction::Sloppy { ratio } => format!("sloppy {:.0} %", ratio * 100.0),
        }
    }
    pub fn is_drop(&self) -> bool {
        matches!(self, LodAction::Drop)
    }
}

/// Rule of one level: action + optional geometric error limit (fraction of the part's bounding
/// diagonal; the simplifier stops early rather than exceed it).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LevelRule {
    #[serde(flatten)]
    pub action: LodAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_error: Option<f32>,
    /// Allow topology-free "sloppy" clustering as the last fallback when edge collapse cannot get
    /// near the target (default rules: L4 only, never glass / emissive / lights).
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_sloppy: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl LevelRule {
    pub const fn new(action: LodAction) -> Self {
        LevelRule { action, max_error: None, allow_sloppy: false }
    }
}

/// Rules of one category for L1..L4 (`levels[0]` = L1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CategoryRule {
    pub levels: [LevelRule; 4],
}

/// Per-part override (key = L0 node name).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PartOverride {
    /// Reclassify the part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<PartCategory>,
    /// Level overrides (`levels[0]` = L1); None = category rule.
    #[serde(default)]
    pub levels: [Option<LevelRule>; 4],
    /// Never generate LODs for this part.
    #[serde(default)]
    pub exclude: bool,
}

/// The project's rule set (JSON in [`crate::PROP_RULES`]). Missing categories fall back to
/// [`default_rule`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LodRules {
    pub version: u32,
    #[serde(default)]
    pub categories: BTreeMap<PartCategory, CategoryRule>,
    #[serde(default)]
    pub parts: BTreeMap<String, PartOverride>,
}

impl Default for LodRules {
    fn default() -> Self {
        LodRules { version: 1, categories: PartCategory::ALL.iter().map(|&c| (c, default_rule(c))).collect(), parts: BTreeMap::new() }
    }
}

impl LodRules {
    /// Parse the scene property; None when absent or invalid.
    pub fn from_scene(scene: &upfit_scene::Scene) -> Option<LodRules> {
        scene.prop(crate::PROP_RULES).and_then(|s| serde_json::from_str(s).ok())
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("serialisable")
    }
    pub fn from_json(s: &str) -> Result<LodRules, String> {
        serde_json::from_str(s).map_err(|e| e.to_string())
    }
    /// Effective category of a part (override or classified).
    pub fn category_of(&self, part: &str, classified: PartCategory) -> PartCategory {
        self.parts.get(part).and_then(|o| o.category).unwrap_or(classified)
    }
    /// Effective rule of a part at `level` (1..=4).
    pub fn rule(&self, part: &str, category: PartCategory, level: u8) -> LevelRule {
        let k = (level.clamp(1, 4) - 1) as usize;
        if let Some(r) = self.parts.get(part).and_then(|o| o.levels[k]) {
            return r;
        }
        self.categories.get(&category).copied().unwrap_or_else(|| default_rule(category)).levels[k]
    }
    pub fn excluded(&self, part: &str) -> bool {
        self.parts.get(part).is_some_and(|o| o.exclude)
    }
}

const fn auto(w: f32) -> LevelRule {
    LevelRule::new(LodAction::Auto { weight: w })
}
const fn drop_() -> LevelRule {
    LevelRule::new(LodAction::Drop)
}

/// Fallback rule of a category when the vanilla statistics have too few samples (< 5) or no
/// meaningful data (wheels: the vanilla wheel lives in the `wheel_lf` child drawable, which the
/// exporter emits with 3 LOD slots, so L4 is dropped).
pub fn fallback_rule(c: PartCategory) -> CategoryRule {
    use PartCategory as C;
    let levels = match c {
        C::BodyShell => [auto(1.0), auto(1.0), auto(1.0), auto(1.6)],
        C::Wheel => [auto(1.0), auto(1.0), auto(1.0), drop_()],
        C::Interior => [auto(0.3), drop_(), drop_(), drop_()],
        C::Lights | C::Emissive => [auto(2.0), auto(2.0), auto(2.0), auto(5.0)],
        C::SmallDetail => [auto(0.7), auto(0.7), auto(0.9), drop_()],
        _ => [auto(1.0), auto(1.0), auto(1.0), drop_()],
    };
    with_sloppy_l4(c, CategoryRule { levels })
}

/// Default rule of a category, derived from the vanilla corpus (`data/lod_vanilla.json`,
/// `examples/lod_corpus`): at level N the category is dropped when
/// fewer than half of the vanilla cars that have it at L0 still have it at LN; otherwise it is
/// `Auto` with the measured weight = median (category LN/L0) / (car LN/L0), clamped to
/// 0.1..10. Categories with < 5 samples, and wheels, use [`fallback_rule`]. `Keep` is never a
/// default (it is an override for parts that must not change).
pub fn default_rule(c: PartCategory) -> CategoryRule {
    let key = serde_json::to_value(c).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let stats = crate::targets::vanilla().categories.get(&key);
    let Some(s) = stats.filter(|s| s.n >= 5 && c != PartCategory::Wheel) else { return fallback_rule(c) };
    let levels = std::array::from_fn(|k| {
        let l = k + 1;
        if s.present[l] < 0.5 {
            drop_()
        } else {
            let w = if s.weight[l] > 0.0 { s.weight[l] } else { 1.0 };
            auto(((w.clamp(0.1, 10.0) * 100.0).round()) / 100.0)
        }
    });
    with_sloppy_l4(c, CategoryRule { levels })
}

/// Opt-in override (not a default): keep panels, bumpers and glass at L4 instead of dropping
/// them. Vanilla drops them at VLow (present on 5 % / 4 % / 3 % of cars) because its VLow body
/// is a separate CLOSED hull; Upfit decimates the L0 body shell, which usually has door / window
/// openings, so the vanilla-like default can leave see-through holes at L4 distance (>~120 m).
/// This sets them to `Auto` with the vanilla weight measured where they are present (0.75 /
/// 0.70 / 0.53), sloppy allowed except glass.
pub fn close_body_at_l4(rules: &mut LodRules) {
    for c in [PartCategory::Panel, PartCategory::Bumper, PartCategory::Glass] {
        let w = l4_weight(c);
        let mut r = rules.categories.get(&c).copied().unwrap_or_else(|| default_rule(c));
        r.levels[3] = LevelRule { action: LodAction::Auto { weight: w }, max_error: None, allow_sloppy: c != PartCategory::Glass };
        rules.categories.insert(c, r);
    }
}

/// Vanilla L4 weight of a category where it is still present at VLow (panels 0.75, bumpers 0.70,
/// glass 0.53; `data/lod_vanilla.json`), used by [`close_body_at_l4`] and the L4 hull's budget.
pub fn l4_weight(c: PartCategory) -> f32 {
    let key = serde_json::to_value(c).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let w = crate::targets::vanilla().categories.get(&key).map(|s| s.weight[4]).filter(|w| *w > 0.0).unwrap_or(0.7);
    ((w.clamp(0.1, 10.0)) * 100.0).round() / 100.0
}

/// Default sloppy permission: L4 of every category except glass, emissive and lights (lenses
/// and light IDs must keep their shape; vanilla keeps lights at VLow, 97 %).
fn with_sloppy_l4(c: PartCategory, mut r: CategoryRule) -> CategoryRule {
    if !matches!(c, PartCategory::Glass | PartCategory::Emissive | PartCategory::Lights) {
        r.levels[3].allow_sloppy = true;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_roundtrip() {
        let mut r = LodRules::default();
        r.parts.insert("bodyshell_L0".into(), PartOverride { levels: [None, Some(LevelRule { action: LodAction::Ratio { ratio: 0.3 }, max_error: Some(0.01), allow_sloppy: false }), None, None], ..Default::default() });
        let s = r.to_json();
        assert_eq!(LodRules::from_json(&s).unwrap(), r);
        assert_eq!(r.rule("bodyshell_L0", PartCategory::BodyShell, 2).action, LodAction::Ratio { ratio: 0.3 });
    }
}
