//! Read-side helpers for the app: field help, plain slot
//! labels, valid attachment bones, node -> entry lookup, import preview.

use std::collections::BTreeSet;

use serde::Serialize;
use upfit_meta::carcols::CarcolsFile;
use upfit_meta::kits::{is_mod_bone_name, MOD_TYPES, VISIBLE_MOD_TYPE_COUNT};
use upfit_scene::Scene;

use crate::edit::scene_bone_names;
use crate::{kits, mod_of, KitError};

/// One editable field of a mod entry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct FieldInfo {
    /// carcols element name.
    pub carcols: &'static str,
    /// Plain label.
    pub label: &'static str,
    /// What it does in game (plain words; UNVERIFIED where the report says so).
    pub help: &'static str,
}

const FIELDS: &[FieldInfo] = &[
    FieldInfo { carcols: "modelName", label: "Model name", help: "Name of the part's model file (<name>.yft). Must be unique; lowercase letters, digits and _." },
    FieldInfo { carcols: "modShopLabel", label: "Mod shop label", help: "Text key the mod shop / trainer menus show for this option. If it is not a known game text key the raw text is shown (UNVERIFIED)." },
    FieldInfo { carcols: "type", label: "Slot", help: "Which mod shop category the part belongs to. One part per slot can be fitted at a time." },
    FieldInfo { carcols: "bone", label: "Attach to bone", help: "The car bone the part is attached to; it moves with that bone (a door, the bonnet, ...)." },
    FieldInfo { carcols: "collisionBone", label: "Collision bone", help: "Bone whose collision is used for the part. Vanilla often points this at mod_col_1..16 or chassis." },
    FieldInfo { carcols: "turnOffBones", label: "Hide stock parts", help: "Bones of the car that are hidden while this part is fitted (e.g. the stock bumper on misc_a)." },
    FieldInfo { carcols: "linkedModels", label: "Linked models", help: "Extra models fitted together with this one (listed in the kit's linkMods)." },
    FieldInfo { carcols: "cameraPos", label: "Shop camera", help: "Mod shop camera position. Every vanilla entry uses VMCP_DEFAULT." },
    FieldInfo { carcols: "audioApply", label: "Audio apply", help: "Engine sound factor for this mod; vanilla visual mods use 1." },
    FieldInfo { carcols: "weight", label: "Weight", help: "Added weight; vanilla DLC visual mods mostly use 20." },
    FieldInfo { carcols: "turnOffExtra", label: "Turn off extra", help: "Vanilla sets it on some parts that replace an extra; exact effect UNVERIFIED." },
    FieldInfo { carcols: "disableBonnetCamera", label: "Disable bonnet camera", help: "Turns off the bonnet (hood) camera while fitted, for parts that block the view." },
    FieldInfo { carcols: "allowBonnetSlide", label: "Allow bonnet slide", help: "Lets peds slide over the bonnet while fitted (vanilla true on almost every entry)." },
];

/// Every entry field with help text.
pub fn fields() -> &'static [FieldInfo] {
    FIELDS
}

