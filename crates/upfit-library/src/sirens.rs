//! Siren bone numbering (`sirenN`) for library inserts: which slots a scene uses, how a part's
//! sirens shift into free slots, and the siren rows a part carries.
//!
//! Mirrors the numbering rules of the app's `siren_tools.rs` (canonical `sirenN`,
//! glass bones `siren_glassN` / `sirenglass_N` follow their siren's number, `upfit.siren_limit`
//! 20 | 32) without depending on the app crate. Duplicated on purpose; unify later.

use std::collections::BTreeMap;
use upfit_meta::carcols::{SirenLight, SirenSetting};
use upfit_meta::SirenLimit;
use upfit_scene::Scene;

/// The lighting editor's siren setting.
pub const PROP_SIRENS: &str = "upfit.carcols.sirens";
/// The project's siren limit, `20` | `32`.
pub use upfit_meta::siren_limit::PROP_SIREN_LIMIT as PROP_LIMIT;
/// Siren rows a part carries: JSON object `{"N": SirenLight}` keyed by the part's own numbers.
pub const PROP_SIREN_ROWS: &str = "upfit.library.siren_rows";

/// Canonical `sirenN` (N >= 1, no leading zero, case-insensitive) -> N. Glass bones are not sirens.
pub fn siren_number(name: &str) -> Option<u32> {
    let l = name.to_ascii_lowercase();
    let rest = l.strip_prefix("siren")?;
    if rest.is_empty() || rest.starts_with('0') || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok().filter(|&n| n >= 1)
}

/// Siren glass bone -> (N, prefix as written) for `siren_glass_N`, `siren_glassN`, `sirenglass_N`, `sirenglassN`.
pub fn parse_glass(name: &str) -> Option<(u32, String)> {
    let l = name.to_ascii_lowercase();
    for p in ["siren_glass_", "siren_glass", "sirenglass_", "sirenglass"] {
        if let Some(d) = l.strip_prefix(p) {
            if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) {
                return Some((d.parse().ok()?, name[..p.len()].to_string()));
            }
        }
    }
    None
}

