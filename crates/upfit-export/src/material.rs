//! Materials editor model: the catalogue-driven schema of every vehicle shader,
//! the parameter block the exporter writes for a material, shader
//! re-templating, and the material-level validator rules (19/R1, R2, R8-R11, R13, R14) the app
//! re-runs live on every edit.
//!
//! A scene material is either *derived* (`Material::shader_params == None`: the block is built
//! from the source data exactly as `build.rs` always did - shader name, z3d params, texture slots,
//! `[PAINT:n]` / `[NOSPLASH]` tags) or *edited* (`Some(block)`: the block is authoritative and the
//! exporter writes it verbatim). [`materialize`] turns the first into the second without changing a
//! single exported byte (test `materialize_is_byte_identical`), so the import mapping is the initial
//! value of every editor control.

use std::collections::HashSet;
use std::sync::OnceLock;

use upfit_rage::joaat;
use upfit_rage::validate::catalog::{Catalog, ParamRule, ShaderRule};
use upfit_rage::validate::Severity;
use upfit_scene::{Material, ParamValue, ShaderParam, TextureSlot};

use crate::material_names::{PARAM_NAMES, SHADER_PURPOSE};
use crate::paint;
use crate::templates::{templates, ParamTemplate, ShaderTemplate};
use crate::ytd;

/// Shaders in the game's list that no vanilla vehicle geometry uses (19/R13): not offered.
pub const NO_VANILLA_GEOMETRY: [&str; 3] = ["vehicle_tire_emissive", "vehicle_cloth", "cloth_normal_spec"];
/// Enhanced (Gen9) conversion-table shaders absent from the Legacy corpus: shown, flagged, not
/// selectable (no vanilla parameter signature to write).
pub const ENHANCED_ONLY: [&str; 5] = ["vehicle_paint7", "vehicle_paint7_enveff", "vehicle_paint3_lvr", "vehicle_paint4_emissive", "vehicle_cloth2"];

/// `.sps` preset variants of `vehicle_paint1` (19/R2): bucket 4 / 5.
pub const PRESETS: [(&str, u8, &str); 2] = [("nosplash", 4, "vehicle_nosplash.sps"), ("nowater", 5, "vehicle_nowater.sps")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStatus {
    /// Used by vanilla vehicle geometry: offered.
    Ok,
    /// In the shader set but no vanilla vehicle geometry uses it (R13): not offered.
    NoVanillaGeometry,
    /// Enhanced-only / no vanilla signature: shown flagged, not selectable.
    EnhancedOnly,
}

#[derive(Clone, Debug)]
pub struct ShaderChoice {
    pub name: String,
    /// Draw buckets seen in vanilla ("0", "1", "0/4/5").
    pub buckets: String,
    pub instances: u32,
    pub purpose: &'static str,
    pub status: ShaderStatus,
}

/// Shader list for the editor dropdown: the 49 vanilla vehicle shaders by use count, then the
/// Enhanced-only names (flagged).
pub fn shader_choices() -> &'static [ShaderChoice] {
    static C: OnceLock<Vec<ShaderChoice>> = OnceLock::new();
    C.get_or_init(|| {
        let cat = Catalog::get();
        let mut v: Vec<ShaderChoice> = cat
            .shaders
            .iter()
            .map(|s| ShaderChoice {
                name: s.name.clone(),
                buckets: s.bucket_list(),
                instances: s.instances,
                purpose: purpose(&s.name),
                status: if NO_VANILLA_GEOMETRY.contains(&s.name.as_str()) { ShaderStatus::NoVanillaGeometry } else { ShaderStatus::Ok },
            })
            .collect();
        v.sort_by(|a, b| b.instances.cmp(&a.instances).then(a.name.cmp(&b.name)));
        v.extend(ENHANCED_ONLY.iter().map(|n| ShaderChoice { name: n.to_string(), buckets: "-".into(), instances: 0, purpose: "Enhanced (Gen9) shader: no vanilla Legacy signature, not exportable", status: ShaderStatus::EnhancedOnly }));
        v
    })
}

pub fn purpose(shader: &str) -> &'static str {
    SHADER_PURPOSE.iter().find(|(n, _)| n.eq_ignore_ascii_case(shader)).map(|(_, p)| *p).unwrap_or("")
}

