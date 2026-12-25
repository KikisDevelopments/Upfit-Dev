//! carcols `<Kits>` (mod kits, `CVehicleKit`) in the game's `.meta` dialect.
//!
//! Schema as it appears in vanilla data (VERIFIED: base + update `carcols.ymt`, 38 DLC
//! `carcols.meta` files):
//!
//! ```text
//! <Kits><Item>
//!   <kitName>107_gburrito2_modkit</kitName>   <id value="107" />   <kitType>MKT_STANDARD</kitType>
//!   <visibleMods><Item>   modelName modShopLabel linkedModels{Item*} turnOffBones{Item*} type bone
//!                          collisionBone cameraPos audioApply weight turnOffExtra disableBonnetCamera
//!                          allowBonnetSlide [weaponSlot weaponSlotSecondary disableProjectileDriveby
//!                          disableDriveby disableDrivebySeat disableDrivebySeatSecondary]
//!   <linkMods><Item>      modelName bone turnOffExtra
//!   <statMods><Item>      identifier modifier audioApply weight type
//!   <slotNames><Item>     slot name
//!   <liveryNames>{Item*}  [<livery2Names>{Item*}]
//! </Item></Kits>
//! ```
//!
//! Lossless contract: a [`ModKit`] parsed from a file remembers the item's source text
//! ([`ModKit::source`]); writing a kit whose fields are unchanged emits that text verbatim.
//! Unknown child elements (of the kit, a visible mod, a link mod) are kept as raw XML and
//! written back after the known fields.

use serde::{Deserialize, Serialize};

use crate::carcols::{indent, parse_u32, CarcolsFile};
use crate::xml::{Document, Element, Node, Result, XmlError};

/// Kit index value that means "no kit" (`0xFFFF`, alexguirre gist: `GET_VEHICLE_MOD_KIT`
/// returns it; the kit `id` is a 16-bit field in memory). UNVERIFIED in game.
pub const KIT_ID_NONE: u32 = 0xFFFF;
/// Highest usable kit id (16-bit field, 0xFFFF reserved). UNVERIFIED in game.
pub const KIT_ID_MAX: u32 = 0xFFFE;
/// Highest kit id single player handles without a limit adjuster: the game's table has 1024 slots
/// (FiveM's `ModKitIdRelocation.cpp` replaces it with one of 65536). The
/// 5mods wiki says 32767 instead. Neither was tried in game.
pub const KIT_ID_MAX_SINGLE_PLAYER: u32 = 1023;
/// Kit ids the game's own cars use, first..=last (615 ids). Measured on the installed game
/// (`tools/measure_game_ids.py`: every carcols file of base, update and DLC).
pub const GAME_KIT_IDS: [(u32, u32); 24] = [
    (0, 183), (185, 199), (201, 202), (204, 230), (232, 254), (256, 270), (272, 274), (276, 287), (290, 322), (324, 332),
    (334, 336), (338, 393), (395, 396), (400, 415), (418, 419), (422, 425), (427, 434), (436, 440), (442, 453), (455, 476),
    (478, 536), (538, 576), (578, 640), (999, 999),
];

/// Ids Upfit gives a new kit: above the game's own and inside the single-player table.
pub const NEW_KIT_IDS: std::ops::RangeInclusive<u32> = VANILLA_KIT_ID_CEILING..=KIT_ID_MAX_SINGLE_PLAYER;

/// A free kit id: the first id in `range` at or after a start derived from `seed` (so two
/// projects rarely pick the same number) that neither a game car nor anyone in `used` has. None
/// when the range is full.
pub fn free_kit_id(used: &std::collections::BTreeSet<u32>, range: std::ops::RangeInclusive<u32>, seed: &str) -> Option<u32> {
    let (lo, hi) = (*range.start(), *range.end());
    if lo > hi {
        return None;
    }
    let span = (hi - lo) as u64 + 1;
    let h = seed.to_ascii_lowercase().bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let start = if seed.is_empty() { 0 } else { h as u64 % span };
    (0..span).map(|k| lo + ((start + k) % span) as u32).find(|id| !used.contains(id) && !is_game_kit_id(*id))
}

/// [`free_kit_id`] for single player (and fine for FiveM): [`NEW_KIT_IDS`] first; when a scanned
/// folder has used all 24 of them, the highest free id below the game's 999.
pub fn free_kit_id_single_player(used: &std::collections::BTreeSet<u32>, seed: &str) -> Option<u32> {
    free_kit_id(used, NEW_KIT_IDS, seed).or_else(|| (1..VANILLA_KIT_ID_CEILING).rev().find(|id| !used.contains(id) && !is_game_kit_id(*id)))
}

