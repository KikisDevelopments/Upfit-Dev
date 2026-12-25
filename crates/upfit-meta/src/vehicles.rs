//! vehicles.meta (`CVehicleModelInfo__InitDataList`).
//!
//! The file is a [`Document`]; each `InitDatas/Item` is one model. Fields are read and
//! written through [`FIELDS`] (schema in vanilla order, see [`crate::field`]); fields the
//! schema does not know survive untouched because the DOM is lossless.

use crate::field::{self, f, FieldSpec, Kind};
use crate::xml::{Document, Element, Result, XmlError};

pub const FIELDS: &[FieldSpec] = &[
    f("modelName", Kind::Text, "Identity", "Spawn name = .yft/.ytd file name (lower case, <= 11 chars is safest for scripts/plates)."),
    f("txdName", Kind::Text, "Identity", "Texture dictionary of the model (normally = modelName)."),
    f("handlingId", Kind::Text, "Identity", "handlingName of the CHandlingData entry (upper case)."),
    f("gameName", Kind::Text, "Identity", "GXT label shown in game (falls back to the label text itself when no GXT entry exists)."),
    f("vehicleMakeName", Kind::Text, "Identity", "Manufacturer GXT label (empty = none)."),
    f("expressionDictName", Kind::Text, "Other", ""),
    f("expressionName", Kind::Text, "Other", ""),
    f("animConvRoofDictName", Kind::Text, "Other", ""),
    f("animConvRoofName", Kind::Text, "Other", ""),
    f("animConvRoofWindowsAffected", Kind::Complex, "Other", ""),
    f("ptfxAssetName", Kind::Text, "Other", ""),
    f("audioNameHash", Kind::Text, "Identity", "Engine/horn audio: a vanilla model name. A renamed copy MUST set it (vanilla police gets its audio from its own name; an add-on with none is silent)."),
    f("layout", Kind::Text, "Class", "Seat/entry layout (anims, door positions). LAYOUT_STANDARD for sedans/SUV-style police cars."),
    f("coverBoundOffsets", Kind::Text, "Other", "Cover info entry (vehiclelayouts)."),
    f("explosionInfo", Kind::Text, "Other", ""),
    f("scenarioLayout", Kind::Text, "Other", ""),
    f("cameraName", Kind::Text, "Cameras", "Third-person follow camera."),
    f("aimCameraName", Kind::Text, "Cameras", "Aim camera while in the vehicle."),
    f("bonnetCameraName", Kind::Text, "Cameras", "Bonnet (hood) camera."),
    f("povCameraName", Kind::Text, "Cameras", "First-person (POV) camera."),
    f("FirstPersonDriveByIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonDriveByUnarmedIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonProjectileDriveByIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonProjectileDriveByPassengerIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonProjectileDriveByRearLeftIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonProjectileDriveByRearRightIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonDriveByLeftPassengerIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonDriveByRightPassengerIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonDriveByRightRearPassengerIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonDriveByLeftPassengerUnarmedIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonDriveByRightPassengerUnarmedIKOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonMobilePhoneOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonPassengerMobilePhoneOffset", Kind::Vec3, "First person", ""),
    f("FirstPersonMobilePhoneSeatIKOffset", Kind::Complex, "First person", ""),
    f("PovCameraOffset", Kind::Vec3, "Cameras", "POV camera position offset."),
    f("PovCameraVerticalAdjustmentForRollCage", Kind::Num, "Cameras", ""),
    f("PovPassengerCameraOffset", Kind::Vec3, "Cameras", ""),
    f("PovRearPassengerCameraOffset", Kind::Vec3, "Cameras", ""),
    f("vfxInfoName", Kind::Text, "Other", ""),
    f("shouldUseCinematicViewMode", Kind::Bool, "Behaviour", ""),
    f("shouldCameraTransitionOnClimbUpDown", Kind::Bool, "Behaviour", ""),
    f("shouldCameraIgnoreExiting", Kind::Bool, "Behaviour", ""),
    f("AllowPretendOccupants", Kind::Bool, "Behaviour", ""),
    f("AllowJoyriding", Kind::Bool, "Behaviour", ""),
    f("AllowSundayDriving", Kind::Bool, "Behaviour", ""),
    f("AllowBodyColorMapping", Kind::Bool, "Behaviour", ""),
    f("wheelScale", Kind::Num, "Model", "Front wheel radius scale (rim+tyre model is scaled to this)."),
    f("wheelScaleRear", Kind::Num, "Model", "Rear wheel radius scale."),
    f("dirtLevelMin", Kind::Num, "Model", "Dirt range 0..1 at spawn."),
    f("dirtLevelMax", Kind::Num, "Model", ""),
    f("envEffScaleMin", Kind::Num, "Model", "Environmental effect (wetness/dust) scale range."),
    f("envEffScaleMax", Kind::Num, "Model", ""),
    f("envEffScaleMin2", Kind::Num, "Model", ""),
    f("envEffScaleMax2", Kind::Num, "Model", ""),
    f("damageMapScale", Kind::Num, "Model", "Deformation texture scale."),
    f("damageOffsetScale", Kind::Num, "Model", ""),
    f("diffuseTint", Kind::Hex, "Model", "ARGB tint for the diffuse2 (dirt/tint) layer."),
    f("steerWheelMult", Kind::Num, "Model", ""),
    f("HDTextureDist", Kind::Num, "Model", "Distance (m) below which +hi.ytd / _hi.yft are streamed."),
    f("lodDistances", Kind::FloatArray, "Model", "Switch distances for L0..L4 (+ last)."),
    f("minSeatHeight", Kind::Num, "Model", ""),
    f("identicalModelSpawnDistance", Kind::Num, "Spawning", ""),
    f("maxNumOfSameColor", Kind::Num, "Spawning", ""),
    f("defaultBodyHealth", Kind::Num, "Model", ""),
    f("pretendOccupantsScale", Kind::Num, "Spawning", ""),
    f("visibleSpawnDistScale", Kind::Num, "Spawning", ""),
    f("trackerPathWidth", Kind::Num, "Other", ""),
    f("weaponForceMult", Kind::Num, "Other", ""),
    f("frequency", Kind::Num, "Spawning", "Ambient spawn weight."),
    f("swankness", Kind::Text, "Spawning", ""),
    f("maxNum", Kind::Num, "Spawning", "Max simultaneous ambient copies."),
    f("flags", Kind::Tokens, "Flags", "Space-separated FLAG_* list."),
    f("type", Kind::Text, "Class", "Vehicle type (physics/AI class)."),
    f("plateType", Kind::Text, "Class", "Which plates the model shows."),
    f("dashboardType", Kind::Text, "Class", "Dashboard gauge set (dials scaleform)."),
    f("vehicleClass", Kind::Text, "Class", "Class shown in game; VC_EMERGENCY for police."),
    f("wheelType", Kind::Text, "Class", "Default rim category for mod shops."),
    f("trailers", Kind::Items, "Other", ""),
    f("additionalTrailers", Kind::Items, "Other", ""),
    f("drivers", Kind::Complex, "Spawning", "Ambient driver peds."),
    f("extraIncludes", Kind::Items, "Other", ""),
    f("doorsWithCollisionWhenClosed", Kind::Items, "Other", ""),
    f("driveableDoors", Kind::Items, "Other", ""),
    f("bumpersNeedToCollideWithMap", Kind::Bool, "Behaviour", ""),
    f("needsRopeTexture", Kind::Bool, "Behaviour", ""),
    f("requiredExtras", Kind::Tokens, "Flags", "EXTRA_n tokens that are always on (vehicles.meta has no per-extra probability)."),
    f("rewards", Kind::Items, "Other", ""),
    f("cinematicPartCamera", Kind::Items, "Cameras", ""),
    f("NmBraceOverrideSet", Kind::Text, "Other", ""),
    f("buoyancySphereOffset", Kind::Vec3, "Other", ""),
    f("buoyancySphereSizeScale", Kind::Num, "Other", ""),
    f("pOverrideRagdollThreshold", Kind::Complex, "Other", ""),
    f("firstPersonDrivebyData", Kind::Items, "First person", ""),
];