/// Plain label of a `VMT_*` slot.
pub fn mod_type_label(t: &str) -> &'static str {
    match t {
        "VMT_SPOILER" => "Spoiler",
        "VMT_BUMPER_F" => "Front bumper",
        "VMT_BUMPER_R" => "Rear bumper",
        "VMT_SKIRT" => "Side skirt",
        "VMT_EXHAUST" => "Exhaust",
        "VMT_CHASSIS" => "Chassis (roll cage)",
        "VMT_GRILL" => "Grille",
        "VMT_BONNET" => "Bonnet",
        "VMT_WING_L" => "Left wing / fender",
        "VMT_WING_R" => "Right wing / fender",
        "VMT_ROOF" => "Roof",
        "VMT_PLTHOLDER" => "Plate holder",
        "VMT_PLTVANITY" => "Vanity plate",
        "VMT_INTERIOR1" => "Interior 1 (trim)",
        "VMT_INTERIOR2" => "Interior 2 (ornaments)",
        "VMT_INTERIOR3" => "Interior 3 (dashboard)",
        "VMT_INTERIOR4" => "Interior 4 (dials)",
        "VMT_INTERIOR5" => "Interior 5 (door speakers)",
        "VMT_SEATS" => "Seats",
        "VMT_STEERING" => "Steering wheel",
        "VMT_KNOB" => "Gear knob",
        "VMT_PLAQUE" => "Plaque",
        "VMT_ICE" => "Speakers (ICE)",
        "VMT_TRUNK" => "Trunk",
        "VMT_HYDRO" => "Hydraulics",
        "VMT_ENGINEBAY1" => "Engine bay 1",
        "VMT_ENGINEBAY2" => "Engine bay 2",
        "VMT_ENGINEBAY3" => "Engine bay 3",
        "VMT_CHASSIS2" => "Chassis 2",
        "VMT_CHASSIS3" => "Chassis 3",
        "VMT_CHASSIS4" => "Chassis 4",
        "VMT_CHASSIS5" => "Chassis 5",
        "VMT_DOOR_L" => "Left door",
        "VMT_DOOR_R" => "Right door",
        "VMT_LIVERY_MOD" => "Livery",
        "VMT_LIGHTBAR" => "Light bar",
        _ => "Other",
    }
}

/// The slot types a model entry may use, in enum order.
pub fn visible_mod_types() -> &'static [&'static str] {
    &MOD_TYPES[..VISIBLE_MOD_TYPE_COUNT]
}

/// Bones of this car that a mod can attach to / hide (car bones the game's mod-bone list knows).
pub fn attach_bones(scene: &Scene) -> Vec<String> {
    scene_bone_names(scene).into_iter().filter(|b| is_mod_bone_name(b)).collect()
}

/// Which kit entry a node belongs to: (kit index, entry index, model name). Link models
/// return the entry that lists them.
pub fn entry_of_node(scene: &Scene, node: usize) -> Option<(usize, usize, String)> {
    let m = mod_of(scene, node)?.to_string();
    let d = kits(scene).ok()?;
    for (ki, k) in d.kits.iter().enumerate() {
        if let Some(ei) = k.visible_mods.iter().position(|v| v.model_name == m) {
            return Some((ki, ei, m));
        }
    }
    for (ki, k) in d.kits.iter().enumerate() {
        if let Some(ei) = k.visible_mods.iter().position(|v| v.linked_models.contains(&m)) {
            return Some((ki, ei, m));
        }
    }
    None
}

/// What importing a carcols file would bring in.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportPreview {
    pub kits: Vec<ImportKit>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportKit {
    pub id: u32,
    pub name: String,
    /// The project already has a kit with this id.
    pub id_taken: bool,
    /// (model name, slot, scene node named like the model if any)
    pub entries: Vec<(String, String, Option<usize>)>,
}

/// Read a carcols file's kits and match each model name with a scene node of the same name
/// (bone-name rules: case, `_L0..4` and `[ ]` ignored).
pub fn import_preview(scene: &Scene, carcols: &str) -> Result<ImportPreview, KitError> {
    let f = CarcolsFile::parse(carcols).map_err(|e| KitError::Meta(e.to_string()))?;
    let have: BTreeSet<u32> = kits(scene)?.kits.iter().map(|k| k.id).collect();
    let names: Vec<String> = scene.nodes.iter().map(upfit_export::rig::bone_name).collect();
    let find = |m: &str| names.iter().position(|n| n.eq_ignore_ascii_case(m));
    let kits = f
        .kits()
        .map_err(|e| KitError::Meta(e.to_string()))?
        .into_iter()
        .map(|k| ImportKit { id: k.id, name: k.kit_name.clone(), id_taken: have.contains(&k.id), entries: k.visible_mods.iter().map(|m| (m.model_name.clone(), m.mod_type.clone(), find(&m.model_name))).collect() })
        .collect();
    Ok(ImportPreview { kits })
}
