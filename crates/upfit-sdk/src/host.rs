//! Host API v1: the read-only view of the project an add-on script receives as `ctx`.
//!
//! Built by the host (`upfit_addons::context::build`) from the project scene; passed to every
//! script call as a plain Lua table with exactly these field names (serde names below).
//! Everything is read-only: scripts change the project only by returning form data / files.

use serde::{Deserialize, Serialize};

/// `ctx` of every script call.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VehicleContext {
    /// Host API major (`1`).
    pub api: u32,
    /// Host API minor (`1`; absent / 0 on a 1.0 host).
    #[serde(default)]
    pub api_minor: u32,
    /// Project (scene) name.
    pub project_name: String,
    /// Model / spawn name (`vehicles.meta` modelName, else the project name), lower case.
    pub model_name: String,
    /// v2: the same name with the letter case of vehicles.meta / the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name_original: Option<String>,
    /// v2: liveries carvariations.meta lists for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub livery_count: Option<u32>,
    /// v2: seats, counted by the `seat_*` bones (driver included). Absent when the
    /// model has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seats: Option<u32>,
    /// v2: the car is exported into a pack of several cars. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<crate::PackInfo>,
    /// `vehicles.meta` vehicleClass (`VC_EMERGENCY`) when known, else empty.
    pub vehicle_class: String,
    /// Every scene node (bones, dummies, meshes), in scene order.
    pub nodes: Vec<NodeInfo>,
    /// `extra_N` bones present (also `extra_ten` = 10), sorted by number.
    pub extras: Vec<ExtraInfo>,
    /// Sirens: union of `sirenN` bones and siren setting entries, sorted by number.
    pub sirens: Vec<SirenInfo>,
    /// Summary of the lighting editor's siren setting (`upfit.carcols.sirens`), if any.
    pub siren_setting: Option<SirenSummary>,
    /// v1.1: the COMPLETE siren setting (same JSON as `upfit.siren_setting("project")`: carcols
    /// fields in snake case, `sirens[]` with `rotation` / `flashiness` / `corona` / `color` (ARGB
    /// integer) ...). Absent when the project has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siren_setting_full: Option<serde_json::Value>,
    pub materials: Vec<MaterialInfo>,
    pub package: PackageInfo,
    /// v2: what the car is called in the package. v1 add-ons never see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<VehicleIdentity>,
}

/// Names and ids of the vehicle as the package will carry them: from the project's
/// meta files, else from the templates the exporter fills in. Texts are empty when unset.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VehicleIdentity {
    /// Spawn name, as written.
    pub model_name: String,
    pub txd_name: String,
    pub handling_id: String,
    /// Key of the car's display name; what `GetDisplayNameFromVehicleModel` returns.
    pub game_name: String,
    /// `vehicleMakeName`: key of the make's display name.
    pub make_name: String,
    /// The texts the project set for the car and its make (`upfit.meta.display_name` /
    /// `.make_name`); the FiveM package registers them. Empty = not set.
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub display_make: String,
    pub audio_name_hash: String,
    /// `VEHICLE_TYPE_CAR` ...
    pub vehicle_type: String,
    /// `VC_EMERGENCY` ...
    pub vehicle_class: String,
    /// carvariations sirenSettings / carcols siren setting id the package will use.
    pub siren_id: u32,
    /// The project has no vehicles.meta: the fields come from the exporter's police template.
    pub from_template: bool,
    /// What is wrong with `game_name`; empty = nothing found.
    pub game_name_problems: Vec<NameProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NameProblem {
    /// `empty`, `too_long`, `characters` or `no_letter`.
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NodeInfo {
    pub name: String,
    /// Parent node name (None = root).
    pub parent: Option<String>,
    /// World-space position (metres, model space: +Y forward, +Z up).
    pub position: [f32; 3],
    /// `bone`, `mesh`, `dummy`, `compound`, ... (lower-case node kind).
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ExtraInfo {
    /// Extra number (`extra_1` = 1, `extra_ten` = 10).
    pub number: u32,
    /// Bone name as written in the model.
    pub bone: String,
    pub position: [f32; 3],
    /// Names of nodes hanging under the extra bone (descendants).
    pub children: Vec<String>,
    /// Descendant meshes use an emissive light shader (likely a light extra).
    pub has_light: bool,
    /// v1.1: `sirenN` numbers below the extra.
    #[serde(default)]
    pub sirens: Vec<u32>,
    /// v1.1: centre of the bounding box of the light meshes below the extra (world, metres);
    /// absent when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_center: Option<[f32; 3]>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SirenInfo {
    /// Siren number (1-based, `siren1` / siren setting entry 1).
    pub number: u32,
    /// `#RRGGBB` from the siren setting, if the siren has a setting entry.
    pub color: Option<String>,
    /// Bone world position when the bone exists.
    pub position: Option<[f32; 3]>,
    pub has_bone: bool,
    /// Entry exists in the siren setting.
    pub in_setting: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SirenSummary {
    pub id: u32,
    pub name: String,
    /// Siren setting entries.
    pub count: u32,
    pub bpm: Option<u32>,
    /// `upfit.siren_limit` (20 vanilla, 32 with the limit adjuster).
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MaterialInfo {
    pub name: String,
    pub shader: String,
    /// Sub-meshes using it.
    pub uses: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PackageInfo {
    /// `upfit.meta.title` / `.author` (empty when unset).
    pub title: String,
    pub author: String,
    /// Metadata files the project carries (`vehicles.meta`, `carvariations.meta`, ...).
    pub meta_files: Vec<String>,
    /// `carvariations.meta` sirenSettings id when set.
    pub siren_id: Option<u32>,
    /// v2: final package name (`package --name X`). Only while a package is built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}