/// Longest `gameName` scripts can rely on. UNVERIFIED as a game limit: it comes from the
/// Luxart Vehicle Control source ("GTA only allows 11 characters", `UTIL/cl_utils.lua`
/// `FixOversizeKeys`) and forum reports. Vanilla itself has longer ones
/// (`FREIGHTTRAILER` 14, `GRAINTRAILER` 12; the other 296 of the 298 base entries are <= 11).
pub const GAME_NAME_MAX: usize = 11;

/// What is wrong with a `gameName` (code, plain words); empty = nothing. Codes: `empty`,
/// `too_long`, `characters`, `no_letter`. Vanilla uses A-Z a-z 0-9 only (298 of 298).
pub fn game_name_problems(name: &str) -> Vec<(&'static str, String)> {
    let n = name.trim();
    if n.is_empty() {
        return vec![("empty", "gameName is empty: the game has no name to show for this car, and scripts that look it up by name (siren scripts, menus) cannot find it".into())];
    }
    let mut out = vec![];
    let len = n.chars().count();
    if len > GAME_NAME_MAX {
        out.push(("too_long", format!("gameName {n} has {len} characters: scripts are reported to see only the first {GAME_NAME_MAX} ({})", n.chars().take(GAME_NAME_MAX).collect::<String>())));
    }
    if !n.chars().all(|c| c.is_ascii_alphanumeric()) {
        out.push(("characters", format!("gameName {n} has other characters than A-Z and 0-9: no base-game car does, and an underscore is reported to come back as a space")));
    }
    if !n.chars().any(|c| c.is_ascii_alphabetic()) {
        out.push(("no_letter", format!("gameName {n} has no letter: siren scripts that match names by their letters fail on it")));
    }
    out
}