/// A game car already has this kit id.
pub fn is_game_kit_id(id: u32) -> bool {
    crate::carcols::in_ranges(&GAME_KIT_IDS, id)
}

/// Every vanilla kit id is below this (measured: highest 999). Ids from here up cannot clash with
/// Rockstar's.
pub const VANILLA_KIT_ID_CEILING: u32 = 1000;

/// Project storage: scene prop holding [`KitsData`] as JSON (one `SetSceneProp` per edit).
pub const PROP_KITS: &str = "upfit.kits";
/// Node prop marking the ROOT of a mod part subtree; value = the mod's `modelName`. The base
/// car export skips flagged subtrees, the mod export writes each model from its flagged nodes.
pub const NODE_PROP_MOD: &str = "upfit.kit.mod";

/// The project's kits (scene prop [`PROP_KITS`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct KitsData {
    #[serde(default = "one")]
    pub format: u32,
    #[serde(default)]
    pub kits: Vec<ModKit>,
}

fn one() -> u32 {
    1
}

impl KitsData {
    /// Parse the prop text (None / empty = no kits).
    pub fn from_prop(text: Option<&str>) -> std::result::Result<KitsData, String> {
        match text {
            None => Ok(KitsData { format: 1, kits: vec![] }),
            Some(t) if t.trim().is_empty() => Ok(KitsData { format: 1, kits: vec![] }),
            Some(t) => serde_json::from_str(t).map_err(|e| format!("{PROP_KITS}: {e}")),
        }
    }

    /// Canonical prop text: compact JSON written through `serde_json::Value`, exactly what the
    /// project journal's JSON patch op re-serialises to (so undo / replay stay byte-identical).
    pub fn to_prop(&self) -> String {
        serde_json::to_string(&serde_json::to_value(self).expect("kits serialise")).expect("kits serialise")
    }

    /// Every model name a kit references (visible mods + link mods), with its kit index.
    pub fn model_names(&self) -> Vec<(usize, String)> {
        let mut v = vec![];
        for (i, k) in self.kits.iter().enumerate() {
            for m in &k.visible_mods {
                v.push((i, m.model_name.clone()));
            }
            for l in &k.link_mods {
                v.push((i, l.model_name.clone()));
            }
        }
        v
    }
}

/// `eVehicleModType` names seen in vanilla visibleMods/statMods (VERIFIED, corpus) plus the
/// remaining enum names listed in the alexguirre gist (UNVERIFIED in data). Order = enum order.
/// Index = the enum value (`SET_VEHICLE_MOD` modType). Values 0..=35 are the visible
/// (model) slots, 36.. are stat / toggle mods without a model.
pub const MOD_TYPES: &[&str] = &[
    "VMT_SPOILER", "VMT_BUMPER_F", "VMT_BUMPER_R", "VMT_SKIRT", "VMT_EXHAUST", "VMT_CHASSIS", "VMT_GRILL", "VMT_BONNET",
    "VMT_WING_L", "VMT_WING_R", "VMT_ROOF", "VMT_PLTHOLDER", "VMT_PLTVANITY", "VMT_INTERIOR1", "VMT_INTERIOR2",
    "VMT_INTERIOR3", "VMT_INTERIOR4", "VMT_INTERIOR5", "VMT_SEATS", "VMT_STEERING", "VMT_KNOB", "VMT_PLAQUE", "VMT_ICE",
    "VMT_TRUNK", "VMT_HYDRO", "VMT_ENGINEBAY1", "VMT_ENGINEBAY2", "VMT_ENGINEBAY3", "VMT_CHASSIS2", "VMT_CHASSIS3",
    "VMT_CHASSIS4", "VMT_CHASSIS5", "VMT_DOOR_L", "VMT_DOOR_R", "VMT_LIVERY_MOD", "VMT_LIGHTBAR", "VMT_ENGINE",
    "VMT_BRAKES", "VMT_GEARBOX", "VMT_HORN", "VMT_SUSPENSION", "VMT_ARMOUR", "VMT_NITROUS", "VMT_TURBO", "VMT_SUBWOOFER",
    "VMT_TYRE_SMOKE", "VMT_HYDRAULICS", "VMT_XENON_LIGHTS", "VMT_WHEELS", "VMT_WHEELS_REAR_OR_HYDRAULICS",
];

/// Number of visible-model slot types (`VMT_SPOILER` .. `VMT_LIGHTBAR`).
pub const VISIBLE_MOD_TYPE_COUNT: usize = 36;

/// `true` for a type that a `visibleMods` entry (a model) may use.
pub fn is_visible_mod_type(t: &str) -> bool {
    MOD_TYPES[..VISIBLE_MOD_TYPE_COUNT].contains(&t)
}

