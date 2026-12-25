//! Built-in templates for police equipment slots.
//!
//! A template only PROPOSES type, bone, label and turn-off bones; every field stays editable.
//! Grounding per template is in [`KitTemplate::grounding`]: VERIFIED = vanilla data uses this
//! type for this kind of part (DLC carcols survey), UNVERIFIED = community convention / our
//! conservative choice. Wheels are deliberately left alone (VMT_WHEELS is a stat slot with
//! its own wheel system, not a model entry).

/// One template.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KitTemplate {
    /// Stable key (`lightbar`, `pushbar`, ...).
    pub key: &'static str,
    /// Plain-words name for the UI.
    pub title: &'static str,
    pub mod_type: &'static str,
    pub bone: &'static str,
    /// Short word for the model name (`<vehicle>_<word><n>`).
    pub slot_word: &'static str,
    /// Suggested mod shop label (plain text).
    pub label: &'static str,
    /// Stock bones these parts typically replace (empty = none by default).
    pub turn_off_bones: &'static [&'static str],
    /// VERIFIED / UNVERIFIED + source.
    pub grounding: &'static str,
}

const T: &[KitTemplate] = &[
    KitTemplate {
        key: "lightbar",
        title: "Light bar on the roof",
        mod_type: "VMT_ROOF",
        bone: "chassis",
        slot_word: "lbar",
        label: "LIGHTBAR",
        turn_off_bones: &[],
        grounding: "VMT_ROOF + bone chassis VERIFIED (vanilla roof entries attach to chassis in 69 of 70 cases); using the roof slot for a light bar is a community convention (UNVERIFIED). VMT_LIGHTBAR exists in the game enum but no vanilla kit uses it, so it is not proposed.",
    },
    KitTemplate {
        key: "pushbar",
        title: "Push bar on the front bumper",
        mod_type: "VMT_BUMPER_F",
        bone: "chassis",
        slot_word: "pbar",
        label: "PUSHBAR",
        turn_off_bones: &[],
        grounding: "VMT_BUMPER_F VERIFIED for front bumper parts; vanilla bull bars also sit in VMT_GRILL / VMT_BONNET. Bone chassis (not bumper_f) so the bar does not fall off with the bumper: our conservative choice, UNVERIFIED.",
    },
    KitTemplate {
        key: "spotlight_l",
        title: "Spotlight, driver side",
        mod_type: "VMT_WING_L",
        bone: "chassis",
        slot_word: "spotl",
        label: "SPOTLIGHT_L",
        turn_off_bones: &[],
        grounding: "UNVERIFIED community convention (VMT_WING_L / _R hold mirror and side parts in vanilla: VERIFIED words mirr / mir).",
    },
    KitTemplate {
        key: "spotlight_r",
        title: "Spotlight, passenger side",
        mod_type: "VMT_WING_R",
        bone: "chassis",
        slot_word: "spotr",
        label: "SPOTLIGHT_R",
        turn_off_bones: &[],
        grounding: "UNVERIFIED community convention (see spotlight_l).",
    },
    KitTemplate {
        key: "antenna",
        title: "Antennas",
        mod_type: "VMT_CHASSIS3",
        bone: "chassis",
        slot_word: "ant",
        label: "ANTENNAS",
        turn_off_bones: &[],
        grounding: "UNVERIFIED: a free CHASSIS2..5 slot is the community habit for extra police equipment (VMT_CHASSIS2..5 VERIFIED to exist and carry models in vanilla, 326..556 entries each).",
    },
    KitTemplate {
        key: "partition",
        title: "Partition / prisoner cage",
        mod_type: "VMT_CHASSIS",
        bone: "chassis",
        slot_word: "cage",
        label: "PARTITION",
        turn_off_bones: &[],
        grounding: "VERIFIED: 'cage' is the most common word in vanilla VMT_CHASSIS model names (468 entries); bone chassis VERIFIED (most VMT_CHASSIS entries).",
    },
    KitTemplate {
        key: "trunk",
        title: "Trunk equipment",
        mod_type: "VMT_TRUNK",
        bone: "chassis",
        slot_word: "trunk",
        label: "TRUNK_EQUIP",
        turn_off_bones: &[],
        grounding: "VMT_TRUNK VERIFIED as the boot-install slot (vanilla words audio / install); bone chassis UNVERIFIED (boot would swing with the lid).",
    },
];

/// Every built-in template.
pub fn templates() -> &'static [KitTemplate] {
    T
}

/// Template by key.
pub fn template(key: &str) -> Option<&'static KitTemplate> {
    T.iter().find(|t| t.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_valid() {
        for t in templates() {
            assert!(upfit_meta::kits::is_visible_mod_type(t.mod_type), "{}", t.key);
            assert!(upfit_meta::kits::is_mod_bone_name(t.bone), "{}", t.key);
            assert!(t.grounding.contains("VERIFIED"), "{}", t.key);
            assert!(crate::naming::check_model_name(&format!("car_{}1", t.slot_word)).is_ok());
        }
        assert!(template("lightbar").is_some());
    }
}