/// Item of `model` (any case); a file with a single model is that model.
pub fn model_index(v: &VehiclesMeta, model: &str) -> Option<usize> {
    let names = v.model_names();
    names.iter().position(|m| m.eq_ignore_ascii_case(model)).or((names.len() == 1).then_some(0))
}

pub fn spec(name: &str) -> Option<&'static FieldSpec> {
    FIELDS.iter().find(|s| s.name == name)
}

/// Enum choices seen in vanilla vehicles.meta (common + update) for the form dropdowns.
pub const TYPES: &[&str] = &[
    "VEHICLE_TYPE_CAR", "VEHICLE_TYPE_BIKE", "VEHICLE_TYPE_QUADBIKE", "VEHICLE_TYPE_BICYCLE", "VEHICLE_TYPE_BOAT", "VEHICLE_TYPE_HELI",
    "VEHICLE_TYPE_PLANE", "VEHICLE_TYPE_BLIMP", "VEHICLE_TYPE_SUBMARINE", "VEHICLE_TYPE_TRAILER", "VEHICLE_TYPE_TRAIN",
];
pub const PLATE_TYPES: &[&str] = &["VPT_FRONT_AND_BACK_PLATES", "VPT_BACK_PLATES", "VPT_FRONT_PLATES", "VPT_NONE"];
pub const DASHBOARDS: &[&str] = &[
    "VDT_GENTAXI", "VDT_BANSHEE", "VDT_BOBCAT", "VDT_CAVALCADE", "VDT_DUKES", "VDT_FELTZER", "VDT_FEROCI", "VDT_FUTO", "VDT_LAZER",
    "VDT_MAVERICK", "VDT_PEYOTE", "VDT_SPEEDO", "VDT_SPORTBK", "VDT_SULTAN", "VDT_SUPERGT", "VDT_TAILGATER", "VDT_TRUCK", "VDT_TRUCKDIGI",
    "VDT_ZTYPE",
];
pub const CLASSES: &[&str] = &[
    "VC_EMERGENCY", "VC_COMPACT", "VC_SEDAN", "VC_SUV", "VC_COUPE", "VC_MUSCLE", "VC_SPORT_CLASSIC", "VC_SPORT", "VC_SUPER", "VC_MOTORCYCLE",
    "VC_OFF_ROAD", "VC_INDUSTRIAL", "VC_UTILITY", "VC_VAN", "VC_CYCLE", "VC_BOAT", "VC_HELICOPTER", "VC_PLANE", "VC_SERVICE", "VC_MILITARY",
    "VC_COMMERCIAL", "VC_RAIL",
];
pub const WHEEL_TYPES: &[&str] = &["VWT_MUSCLE", "VWT_SPORT", "VWT_SUV", "VWT_OFFROAD", "VWT_TUNER", "VWT_BIKE", "VWT_HIEND", "VWT_LOWRIDER"];
pub const LAYOUTS: &[&str] = &[
    "LAYOUT_STANDARD", "LAYOUT_RANGER", "LAYOUT_RANGER_SWAT", "LAYOUT_VAN_POLICE", "LAYOUT_VAN", "LAYOUT_4X4", "LAYOUT_LOW",
    "LAYOUT_STD_HIGHWINDOW", "LAYOUT_STD_LOWROOF", "LAYOUT_STD_EXITFIXUP", "LAYOUT_RIOT_VAN", "LAYOUT_PRISON_BUS", "LAYOUT_BIKE_POLICE",
    "LAYOUT_TRUCK", "LAYOUT_BUS", "LAYOUT_FIRETRUCK", "LAYOUT_HELI", "LAYOUT_BISON",
];
pub const FOLLOW_CAMERAS: &[&str] = &["DEFAULT_FOLLOW_VEHICLE_CAMERA", "FOLLOW_JEEP_CAMERA", "FOLLOW_TACO_CAMERA", "FOLLOW_CHEETAH_CAMERA", "FOLLOW_BIKE_CAMERA", "FOLLOW_HELI_CAMERA"];
pub const BONNET_CAMERAS: &[&str] = &[
    "VEHICLE_BONNET_CAMERA_MID_HIGH", "VEHICLE_BONNET_CAMERA_STANDARD", "VEHICLE_BONNET_CAMERA_STANDARD_HIGH", "VEHICLE_BONNET_CAMERA_STANDARD_LONG",
    "VEHICLE_BONNET_CAMERA_MID", "VEHICLE_BONNET_CAMERA_HIGH", "VEHICLE_BONNET_CAMERA_LOW", "VEHICLE_BONNET_CAMERA_NEAR", "VEHICLE_BONNET_CAMERA_NEAR_HIGH",
    "DEFAULT_VEHICLE_BONNET_CAMERA",
];