/// Bone names a mod entry's `bone` / `collisionBone` / `turnOffBones` may use: the game
/// resolves them through its own `eVehicleModBone` enum (alexguirre gist; names only,
/// UNVERIFIED that the list is complete). Generated families are matched by [`is_mod_bone_name`].
pub const MOD_BONES_FIXED: &[&str] = &[
    "chassis", "bodyshell", "bumper_f", "bumper_r", "wing_rf", "wing_lf", "bonnet", "boot", "exhaust", "handlebars",
    "steeringwheel", "swingarm", "forks_u", "forks_l", "headlight_l", "headlight_r", "indicator_lr", "indicator_lf",
    "indicator_rr", "indicator_rf", "taillight_l", "taillight_r", "window_lf", "window_rf", "window_rr", "window_lr",
    "window_lm", "window_rm", "hub_lf", "hub_rf", "windscreen_r", "neon_l", "neon_r", "neon_f", "neon_b", "door_dside_f",
    "door_dside_r", "door_pside_f", "door_pside_r", "bobble_head", "bobble_base", "bobble_hand", "engineblock", "spoiler",
    "misc_1", "misc_2", "reversinglight_l", "reversinglight_r", "supercharger_1", "supercharger_2", "supercharger_3",
];

/// Whether the game's mod-bone enum knows `name` (fixed names + the families `exhaust_2..32`,
/// `extra_1..14`, `break_extra_1..10`, `mod_col_1..16`, `misc_a..z`, `mod_a..z`, `mod_aa..ak`,
/// `miscwobble_1..8`). Weapon / blade / ramp bones of the arena cars are not listed.
pub fn is_mod_bone_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if MOD_BONES_FIXED.contains(&n.as_str()) {
        return true;
    }
    let num = |p: &str, lo: u32, hi: u32| n.strip_prefix(p).and_then(|r| r.parse::<u32>().ok()).map(|v| (lo..=hi).contains(&v) && !r_has_lead_zero(&n, p)).unwrap_or(false);
    if num("exhaust_", 2, 32) || num("extra_", 1, 14) || num("break_extra_", 1, 10) || num("mod_col_", 1, 16) || num("miscwobble_", 1, 8) {
        return true;
    }
    let letters = |p: &str| n.strip_prefix(p).map(|r| r.len() == 1 && r.as_bytes()[0].is_ascii_lowercase()).unwrap_or(false);
    if letters("misc_") || letters("mod_") {
        return true;
    }
    n.strip_prefix("mod_a").map(|r| r.len() == 1 && (b'a'..=b'k').contains(&r.as_bytes()[0])).unwrap_or(false)
}

fn r_has_lead_zero(n: &str, p: &str) -> bool {
    n[p.len()..].starts_with('0')
}

/// Kit types seen in vanilla (VERIFIED).
pub const KIT_TYPES: &[&str] = &["MKT_STANDARD", "MKT_SPORT", "MKT_SUV", "MKT_SPECIAL"];

/// `cameraPos` values seen in vanilla data (VERIFIED: every vanilla entry uses VMCP_DEFAULT).
pub const CAMERA_POS_DEFAULT: &str = "VMCP_DEFAULT";

/// One `visibleMods` item: a model the mod shop can attach.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisibleMod {
    pub model_name: String,
    pub mod_shop_label: String,
    #[serde(default)]
    pub linked_models: Vec<String>,
    #[serde(default)]
    pub turn_off_bones: Vec<String>,
    /// `VMT_*`.
    pub mod_type: String,
    pub bone: String,
    pub collision_bone: String,
    pub camera_pos: String,
    /// Kept as text so `1` / `1.000000` survive.
    pub audio_apply: String,
    pub weight: String,
    pub turn_off_extra: bool,
    pub disable_bonnet_camera: bool,
    pub allow_bonnet_slide: bool,
    /// Newer fields (update.rpf / later DLC); `None` = absent in the source (written only when set).
    #[serde(default)]
    pub weapon_slot: Option<String>,
    #[serde(default)]
    pub weapon_slot_secondary: Option<String>,
    #[serde(default)]
    pub disable_projectile_driveby: Option<String>,
    #[serde(default)]
    pub disable_driveby: Option<String>,
    #[serde(default)]
    pub disable_driveby_seat: Option<String>,
    #[serde(default)]
    pub disable_driveby_seat_secondary: Option<String>,
    /// Unknown child elements, raw XML.
    #[serde(default)]
    pub extra: Vec<String>,
}

