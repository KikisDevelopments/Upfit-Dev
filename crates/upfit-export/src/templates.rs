//! Vehicle shader / bone templates derived from the vanilla corpus.
//!
//! The table lives in `data/vehicle_templates.json` (committed, regenerated with
//! `examples/gen_templates.rs` from the vanilla files). It holds numbers taken from game data
//! (parameter layouts, default values, register bytes), not code from any third-party tool.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use upfit_rage::joaat;

/// One shader parameter of a template.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParamTemplate {
    /// JOAAT of the parameter name (`DiffuseSampler`, `specularIntensityMult`, ...).
    pub hash: u32,
    /// 0 = texture, n = number of float4 registers.
    pub data_type: u8,
    pub unknown_1: u8,
    pub unknown_2: u16,
    pub unknown_4: u32,
    /// Most common vanilla value (float4 registers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Vec<[f32; 4]>>,
    /// Most common vanilla texture name for samplers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
}

/// One vehicle shader as used by vanilla vehicles.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShaderTemplate {
    pub name: Option<String>,
    pub hash: u32,
    /// JOAAT of the `.sps` preset.
    pub file_hash: u32,
    /// Most common vanilla render bucket.
    pub bucket: u8,
    pub occurrences: usize,
    /// Share of instances using exactly this parameter signature.
    pub signature_share: f32,
    /// The 48-byte `grmShaderFx` of a vanilla instance with the parameter pointer zeroed.
    pub raw_hex: String,
    /// Most common vertex declaration semantic mask of geometries using this shader.
    pub layout_flags: u32,
    pub params: Vec<ParamTemplate>,
}

impl ShaderTemplate {
    pub fn raw(&self) -> Vec<u8> {
        (0..self.raw_hex.len() / 2).map(|i| u8::from_str_radix(&self.raw_hex[2 * i..2 * i + 2], 16).unwrap_or(0)).collect()
    }
}

/// Most common flags of a vanilla bone name.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoneTemplate {
    pub name: String,
    pub flags: u16,
    pub occurrences: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Templates {
    pub generated_from: String,
    pub shaders: Vec<ShaderTemplate>,
    pub bones: Vec<BoneTemplate>,
}

static DATA: &str = include_str!("../data/vehicle_templates.json");

pub struct Index {
    pub t: Templates,
    by_hash: HashMap<u32, usize>,
    bones: HashMap<String, u16>,
}

impl Index {
    pub fn shader(&self, name: &str) -> Option<&ShaderTemplate> {
        self.by_hash.get(&joaat(name)).map(|&i| &self.t.shaders[i])
    }
    pub fn bone_flags(&self, name: &str) -> Option<u16> {
        self.bones.get(&name.to_ascii_lowercase()).copied()
    }
}

/// The committed template table.
pub fn templates() -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| {
        let t: Templates = serde_json::from_str(DATA).expect("vehicle_templates.json");
        let by_hash = t.shaders.iter().enumerate().map(|(i, s)| (s.hash, i)).collect();
        let bones = t.bones.iter().map(|b| (b.name.clone(), b.flags)).collect();
        Index { t, by_hash, bones }
    })
}

/// Vehicle shader names used to label template hashes (labels only; lookup is by JOAAT).
pub const KNOWN_SHADER_NAMES: &[&str] = &[
    "vehicle_badges",
    "vehicle_basic",
    "vehicle_blurredrotor",
    "vehicle_blurredrotor_emissive",
    "vehicle_cloth",
    "vehicle_cloth2",
    "vehicle_cutout",
    "vehicle_dash_emissive",
    "vehicle_dash_emissive_opaque",
    "vehicle_decal",
    "vehicle_decal2",
    "vehicle_detail",
    "vehicle_detail2",
    "vehicle_emissive_alpha",
    "vehicle_emissive_opaque",
    "vehicle_generic",
    "vehicle_interior",
    "vehicle_interior2",
    "vehicle_licenseplate",
    "vehicle_lights",
    "vehicle_lightsemissive",
    "vehicle_lightsemissive_siren",
    "vehicle_mesh",
    "vehicle_mesh2_enveff",
    "vehicle_mesh_enveff",
    "vehicle_nosplash",
    "vehicle_nowater",
    "vehicle_paint1",
    "vehicle_paint1_enveff",
    "vehicle_paint2",
    "vehicle_paint2_enveff",
    "vehicle_paint3",
    "vehicle_paint3_enveff",
    "vehicle_paint3_lvr",
    "vehicle_paint4",
    "vehicle_paint4_emissive",
    "vehicle_paint4_enveff",
    "vehicle_paint5_enveff",
    "vehicle_paint6",
    "vehicle_paint6_enveff",
    "vehicle_paint7",
    "vehicle_paint7_enveff",
    "vehicle_paint8",
    "vehicle_paint9",
    "vehicle_shuts",
    "vehicle_tire",
    "vehicle_tire_emissive",
    "vehicle_track",
    "vehicle_track2",
    "vehicle_track2_emissive",
    "vehicle_track_ammo",
    "vehicle_track_cutout",
    "vehicle_track_emissive",
    "vehicle_track_siren",
    "vehicle_vehglass",
    "vehicle_vehglass_inner",
    "vehicle_vehglass_crack",
    "vehicle_mesh_emissive",
    "vehicle_lightsemissive_slow",
    "vehicle_emissive",
];
