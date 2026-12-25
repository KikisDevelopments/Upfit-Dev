//! What each UV channel MEANS for a node's materials, read from the actual shader: which
//! samplers (textures) read which channel, how many channels the exporter writes for the shader,
//! and findings when the mesh does not carry what the shader reads.
//!
//! Sources: sampler lists and exported texcoord counts are corpus-measured
//! (`crates/upfit-rage/data/shader_rules.json`, 1,548 vanilla .yft; test
//! `exported_sets_match_shader_rules` keeps them in step). Which channel a sampler reads comes
//! from the Sollumz vehicle shader documentation (`ShaderUv::source == "sollumz"`) or, for
//! shaders that page does not list, from the rule "diffuse / specular / normal on UV0, dirt and
//! the second diffuse (livery) on UV1 when the shader has two channels" (`source == "inferred"`).
//! The exporter never fails on a missing channel: it repeats the mesh's LAST channel
//! (`upfit_export::mesh::encode_vertex`), so a missing dirt channel means dirt follows the paint
//! UVs. The preflight validator checks the exported vertex layout against vanilla, not the mesh's
//! channels, so these findings do not duplicate it.

use serde::Serialize;
use upfit_scene::{ParamValue, Scene, TextureSlot};

use crate::{node_mesh, MeshError};

/// What a sampler is for (UI label).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UvRole {
    Diffuse,
    Specular,
    Normal,
    Dirt,
    DirtNormal,
    /// `diffusesampler2`: the livery / second diffuse of paint3..paint9.
    Livery,
    LiveryNormal,
    Detail,
    Snow,
    PlateBackground,
    PlateNormal,
    PlateFont,
    PlateFontNormal,
    /// `DamageSampler`: always empty in vanilla (engine-driven).
    Damage,
    Other,
}

impl UvRole {
    pub fn label(self) -> &'static str {
        match self {
            UvRole::Diffuse => "Diffuse",
            UvRole::Specular => "Specular",
            UvRole::Normal => "Normal",
            UvRole::Dirt => "Dirt",
            UvRole::DirtNormal => "Dirt normal",
            UvRole::Livery => "Livery",
            UvRole::LiveryNormal => "Livery normal",
            UvRole::Detail => "Detail",
            UvRole::Snow => "Snow",
            UvRole::PlateBackground => "Plate",
            UvRole::PlateNormal => "Plate normal",
            UvRole::PlateFont => "Plate font",
            UvRole::PlateFontNormal => "Plate font normal",
            UvRole::Damage => "Damage",
            UvRole::Other => "Other",
        }
    }
}

/// UV usage of one shader.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShaderUv {
    pub shader: &'static str,
    /// Texcoord channels the exporter writes for this shader (vanilla vertex layout).
    pub exported: u8,
    /// `(sampler, channel, role)` for every texture sampler of the shader.
    pub samplers: Vec<(&'static str, u8, UvRole)>,
    /// `"sollumz"` (documented) or `"inferred"` (rule of thumb, see module docs).
    pub source: &'static str,
}

impl ShaderUv {
    /// Samplers reading `channel`.
    pub fn on_channel(&self, channel: u8) -> impl Iterator<Item = &(&'static str, u8, UvRole)> {
        self.samplers.iter().filter(move |s| s.1 == channel)
    }
    /// Highest channel any sampler reads + 1.
    pub fn read(&self) -> u8 {
        self.samplers.iter().filter(|s| s.2 != UvRole::Damage && s.2 != UvRole::Snow).map(|s| s.1 + 1).max().unwrap_or(1)
    }
}