impl VisibleMod {
    /// A new entry with the defaults most vanilla DLC entries use (1,093/1,153
    /// `turnOffExtra false`, 1,128 `disableBonnetCamera false`, 1,133 `allowBonnetSlide true`,
    /// audioApply 1, weight 20 in DLC text files, cameraPos VMCP_DEFAULT everywhere).
    pub fn new(model_name: &str, mod_type: &str, bone: &str) -> VisibleMod {
        VisibleMod {
            model_name: model_name.into(),
            mod_shop_label: String::new(),
            linked_models: vec![],
            turn_off_bones: vec![],
            mod_type: mod_type.into(),
            bone: bone.into(),
            collision_bone: bone.into(),
            camera_pos: CAMERA_POS_DEFAULT.into(),
            audio_apply: "1.000000".into(),
            weight: "20".into(),
            turn_off_extra: false,
            disable_bonnet_camera: false,
            allow_bonnet_slide: true,
            weapon_slot: None,
            weapon_slot_secondary: None,
            disable_projectile_driveby: None,
            disable_driveby: None,
            disable_driveby_seat: None,
            disable_driveby_seat_secondary: None,
            extra: vec![],
        }
    }
}

/// One `linkMods` item: a model attached together with a visible mod that lists it in
/// `linkedModels`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkMod {
    pub model_name: String,
    pub bone: String,
    pub turn_off_extra: bool,
    #[serde(default)]
    pub extra: Vec<String>,
}

/// One `statMods` item (engine / brakes / armour / horn upgrades; no model).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatMod {
    pub identifier: String,
    pub modifier: String,
    pub audio_apply: String,
    pub weight: String,
    pub mod_type: String,
}

/// A `CVehicleKit` item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ModKit {
    /// `<id>_<model>_modkit` by Rockstar's convention (VERIFIED: every named DLC kit).
    pub kit_name: String,
    pub id: u32,
    pub kit_type: String,
    #[serde(default)]
    pub visible_mods: Vec<VisibleMod>,
    #[serde(default)]
    pub link_mods: Vec<LinkMod>,
    #[serde(default)]
    pub stat_mods: Vec<StatMod>,
    /// (slot `VMT_*`, game-text label) overrides of the mod shop menu name.
    #[serde(default)]
    pub slot_names: Vec<(String, String)>,
    #[serde(default)]
    pub livery_names: Vec<String>,
    /// `None` = element absent.
    #[serde(default)]
    pub livery2_names: Option<Vec<String>>,
    /// Unknown kit children, raw XML.
    #[serde(default)]
    pub extra: Vec<String>,
    /// Source text of the `<Item>` this kit was parsed from (None for a new kit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

fn txt(e: &Element, n: &str) -> String {
    e.child(n).map(|c| c.text_trim()).unwrap_or_default()
}
fn val(e: &Element, n: &str) -> Option<String> {
    e.child(n).and_then(|c| c.value()).map(str::to_string)
}
fn flag(e: &Element, n: &str, default: bool) -> bool {
    val(e, n).map(|v| v.eq_ignore_ascii_case("true") || v == "1").unwrap_or(default)
}
fn items(e: &Element, n: &str) -> Vec<String> {
    e.child(n).map(|c| c.children_named("Item").map(|i| i.text_trim()).collect()).unwrap_or_default()
}
fn unknown(e: &Element, known: &[&str]) -> Vec<String> {
    e.elements().filter(|c| !known.contains(&c.name.as_str())).map(|c| c.to_xml()).collect()
}

const VM_KNOWN: &[&str] = &[
    "modelName", "modShopLabel", "linkedModels", "turnOffBones", "type", "bone", "collisionBone", "cameraPos", "audioApply", "weight",
    "turnOffExtra", "disableBonnetCamera", "allowBonnetSlide", "weaponSlot", "weaponSlotSecondary", "disableProjectileDriveby",
    "disableDriveby", "disableDrivebySeat", "disableDrivebySeatSecondary",
];
const KIT_KNOWN: &[&str] = &["kitName", "id", "kitType", "visibleMods", "linkMods", "statMods", "slotNames", "liveryNames", "livery2Names"];