/// Canonical spelling of a parameter hash.
pub fn param_name(hash: u32) -> String {
    PARAM_NAMES.iter().find(|n| joaat(n) == hash).map(|s| s.to_string()).unwrap_or_else(|| format!("hash_{hash:08x}"))
}

// ------------------------------------------------------------------------------------- schema

/// How the editor presents a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Varies in vanilla: slider/field with default + soft range.
    Exposed,
    /// `matDiffuseColor`: paint-layer dropdown or custom RGB tint.
    Paint,
    /// Identical in every vanilla instance: read-only under "Engine constants" (R11).
    Locked,
    /// Overwritten by the engine at run time (dirt colour/level, dimmers, UV animation): R14.
    Runtime,
    /// Texture sampler.
    Texture,
}

/// Whether the app viewport can show the parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    /// matDiffuseColor: paint layer (test colour set) or literal tint.
    Tint,
    /// emissiveMultiplier: lit-lens brightness.
    Emissive,
    /// DiffuseSampler: the viewport's base colour map.
    DiffuseTexture,
    /// No viewport path: written to the .yft only.
    ExportOnly,
}

#[derive(Clone, Debug)]
pub struct ParamSpec {
    pub name: String,
    pub hash: u32,
    /// 0 = texture, n = float4 registers.
    pub regs: u8,
    pub role: Role,
    /// "Paint", "Specular", "Reflection", "Normal", "Emissive", "Detail", "Tiling", "Plate",
    /// "Env effect (snow)", "Textures", "Engine constants", "Runtime-overwritten".
    pub section: &'static str,
    /// Vanilla mode (template default).
    pub default: Vec<[f32; 4]>,
    pub default_texture: Option<String>,
    /// This shader's vanilla min/max per component (flattened registers).
    pub min: Vec<f64>,
    pub max: Vec<f64>,
    /// Corpus-wide min/max over every shader (R11 warn range).
    pub global_min: Vec<f64>,
    pub global_max: Vec<f64>,
    /// Texture: bound in every vanilla instance (R8 "required").
    pub required: bool,
    /// Texture: empty in every vanilla instance (DamageSampler).
    pub always_empty: bool,
    pub preview: Preview,
}

impl ParamSpec {
    /// Default value of component `k` of register 0.
    pub fn default0(&self) -> [f32; 4] {
        self.default.first().copied().unwrap_or([0.0; 4])
    }
    /// Slider range of component `k`: the corpus-wide range, widened to include the shader's.
    pub fn slider_range(&self, k: usize) -> (f64, f64) {
        let lo = self.global_min.get(k).copied().unwrap_or(0.0).min(self.min.get(k).copied().unwrap_or(0.0));
        let hi = self.global_max.get(k).copied().unwrap_or(1.0).max(self.max.get(k).copied().unwrap_or(1.0));
        if hi - lo < 1e-6 {
            (lo - 1.0, hi + 1.0)
        } else {
            (lo, hi)
        }
    }
    /// Components the editor shows for an exposed vector (those that vary in vanilla).
    pub fn varying_components(&self) -> Vec<usize> {
        let n = self.min.len().min(self.max.len());
        let v: Vec<usize> = (0..n).filter(|&k| (self.max[k] - self.min[k]).abs() > 1e-9).collect();
        if v.is_empty() {
            vec![0]
        } else {
            v
        }
    }
}

const SECTION_ORDER: [&str; 12] = ["Paint", "Specular", "Reflection", "Normal", "Emissive", "Detail", "Tiling", "Plate", "Env effect (snow)", "Textures", "Engine constants", "Runtime-overwritten"];

pub fn section_rank(s: &str) -> usize {
    SECTION_ORDER.iter().position(|x| *x == s).unwrap_or(99)
}

fn section_of(name: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    match l.as_str() {
        "matdiffusecolor" | "matdiffusecolor2" => "Paint",
        "reflectivepower" => "Reflection",
        "bumpiness" => "Normal",
        "emissivemultiplier" => "Emissive",
        "detailsettings" => "Detail",
        "spectextileuv" | "diffusetextileuv" => "Tiling",
        _ if l.starts_with("licenseplate") => "Plate",
        _ if l.starts_with("enveff") => "Env effect (snow)",
        _ if l.starts_with("spec") || l == "diffuse2specmod" => "Specular",
        _ => "Other",
    }
}