/// FLAG_* entries with a one-line description (community documentation: gtamods.com
/// "Vehicles.meta" + FiveM docs; wording ours). Grouped for the checkbox grid.
pub const FLAG_DOCS: &[(&str, &str, &str)] = &[
    ("Police", "FLAG_LAW_ENFORCEMENT", "Counts as a police vehicle: cops use it, wanted-level logic, police scanner."),
    ("Police", "FLAG_EMERGENCY_SERVICE", "Emergency vehicle (sirens make traffic yield; peds react)."),
    ("Police", "FLAG_NO_RESPRAY", "Pay 'n' Spray refuses it / respray does not clear wanted level."),
    ("Police", "FLAG_DONT_SPAWN_IN_CARGEN", "Never placed by car generators (parking spots)."),
    ("Police", "FLAG_DONT_SPAWN_AS_AMBIENT", "Never spawned as ambient traffic."),
    ("Police", "FLAG_REPORT_CRIME_IF_STANDING_ON", "Standing on the vehicle is reported as a crime."),
    ("Police", "FLAG_HAS_BULLETPROOF_GLASS", "Windows do not break from bullets."),
    ("Livery", "FLAG_HAS_LIVERY", "Model uses liveries (sign_N textures / carvariations liveries)."),
    ("Extras", "FLAG_EXTRAS_REQUIRE", "At least one extra is always switched on at spawn."),
    ("Extras", "FLAG_EXTRAS_STRONG", "Extras do not break off on impacts."),
    ("Extras", "FLAG_EXTRAS_ALL", "All extras are switched on at spawn."),
    ("Extras", "FLAG_EXTRAS_RARE", "Extras are rarely switched on."),
    ("Extras", "FLAG_EXTRAS_ONLY_BREAK_WHEN_DESTROYED", "Extras only come off when the vehicle is destroyed."),
    ("Extras", "FLAG_EXTRAS_SCRIPT", "Extras are only switched on by script (none at spawn)."),
    ("Extras", "FLAG_EXTRAS_CONVERTIBLE", "Extras are roofs of a convertible."),
    ("Extras", "FLAG_EXTRAS_TAXI", "Extras are taxi signs."),
    ("Extras", "FLAG_EXTRAS_GANG", "Gang extras."),
    ("Extras", "FLAG_HAS_INTERIOR_EXTRAS", "Some extras are in the interior (affects visibility culling)."),
    ("Lights", "FLAG_FAKE_EXTRALIGHTS", "extralight_1..4 are driven without real light sources (cheap)."),
    ("Lights", "FLAG_HEADLIGHTS_USE_ACTUAL_BONE_POS", "Headlight beams start at the headlight bones, not the default offset."),
    ("Lights", "FLAG_RECESSED_HEADLIGHT_CORONAS", "Headlight coronas are recessed (hidden at angles)."),
    ("Lights", "FLAG_RECESSED_TAILLIGHT_CORONAS", "Taillight coronas are recessed."),
    ("Lights", "FLAG_USE_FAT_INTERIOR_LIGHT", "Bigger interior light."),
    ("Lights", "FLAG_USE_LIGHTING_INTERIOR_OVERRIDE", ""),
    ("Spawning", "FLAG_AVERAGE_CAR", "Spawns in average-wealth areas."),
    ("Spawning", "FLAG_POOR_CAR", "Spawns in poor areas."),
    ("Spawning", "FLAG_RICH_CAR", "Spawns in rich areas."),
    ("Spawning", "FLAG_SPORTS", "Counts as a sports car."),
    ("Spawning", "FLAG_BIG", "Big vehicle (AI/parking)."),
    ("Spawning", "FLAG_IS_VAN", "Van (rear doors / layout logic)."),
    ("Spawning", "FLAG_IS_OFFROAD_VEHICLE", "Off-road capable (AI route choice)."),
    ("Spawning", "FLAG_DELIVERY", ""),
    ("Spawning", "FLAG_SMALL_WORKER", ""),
    ("Behaviour", "FLAG_NO_BOOT", "No boot (trunk)."),
    ("Behaviour", "FLAG_BOOT_IN_FRONT", "Boot is at the front."),
    ("Behaviour", "FLAG_INTERIOR_BLOCKED_BY_BOOT", ""),
    ("Behaviour", "FLAG_PARKING_SENSORS", "Beeps when reversing close to objects."),
    ("Behaviour", "FLAG_IS_ELECTRIC", "Electric (engine sound/fuel)."),
    ("Behaviour", "FLAG_IS_BULKY", ""),
    ("Behaviour", "FLAG_CAN_HAVE_NEONS", "Neon kits allowed in the mod shop."),
    ("Behaviour", "FLAG_CANNOT_BE_MODDED", "Mod shops refuse it."),
    ("Behaviour", "FLAG_USE_HIGHER_DOOR_TORQUE", ""),
    ("Behaviour", "FLAG_DONT_CLOSE_DOOR_UPON_EXIT", ""),
    ("Behaviour", "FLAG_PEDS_CAN_STAND_ON_TOP", ""),
    ("Behaviour", "FLAG_USE_RESTRICTED_DRIVEBY_HEIGHT", ""),
    ("Behaviour", "FLAG_HAS_NO_ROOF", ""),
    ("Behaviour", "FLAG_TWO_DOORS_ONE_SEAT", ""),
];