impl VisibleMod {
    pub fn from_element(e: &Element) -> VisibleMod {
        VisibleMod {
            model_name: txt(e, "modelName"),
            mod_shop_label: txt(e, "modShopLabel"),
            linked_models: items(e, "linkedModels"),
            turn_off_bones: items(e, "turnOffBones"),
            mod_type: txt(e, "type"),
            bone: txt(e, "bone"),
            collision_bone: txt(e, "collisionBone"),
            camera_pos: txt(e, "cameraPos"),
            audio_apply: val(e, "audioApply").unwrap_or_default(),
            weight: val(e, "weight").unwrap_or_default(),
            turn_off_extra: flag(e, "turnOffExtra", false),
            disable_bonnet_camera: flag(e, "disableBonnetCamera", false),
            allow_bonnet_slide: flag(e, "allowBonnetSlide", true),
            weapon_slot: val(e, "weaponSlot"),
            weapon_slot_secondary: val(e, "weaponSlotSecondary"),
            disable_projectile_driveby: val(e, "disableProjectileDriveby"),
            disable_driveby: val(e, "disableDriveby"),
            disable_driveby_seat: val(e, "disableDrivebySeat"),
            disable_driveby_seat_secondary: val(e, "disableDrivebySeatSecondary"),
            extra: unknown(e, VM_KNOWN),
        }
    }

    pub fn to_element(&self) -> Element {
        let b = |v: bool| if v { "true" } else { "false" };
        let mut it = Element::new("Item");
        let mut k = vec![
            Element::with_text("modelName", &self.model_name),
            Element::with_text("modShopLabel", &self.mod_shop_label),
            list_el("linkedModels", &self.linked_models),
            list_el("turnOffBones", &self.turn_off_bones),
            Element::with_text("type", &self.mod_type),
            Element::with_text("bone", &self.bone),
            Element::with_text("collisionBone", &self.collision_bone),
            Element::with_text("cameraPos", &self.camera_pos),
            Element::with_value("audioApply", self.audio_apply.clone()),
            Element::with_value("weight", self.weight.clone()),
            Element::with_value("turnOffExtra", b(self.turn_off_extra)),
            Element::with_value("disableBonnetCamera", b(self.disable_bonnet_camera)),
            Element::with_value("allowBonnetSlide", b(self.allow_bonnet_slide)),
        ];
        for (n, v) in [
            ("weaponSlot", &self.weapon_slot),
            ("weaponSlotSecondary", &self.weapon_slot_secondary),
            ("disableProjectileDriveby", &self.disable_projectile_driveby),
            ("disableDriveby", &self.disable_driveby),
            ("disableDrivebySeat", &self.disable_driveby_seat),
            ("disableDrivebySeatSecondary", &self.disable_driveby_seat_secondary),
        ] {
            if let Some(v) = v {
                k.push(Element::with_value(n, v.clone()));
            }
        }
        k.extend(raw_elements(&self.extra));
        it.set_element_children(k, "", "", "\n");
        it
    }
}

impl LinkMod {
    pub fn from_element(e: &Element) -> LinkMod {
        LinkMod { model_name: txt(e, "modelName"), bone: txt(e, "bone"), turn_off_extra: flag(e, "turnOffExtra", false), extra: unknown(e, &["modelName", "bone", "turnOffExtra"]) }
    }
    pub fn to_element(&self) -> Element {
        let mut it = Element::new("Item");
        let mut k = vec![
            Element::with_text("modelName", &self.model_name),
            Element::with_text("bone", &self.bone),
            Element::with_value("turnOffExtra", if self.turn_off_extra { "true" } else { "false" }),
        ];
        k.extend(raw_elements(&self.extra));
        it.set_element_children(k, "", "", "\n");
        it
    }
}

impl StatMod {
    pub fn from_element(e: &Element) -> StatMod {
        StatMod {
            identifier: txt(e, "identifier"),
            modifier: val(e, "modifier").unwrap_or_default(),
            audio_apply: val(e, "audioApply").unwrap_or_default(),
            weight: val(e, "weight").unwrap_or_default(),
            mod_type: txt(e, "type"),
        }
    }
    pub fn to_element(&self) -> Element {
        let mut it = Element::new("Item");
        let k = vec![
            Element::with_text("identifier", &self.identifier),
            Element::with_value("modifier", self.modifier.clone()),
            Element::with_value("audioApply", self.audio_apply.clone()),
            Element::with_value("weight", self.weight.clone()),
            Element::with_text("type", &self.mod_type),
        ];
        it.set_element_children(k, "", "", "\n");
        it
    }
}

fn list_el(name: &str, v: &[String]) -> Element {
    let mut e = Element::new(name);
    e.set_element_children(v.iter().map(|s| Element::with_text("Item", s)).collect(), "", "", "\n");
    e
}

fn raw_elements(extra: &[String]) -> Vec<Element> {
    extra.iter().filter_map(|x| Document::parse(x).ok().map(|d| d.root().clone())).collect()
}

impl ModKit {
    /// A new, empty kit (`kitType` MKT_STANDARD, no stat mods).
    pub fn new(name: &str, id: u32) -> ModKit {
        ModKit { kit_name: name.into(), id, kit_type: "MKT_STANDARD".into(), livery_names: vec![], ..Default::default() }
    }