pub fn preview_of(name: &str) -> Preview {
    match name.to_ascii_lowercase().as_str() {
        "matdiffusecolor" => Preview::Tint,
        "emissivemultiplier" => Preview::Emissive,
        "diffusesampler" => Preview::DiffuseTexture,
        _ => Preview::ExportOnly,
    }
}

/// Corpus-wide per-param, per-component range over every shader (R11 soft ranges).
fn global_range(hash: u32) -> (Vec<f64>, Vec<f64>) {
    static R: OnceLock<std::collections::HashMap<u32, (Vec<f64>, Vec<f64>)>> = OnceLock::new();
    let m = R.get_or_init(|| {
        let mut m: std::collections::HashMap<u32, (Vec<f64>, Vec<f64>)> = std::collections::HashMap::new();
        for s in &Catalog::get().shaders {
            for p in s.params.iter().filter(|p| p.data_type > 0) {
                let e = m.entry(p.hash).or_insert_with(|| (p.min.clone(), p.max.clone()));
                for (k, (lo, hi)) in p.min.iter().zip(&p.max).enumerate() {
                    if k < e.0.len() {
                        e.0[k] = e.0[k].min(*lo);
                        e.1[k] = e.1[k].max(*hi);
                    }
                }
            }
        }
        m
    });
    m.get(&hash).cloned().unwrap_or_default()
}

fn rule_of(shader: &str) -> Option<&'static ShaderRule> {
    Catalog::get().shader(joaat(shader))
}

/// The editor schema of `shader` in signature order (None when the shader has no vanilla
/// template). Use [`ordered_specs`] for display order.
pub fn param_specs(shader: &str) -> Option<Vec<ParamSpec>> {
    let t = templates().shader(shader)?;
    let r = rule_of(shader);
    let cat = Catalog::get();
    Some(
        t.params
            .iter()
            .map(|p| {
                let pr: Option<&ParamRule> = r.and_then(|r| r.param(p.hash));
                let name = param_name(p.hash);
                let lname = name.to_ascii_lowercase();
                let (gmin, gmax) = global_range(p.hash);
                let role = if p.data_type == 0 {
                    Role::Texture
                } else if lname == "matdiffusecolor" {
                    Role::Paint
                } else if cat.is_runtime_param(&lname) {
                    Role::Runtime
                } else if lname == "matdiffusecolor2" {
                    // vanilla constant (1,1,1,1) but ZModeler writes the z3d value: editable
                    Role::Exposed
                } else if pr.map(|q| q.distinct == Some(1)).unwrap_or(true) {
                    Role::Locked
                } else {
                    Role::Exposed
                };
                let section = match role {
                    Role::Texture => "Textures",
                    Role::Locked => "Engine constants",
                    Role::Runtime => "Runtime-overwritten",
                    _ => section_of(&name),
                };
                ParamSpec {
                    hash: p.hash,
                    regs: p.data_type,
                    role,
                    section,
                    default: p.default.clone().unwrap_or_else(|| vec![[0.0; 4]; p.data_type as usize]),
                    default_texture: p.texture.clone(),
                    min: pr.map(|q| q.min.clone()).unwrap_or_default(),
                    max: pr.map(|q| q.max.clone()).unwrap_or_default(),
                    global_min: gmin,
                    global_max: gmax,
                    required: p.data_type == 0 && pr.is_some_and(|q| q.empty == 0),
                    always_empty: p.data_type == 0 && pr.is_some_and(|q| q.instances > 0 && q.empty == q.instances),
                    preview: preview_of(&name),
                    name,
                }
            })
            .collect(),
    )
}

/// [`param_specs`] sorted for display: exposed sections first, textures, then locked/runtime.
pub fn ordered_specs(shader: &str) -> Vec<ParamSpec> {
    let mut v = param_specs(shader).unwrap_or_default();
    v.sort_by_key(|s| section_rank(s.section));
    v
}

// ------------------------------------------------------------------------------- export block

/// Exporter's shader name for a material: lower-case, `.sps` stripped, empty/unknown ->
/// `vehicle_mesh`, Legacy `vehicle_nosplash`/`vehicle_nowater` -> `vehicle_paint1` (as build.rs).
pub fn export_shader_name(mat: &Material) -> String {
    let mut s = mat.shader.clone().unwrap_or_default().trim().to_ascii_lowercase();
    if let Some(x) = s.strip_suffix(".sps") {
        s = x.to_string();
    }
    if s == "vehicle_nosplash" || s == "vehicle_nowater" {
        s = "vehicle_paint1".into();
    }
    if s.is_empty() || templates().shader(&s).is_none() {
        s = "vehicle_mesh".into();
    }
    s
}