/// `(shader, exported texcoord sets, samplers)` measured from the vanilla corpus.
const SHADERS: &[(&str, u8, &[&str])] = &[
    ("DEFAULT", 1, &["DiffuseSampler"]),
    ("vehicle_badges", 1, &["DiffuseSampler", "DamageSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_basic", 1, &["DiffuseSampler", "DamageSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_blurredrotor", 2, &["DiffuseSampler", "SpecSampler"]),
    ("vehicle_blurredrotor_emissive", 2, &["DiffuseSampler", "SpecSampler"]),
    ("vehicle_cutout", 1, &["DiffuseSampler", "DamageSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_dash_emissive", 1, &["DiffuseSampler", "DamageSampler", "SpecSampler"]),
    ("vehicle_dash_emissive_opaque", 1, &["DiffuseSampler", "DamageSampler", "SpecSampler"]),
    ("vehicle_decal", 1, &["DiffuseSampler", "DamageSampler", "SpecSampler"]),
    ("vehicle_decal2", 1, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_detail", 2, &["DiffuseSampler", "DamageSampler", "DetailSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_detail2", 2, &["DiffuseSampler", "DamageSampler", "DetailSampler", "SpecSampler"]),
    ("vehicle_emissive_alpha", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_emissive_opaque", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_generic", 1, &["DiffuseSampler", "DamageSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_interior", 1, &["DiffuseSampler", "DamageSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_interior2", 1, &["DiffuseSampler", "DamageSampler", "SpecSampler"]),
    ("vehicle_licenseplate", 2, &["DamageSampler", "DirtSampler", "platebgsampler", "PlateBgBumpSampler", "fontsampler", "FontNormalSampler"]),
    ("vehicle_lightsemissive", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_lightsemissive_siren", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_mesh", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_mesh2_enveff", 3, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_mesh_enveff", 2, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_paint1", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint1_enveff", 2, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint2", 1, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint2_enveff", 1, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint3", 2, &["DiffuseSampler", "DamageSampler", "diffusesampler2", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint3_enveff", 2, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "diffusesampler2", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint4", 2, &["DiffuseSampler", "DamageSampler", "diffusesampler2", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint4_enveff", 2, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "diffusesampler2", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint5_enveff", 2, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "diffusesampler2", "DirtSampler", "SpecSampler"]),
    ("vehicle_paint6", 2, &["DiffuseSampler", "DamageSampler", "diffusesampler2", "DirtSampler", "BumpSampler2", "SpecSampler"]),
    ("vehicle_paint6_enveff", 2, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "diffusesampler2", "DirtSampler", "BumpSampler2", "SpecSampler"]),
    ("vehicle_paint8", 3, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "diffusesampler2", "DirtSampler", "dirtbumpsampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_paint9", 3, &["DiffuseSampler", "DamageSampler", "SnowSampler0", "snowsampler1", "diffusesampler2", "DirtSampler", "dirtbumpsampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_shuts", 1, &["DiffuseSampler", "DamageSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_tire", 2, &["DiffuseSampler", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_track", 2, &["DiffuseSampler", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_track2", 2, &["DiffuseSampler", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_track2_emissive", 2, &["DiffuseSampler", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_track_ammo", 2, &["DiffuseSampler", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_track_emissive", 2, &["DiffuseSampler", "DirtSampler", "bumpsampler", "SpecSampler"]),
    ("vehicle_track_siren", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_vehglass", 3, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
    ("vehicle_vehglass_inner", 2, &["DiffuseSampler", "DamageSampler", "DirtSampler", "SpecSampler"]),
];

fn role_of(sampler: &str) -> UvRole {
    match sampler.to_ascii_lowercase().as_str() {
        "diffusesampler" => UvRole::Diffuse,
        "specsampler" => UvRole::Specular,
        "bumpsampler" => UvRole::Normal,
        "dirtsampler" => UvRole::Dirt,
        "dirtbumpsampler" => UvRole::DirtNormal,
        "diffusesampler2" => UvRole::Livery,
        "bumpsampler2" => UvRole::LiveryNormal,
        "detailsampler" => UvRole::Detail,
        "snowsampler0" | "snowsampler1" => UvRole::Snow,
        "platebgsampler" => UvRole::PlateBackground,
        "platebgbumpsampler" => UvRole::PlateNormal,
        "fontsampler" => UvRole::PlateFont,
        "fontnormalsampler" => UvRole::PlateFontNormal,
        "damagesampler" => UvRole::Damage,
        _ => UvRole::Other,
    }
}

/// Channel of `role` for `shader` with `exported` channels (Sollumz table, else the rule).
fn channel_of(shader: &str, exported: u8, role: UvRole) -> (u8, bool) {
    use UvRole::*;
    let two = if exported >= 2 { 1 } else { 0 };
    let doc = |c: u8| (c, true);
    match shader {
        "vehicle_paint1" | "vehicle_paint1_enveff" | "vehicle_lightsemissive" | "vehicle_lightsemissive_siren" | "vehicle_vehglass" | "vehicle_vehglass_inner" | "vehicle_mesh" | "vehicle_mesh_enveff" | "vehicle_track" | "vehicle_track2" | "vehicle_track_emissive" | "vehicle_track2_emissive" | "vehicle_track_ammo" | "vehicle_track_siren" => match role {
            Dirt => doc(1),
            _ => doc(0),
        },
        "vehicle_paint2" | "vehicle_paint2_enveff" | "vehicle_tire" | "vehicle_shuts" => doc(0),
        "vehicle_paint3" | "vehicle_paint3_enveff" => match role {
            Livery | Specular => doc(1),
            _ => doc(0),
        },
        "vehicle_paint4" | "vehicle_paint4_enveff" => match role {
            Specular => doc(1),
            Livery => (1, false),
            _ => doc(0),
        },
        "vehicle_paint5_enveff" | "vehicle_paint6" | "vehicle_paint6_enveff" => match role {
            Livery => doc(1),
            LiveryNormal => (1, false),
            _ => doc(0),
        },
        "vehicle_paint8" | "vehicle_paint9" => match role {
            Dirt | DirtNormal => doc(0),
            Livery => doc(1),
            _ => doc(2),
        },
        "vehicle_licenseplate" => match role {
            Dirt => doc(1),
            _ => doc(0),
        },
        _ => match role {
            Dirt | Livery | LiveryNormal => (two, false),
            _ => (0, false),
        },
    }
}

/// UV usage of `shader` (case-insensitive; `None` for shaders not in the vanilla corpus).
pub fn shader_uv(shader: &str) -> Option<ShaderUv> {
    let (name, exported, samplers) = SHADERS.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(shader))?;
    let mut all_doc = true;
    let samplers = samplers
        .iter()
        .map(|&s| {
            let role = role_of(s);
            let (c, doc) = channel_of(name, *exported, role);
            if !doc && role != UvRole::Damage && role != UvRole::Snow {
                all_doc = false;
            }
            (s, c.min(exported.saturating_sub(1)), role)
        })
        .collect();
    Some(ShaderUv { shader: name, exported: *exported, samplers, source: if all_doc { "sollumz" } else { "inferred" } })
}

/// Shader names in the table.
pub fn known_shaders() -> impl Iterator<Item = &'static str> {
    SHADERS.iter().map(|s| s.0)
}

/// One sampler reading a channel, for one material of the node.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SamplerUse {
    pub material: usize,
    pub material_name: String,
    pub shader: String,
    pub sampler: String,
    pub role: UvRole,
    /// Texture bound to the sampler (when known).
    pub texture: Option<String>,
}

/// One UV channel of a node: present on the mesh, exported, and who reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChannelInfo {
    pub channel: u8,
    /// The mesh carries this channel.
    pub present: bool,
    /// At least one of the node's shaders exports this channel.
    pub exported: bool,
    pub uses: Vec<SamplerUse>,
    /// Short UI label, e.g. `"UV0: Diffuse, Specular (vehicle_paint1)"`.
    pub label: String,
}

fn texture_of(scene: &Scene, mi: usize, sampler: &str, role: UvRole) -> Option<String> {
    let mat = scene.materials.get(mi)?;
    if let Some(ParamValue::Texture(t)) = mat.param_value(sampler) {
        return t.clone();
    }
    let slot = match role {
        UvRole::Diffuse => TextureSlot::Diffuse,
        UvRole::Livery => TextureSlot::Diffuse2,
        UvRole::Normal => TextureSlot::Normal,
        UvRole::Dirt => TextureSlot::Dirt,
        UvRole::Specular => TextureSlot::Specular,
        _ => return None,
    };
    mat.textures.iter().find(|t| t.slot == slot).map(|t| t.name.clone())
}

/// Materials used by `node`'s mesh (sub-mesh order, unique).
pub fn node_materials(scene: &Scene, node: usize) -> Result<Vec<usize>, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let mut out: Vec<usize> = Vec::new();
    for s in &m.submeshes {
        if !out.contains(&s.material) {
            out.push(s.material);
        }
    }
    Ok(out)
}

/// Channels of `node` with their meaning for the node's materials: every channel the mesh has
/// plus every channel a shader reads or exports.
pub fn node_channels(scene: &Scene, node: usize) -> Result<Vec<ChannelInfo>, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let mats = node_materials(scene, node)?;
    let mut uses: Vec<Vec<SamplerUse>> = Vec::new();
    let mut exported = 0u8;
    for &mi in &mats {
        let Some(mat) = scene.materials.get(mi) else { continue };
        let Some(sh) = mat.shader.as_deref().and_then(shader_uv) else { continue };
        exported = exported.max(sh.exported);
        for &(s, c, role) in &sh.samplers {
            if role == UvRole::Damage {
                continue;
            }
            while uses.len() <= c as usize {
                uses.push(Vec::new());
            }
            uses[c as usize].push(SamplerUse { material: mi, material_name: mat.name.clone(), shader: sh.shader.to_string(), sampler: s.to_string(), role, texture: texture_of(scene, mi, s, role) });
        }
    }
    // channels the mesh has + channels a sampler reads (a channel only the vertex layout carries,
    // e.g. vehglass's third, is left out: the exporter fills it from the last channel)
    let n = m.uvs.len().max(uses.iter().rposition(|u| !u.is_empty()).map_or(0, |i| i + 1));
    Ok((0..n)
        .map(|c| {
            let u = uses.get(c).cloned().unwrap_or_default();
            let mut roles: Vec<&str> = Vec::new();
            for x in &u {
                if x.role != UvRole::Snow && !roles.contains(&x.role.label()) {
                    roles.push(x.role.label());
                }
            }
            let mut shaders: Vec<&str> = Vec::new();
            for x in &u {
                if !shaders.contains(&x.shader.as_str()) {
                    shaders.push(&x.shader);
                }
            }
            let label = if roles.is_empty() { format!("UV{c}: unused") } else { format!("UV{c}: {} ({})", roles.join(", "), shaders.join(", ")) };
            ChannelInfo { channel: c as u8, present: c < m.uvs.len(), exported: (c as u8) < exported, uses: u, label }
        })
        .collect())
}

/// A finding about a node's channels versus what its shaders read.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChannelFinding {
    /// `"uv/missing"`: a shader reads a channel the mesh lacks (export repeats the last one);
    /// `"uv/unexported"`: the mesh carries a channel no shader of the node exports;
    /// `"uv/none"`: the mesh has no UVs at all.
    pub rule: &'static str,
    /// `"info"` or `"warn"`.
    pub severity: &'static str,
    pub channel: u8,
    pub material: Option<usize>,
    pub message: String,
}

/// Findings for `node` (see [`ChannelFinding`]). Informational: the exporter never fails here.
pub fn channel_requirements(scene: &Scene, node: usize) -> Result<Vec<ChannelFinding>, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let mut out = Vec::new();
    let have = m.uvs.len() as u8;
    if have == 0 {
        out.push(ChannelFinding { rule: "uv/none", severity: "warn", channel: 0, material: None, message: "mesh has no UV channel: every texture samples one point (export writes zeros)".into() });
        return Ok(out);
    }
    let mut max_exported = 0u8;
    for mi in node_materials(scene, node)? {
        let Some(mat) = scene.materials.get(mi) else { continue };
        let Some(sh) = mat.shader.as_deref().and_then(shader_uv) else { continue };
        max_exported = max_exported.max(sh.exported);
        for c in have..sh.read() {
            let roles: Vec<&str> = sh.on_channel(c).filter(|s| s.2 != UvRole::Damage && s.2 != UvRole::Snow).map(|s| s.2.label()).collect();
            if roles.is_empty() {
                continue;
            }
            out.push(ChannelFinding {
                rule: "uv/missing",
                severity: if roles.contains(&"Livery") { "warn" } else { "info" },
                channel: c,
                material: Some(mi),
                message: format!("{} ({}) reads UV{c} for {}, the mesh has {have} channel(s): export repeats UV{} there", mat.name, sh.shader, roles.join(", "), have - 1),
            });
        }
    }
    if max_exported > 0 {
        for c in max_exported..have {
            out.push(ChannelFinding { rule: "uv/unexported", severity: "info", channel: c, material: None, message: format!("UV{c} is not exported by any shader of this part (they write {max_exported} channel(s))") });
        }
    }
    Ok(out)
}