    pub fn from_element(e: &Element) -> Result<ModKit> {
        let id = val(e, "id").and_then(|v| parse_u32(&v)).ok_or_else(|| XmlError::Meta(format!("kit '{}' has no numeric <id value>", txt(e, "kitName"))))?;
        Ok(ModKit {
            kit_name: txt(e, "kitName"),
            id,
            kit_type: txt(e, "kitType"),
            visible_mods: e.child("visibleMods").map(|l| l.children_named("Item").map(VisibleMod::from_element).collect()).unwrap_or_default(),
            link_mods: e.child("linkMods").map(|l| l.children_named("Item").map(LinkMod::from_element).collect()).unwrap_or_default(),
            stat_mods: e.child("statMods").map(|l| l.children_named("Item").map(StatMod::from_element).collect()).unwrap_or_default(),
            slot_names: e.child("slotNames").map(|l| l.children_named("Item").map(|i| (txt(i, "slot"), txt(i, "name"))).collect()).unwrap_or_default(),
            livery_names: items(e, "liveryNames"),
            livery2_names: e.child("livery2Names").map(|_| items(e, "livery2Names")),
            extra: unknown(e, KIT_KNOWN),
            source: Some(e.to_xml()),
        })
    }

    pub fn from_xml(item: &str) -> Result<ModKit> {
        ModKit::from_element(Document::parse(item)?.root())
    }

    /// Same content as `other`, ignoring [`ModKit::source`].
    pub fn same_content(&self, other: &ModKit) -> bool {
        let mut a = self.clone();
        a.source = None;
        let mut b = other.clone();
        b.source = None;
        a == b
    }

    /// The source item when the content is unchanged, else a fresh rendering (unindented;
    /// [`indent`] lays it out when inserted into a file).
    pub fn to_element(&self) -> Element {
        if let Some(src) = &self.source {
            if let Ok(orig) = ModKit::from_xml(src) {
                if orig.same_content(self) {
                    if let Ok(d) = Document::parse(src) {
                        return d.root().clone();
                    }
                }
            }
        }
        let mut it = Element::new("Item");
        let mut sn = Element::new("slotNames");
        sn.set_element_children(
            self.slot_names
                .iter()
                .map(|(s, n)| {
                    let mut i = Element::new("Item");
                    i.set_element_children(vec![Element::with_text("slot", s), Element::with_text("name", n)], "", "", "\n");
                    i
                })
                .collect(),
            "",
            "",
            "\n",
        );
        let mut vm = Element::new("visibleMods");
        vm.set_element_children(self.visible_mods.iter().map(VisibleMod::to_element).collect(), "", "", "\n");
        let mut lm = Element::new("linkMods");
        lm.set_element_children(self.link_mods.iter().map(LinkMod::to_element).collect(), "", "", "\n");
        let mut sm = Element::new("statMods");
        sm.set_element_children(self.stat_mods.iter().map(StatMod::to_element).collect(), "", "", "\n");
        let mut k = vec![
            Element::with_text("kitName", &self.kit_name),
            Element::with_value("id", self.id.to_string()),
            Element::with_text("kitType", &self.kit_type),
            vm,
            lm,
            sm,
            sn,
            list_el("liveryNames", &self.livery_names),
        ];
        if let Some(l2) = &self.livery2_names {
            k.push(list_el("livery2Names", l2));
        }
        k.extend(raw_elements(&self.extra));
        it.set_element_children(k, "", "", "\n");
        it
    }

    /// Indices of the visible mods of one `VMT_*` type, in order: what the game calls mod
    /// index 0, 1, ... of that slot (`SET_VEHICLE_MOD(veh, type, index)`).
    pub fn entries_of_type(&self, mod_type: &str) -> Vec<usize> {
        self.visible_mods.iter().enumerate().filter(|(_, m)| m.mod_type == mod_type).map(|(i, _)| i).collect()
    }
}

/// Rockstar's kit name convention `<id>_<model>_modkit` (VERIFIED, every named DLC kit).
pub fn kit_name_for(id: u32, model: &str) -> String {
    format!("{id}_{}_modkit", model.to_ascii_lowercase())
}