pub fn flag_doc(flag: &str) -> Option<&'static str> {
    FLAG_DOCS.iter().find(|(_, f, _)| *f == flag).map(|(_, _, d)| *d)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VehiclesMeta {
    pub doc: Document,
}

impl VehiclesMeta {
    pub fn parse(s: &str) -> Result<Self> {
        let doc = Document::parse(s)?;
        if doc.root().name != "CVehicleModelInfo__InitDataList" {
            return Err(XmlError::Meta(format!("vehicles.meta root is <{}>", doc.root().name)));
        }
        Ok(VehiclesMeta { doc })
    }

    pub fn items(&self) -> Vec<&Element> {
        self.doc.root().child("InitDatas").map(|d| d.children_named("Item").collect()).unwrap_or_default()
    }

    pub fn item_mut(&mut self, index: usize) -> Option<&mut Element> {
        self.doc.root_mut().child_mut("InitDatas")?.elements_mut().filter(|e| e.name == "Item").nth(index)
    }

    pub fn model_names(&self) -> Vec<String> {
        self.items().iter().map(|i| i.child("modelName").map(|e| e.text_trim()).unwrap_or_default()).collect()
    }

    pub fn get(&self, index: usize, field: &str) -> Option<String> {
        field::get(self.items().get(index)?, spec(field)?)
    }

    /// Set a field of item `index`; false when unchanged / unknown field.
    pub fn set(&mut self, index: usize, field: &str, value: &str) -> bool {
        let nl = self.doc.newline();
        let Some(s) = spec(field) else { return false };
        match self.item_mut(index) {
            Some(it) => field::set(it, s, value, FIELDS, nl),
            None => false,
        }
    }

    pub fn flags(&self, index: usize) -> Vec<String> {
        self.get(index, "flags").map(|s| s.split_whitespace().map(str::to_string).collect()).unwrap_or_default()
    }

    /// Replace the flag list (order kept for existing flags, new ones appended).
    pub fn set_flags(&mut self, index: usize, flags: &[String]) -> bool {
        self.set(index, "flags", &flags.join(" "))
    }

    pub fn set_flag(&mut self, index: usize, flag: &str, on: bool) -> bool {
        let mut f = self.flags(index);
        let has = f.iter().any(|x| x == flag);
        if has == on {
            return false;
        }
        if on {
            f.push(flag.to_string());
        } else {
            f.retain(|x| x != flag);
        }
        self.set_flags(index, &f)
    }