/// `.sps` preset of a material ("nosplash"/"nowater"): the edited field for edited materials,
/// else the source conventions (Legacy shader name, Enhanced `[NOSPLASH]`/`[NOWATER]` name tag).
/// Only `vehicle_paint1` has presets.
pub fn preset_of(mat: &Material) -> Option<&'static str> {
    if export_shader_name(mat) != "vehicle_paint1" {
        return None;
    }
    if mat.shader_params.is_some() {
        return mat.preset.as_deref().and_then(|p| PRESETS.iter().find(|x| x.0.eq_ignore_ascii_case(p))).map(|x| x.0);
    }
    let raw = mat.shader.clone().unwrap_or_default().trim().to_ascii_lowercase();
    let raw = raw.strip_suffix(".sps").unwrap_or(&raw).to_string();
    let up = mat.name.to_ascii_uppercase();
    match raw.as_str() {
        "vehicle_nosplash" => Some("nosplash"),
        "vehicle_nowater" => Some("nowater"),
        _ if up.contains("[NOSPLASH]") => Some("nosplash"),
        _ if up.contains("[NOWATER]") => Some("nowater"),
        _ => None,
    }
}

/// Draw bucket the exporter writes for a material (19/R2: a function of the shader and the
/// paint1 preset). Read-only in the editor.
pub fn bucket_of(mat: &Material) -> u8 {
    let s = export_shader_name(mat);
    if let Some(p) = preset_of(mat) {
        return PRESETS.iter().find(|x| x.0 == p).map(|x| x.1).unwrap_or(0);
    }
    templates().shader(&s).map(|t| crate::build::bucket_for(&s, t)).unwrap_or(0)
}

/// Texture-slot samplers a z3d/scene texture slot feeds (same table as build.rs).
pub fn samplers_for(slot: TextureSlot) -> &'static [&'static str] {
    match slot {
        TextureSlot::Diffuse => &["DiffuseSampler", "PlateBgSampler"],
        TextureSlot::Diffuse2 => &["DiffuseSampler2"],
        TextureSlot::Normal => &["BumpSampler", "PlateBgBumpSampler"],
        TextureSlot::Specular => &["SpecSampler"],
        TextureSlot::Dirt => &["DirtSampler"],
        _ => &[],
    }
}

fn derived_param(mat: &Material, sname: &str, p: &ParamTemplate) -> ParamValue {
    if p.data_type == 0 {
        let from_mat = mat.textures.iter().find(|tr| samplers_for(tr.slot).iter().any(|s| joaat(s) == p.hash));
        let name = match from_mat {
            Some(tr) => Some(ytd::tex_name(&tr.name)),
            None => p.texture.clone().filter(|n| n.starts_with("vehicle_generic")),
        };
        return ParamValue::Texture(name);
    }
    let mut v = p.default.clone().unwrap_or_else(|| vec![[0.0; 4]; p.data_type as usize]);
    if p.hash == joaat("matDiffuseColor") {
        v[0] = paint::mat_diffuse_color(sname, &mat.name, &mat.params, mat.base_color, v[0]).0;
    } else if let Some((_, val)) = mat.params.iter().find(|(k, _)| joaat(k) == p.hash) {
        if let Some(f) = paint::parse_param(val) {
            v[0] = f;
        }
    }
    ParamValue::Vectors(v)
}

/// The block the exporter derives for an *unedited* material (build.rs rules).
pub fn derived_block(mat: &Material) -> Vec<ShaderParam> {
    let s = export_shader_name(mat);
    let t = templates().shader(&s).expect("export_shader_name returns a template shader");
    t.params.iter().map(|p| ShaderParam { name: param_name(p.hash), value: derived_param(mat, &s, p) }).collect()
}

/// The block that will be exported: the edited one, else [`derived_block`].
pub fn effective_block(mat: &Material) -> Vec<ShaderParam> {
    match &mat.shader_params {
        Some(b) => b.clone(),
        None => derived_block(mat),
    }
}