/// Siren numbers used by a scene's nodes, sorted, deduped.
pub fn used_sirens(scene: &Scene) -> Vec<u32> {
    let mut v: Vec<u32> = scene.nodes.iter().filter_map(|n| siren_number(&n.name)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The project's siren limit.
pub fn limit(scene: &Scene) -> SirenLimit {
    SirenLimit::from_prop(scene.prop(PROP_LIMIT))
}

/// [`limit`] as a number: 20 by default, 32 with the limit adjuster.
pub fn siren_limit(scene: &Scene) -> u32 {
    limit(scene).rows()
}

/// One line when the project was made by a newer Upfit for more sirens than this one knows.
pub fn limit_note(scene: &Scene) -> Option<String> {
    upfit_meta::siren_limit::newer_note(scene.prop(PROP_LIMIT))
}

/// Where the part's sirens go. No overlap with `taken` = numbers kept; otherwise every part
/// siren moves, in order, to the lowest free slots (siren1..3 into a project using 1..4 ->
/// 5..7). Returns `(from, to)` for every part siren (identity pairs included).
pub fn shift_plan(taken: &[u32], part: &[u32]) -> Vec<(u32, u32)> {
    let mut part: Vec<u32> = part.to_vec();
    part.sort_unstable();
    part.dedup();
    if part.iter().all(|n| !taken.contains(n)) {
        return part.iter().map(|&n| (n, n)).collect();
    }
    let mut used: std::collections::BTreeSet<u32> = taken.iter().copied().collect();
    let mut out = vec![];
    let mut k = 1;
    for &n in &part {
        while used.contains(&k) {
            k += 1;
        }
        used.insert(k);
        out.push((n, k));
    }
    out
}

/// Node renames `(node index, new name)` that apply `plan` to `scene` (sirens + glass bones).
pub fn renames(scene: &Scene, plan: &[(u32, u32)]) -> Vec<(usize, String)> {
    let map: BTreeMap<u32, u32> = plan.iter().copied().filter(|(a, b)| a != b).collect();
    let mut out = vec![];
    for (i, n) in scene.nodes.iter().enumerate() {
        if let Some(to) = siren_number(&n.name).and_then(|k| map.get(&k)) {
            out.push((i, format!("{}{to}", &n.name[..5])));
        } else if let Some((k, prefix)) = parse_glass(&n.name) {
            if let Some(to) = map.get(&k) {
                out.push((i, format!("{prefix}{to}")));
            }
        }
    }
    out
}

/// Parse the lighting editor's siren setting of a scene.
pub fn siren_setting(scene: &Scene) -> Option<SirenSetting> {
    scene.prop(PROP_SIRENS).and_then(|s| serde_json::from_str(s).ok())
}

/// Siren rows carried by a (part) scene for its sirens `nums`: the part's own
/// [`PROP_SIREN_ROWS`], else rows from a full siren setting (a base inserted as a part).
pub fn carried_rows(scene: &Scene, nums: &[u32]) -> BTreeMap<u32, SirenLight> {
    let mut out = BTreeMap::new();
    if let Some(m) = scene.prop(PROP_SIREN_ROWS).and_then(|s| serde_json::from_str::<BTreeMap<String, SirenLight>>(s).ok()) {
        for (k, v) in m {
            if let Ok(n) = k.trim().parse::<u32>() {
                if nums.contains(&n) {
                    out.insert(n, v);
                }
            }
        }
        return out;
    }
    if let Some(s) = siren_setting(scene) {
        for &n in nums {
            if let Some(r) = s.sirens.get(n as usize - 1) {
                out.insert(n, r.clone());
            }
        }
    }
    out
}

/// [`PROP_SIRENS`] of `scene` with a part's `rows` put where `plan` moves its sirens; None when the part brings none.
pub fn with_rows(scene: &Scene, rows: &BTreeMap<u32, SirenLight>, plan: &[(u32, u32)], limit: u32) -> Result<Option<String>, String> {
    if rows.is_empty() {
        return Ok(None);
    }
    let mut setting = siren_setting(scene).unwrap_or_default();
    let need = plan.iter().filter(|(a, _)| rows.contains_key(a)).map(|p| p.1 as usize).max().unwrap_or(0).max(limit as usize);
    if setting.sirens.len() < need {
        setting.resize(need);
    }
    for (a, b) in plan {
        if let Some(r) = rows.get(a) {
            setting.sirens[*b as usize - 1] = r.clone();
        }
    }
    serde_json::to_string(&setting).map(Some).map_err(|e| e.to_string())
}

/// `{"N": row}` JSON for [`PROP_SIREN_ROWS`].
pub fn rows_json(rows: &BTreeMap<u32, SirenLight>) -> String {
    let m: BTreeMap<String, &SirenLight> = rows.iter().map(|(k, v)| (k.to_string(), v)).collect();
    serde_json::to_string(&m).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbering() {
        assert_eq!(siren_number("siren12"), Some(12));
        assert_eq!(siren_number("Siren3"), Some(3));
        assert_eq!(siren_number("siren_1"), None);
        assert_eq!(siren_number("siren_glass1"), None);
        assert_eq!(siren_number("siren0"), None);
        assert_eq!(parse_glass("siren_glass7"), Some((7, "siren_glass".into())));
        assert_eq!(shift_plan(&[1, 2, 3, 4], &[1, 2, 3]), vec![(1, 5), (2, 6), (3, 7)]);
        assert_eq!(shift_plan(&[1, 2], &[5, 6]), vec![(5, 5), (6, 6)]);
        assert_eq!(shift_plan(&[1, 2, 5], &[1, 2]), vec![(1, 3), (2, 4)]);
        let mut s = Scene::default();
        for n in ["siren1", "siren_glass1", "chassis", "siren2"] {
            s.add_node(upfit_scene::Node::new(n, upfit_scene::NodeKind::Mesh), None);
        }
        let r = renames(&s, &[(1, 5), (2, 6)]);
        assert_eq!(r, vec![(0, "siren5".into()), (1, "siren_glass5".into()), (3, "siren6".into())]);
    }
}
