//! Mod model names.
//!
//! VERIFIED (39 DLC carcols.meta, 38,182 visible mods): every vanilla mod model name contains
//! `_`; the usual shape is `<vehicle>_<word><n>` (18,177 names end in a word + number, 4,424
//! in `_<n>`, 15,581 have no number); the longest is 27 characters; letters / digits / `_`
//! only (328 have capitals: names are case-insensitive hashes). The model name is also the
//! file name of the streamed `.yft` (`<modelName>.yft`, VERIFIED: base-game `sultan_mods.rpf`).

use std::collections::BTreeSet;

/// Longest model name vanilla uses (VERIFIED). Longer names are allowed up to
/// [`MAX_MODEL_NAME`] but flagged.
pub const VANILLA_MAX_MODEL_NAME: usize = 27;
/// Hard limit Upfit enforces (UNVERIFIED: conservative; the game hashes the name, but file
/// systems / archive tools are the practical limit).
pub const MAX_MODEL_NAME: usize = 63;

/// `Ok` when `name` is usable as a mod model / file name.
pub fn check_model_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("the name is empty".into());
    }
    if name.len() > MAX_MODEL_NAME {
        return Err(format!("{} characters; keep it to {MAX_MODEL_NAME} or fewer (vanilla names are at most {VANILLA_MAX_MODEL_NAME})", name.len()));
    }
    if !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Err("use only lowercase letters, digits and _ (it becomes the file name)".into());
    }
    if !name.as_bytes()[0].is_ascii_lowercase() {
        return Err("start with a letter".into());
    }
    for bad in ["_hi", "_lod"] {
        if name.ends_with(bad) {
            return Err(format!("names ending in {bad} collide with the game's file naming for detail / LOD models"));
        }
    }
    Ok(())
}

/// Default short word per slot type: the most common word in vanilla model names of that type
/// (VERIFIED, DLC carcols survey), or a readable fallback.
pub fn slot_word(mod_type: &str) -> &'static str {
    match mod_type {
        "VMT_SPOILER" => "wing",
        "VMT_BUMPER_F" => "bumf",
        "VMT_BUMPER_R" => "bumr",
        "VMT_SKIRT" => "skirt",
        "VMT_EXHAUST" => "exh",
        "VMT_CHASSIS" => "cage",
        "VMT_GRILL" => "grill",
        "VMT_BONNET" => "hood",
        "VMT_WING_L" => "arch",
        "VMT_WING_R" => "mod",
        "VMT_ROOF" => "roof",
        "VMT_LIVERY_MOD" => "livery",
        "VMT_TRUNK" => "audio",
        "VMT_LIGHTBAR" => "lbar",
        _ => "mod",
    }
}

/// `<vehicle>_<word><n>` with the first `n >= 1` not in `taken` (compared lowercase).
pub fn suggest_model_name(vehicle: &str, word: &str, taken: &BTreeSet<String>) -> String {
    let v: String = vehicle.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    let w: String = word.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    let v = if v.is_empty() { "mod".to_string() } else { v };
    (1..).map(|n| format!("{v}_{w}{n}")).find(|c| !taken.contains(c)).expect("unbounded")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        assert!(check_model_name("mycar_lbar1").is_ok());
        assert!(check_model_name("").is_err());
        assert!(check_model_name("Lbar").is_err());
        assert!(check_model_name("1bar").is_err());
        assert!(check_model_name("a-b").is_err());
        assert!(check_model_name("car_hi").is_err());
        assert!(check_model_name(&"a".repeat(64)).is_err());
        let mut t = BTreeSet::new();
        assert_eq!(suggest_model_name("MyCar", "lbar", &t), "mycar_lbar1");
        t.insert("mycar_lbar1".into());
        assert_eq!(suggest_model_name("mycar", "lbar", &t), "mycar_lbar2");
        assert_eq!(slot_word("VMT_ROOF"), "roof");
    }
}