/// Turn a derived material into an edited one with the identical export (idempotent).
pub fn materialize(mat: &mut Material) {
    if mat.shader_params.is_some() {
        return;
    }
    let preset = preset_of(mat);
    let block = derived_block(mat);
    mat.shader = Some(export_shader_name(mat));
    mat.preset = preset.map(str::to_string);
    mat.shader_params = Some(block);
}

/// Value of `p` in a template's default form (used for reset / new parameters).
pub fn default_value(t: &ShaderTemplate, hash: u32) -> Option<ParamValue> {
    let p = t.params.iter().find(|p| p.hash == hash)?;
    Some(if p.data_type == 0 {
        ParamValue::Texture(p.texture.clone().filter(|n| n.starts_with("vehicle_generic")))
    } else {
        ParamValue::Vectors(p.default.clone().unwrap_or_else(|| vec![[0.0; 4]; p.data_type as usize]))
    })
}

/// `mat` switched to `shader`: the block is re-templated from the new signature; parameters
/// whose hash exists in both keep their value (texture slots included), the rest start at the
/// new shader's vanilla value (textures from the material's source slots). The preset is
/// dropped when the new shader has none. Returns None for a shader without a template.
pub fn retemplate(mat: &Material, shader: &str) -> Option<Material> {
    let shader = shader.trim().to_ascii_lowercase();
    let t = templates().shader(&shader)?;
    let mut m = mat.clone();
    materialize(&mut m);
    let old = m.shader_params.take().unwrap_or_default();
    let mut probe = mat.clone();
    probe.shader = Some(shader.clone());
    probe.shader_params = None;
    let block = t
        .params
        .iter()
        .map(|p| {
            let keep = old.iter().find(|q| joaat(&q.name) == p.hash).map(|q| q.value.clone()).filter(|v| match v {
                ParamValue::Texture(_) => p.data_type == 0,
                ParamValue::Vectors(r) => p.data_type as usize == r.len(),
            });
            ShaderParam { name: param_name(p.hash), value: keep.unwrap_or_else(|| derived_param(&probe, &shader, p)) }
        })
        .collect();
    m.shader = Some(shader.clone());
    if shader != "vehicle_paint1" {
        m.preset = None;
    }
    m.shader_params = Some(block);
    Some(m)
}

// ---------------------------------------------------------------------------------- validator

/// One live-validation finding on a material (rule ids as the package validator: `19/Rn`).
#[derive(Clone, Debug, PartialEq)]
pub struct MatFinding {
    pub severity: Severity,
    pub rule: &'static str,
    pub message: String,
    /// Parameter the finding is about (for inline display next to the control).
    pub param: Option<String>,
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-4 + 1e-4 * b.abs()
}

fn in_range(val: &[f64], lo: &[f64], hi: &[f64]) -> bool {
    val.iter().enumerate().all(|(k, x)| match (lo.get(k), hi.get(k)) {
        (Some(a), Some(b)) => *x >= a - 1e-4 - 1e-4 * a.abs() && *x <= b + 1e-4 + 1e-4 * b.abs(),
        _ => true,
    })
}

fn fmt_vec(v: &[f64]) -> String {
    let s: Vec<String> = v.iter().map(|x| format!("{}", (x * 1e4).round() / 1e4)).collect();
    format!("[{}]", s.join(","))
}

/// Where a texture name resolves (19/R9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TexSource {
    /// Embedded scene texture -> the vehicle's own .ytd.
    Own,
    /// Vanilla shared dictionary (name).
    Shared(&'static str),
    Unresolved,
}

/// Resolve a texture reference against the project's own textures (lower-case `tex_name`s).
pub fn tex_source(name: &str, own: &HashSet<String>) -> TexSource {
    let n = ytd::tex_name(name);
    if own.contains(&n) {
        TexSource::Own
    } else if let Some(d) = upfit_rage::validate::shaders::shared_dictionary(&n) {
        TexSource::Shared(d)
    } else {
        TexSource::Unresolved
    }
}

/// Lower-case texture names embedded in the scene (the vehicle's own .ytd candidates).
pub fn own_texture_names(scene: &upfit_scene::Scene) -> HashSet<String> {
    scene.textures.iter().map(|t| ytd::tex_name(&t.name)).collect()
}