    /// `txdRelationships` (parent, child) pairs.
    pub fn txd_relationships(&self) -> Vec<(String, String)> {
        self.doc
            .root()
            .child("txdRelationships")
            .map(|t| {
                t.children_named("Item")
                    .map(|i| (i.child("parent").map(|e| e.text_trim()).unwrap_or_default(), i.child("child").map(|e| e.text_trim()).unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Rename model `index` and everything that follows the model name (txd, handling id,
    /// game name, txdRelationships child).
    pub fn rename_model(&mut self, index: usize, new: &str) -> bool {
        let Some(old) = self.get(index, "modelName") else { return false };
        let mut ch = false;
        ch |= self.set(index, "modelName", new);
        if self.get(index, "txdName").as_deref() == Some(old.as_str()) {
            ch |= self.set(index, "txdName", new);
        }
        if self.get(index, "handlingId").map(|h| h.eq_ignore_ascii_case(&old)) == Some(true) {
            ch |= self.set(index, "handlingId", &new.to_uppercase());
        }
        if self.get(index, "gameName").map(|h| h.eq_ignore_ascii_case(&old)) == Some(true) {
            ch |= self.set(index, "gameName", &new.to_uppercase());
        }
        if let Some(t) = self.doc.root_mut().child_mut("txdRelationships") {
            for it in t.elements_mut().filter(|e| e.name == "Item") {
                if let Some(c) = it.child_mut("child") {
                    if c.text_trim() == old {
                        c.set_text(new);
                        ch = true;
                    }
                }
            }
        }
        ch
    }
}

impl std::fmt::Display for VehiclesMeta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.doc.fmt(f)
    }
}

// ------------------------------------------------------------------ extras ---

/// Extra number of a bone name: `extra_1`..`extra_12`, `extra_ten` (vanilla spelling of 10).
/// `extra_10` is accepted too (the validator warns about it: vanilla never uses it).
pub fn extra_index(bone: &str) -> Option<u32> {
    let b = bone.to_ascii_lowercase();
    let rest = b.strip_prefix("extra_")?;
    if rest == "ten" {
        return Some(10);
    }
    let n: u32 = rest.parse().ok()?;
    (1..=14).contains(&n).then_some(n)
}

/// Canonical bone name of extra `n` (`extra_ten` for 10).
pub fn extra_bone(n: u32) -> String {
    if n == 10 {
        "extra_ten".into()
    } else {
        format!("extra_{n}")
    }
}

/// How one extra behaves at spawn (from the bone's `upfit.extra_flags`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExtraMode {
    /// Game rolls it (vanilla default).
    #[default]
    Random,
    /// Always on (`requiredExtras` EXTRA_n).
    Required,
    /// Only a script turns it on (FLAG_EXTRAS_SCRIPT when every extra is script-only).
    Script,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtraSpec {
    pub n: u32,
    pub mode: ExtraMode,
    /// Must not break off (FLAG_EXTRAS_STRONG).
    pub strong: bool,
    /// Rarely on (FLAG_EXTRAS_RARE).
    pub rare: bool,
}

/// Parse the free-text `upfit.extra_flags` bone property: comma/space separated keywords
/// `required|always`, `script`, `random`, `strong`, `rare` (unknown words are ignored and
/// returned so the UI can show them).
pub fn parse_extra_flags(n: u32, text: &str) -> (ExtraSpec, Vec<String>) {
    let mut s = ExtraSpec { n, ..Default::default() };
    let mut unknown = vec![];
    for w in text.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()) {
        match w.to_ascii_lowercase().as_str() {
            "required" | "always" | "on" | "default_on" => s.mode = ExtraMode::Required,
            "script" | "script_only" => s.mode = ExtraMode::Script,
            "random" => s.mode = ExtraMode::Random,
            "strong" => s.strong = true,
            "rare" => s.rare = true,
            _ => unknown.push(w.to_string()),
        }
    }
    (s, unknown)
}

pub fn format_extra_flags(s: &ExtraSpec) -> String {
    let mut w = vec![];
    match s.mode {
        ExtraMode::Required => w.push("required"),
        ExtraMode::Script => w.push("script"),
        ExtraMode::Random => {}
    }
    if s.strong {
        w.push("strong");
    }
    if s.rare {
        w.push("rare");
    }
    w.join(", ")
}

/// Whole-car extras options.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtrasPlan {
    pub extras: Vec<ExtraSpec>,
    /// At least one extra always on (FLAG_EXTRAS_REQUIRE).
    pub require_one: bool,
    /// All extras on (FLAG_EXTRAS_ALL).
    pub all: bool,
    /// Extras only come off when destroyed.
    pub only_break_when_destroyed: bool,
}

pub const EXTRA_FLAGS: &[&str] = &[
    "FLAG_EXTRAS_REQUIRE",
    "FLAG_EXTRAS_STRONG",
    "FLAG_EXTRAS_ALL",
    "FLAG_EXTRAS_RARE",
    "FLAG_EXTRAS_SCRIPT",
    "FLAG_EXTRAS_ONLY_BREAK_WHEN_DESTROYED",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtrasOutput {
    /// FLAG_EXTRAS_* the plan needs (subset of [`EXTRA_FLAGS`]).
    pub flags: Vec<String>,
    /// `requiredExtras` tokens.
    pub required: Vec<String>,
    pub notes: Vec<String>,
}

impl ExtrasPlan {
    pub fn generate(&self) -> ExtrasOutput {
        let mut flags = vec![];
        let mut notes = vec![];
        let req: Vec<String> = self.extras.iter().filter(|e| e.mode == ExtraMode::Required).map(|e| format!("EXTRA_{}", e.n)).collect();
        if self.require_one || !req.is_empty() {
            flags.push("FLAG_EXTRAS_REQUIRE");
        }
        if self.extras.iter().any(|e| e.strong) {
            flags.push("FLAG_EXTRAS_STRONG");
            if !self.extras.iter().all(|e| e.strong) {
                notes.push("FLAG_EXTRAS_STRONG applies to every extra (the game has no per-extra strength)".into());
            }
        }
        if self.all {
            flags.push("FLAG_EXTRAS_ALL");
        }
        if self.extras.iter().any(|e| e.rare) {
            flags.push("FLAG_EXTRAS_RARE");
            if !self.extras.iter().all(|e| e.rare || e.mode != ExtraMode::Random) {
                notes.push("FLAG_EXTRAS_RARE applies to every random extra".into());
            }
        }
        let script = self.extras.iter().filter(|e| e.mode == ExtraMode::Script).count();
        if script > 0 && script == self.extras.len() {
            flags.push("FLAG_EXTRAS_SCRIPT");
        } else if script > 0 {
            notes.push(format!("{script} extra(s) marked script-only, but FLAG_EXTRAS_SCRIPT is per car: they stay random"));
        }
        if self.only_break_when_destroyed {
            flags.push("FLAG_EXTRAS_ONLY_BREAK_WHEN_DESTROYED");
        }
        if self.all && !req.is_empty() {
            notes.push("FLAG_EXTRAS_ALL already turns every extra on; requiredExtras is redundant".into());
        }
        ExtrasOutput { flags: flags.into_iter().map(str::to_string).collect(), required: req, notes }
    }

    /// Apply to model `index`: replace the FLAG_EXTRAS_* subset of the flags (others kept
    /// in place) and `requiredExtras`. Returns true when the file changed.
    pub fn apply(&self, meta: &mut VehiclesMeta, index: usize) -> bool {
        let out = self.generate();
        let mut f: Vec<String> = meta.flags(index).into_iter().filter(|x| !EXTRA_FLAGS.contains(&x.as_str())).collect();
        f.extend(out.flags.iter().cloned());
        // keep the original flag order when the set is equal
        let cur = meta.flags(index);
        let same = {
            let mut a = cur.clone();
            let mut b = f.clone();
            a.sort();
            b.sort();
            a == b
        };
        let mut ch = false;
        if !same {
            ch |= meta.set_flags(index, &f);
        }
        ch |= meta.set(index, "requiredExtras", &out.required.join(" "));
        ch
    }
}

// --------------------------------------------------------------- template ---

/// The vanilla `police` entry (update.rpf vehicles.meta), LF line endings.
pub const POLICE_ITEM: &str = include_str!("../data/police/vehicles_item.xml");

/// Same text as `tools/make_install_layouts.py::vehicles_meta(name)`.
pub fn police_template(name: &str) -> String {
    let item = crate::lf(POLICE_ITEM);
    let item = item.trim();
    let item = item
        .replace("<modelName>police</modelName>", &format!("<modelName>{name}</modelName>"))
        .replace("<txdName>police</txdName>", &format!("<txdName>{name}</txdName>"))
        .replace("<handlingId>POLICE</handlingId>", &format!("<handlingId>{}</handlingId>", name.to_uppercase()))
        .replace("<gameName>POLICE</gameName>", &format!("<gameName>{}</gameName>", name.to_uppercase()))
        .replace("<audioNameHash />", "<audioNameHash>police</audioNameHash>");
    let body: Vec<String> = item.split('\n').map(|l| format!("    {l}")).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- vanilla 'police' entry (update.rpf vehicles.meta) renamed to {name} by Upfit -->\n<CVehicleModelInfo__InitDataList>\n  <residentTxd>vehshare</residentTxd>\n  <residentAnims />\n  <InitDatas>\n{}\n  </InitDatas>\n  <txdRelationships>\n    <Item>\n      <parent>vehicles_poltax_interior</parent>\n      <child>{name}</child>\n    </Item>\n  </txdRelationships>\n</CVehicleModelInfo__InitDataList>\n",
        body.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_fields_and_edits() {
        let t = police_template("mycar");
        let mut m = VehiclesMeta::parse(&t).unwrap();
        assert_eq!(m.to_string(), t);
        assert_eq!(m.get(0, "audioNameHash").as_deref(), Some("police"));
        assert_eq!(m.get(0, "wheelScale").as_deref(), Some("0.236900"));
        assert!(m.flags(0).contains(&"FLAG_HAS_LIVERY".to_string()));
        assert_eq!(m.get(0, "rewards").unwrap().split(' ').count(), 3);
        assert!(m.set(0, "gameName", "CAR"));
        assert!(m.set_flag(0, "FLAG_EXTRAS_STRONG", false));
        assert!(m.set(0, "FirstPersonDriveByIKOffset", "0.1 0.2 0.3"));
        let out = m.to_string();
        assert!(out.contains("<gameName>CAR</gameName>"));
        assert!(out.contains("<FirstPersonDriveByIKOffset x=\"0.1\" y=\"0.2\" z=\"0.3\" />"));
        // only the touched lines changed
        let diff = t.lines().zip(out.lines()).filter(|(a, b)| a != b).count();
        assert_eq!(diff, 3, "{out}");
        assert_eq!(t.lines().count(), out.lines().count());
    }

    #[test]
    fn game_names() {
        let codes = |n: &str| game_name_problems(n).into_iter().map(|p| p.0).collect::<Vec<_>>();
        assert!(codes("20CRSR").is_empty() && codes("ABCDEFGHIJK").is_empty());
        assert_eq!(codes(" "), ["empty"]);
        assert_eq!(codes("ABCDEFGHIJKL"), ["too_long"]);
        assert_eq!(codes("rfs_cat6"), ["characters"]);
        assert_eq!(codes("2020"), ["no_letter"]);
    }

    #[test]
    fn rename_follows() {
        let mut m = VehiclesMeta::parse(&police_template("a1")).unwrap();
        m.rename_model(0, "b2");
        assert_eq!(m.get(0, "txdName").as_deref(), Some("b2"));
        assert_eq!(m.get(0, "handlingId").as_deref(), Some("B2"));
        assert_eq!(m.txd_relationships()[0].1, "b2");
    }

    #[test]
    fn extras() {
        assert_eq!(extra_index("extra_ten"), Some(10));
        assert_eq!(extra_index("EXTRA_3"), Some(3));
        assert_eq!(extra_index("extralight_1"), None);
        assert_eq!(extra_bone(10), "extra_ten");
        let (s, unk) = parse_extra_flags(2, "required, strong, blue");
        assert_eq!((s.mode, s.strong, unk), (ExtraMode::Required, true, vec!["blue".to_string()]));
        assert_eq!(format_extra_flags(&s), "required, strong");
        let plan = ExtrasPlan {
            extras: vec![s, ExtraSpec { n: 1, ..Default::default() }, ExtraSpec { n: 3, rare: true, ..Default::default() }],
            ..Default::default()
        };
        let o = plan.generate();
        assert_eq!(o.flags, vec!["FLAG_EXTRAS_REQUIRE", "FLAG_EXTRAS_STRONG", "FLAG_EXTRAS_RARE"]);
        assert_eq!(o.required, vec!["EXTRA_2"]);
        let mut m = VehiclesMeta::parse(&police_template("a1")).unwrap();
        assert!(plan.apply(&mut m, 0));
        let f = m.flags(0);
        assert!(f.contains(&"FLAG_EXTRAS_RARE".into()) && f.contains(&"FLAG_LAW_ENFORCEMENT".into()));
        assert!(m.to_string().contains("<requiredExtras>EXTRA_2</requiredExtras>"));
        assert!(!plan.apply(&mut m, 0), "idempotent");
        // all script-only -> FLAG_EXTRAS_SCRIPT; empty plan clears requiredExtras
        let p2 = ExtrasPlan { extras: vec![ExtraSpec { n: 1, mode: ExtraMode::Script, ..Default::default() }], ..Default::default() };
        assert_eq!(p2.generate().flags, vec!["FLAG_EXTRAS_SCRIPT"]);
        assert!(ExtrasPlan::default().apply(&mut m, 0));
        assert!(m.to_string().contains("<requiredExtras />"));
    }
}