/// carvariations.meta text with `kit_names` listed in `model`'s `<kits>` (these first, in
/// order, then the entries already there). `Ok(None)` when the model has no item or nothing
/// changes. Other bytes of the file are untouched.
pub fn link_kits(carvariations: &str, model: &str, kit_names: &[String]) -> Result<Option<String>> {
    let mut cv = crate::carvariations::CarVariationsMeta::parse(carvariations)?;
    let Some(i) = cv.find(model) else { return Ok(None) };
    let mut v = cv.variation(i).expect("found");
    let mut list: Vec<String> = kit_names.to_vec();
    for k in &v.kits {
        if !list.iter().any(|x| x.eq_ignore_ascii_case(k)) {
            list.push(k.clone());
        }
    }
    if list == v.kits {
        return Ok(None);
    }
    v.kits = list;
    cv.set_variation(i, &v);
    Ok(Some(cv.to_string()))
}

/// carcols.meta text with every kit of `data` upserted into `<Kits>` (by id). Unchanged kits
/// keep their bytes.
pub fn merge_kits(carcols: &str, data: &KitsData) -> Result<String> {
    let mut f = CarcolsFile::parse(carcols)?;
    for k in &data.kits {
        f.upsert_kit(k);
    }
    Ok(f.to_string())
}

// ------------------------------------------------------------------- file ops --

impl CarcolsFile {
    /// Every kit in `<Kits>` (source text kept per item).
    pub fn kits(&self) -> Result<Vec<ModKit>> {
        self.doc.root().child("Kits").map(|l| l.children_named("Item").map(ModKit::from_element).collect()).unwrap_or(Ok(vec![]))
    }

    /// Kit ids in `<Kits>` without fully parsing (ids that fail to parse are skipped).
    pub fn kit_ids(&self) -> Vec<(u32, String)> {
        self.doc
            .root()
            .child("Kits")
            .map(|l| l.children_named("Item").filter_map(|i| Some((val(i, "id").and_then(|v| parse_u32(&v))?, txt(i, "kitName")))).collect())
            .unwrap_or_default()
    }

    /// Replace the kit with the same id (only when its content differs) or append it.
    /// Returns true when the document changed.
    pub fn upsert_kit(&mut self, k: &ModKit) -> bool {
        let nl = self.doc.newline();
        let l1 = self.doc.root().child_indent().unwrap_or_else(|| "  ".into());
        let step = if l1.starts_with('\t') { "\t".to_string() } else { "  ".to_string() };
        let item_level = format!("{l1}{step}");
        let mut el = k.to_element();
        let from_source = k.source.as_ref().map(|s| ModKit::from_xml(s).map(|o| o.same_content(k)).unwrap_or(false)).unwrap_or(false);
        if !from_source {
            indent(&mut el, &item_level, &step, nl);
        } else {
            el.set_newlines(nl);
        }
        if self.doc.root().child("Kits").is_none() {
            let root = self.doc.root_mut();
            let at = root.node_index("Lights").or_else(|| root.node_index("Sirens"));
            match at {
                Some(p) => {
                    root.children.insert(p, Node::Element(Element::empty("Kits")));
                    root.children.insert(p + 1, Node::Text(format!("{nl}{l1}")));
                }
                None => {
                    root.insert_element_after(None, Element::empty("Kits"), nl);
                }
            }
        }
        let list = self.doc.root_mut().child_mut("Kits").expect("just ensured");
        let pos = list.children.iter().position(|n| matches!(n, Node::Element(e) if e.name == "Item" && val(e, "id").and_then(|v| parse_u32(&v)) == Some(k.id)));
        match pos {
            Some(p) => {
                let Node::Element(cur) = &list.children[p] else { unreachable!() };
                if ModKit::from_element(cur).map(|c| c.same_content(k)).unwrap_or(false) {
                    return false;
                }
                list.children[p] = Node::Element(el);
            }
            None => {
                if list.elements().next().is_none() {
                    list.set_element_children(vec![el], &l1, &item_level, nl);
                } else {
                    list.insert_element_after(None, el, nl);
                }
            }
        }
        true
    }

    /// Remove the kit with `id`. Returns true when found.
    pub fn remove_kit(&mut self, id: u32) -> bool {
        let Some(l) = self.doc.root_mut().child_mut("Kits") else { return false };
        let Some(p) = l.children.iter().position(|n| matches!(n, Node::Element(e) if e.name == "Item" && val(e, "id").and_then(|v| parse_u32(&v)) == Some(id))) else {
            return false;
        };
        l.children.remove(p);
        if p > 0 && matches!(&l.children[p - 1], Node::Text(t) if t.trim().is_empty()) {
            l.children.remove(p - 1);
        }
        true
    }

