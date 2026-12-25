//! Livery sets: textures named `<name>_sign_1`, `<name>_sign_2` ... in a car's `.ytd`. The game picks
//! one by its number, so a missing number is a livery that does not show.

use std::collections::{BTreeMap, BTreeSet};

use upfit_meta::carvariations::Variation;

/// `policenew_sign_3` -> (`policenew_sign`, 3); None when the name is not a numbered livery.
pub fn split(name: &str) -> Option<(&str, u32)> {
    let (stem, n) = name.rsplit_once('_')?;
    let lower = stem.to_ascii_lowercase();
    let livery = ["sign", "livery"].iter().any(|w| lower == *w || lower.strip_suffix(w).is_some_and(|r| r.ends_with('_')));
    let n = n.parse::<u32>().ok().filter(|_| !n.starts_with(['0', '+']))?;
    livery.then_some((stem, n))
}

/// Livery sets among texture names: lower-case stem -> the numbers present.
pub fn sets<'a>(names: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, BTreeSet<u32>> {
    let mut out: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for (stem, n) in names.into_iter().filter_map(split) {
        out.entry(stem.to_ascii_lowercase()).or_default().insert(n);
    }
    out
}

/// The highest livery a colour combination of the car switches on (0 = none does). The LENGTH of the
/// list says nothing: the game's own police cars list 30 for 8 or fewer textures.
pub fn asked(v: &Variation) -> u32 {
    v.colors.iter().filter_map(|c| c.liveries.iter().rposition(|on| *on)).max().map_or(0, |i| i as u32 + 1)
}

/// What is missing, one line per set: gaps in the numbers, and numbers up to `asked` that no
/// texture has. A set of one livery with another number than 1 is left alone (two game cars have
/// one).
pub fn missing(sets: &BTreeMap<String, BTreeSet<u32>>, asked: u32) -> Vec<(String, String)> {
    let most = sets.values().filter_map(|s| s.last()).max().copied().unwrap_or(0);
    let mut out = vec![];
    for (stem, have) in sets {
        let last = have.last().copied().unwrap_or(0);
        // only the largest set answers to carvariations
        let end = if last == most { last.max(asked) } else { last };
        if have.len() == 1 && !have.contains(&1) && end == last {
            continue;
        }
        let gone: Vec<u32> = (1..=end.min(1000)).filter(|n| !have.contains(n)).collect();
        if gone.is_empty() {
            continue;
        }
        let list = |v: &[u32]| v.iter().take(12).map(|n| n.to_string()).collect::<Vec<_>>().join(", ") + if v.len() > 12 { " ..." } else { "" };
        let have: Vec<u32> = have.iter().copied().collect();
        let why = if end > last { format!(" (carvariations.meta switches on livery {asked})") } else { String::new() };
        out.push((stem.clone(), format!("the livery set {stem}_N is incomplete: it has {}, missing {}{why}", list(&have), list(&gone))));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_gaps() {
        assert_eq!(split("policenew_sign_3"), Some(("policenew_sign", 3)));
        assert_eq!(split("sign_1"), Some(("sign", 1)));
        for n in ["design_2", "stop_signs_2", "car_sign", "car_sign_n", "car_sign_01", "car_sign_+1", "mammatus_livery_nrm"] {
            assert_eq!(split(n), None, "{n}");
        }
        let s = |v: &[&str]| sets(v.iter().copied());
        assert!(missing(&s(&["a_sign_1", "A_sign_2"]), 0).is_empty());
        assert!(missing(&s(&["a_sign_3"]), 0).is_empty(), "rumpo2 of the game");
        assert!(missing(&s(&[]), 4).is_empty(), "no livery textures at all: nothing to judge");
        let m = missing(&s(&["a_sign_1", "a_sign_3"]), 0);
        assert!(m.len() == 1 && m[0].1.ends_with("it has 1, 3, missing 2"), "{m:?}");
        let m = missing(&s(&["a_sign_1", "b_sign_1", "b_sign_2"]), 8);
        assert!(m.len() == 1 && m[0].1.contains("b_sign_N") && m[0].1.contains("missing 3, 4, 5, 6, 7, 8 (carvariations.meta switches on livery 8)"), "{m:?}");
    }
}