/// Material-level validator rules on the block the exporter will write.
pub fn check_material(mat: &Material, own: &HashSet<String>) -> Vec<MatFinding> {
    let mut out = Vec::new();
    let mut f = |severity, rule, message: String, param: Option<&str>| out.push(MatFinding { severity, rule, message, param: param.map(str::to_string) });
    let raw = mat.shader.clone().unwrap_or_default().trim().to_ascii_lowercase();
    let raw = raw.strip_suffix(".sps").unwrap_or(&raw).to_string();
    let sname = export_shader_name(mat);
    if raw.is_empty() {
        f(Severity::Warn, "19/R1 shader name", "no GTA shader: exported as vehicle_mesh".into(), None);
    } else if ENHANCED_ONLY.contains(&raw.as_str()) {
        f(Severity::Error, "19/R13 forbidden shader", format!("{raw} is an Enhanced (Gen9) shader with no Legacy vanilla signature: exported as vehicle_mesh"), None);
    } else if raw.ends_with("_lod") {
        f(Severity::Warn, "19/R13 forbidden shader", format!("{raw}: _lod variants are never used by vanilla vehicles: exported as vehicle_mesh"), None);
    } else if raw != sname && raw != "vehicle_nosplash" && raw != "vehicle_nowater" {
        f(Severity::Warn, "19/R1 shader name", format!("shader '{raw}' is not one of the 49 vanilla vehicle shaders: exported as vehicle_mesh"), None);
    }
    if NO_VANILLA_GEOMETRY.contains(&sname.as_str()) {
        f(Severity::Warn, "19/R13 forbidden shader", format!("{sname}: no vanilla vehicle geometry uses this shader"), None);
    }
    if let (Some(p), true) = (&mat.preset, mat.shader_params.is_some()) {
        if sname != "vehicle_paint1" {
            f(Severity::Warn, "19/R2 sps preset", format!("preset '{p}' only exists on vehicle_paint1 (ignored on {sname})"), None);
        }
    }
    let Some(specs) = param_specs(&sname) else { return out };
    let block = effective_block(mat);
    let cat = Catalog::get();
    let r = rule_of(&sname);
    // R1: an edited block must be the signature (same names, same order, same types)
    if mat.shader_params.is_some() {
        let same = block.len() == specs.len()
            && block.iter().zip(&specs).all(|(b, s)| {
                joaat(&b.name) == s.hash
                    && match &b.value {
                        ParamValue::Texture(_) => s.regs == 0,
                        ParamValue::Vectors(v) => v.len() == s.regs as usize,
                    }
            });
        if !same {
            f(Severity::Error, "19/R1 signature", format!("edited parameter block does not match the {sname} signature ({} params): re-select the shader to re-template", specs.len()), None);
            return out;
        }
    }
    for (b, s) in block.iter().zip(&specs) {
        match (&b.value, s.role) {
            (ParamValue::Texture(t), _) => {
                let bound = t.as_deref().is_some_and(|n| !n.is_empty());
                if bound && s.always_empty {
                    f(Severity::Warn, "19/R8 texture slots", format!("{} is bound to '{}' (empty in every vanilla instance; engine-driven)", s.name, t.as_deref().unwrap_or("")), Some(&s.name));
                }
                if !bound && s.required {
                    f(Severity::Warn, "19/R8 texture slots", format!("{} is empty (required: bound in every vanilla {sname})", s.name), Some(&s.name));
                }
                if let (true, Some(n)) = (bound, t) {
                    if tex_source(n, own) == TexSource::Unresolved {
                        f(Severity::Warn, "19/R9 texture source", format!("{} '{}' is not a project texture nor in a vanilla shared dictionary (renders missing in game)", s.name, ytd::tex_name(n)), Some(&s.name));
                    }
                }
            }
            (ParamValue::Vectors(v), role) => {
                let val: Vec<f64> = v.iter().flat_map(|r| r.iter().map(|&x| x as f64)).collect();
                match role {
                    Role::Paint => {
                        if val.len() >= 3 && close(val[0], 2.0) && !(close(val[1], val[2]) && (1..=7).any(|n| close(val[1], n as f64))) {
                            f(Severity::Warn, "19/R10 paint layer", format!("matDiffuseColor {} has x=2 (paint layer) but y,z are not one equal integer 1..7", fmt_vec(&val)), Some(&s.name));
                        }
                    }
                    Role::Runtime | Role::Locked => {
                        let pr = r.and_then(|r| r.param(s.hash));
                        let ok = match pr.and_then(|p| p.set.as_ref()) {
                            Some(set) => set.iter().any(|w| w.len() == val.len() && w.iter().zip(&val).all(|(a, b)| close(*b, *a))),
                            None => pr.map(|p| in_range(&val, &p.min, &p.max)).unwrap_or(true),
                        };
                        if !ok {
                            let (rule, what) = if role == Role::Runtime { ("19/R14 runtime constant", "is engine-driven") } else { ("19/R11 engine constant", "is identical in every vanilla instance") };
                            f(Severity::Warn, rule, format!("{} = {} {what}; vanilla {}", s.name, fmt_vec(&val), fmt_vec(&s.default.iter().flat_map(|r| r.iter().map(|&x| x as f64)).collect::<Vec<_>>())), Some(&s.name));
                        }
                    }
                    Role::Exposed if s.name == "matDiffuseColor2" => {
                        // vanilla constant (1,1,1,1) but ZModeler writes the z3d value ((1,1,1,0) on
                        // the author's in-game-proven export): only flag tints outside 0..1
                        if val.iter().take(3).any(|x| !(0.0..=1.0).contains(x)) {
                            f(Severity::Info, "19/R11 soft range", format!("matDiffuseColor2 = {} outside 0..1 (vanilla always (1,1,1,1))", fmt_vec(&val)), Some(&s.name));
                        }
                    }
                    Role::Exposed => {
                        if !in_range(&val, &s.global_min, &s.global_max) {
                            f(Severity::Warn, "19/R11 soft range", format!("{} = {} outside the vanilla range {}..{}", s.name, fmt_vec(&val), fmt_vec(&s.global_min), fmt_vec(&s.global_max)), Some(&s.name));
                        } else if !in_range(&val, &s.min, &s.max) {
                            f(Severity::Info, "19/R11 soft range", format!("{} = {} outside the {sname} range {}..{} (within other shaders' range)", s.name, fmt_vec(&val), fmt_vec(&s.min), fmt_vec(&s.max)), Some(&s.name));
                        }
                    }
                    Role::Texture => {}
                }
            }
        }
    }
    let _ = cat;
    out
}