    /// Siren setting ids in `<Sirens>` (for the id scanner).
    pub fn siren_ids(&self) -> Vec<u32> {
        self.doc.root().child("Sirens").map(|l| l.children_named("Item").filter_map(|i| val(i, "id").and_then(|v| parse_u32(&v))).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<CVehicleModelInfoVarGlobal>\r\n <Kits>\r\n    <Item>\r\n      <kitName>901_testcar_modkit</kitName>\r\n      <id value=\"901\" />\t  \r\n      <kitType>MKT_STANDARD</kitType>\r\n      <visibleMods>\r\n        <Item>\r\n          <modelName>testcar_lbar1</modelName>\r\n          <modShopLabel>TC_LBAR1</modShopLabel>\r\n          <linkedModels>\r\n            <Item>testcar_lbar1_l</Item>\r\n          </linkedModels>\r\n          <turnOffBones>\r\n            <Item>misc_a</Item>            \r\n          </turnOffBones>\r\n          <type>VMT_ROOF</type>\r\n          <bone>chassis</bone>\r\n          <collisionBone>mod_col_1</collisionBone>\r\n          <cameraPos>VMCP_DEFAULT</cameraPos>\r\n          <audioApply value=\"1.000000\" />\r\n          <weight value=\"20\" />\r\n          <turnOffExtra value=\"false\" />\r\n          <disableBonnetCamera value=\"false\" />\r\n          <allowBonnetSlide value=\"true\" />\r\n          <futureField value=\"7\" />\r\n        </Item>\r\n      </visibleMods>\r\n      <linkMods>\r\n        <Item>\r\n          <modelName>testcar_lbar1_l</modelName>\r\n          <bone>chassis</bone>\r\n          <turnOffExtra value=\"false\" />\r\n        </Item>\r\n      </linkMods>\r\n      <statMods />\r\n      <slotNames>\r\n        <Item>\r\n          <slot>VMT_ROOF</slot>\r\n          <name>TC_SLOT_LB</name>\r\n        </Item>\r\n      </slotNames>\r\n      <liveryNames />\r\n      <someKitThing>x</someKitThing>\r\n    </Item>\r\n </Kits>\r\n <Lights />\r\n <Sirens />\r\n</CVehicleModelInfoVarGlobal>\r\n";

    #[test]
    fn parse_fixture_and_unknown_fields() {
        let f = CarcolsFile::parse(FIX).unwrap();
        let k = f.kits().unwrap();
        assert_eq!(k.len(), 1);
        let k = &k[0];
        assert_eq!((k.id, k.kit_name.as_str()), (901, "901_testcar_modkit"));
        let m = &k.visible_mods[0];
        assert_eq!(m.linked_models, vec!["testcar_lbar1_l"]);
        assert_eq!(m.turn_off_bones, vec!["misc_a"]);
        assert_eq!(m.collision_bone, "mod_col_1");
        assert_eq!(m.extra, vec!["<futureField value=\"7\" />"]);
        assert_eq!(k.extra, vec!["<someKitThing>x</someKitThing>"]);
        assert_eq!(k.slot_names, vec![("VMT_ROOF".into(), "TC_SLOT_LB".into())]);
        assert!(k.livery2_names.is_none());
        // unchanged -> byte identical file
        let mut f2 = f.clone();
        assert!(!f2.upsert_kit(k));
        assert_eq!(f2.to_string(), FIX);
        // re-rendered kit (source dropped) parses back to the same content, unknowns kept
        let mut k2 = k.clone();
        k2.source = None;
        let mut f3 = CarcolsFile::parse(FIX).unwrap();
        f3.remove_kit(901);
        assert!(f3.upsert_kit(&k2));
        let back = f3.kits().unwrap();
        assert!(back[0].same_content(&k2), "{}", f3);
        assert!(f3.to_string().contains("\r\n"));
        // json round trip
        let j = serde_json::to_string(&k2).unwrap();
        assert_eq!(serde_json::from_str::<ModKit>(&j).unwrap(), k2);
    }

    #[test]
    fn edit_and_append() {
        let mut f = CarcolsFile::new_empty();
        let mut k = ModKit::new(&kit_name_for(1500, "MyCar"), 1500);
        k.visible_mods.push(VisibleMod::new("mycar_lbar1", "VMT_ROOF", "chassis"));
        assert!(f.upsert_kit(&k));
        let s = f.to_string();
        assert!(s.contains("<kitName>1500_mycar_modkit</kitName>"), "{s}");
        assert!(s.contains("        <Item>\n          <modelName>mycar_lbar1</modelName>"), "{s}");
        let back = CarcolsFile::parse(&s).unwrap().kits().unwrap();
        assert!(back[0].same_content(&k));
        assert!(!f.upsert_kit(&back[0]));
        assert_eq!(f.kit_ids(), vec![(1500, "1500_mycar_modkit".into())]);
        assert!(f.remove_kit(1500));
        assert!(f.kits().unwrap().is_empty());
    }
}
