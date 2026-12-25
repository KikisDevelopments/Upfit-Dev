//! Vanilla per-class LOD statistics: ratios LN/L0, medians, part-category presence per level.
//! Derived statistics only (`data/lod_vanilla.json`, written by `examples/lod_corpus` from the
//! gitignored vanilla corpus); no game geometry.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Statistics of one vehicle class.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClassStats {
    /// Cars measured.
    pub n: usize,
    /// Median triangles per level L0..L4 (whole vehicle, skinned model + wheel child drawable).
    pub median_tris: [usize; 5],
    /// Median of per-car ratios LN/L0 (index 0 = 1.0).
    pub median_ratio: [f32; 5],
    /// 25th / 75th percentile of the per-car ratios.
    pub p25_ratio: [f32; 5],
    pub p75_ratio: [f32; 5],
    /// Share of cars that have any geometry at that level.
    pub has_level: [f32; 5],
}

/// Part-category statistics (all classes pooled).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CategoryStats {
    /// (car, bone) pairs with L0 geometry of this category.
    pub n: usize,
    /// Share of those that still have geometry at L1..L4 (index 0 = L0 = 1.0).
    pub present: [f32; 5],
    /// Median ratio LN/L0 of the category's triangles where present.
    pub median_ratio: [f32; 5],
    /// Median of (category ratio LN/L0) / (whole-car ratio LN/L0) where present: how much more
    /// (> 1) or less (< 1) than average vanilla keeps of this category = the default `Auto` weight.
    #[serde(default)]
    pub weight: [f32; 5],
}

/// `data/lod_vanilla.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VanillaLod {
    pub source: String,
    pub cars: usize,
    pub classes: BTreeMap<String, ClassStats>,
    pub categories: BTreeMap<String, CategoryStats>,
}

static DATA: &str = include_str!("../data/lod_vanilla.json");

/// The embedded statistics.
pub fn vanilla() -> &'static VanillaLod {
    static V: OnceLock<VanillaLod> = OnceLock::new();
    V.get_or_init(|| serde_json::from_str(DATA).unwrap_or_default())
}

/// Stats of `class` (falls back to `"all"`).
pub fn class_stats(class: &str) -> Option<&'static ClassStats> {
    let v = vanilla();
    v.classes.get(&class.to_ascii_lowercase()).or_else(|| v.classes.get("all"))
}