/// Vertex-data conventions the editor reminds about per shader.
pub fn shader_notes(shader: &str) -> &'static str {
    match shader {
        "vehicle_lightsemissive" => "Colour0 alpha = light ID 0..18 (from ZModeler's per-vertex IDs); without IDs the lens is always lit; bucket 1",
        "vehicle_lightsemissive_siren" => "Colour0 alpha 0/255; bucket 1",
        "vehicle_vehglass" => "Colour0 alpha 255 = tintable (vehicles.meta diffuseTint), 0 = no tint; needs UV2; bucket 1; draws after inner glass",
        "vehicle_vehglass_inner" => "same layout as vehglass; drawn before the outer glass",
        "vehicle_paint1" => "needs UV1 for dirt; the .sps preset decides bucket 0/4/5",
        "vehicle_paint3" => "UV1 carries the livery; DiffuseSampler2 = <veh>_sign_N",
        "vehicle_badges" | "vehicle_decal" => "alpha = opacity; bucket 1; no tint",
        "vehicle_tire" => "wheels only; needs Tangent",
        "vehicle_licenseplate" => "run-time text; keep all 6 samplers",
        "vehicle_cutout" => "bucket 3 (alpha test)",
        "vehicle_decal2" => "bucket 2 (decal), dirt on UV0",
        "vehicle_paint2" => "no UV1 in layout (dirt on UV0)",
        "vehicle_paint8" | "vehicle_paint9" | "vehicle_mesh2_enveff" => "needs UV2 + Tangent (declaration 0x41df)",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_matches_report_19_section_8() {
        let s = param_specs("vehicle_paint1").unwrap();
        let get = |n: &str| s.iter().find(|p| p.name == n).unwrap();
        assert_eq!(get("matDiffuseColor").role, Role::Paint);
        assert_eq!(get("specularIntensityMult").role, Role::Exposed);
        assert_eq!(get("specularIntensityMult").default0()[0], 0.15);
        assert_eq!(get("specularFalloffMult").default0()[0], 180.0);
        assert_eq!(get("envEffScale").role, Role::Locked);
        assert_eq!(get("dirtLevelMod").role, Role::Runtime);
        assert_eq!(get("dirtColor").role, Role::Runtime);
        assert_eq!(get("DamageSampler").role, Role::Texture);
        assert!(get("DamageSampler").always_empty);
        assert!(get("DirtSampler").required);
        assert_eq!(get("matDiffuseColor").preview, Preview::Tint);
        let e = param_specs("vehicle_lightsemissive").unwrap();
        let em = e.iter().find(|p| p.name == "emissiveMultiplier").unwrap();
        assert_eq!((em.role, em.default0()[0], em.preview), (Role::Exposed, 3.5, Preview::Emissive));
        assert_eq!(e.iter().find(|p| p.name == "dimmerSetPacked").unwrap().role, Role::Runtime);
        // ordered: exposed sections first, locked/runtime last
        let o = ordered_specs("vehicle_paint1");
        assert_eq!(o[0].name, "matDiffuseColor");
        assert!(matches!(o.last().unwrap().role, Role::Runtime | Role::Locked));
        // choices: 49 vanilla (3 not offered) + 5 Enhanced-only
        let c = shader_choices();
        assert_eq!(c.len(), 54);
        assert_eq!(c.iter().filter(|x| x.status == ShaderStatus::Ok).count(), 46);
        assert_eq!(c[0].name, "vehicle_mesh");
    }

    #[test]
    fn materialize_retemplate_and_validate() {
        let mut m = Material::named("body [PAINT:2] [NOSPLASH]");
        m.shader = Some("Vehicle_Paint1.sps".into());
        m.params.push(("specularIntensityMult".into(), "0.5".into()));
        materialize(&mut m);
        assert_eq!(m.shader.as_deref(), Some("vehicle_paint1"));
        assert_eq!(m.preset.as_deref(), Some("nosplash"));
        assert_eq!(bucket_of(&m), 4);
        assert_eq!(m.param_vec("matDiffuseColor"), Some([2.0, 2.0, 2.0, 0.0]));
        assert_eq!(m.param_vec("specularIntensityMult"), Some([0.5, 0.0, 0.0, 0.0]));
        let own = HashSet::new();
        assert!(check_material(&m, &own).iter().all(|f| f.severity != Severity::Error), "{:?}", check_material(&m, &own));
        // re-template keeps shared params, drops the preset
        m.set_param_value("reflectivePower", ParamValue::Vectors(vec![[0.3, 0.0, 0.0, 0.0]]));
        let g = retemplate(&m, "vehicle_mesh").unwrap();
        assert_eq!(g.preset, None);
        assert_eq!(g.param_vec("reflectivePower"), Some([0.3, 0.0, 0.0, 0.0]));
        assert_eq!(g.param_vec("matDiffuseColor"), Some([2.0, 2.0, 2.0, 0.0]));
        assert!(g.param_value("specularIntensityMult").is_none(), "vehicle_mesh has no specularIntensityMult");
        assert_eq!(g.shader_params.as_ref().unwrap().len(), param_specs("vehicle_mesh").unwrap().len());
        // live rules
        let mut bad = g.clone();
        bad.set_param_value("reflectivePower", ParamValue::Vectors(vec![[50.0, 0.0, 0.0, 0.0]]));
        bad.set_param_value("matDiffuseColor", ParamValue::Vectors(vec![[2.0, 2.0, 3.0, 0.0]]));
        bad.set_param_value("envEffScale", ParamValue::Vectors(vec![[5.0, 0.0, 0.0, 0.0]]));
        bad.set_param_value("DirtSampler", ParamValue::Texture(None));
        bad.set_param_value("DiffuseSampler", ParamValue::Texture(Some("my_missing_tex".into())));
        let rules: Vec<&str> = check_material(&bad, &own).iter().map(|f| f.rule).collect();
        for want in ["19/R11 soft range", "19/R10 paint layer", "19/R11 engine constant", "19/R8 texture slots", "19/R9 texture source"] {
            assert!(rules.contains(&want), "{want} missing in {rules:?}");
        }
        let own: HashSet<String> = ["my_missing_tex".to_string()].into();
        assert!(!check_material(&bad, &own).iter().any(|f| f.rule == "19/R9 texture source"));
        assert_eq!(tex_source("vehicle_generic_smallspecmap.dds", &HashSet::new()), TexSource::Shared("vehshare"));
    }
}
