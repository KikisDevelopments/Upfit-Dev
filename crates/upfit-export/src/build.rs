//! The export pipeline: rig -> shaders -> geometries -> physics -> fragment/ytd.

use std::collections::{BTreeSet, HashMap};

use glam::Vec3;
use serde::Serialize;
use upfit_rage::{joaat, Yft};
use upfit_scene::{Scene, TextureSlot};

use crate::collision::{self, ColInput, GeomBound};
use crate::paint;
use crate::mesh::{build_geometries, part_data, GeoOut, Grouping, PartData};
use crate::rig::Rig;
use crate::templates::{templates, ShaderTemplate};
use crate::yft::{self, BoundOut, ChildOut, FragmentIn, JointOut, ShaderOut};
use crate::ytd;

#[derive(Clone, Debug)]
pub struct ExportOptions {
    /// Model name: `<name>.yft`, `<name>_hi.yft`, `<name>.ytd`.
    pub name: String,
    pub grouping: Grouping,
    /// Old placeholder collision: AABB boxes + wheel discs instead of geometry bounds
    /// from the `[COL]` meshes (kept for reproducing older packages).
    pub box_collision: bool,
    /// Lock the model: every `.yft` carries the author-lock records, so Upfit and
    /// ZModeler refuse to import it. Off = the files are exactly what they are without this option.
    /// An error in a build that cannot lock ([`crate::lock::AVAILABLE`]).
    pub lock: bool,
    /// Author named in the lock; None = the project's `upfit.meta.author`.
    pub lock_author: Option<String>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions { name: "mycar".into(), grouping: Grouping::PerShader, box_collision: false, lock: false, lock_author: None }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct SlotStats {
    pub slot: &'static str,
    pub source_level: Option<u8>,
    pub geometries: usize,
    pub vertices: usize,
    pub triangles: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct FileStats {
    pub file: String,
    pub bytes: usize,
    pub shaders: Vec<String>,
    pub slots: Vec<SlotStats>,
    pub physics_children: Vec<String>,
    pub wheel_child_geometries: usize,
}

/// Per-material `matDiffuseColor` decision, listed once per material + shader.
#[derive(Clone, Debug, Default, Serialize)]
pub struct MaterialColour {
    pub material: String,
    pub shader: String,
    pub mat_diffuse_color: [f32; 4],
    /// `PaintTag`, `Param`, `Diffuse`, `ZmDefaultLayer` or `Vanilla` (see `paint::Source`).
    pub source: String,
    /// Paint layer name when the value is `(2,n,n)`.
    pub layer: Option<&'static str>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ExportReport {
    pub bones: usize,
    pub bone_names: Vec<String>,
    /// Effective source level for L0..L4 (after reuse of missing levels).
    pub levels: Vec<Option<u8>>,
    pub files: Vec<FileStats>,
    pub textures_written: Vec<String>,
    pub textures_skipped: Vec<String>,
    /// Names of the written textures no material uses (liveries the game picks by number ...).
    pub textures_unused: Vec<String>,
    /// Names materials use that are not in the project: textures of the game's shared dictionaries,
    /// or missing ones. The model refers to them by name.
    pub textures_elsewhere: Vec<String>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    /// Geometry/BVH collision bounds as built, in physics-child order; lets tests
    /// compare the written-and-re-read bounds with what the builder produced.
    pub collision: Vec<CollisionSummary>,
    /// matDiffuseColor (paint layer / tint) chosen per material.
    pub materials: Vec<MaterialColour>,
}

/// What the collision builder produced for one physics child (geometry/BVH bounds only).
#[derive(Clone, Debug, Default, Serialize)]
pub struct CollisionSummary {
    pub part: String,
    pub child: usize,
    pub bvh: bool,
    pub origin: [f32; 3],
    pub margin: f32,
    pub shrink: f32,
    pub volume: f32,
    pub materials: Vec<u64>,
    pub verts_q: Vec<[i16; 3]>,
    pub shrunk_q: Vec<[i16; 3]>,
    pub tris: Vec<[u16; 3]>,
    pub edges: Vec<[u16; 3]>,
    pub tri_mat: Vec<u8>,
    pub octant_counts: Option<[u32; 8]>,
}

pub struct ExportOutput {
    /// (file name, bytes)
    pub files: Vec<(String, Vec<u8>)>,
    pub report: ExportReport,
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("scene has nothing to export: {0}")]
    Empty(String),
    /// A name that becomes a file name is not usable (field and reason).
    #[error("{0}")]
    Name(String),
    #[error("rage: {0}")]
    Rage(#[from] upfit_rage::Error),
}

/// Shader budget per drawable before *lossy* merging starts (identical shaders are always
/// merged). The vanilla corpus maximum is 37 (bruiser3_hi), but the ZModeler export of the reference car
/// (`reference_hi.yft`, a known-good add-on) runs 46 in game, so 46 is the largest
/// count proven safe. Lossy merges (dropping normal/spec maps or numeric params) render wrong,
/// so they are reserved for drawables above that.
pub const MAX_SHADERS: usize = 46;

/// ZModeler3 writes a `[COL]` `Mass` property multiplied by 2.204623 (kg -> lb): all 25 physics
/// children of the author's `reference.yft` are exactly z3d `Mass` x 2.204623.
pub const ZMOD_MASS_SCALE: f32 = 2.204_623;

const BUCKET1: [&str; 5] = ["vehicle_vehglass", "vehicle_vehglass_inner", "vehicle_badges", "vehicle_lightsemissive", "vehicle_dash_emissive"];

/// Render bucket by the verified vehicle rules, else the vanilla template's.
pub fn bucket_for(shader: &str, t: &ShaderTemplate) -> u8 {
    match shader {
        s if BUCKET1.contains(&s) => 1,
        "vehicle_nosplash" => 4,
        "vehicle_nowater" => 5,
        "vehicle_paint1" | "vehicle_paint2" | "vehicle_paint3" | "vehicle_mesh" | "vehicle_tire" | "vehicle_interior2" | "vehicle_shuts" | "vehicle_licenseplate" | "vehicle_dash_emissive_opaque" | "vehicle_detail2" => 0,
        _ => t.bucket,
    }
}

/// Alpha draw rank inside bucket 1: inner glass before badges/emissives before outer glass.
fn alpha_rank(s: &str) -> u8 {
    match s {
        "vehicle_vehglass_inner" => 0,
        "vehicle_badges" => 1,
        "vehicle_lightsemissive" => 2,
        "vehicle_dash_emissive" => 3,
        "vehicle_vehglass" => 4,
        _ => 2,
    }
}

fn samplers_for(slot: TextureSlot) -> &'static [&'static str] {
    match slot {
        TextureSlot::Diffuse => &["DiffuseSampler", "PlateBgSampler"],
        TextureSlot::Diffuse2 => &["DiffuseSampler2"],
        TextureSlot::Normal => &["BumpSampler", "PlateBgBumpSampler"],
        TextureSlot::Specular => &["SpecSampler"],
        TextureSlot::Dirt => &["DirtSampler"],
        _ => &[],
    }
}

/// The `matDiffuseColor` value of a built shader, if the shader has the parameter.
fn mat_diffuse_of(s: &ShaderOut) -> Option<[f32; 4]> {
    let h = joaat("matDiffuseColor");
    let k = s.template.params.iter().position(|p| p.hash == h)?;
    s.vectors.get(k)?.as_ref()?.first().copied()
}

/// The export warning of a car whose textures are all in the game's shared dictionaries.
pub const NO_YTD: &str = "the car has no textures of its own, so no .ytd was written: it relies on textures the game already has";

struct Ctx<'a> {
    /// Author-lock records for every `.yft` of this export; None = not locked.
    lock: Option<upfit_rage::lock::LockInfo>,
    scene: &'a Scene,
    rig: Rig,
    opts: ExportOptions,
    eff: [Option<u8>; 5],
    data: HashMap<(usize, bool), PartData>,
    rep: ExportReport,
    /// Physics children (without drawables), shared by `.yft` and `_hi.yft`.
    phys: Vec<PhysPart>,
    joints: Vec<JointOut>,
    /// Building a mod part file.
    mod_part: bool,
    /// LOD levels that have meshes.
    present: BTreeSet<u8>,
}

/// One planned physics child.
#[derive(Clone, Debug)]
struct PhysPart {
    bone: usize,
    mass: f32,
    bound: BoundOut,
    parent: Option<usize>,
    material: u8,
    own_link: bool,
    wheel_lf: bool,
}

/// 72 degrees: the opening angle of every vanilla police-family door/bonnet/boot limit.
const OPEN: f32 = 1.256_637;

/// Breakable/openable parts in vanilla child order (police: bonnet, boot, 4 doors, wings,
/// bumpers, screens, wheels, chassis_dummy, then windows). (bone, default mass from vanilla
/// police, bound material, parent part, joint (min, max)). Corpus: when the bone exists these
/// parts have a physics child in 97-100 % of the 1542 vanilla `.yft` (chassis_dummy 1536/1536,
/// doors and windows 100 %).
#[allow(clippy::type_complexity)]
const PARTS: &[(&str, f32, u8, Option<&str>, Option<([f32; 3], [f32; 3])>)] = &[
    ("bonnet", 32.3, 116, None, Some(([0.0, 0.0, 0.0], [OPEN, 0.0, 0.0]))),
    ("boot", 13.8, 116, None, Some(([-OPEN, 0.0, 0.0], [0.0, 0.0, 0.0]))),
    ("door_dside_r", 29.0, 116, None, Some(([0.0, 0.0, -OPEN], [0.0, 0.0, 0.0]))),
    ("door_dside_f", 35.6, 116, None, Some(([0.0, 0.0, -OPEN], [0.0, 0.0, 0.0]))),
    ("door_pside_r", 29.0, 116, None, Some(([0.0, 0.0, 0.0], [0.0, 0.0, OPEN]))),
    ("door_pside_f", 35.6, 116, None, Some(([0.0, 0.0, 0.0], [0.0, 0.0, OPEN]))),
    ("wing_lf", 14.6, 116, None, None),
    ("wing_rf", 14.6, 116, None, None),
    ("bumper_f", 42.3, 116, None, None),
    ("bumper_r", 55.7, 116, None, None),
    ("windscreen_r", 1.0, 121, None, None),
    ("windscreen", 1.1, 122, None, None),
    ("wheel_rf", 28.6, 0, None, None),
    ("wheel_rr", 28.6, 0, None, None),
    ("wheel_lr", 28.6, 0, None, None),
    ("wheel_lf", 28.6, 0, None, None),
    ("chassis_lowlod", 0.0, 116, None, None),
    ("chassis_dummy", 0.0, 116, None, None),
    ("window_lr", 1.8, 120, Some("door_dside_r"), None),
    ("window_lf", 2.0, 120, Some("door_dside_f"), None),
    ("window_rr", 1.9, 120, Some("door_pside_r"), None),
    ("window_rf", 1.6, 120, Some("door_pside_f"), None),
];

/// Part names that get a physics child when present (vanilla child order), for the Collision
/// panel.
pub fn physics_part_names() -> Vec<&'static str> {
    PARTS.iter().map(|p| p.0).collect()
}

/// Export a scene as a vehicle. The model name and every mod part name become file names, so an
/// unsafe one is an error before anything is built ([`crate::safe_path::safe_model_name`]).
pub fn export_vehicle(scene: &Scene, opts: &ExportOptions) -> Result<ExportOutput, ExportError> {
    let opts = &with_lock_author(scene, opts);
    let models = crate::kits::flagged_models(scene);
    for m in &models {
        crate::kits::check_mod_name(m)?;
        if *m == opts.name || *m == format!("{}_hi", opts.name) {
            return Err(ExportError::Name(format!("mod part name (upfit.kit.mod): the car writes {m}.yft itself: rename the mod part")));
        }
    }
    // mod kit parts: each flagged model is exported as its own `<model>.yft`; its
    // textures go into the vehicle's `.ytd` (the base car leaves the parts out, see rig.rs)
    let mut extra_tex = BTreeSet::new();
    let mut mod_files = Vec::new();
    let mut mod_notes = Vec::new();
    for model in models {
        match crate::kits::export_mod_part_with(scene, &model, opts) {
            Ok((out, used)) => {
                extra_tex.extend(used);
                mod_notes.extend(out.report.warnings.iter().map(|w| format!("mod {model}: {w}")));
                mod_files.extend(out.files);
            }
            Err(e) => mod_notes.push(format!("mod {model} not exported: {e}")),
        }
    }
    let mut out = export_impl(scene, opts, Rig::build(scene), Mode::Vehicle { extra_tex })?;
    if !mod_files.is_empty() || !mod_notes.is_empty() {
        out.report.notes.push(format!("{} mod part file(s) exported", mod_files.len()));
        out.report.warnings.extend(mod_notes);
        out.files.extend(mod_files);
    }
    Ok(out)
}

/// `opts` with the lock's author filled in from the project (mod parts are built from a
/// sub-scene, so this is settled once, before anything is split off).
fn with_lock_author(scene: &Scene, opts: &ExportOptions) -> ExportOptions {
    let mut o = opts.clone();
    if o.lock && o.lock_author.is_none() {
        o.lock_author = scene.prop(upfit_meta::template::PROP_AUTHOR).map(str::to_string);
    }
    o
}

/// The car without its mod parts (the Mod kits add-on is off and the user chose
/// "Export anyway as a plain car"). Parts marked as mod parts stay out of the base car exactly
/// as in a normal build, but no `<model>.yft` is written for them. The caller also leaves the
/// kits out of the package (`PackageOptions::kits = None`).
pub fn export_vehicle_plain(scene: &Scene, opts: &ExportOptions) -> Result<ExportOutput, ExportError> {
    let mut out = export_impl(scene, &with_lock_author(scene, opts), Rig::build(scene), Mode::Vehicle { extra_tex: BTreeSet::new() })?;
    let n = crate::kits::flagged_models(scene).len();
    if n > 0 {
        out.report.notes.push(format!("{n} mod part(s) left out: plain car build (Mod kits add-on off)"));
    }
    Ok(out)
}

/// What [`export_impl`] builds.
pub(crate) enum Mode {
    /// `<name>.yft` + `<name>_hi.yft` + `.ytd` (textures used + `extra_tex`).
    Vehicle { extra_tex: BTreeSet<String> },
    /// One `<name>.yft` with L0..L3 (the levels present) in High..VLow, no `_hi`, no `.ytd`.
    ModPart,
}

pub(crate) fn export_impl(scene: &Scene, opts: &ExportOptions, rig: Rig, mode: Mode) -> Result<ExportOutput, ExportError> {
    let mod_part = matches!(mode, Mode::ModPart);
    if !mod_part {
        crate::package::check_name("model name", &opts.name).map_err(ExportError::Name)?;
    }
    if rig.parts.is_empty() {
        return Err(ExportError::Empty("no LOD meshes found".into()));
    }
    let mut rep = ExportReport { bones: rig.bones.len(), bone_names: rig.bones.iter().map(|b| b.name.clone()).collect(), ..Default::default() };
    rep.warnings.extend(rig.warnings.iter().cloned());
    rep.notes.extend(rig.notes.iter().cloned());
    // effective levels: a level with no meshes at all reuses the next-higher-detail level
    let present: BTreeSet<u8> = rig.parts.iter().map(|p| p.level).collect();
    let mut eff = [None; 5];
    for k in 0..5u8 {
        eff[k as usize] = if present.contains(&k) {
            Some(k)
        } else {
            let e = (0..k).rev().find(|l| present.contains(l)).or_else(|| (k + 1..5).find(|l| present.contains(l)));
            if let Some(e) = e {
                rep.notes.push(format!("z3d has no L{k} meshes: L{k} reuses L{e}"));
            }
            e
        };
    }
    rep.levels = eff.to_vec();
    let lock = opts.lock.then(|| upfit_rage::lock::LockInfo::now(opts.lock_author.as_deref()));
    let mut ctx = Ctx { scene, lock, rig, opts: opts.clone(), eff, data: HashMap::new(), rep, phys: Vec::new(), joints: Vec::new(), mod_part, present };
    // part data cache (child-drawable wheel parts in bone-local space)
    for p in ctx.rig.parts.clone() {
        let child = ctx.is_wheel_child(p.bone);
        let origin = if child { ctx.rig.bones[p.bone].world } else { Vec3::ZERO };
        let mut d = part_data(scene, p.node, origin);
        // light ID alpha: z3d vertex IDs, else the light bone's vanilla ID
        if d.vertex_ids.is_none() {
            let bone = &ctx.rig.bones[p.bone].name;
            // Rig panel light ID beats the vanilla ID of the bone name
            let custom = ctx.rig.bones[p.bone].prop(upfit_scene::edit_rig::PROP_LIGHT_ID).and_then(|v| v.trim().parse::<u8>().ok()).filter(|v| *v <= 18);
            if let Some(id) = custom.or_else(|| crate::mesh::light_id_for_bone(bone)) {
                d.default_id = id;
                if d.tris.iter().any(|(_, m)| scene.materials[*m].shader.as_deref().is_some_and(|s| s.to_ascii_lowercase().contains("vehicle_lightsemissive"))) {
                    ctx.rep.warnings.push(format!("{}: no ZModeler light ID on the mesh: vehicle_lightsemissive alpha = {id} from bone '{bone}'", scene.nodes[p.node].name));
                }
            }
        }
        if d.derived_tangents {
            ctx.rep.notes.push(format!("{}: tangents derived from UV0 (source tangents absent/invalid)", scene.nodes[p.node].name));
        }
        ctx.data.insert((p.node, child), d);
    }
    ctx.plan_physics();
    let mut files = Vec::new();
    let mut used_tex = BTreeSet::new();
    if ctx.mod_part {
        let (name, bytes, used) = ctx.build_file(false)?;
        ctx.rep.textures_written = used.iter().cloned().collect();
        files.push((name, bytes));
        return Ok(ExportOutput { files, report: ctx.rep });
    }
    for hi in [false, true] {
        let (name, bytes, used) = ctx.build_file(hi)?;
        used_tex.extend(used);
        files.push((name, bytes));
    }
    if let Mode::Vehicle { extra_tex } = &mode {
        used_tex.extend(extra_tex.iter().cloned());
    }
    let own: BTreeSet<String> = scene.textures.iter().filter(|t| !ytd::is_shared(&t.dictionary)).map(|t| ytd::tex_name(&t.name)).collect();
    ctx.rep.textures_elsewhere = used_tex.iter().filter(|n| !own.contains(*n)).cloned().collect();
    let mut trep = ytd::TexReport::default();
    if let Some(y) = ytd::build_ytds(scene, &used_tex, &mut trep) {
        files.push((format!("{}.ytd", ctx.opts.name), y.base));
        if let Some(hi) = y.hi {
            files.push((format!("{}+hi.ytd", ctx.opts.name), hi));
        }
    } else {
        ctx.rep.warnings.push(NO_YTD.into());
    }
    ctx.rep.textures_written = trep.written;
    ctx.rep.textures_skipped = trep.skipped;
    ctx.rep.textures_unused = trep.unused;
    ctx.rep.notes.extend(trep.notes);
    Ok(ExportOutput { files, report: ctx.rep })
}

impl Ctx<'_> {
    fn is_wheel_child(&self, bone: usize) -> bool {
        let b = &self.rig.bones[bone];
        b.child_drawable && b.name.starts_with("wheel_")
    }

    /// (file name, bytes, texture names used)
    fn build_file(&mut self, hi: bool) -> Result<(String, Vec<u8>, BTreeSet<String>), ExportError> {
        let fname = if hi { format!("{}_hi", self.opts.name) } else { self.opts.name.clone() };
        let src: Vec<Option<u8>> = if self.mod_part {
            // mod part: no _hi file in vanilla (76/76 surveyed), High..Low from the most detailed
            // levels present (vanilla mods carry High+Med+Low 52x, High+Med 14x, High only 10x)
            let mut v: Vec<Option<u8>> = self.present.iter().take(4).map(|l| Some(*l)).collect();
            v.resize(4, None);
            v
        } else if hi {
            vec![self.eff[0]]
        } else {
            self.eff[1..5].to_vec()
        };
        let levels: BTreeSet<u8> = src.iter().flatten().copied().collect();
        let parts: Vec<_> = self.rig.parts.iter().filter(|p| levels.contains(&p.level)).cloned().collect();
        // materials used by this file -> shader list
        let mut mats: BTreeSet<usize> = BTreeSet::new();
        for p in &parts {
            let child = self.is_wheel_child(p.bone);
            for (_, m) in &self.data[&(p.node, child)].tris {
                mats.insert(*m);
            }
        }
        let t = templates();
        let mut entries: Vec<(usize, String, &ShaderTemplate, u8)> = Vec::new();
        for &m in &mats {
            let mat = &self.scene.materials[m];
            let mut sname = mat.shader.clone().unwrap_or_default().trim().to_ascii_lowercase();
            if let Some(s) = sname.strip_suffix(".sps") {
                sname = s.to_string();
            }
            if sname.is_empty() {
                self.rep.warnings.push(format!("material '{}' has no GTA shader: exported as vehicle_mesh", mat.name));
                sname = "vehicle_mesh".into();
            }
            // [NOSPLASH]/[NOWATER]: Legacy ZModeler names the preset as the shader
            // (vehicle_nosplash/vehicle_nowater), Enhanced tags the material name; both are
            // vehicle_paint1 in bucket 4/5 with the matching .sps (yft::paint1_preset)
            let up = mat.name.to_ascii_uppercase();
            let mask = match sname.as_str() {
                // edited material: the preset is the editor's toggle, not the name tag
                _ if mat.shader_params.is_some() => crate::material::preset_of(mat).and_then(|p| crate::material::PRESETS.iter().find(|x| x.0 == p)).map(|x| x.1),
                "vehicle_nosplash" => Some(4u8),
                "vehicle_nowater" => Some(5u8),
                _ if up.contains("[NOSPLASH]") => Some(4),
                _ if up.contains("[NOWATER]") => Some(5),
                _ => None,
            };
            if mask.is_some() && (sname == "vehicle_nosplash" || sname == "vehicle_nowater") {
                sname = "vehicle_paint1".into();
            }
            let mask = match mask {
                Some(_) if sname != "vehicle_paint1" => {
                    self.rep.warnings.push(format!("material '{}': [NOSPLASH]/[NOWATER] only exists on vehicle_paint1 (vanilla), ignored on {sname}", mat.name));
                    None
                }
                m => m,
            };
            let tpl = match t.shader(&sname) {
                Some(x) => x,
                None => {
                    self.rep.warnings.push(format!("material '{}': shader '{sname}' not in the vanilla template table: exported as vehicle_mesh", mat.name));
                    sname = "vehicle_mesh".into();
                    t.shader("vehicle_mesh").expect("vehicle_mesh template")
                }
            };
            let b = mask.unwrap_or_else(|| bucket_for(&sname, tpl));
            entries.push((m, sname, tpl, b));
        }
        entries.sort_by_key(|(m, s, _, b)| (*b, if *b == 1 { alpha_rank(s) } else { 0 }, *m));
        let mut mat_to_shader: HashMap<usize, u16> = HashMap::new();
        let mut shaders: Vec<ShaderOut> = Vec::new();
        for (i, (m, sname, tpl, bucket)) in entries.iter().enumerate() {
            mat_to_shader.insert(*m, i as u16);
            let so = self.shader_out(*m, sname, tpl, *bucket);
            shaders.push(so);
        }
        // shader budget: merge identical shaders; only above MAX_SHADERS (46, proven in game by
        // the ZModeler reference car export; M1 wrote 56) merge ones that differ only in numeric
        // parameters, then ones sharing shader + bucket + diffuse texture, until within budget.
        let (shaders, entries, remap) = self.merge_shaders(shaders, entries, &fname);
        for v in mat_to_shader.values_mut() {
            *v = remap[*v as usize];
        }
        let used_tex: BTreeSet<String> = shaders.iter().flat_map(|so| so.textures.iter().flatten().cloned()).collect();
        let layouts: Vec<u32> = entries.iter().map(|e| e.2.layout_flags).collect();
        let shader_of = |m: usize| *mat_to_shader.get(&m).unwrap_or(&0);
        let layout_of = |s: u16| layouts.get(s as usize).copied().unwrap_or(0x40DF);
        let id_alphas: Vec<bool> = entries.iter().map(|e| crate::mesh::alpha_is_id(&e.1)).collect();
        let id_alpha = |s: u16| id_alphas.get(s as usize).copied().unwrap_or(false);
        // main model per slot
        let slot_names = ["High", "Med", "Low", "VLow"];
        let mut lods: [Option<Vec<GeoOut>>; 4] = Default::default();
        let mut stats = FileStats { file: format!("{fname}.yft"), ..Default::default() };
        let mut lod_flags = [0u8; 4];
        for (i, lv) in src.iter().enumerate() {
            let Some(lv) = lv else { continue };
            let ps: Vec<(&PartData, u8)> = parts
                .iter()
                .filter(|p| p.level == *lv && !self.is_wheel_child(p.bone))
                .map(|p| (&self.data[&(p.node, false)], p.bone as u8))
                .collect();
            let geoms = build_geometries(&ps, &shader_of, &layout_of, &id_alpha, !self.mod_part, self.opts.grouping);
            stats.slots.push(SlotStats {
                slot: slot_names[i],
                source_level: Some(*lv),
                geometries: geoms.len(),
                vertices: geoms.iter().map(|g| g.vertex_count).sum(),
                triangles: geoms.iter().map(|g| g.indices.len() / 3).sum(),
            });
            if !geoms.is_empty() {
                lod_flags[i] = 3;
                lods[i] = Some(geoms);
            }
        }
        // physics children: chassis box + wheel discs; wheel_lf child drawable carries the wheel
        let children = self.physics_children(&src, &shader_of, &layout_of, &id_alpha, &mut stats);
        stats.shaders = entries.iter().map(|e| e.1.clone()).collect();
        // archetype name = file name (vanilla police_hi -> "police_hi"; ZModeler "reference_hi")
        let fin = FragmentIn { name: fname.clone(), archetype: fname.clone(), rig: &self.rig, shaders, lods, lod_flags, children, joints: self.joints.clone(), glass_windows: !hi && !self.mod_part, skinned: !self.mod_part };
        let res = yft::emit(&fin);
        let y = Yft::from_resource(res)?;
        let bytes = match &self.lock {
            Some(info) => crate::lock::seal(&y, info)?,
            None => y.write()?,
        };
        // re-read check of the final file
        Yft::read(&bytes)?;
        stats.bytes = bytes.len();
        self.rep.files.push(stats);
        Ok((format!("{fname}.yft"), bytes, used_tex))
    }

    #[allow(clippy::type_complexity)]
    fn merge_shaders<'t>(
        &mut self,
        shaders: Vec<ShaderOut<'t>>,
        entries: Vec<(usize, String, &'t ShaderTemplate, u8)>,
        fname: &str,
    ) -> (Vec<ShaderOut<'t>>, Vec<(usize, String, &'t ShaderTemplate, u8)>, Vec<u16>) {
        let n = shaders.len();
        // matDiffuseColor (paint layer or literal tint) is part of every key: lossy
        // merges may drop numeric params, never turn a secondary-paint part into a primary one
        // (or a tinted glass into an untinted one).
        let key = |level: u8, i: usize| -> String {
            let s = &shaders[i];
            let e = &entries[i];
            let mdc = mat_diffuse_of(s);
            match level {
                0 => format!("{}|{}|{:?}|{:?}", e.1, e.3, s.textures, s.vectors),
                1 => format!("{}|{}|{:?}|{:?}", e.1, e.3, s.textures, mdc),
                _ => format!("{}|{}|{:?}|{:?}", e.1, e.3, s.textures.iter().flatten().next(), mdc),
            }
        };
        let mut rep: Vec<usize> = (0..n).collect(); // representative of each shader
        for level in 0..3u8 {
            let distinct = rep.iter().enumerate().filter(|(i, r)| *i == **r).count();
            if level > 0 && distinct <= MAX_SHADERS {
                break;
            }
            let mut first: HashMap<String, usize> = HashMap::new();
            for i in 0..n {
                if rep[i] != i {
                    continue;
                }
                let k = key(level, i);
                match first.get(&k) {
                    Some(&f) => {
                        for r in rep.iter_mut() {
                            if *r == i {
                                *r = f;
                            }
                        }
                    }
                    None => {
                        first.insert(k, i);
                    }
                }
            }
        }
        let keep: Vec<usize> = (0..n).filter(|&i| rep[i] == i).collect();
        let new_index: HashMap<usize, u16> = keep.iter().enumerate().map(|(k, &i)| (i, k as u16)).collect();
        let remap: Vec<u16> = (0..n).map(|i| new_index[&rep[i]]).collect();
        let merged = n - keep.len();
        if merged > 0 {
            self.rep.notes.push(format!("{fname}: {n} shaders merged to {} (budget {MAX_SHADERS}; vanilla max 37)", keep.len()));
        }
        if keep.len() > MAX_SHADERS {
            self.rep.warnings.push(format!("{fname}: {} shaders after merging, above the proven-safe {MAX_SHADERS}", keep.len()));
        } else if keep.len() > 37 {
            self.rep.notes.push(format!("{fname}: {} shaders: above the vanilla maximum 37, within the in-game-proven {MAX_SHADERS}", keep.len()));
        }
        let mut sh: Vec<Option<ShaderOut>> = shaders.into_iter().map(Some).collect();
        let mut en: Vec<Option<(usize, String, &ShaderTemplate, u8)>> = entries.into_iter().map(Some).collect();
        let shaders = keep.iter().map(|&i| sh[i].take().unwrap()).collect();
        let entries = keep.iter().map(|&i| en[i].take().unwrap()).collect();
        (shaders, entries, remap)
    }

    fn shader_out<'t>(&mut self, m: usize, sname: &str, tpl: &'t ShaderTemplate, bucket: u8) -> ShaderOut<'t> {
        let mat = &self.scene.materials[m];
        let mdc_hash = joaat("matDiffuseColor");
        let mut vectors = Vec::new();
        let mut textures = Vec::new();
        let mut used_params = BTreeSet::new();
        for p in &tpl.params {
            // edited material: the editor's block is authoritative, matched by hash
            let edited = mat.shader_params.as_ref().and_then(|ps| ps.iter().find(|q| joaat(&q.name) == p.hash)).map(|q| &q.value);
            match edited {
                Some(upfit_scene::ParamValue::Texture(t)) if p.data_type == 0 => {
                    textures.push(t.as_deref().filter(|n| !n.is_empty()).map(ytd::tex_name));
                    vectors.push(None);
                    continue;
                }
                Some(upfit_scene::ParamValue::Vectors(regs)) if p.data_type > 0 => {
                    let mut v = p.default.clone().unwrap_or_else(|| vec![[0.0; 4]; p.data_type as usize]);
                    for (k, r) in regs.iter().take(v.len()).enumerate() {
                        v[k] = *r;
                    }
                    if p.hash == mdc_hash {
                        let rec = MaterialColour { material: mat.name.clone(), shader: sname.to_string(), mat_diffuse_color: v[0], source: "Edited".into(), layer: paint::layer_of(v[0]).and_then(paint::layer_name) };
                        if !self.rep.materials.iter().any(|r| r.material == rec.material && r.shader == rec.shader) {
                            self.rep.materials.push(rec);
                        }
                    }
                    if let Some((k, _)) = mat.params.iter().find(|(k, _)| joaat(k) == p.hash) {
                        used_params.insert(k.to_ascii_lowercase());
                    }
                    vectors.push(Some(v));
                    textures.push(None);
                    continue;
                }
                _ => {}
            }
            if p.data_type == 0 {
                let from_mat = mat.textures.iter().find(|tr| samplers_for(tr.slot).iter().any(|s| joaat(s) == p.hash));
                let name = match from_mat {
                    Some(tr) => Some(ytd::tex_name(&tr.name)),
                    None => p.texture.clone().filter(|n| n.starts_with("vehicle_generic")),
                };
                textures.push(name);
                vectors.push(None);
            } else {
                let mut v = p.default.clone().unwrap_or_else(|| vec![[0.0; 4]; p.data_type as usize]);
                if p.hash == mdc_hash {
                    // paint layer / tint: ZModeler's rule (crate::paint)
                    let (c, src) = paint::mat_diffuse_color(sname, &mat.name, &mat.params, mat.base_color, v[0]);
                    v[0] = c;
                    if src == paint::Source::Param {
                        used_params.insert("matdiffusecolor".into());
                    }
                    let rec = MaterialColour { material: mat.name.clone(), shader: sname.to_string(), mat_diffuse_color: c, source: format!("{src:?}"), layer: paint::layer_of(c).and_then(paint::layer_name) };
                    if !self.rep.materials.iter().any(|r| r.material == rec.material && r.shader == rec.shader) {
                        self.rep.materials.push(rec);
                    }
                } else if let Some((k, val)) = mat.params.iter().find(|(k, _)| joaat(k) == p.hash) {
                    // ZModeler writes the given components and zero-fills the rest (author:
                    // matDiffuseColor2 "1.0, 1.0, 1.0" -> (1,1,1,0)); unparsable values keep the default
                    if let Some(f) = paint::parse_param(val) {
                        v[0] = f;
                    }
                    used_params.insert(k.to_ascii_lowercase());
                }
                vectors.push(Some(v));
                textures.push(None);
            }
        }
        for (k, _) in &mat.params {
            if !used_params.contains(&k.to_ascii_lowercase()) && !k.eq_ignore_ascii_case("crash") {
                let msg = format!("{sname}: z3d parameter '{k}' has no slot in the vanilla parameter set (ignored)");
                if !self.rep.notes.contains(&msg) {
                    self.rep.notes.push(msg);
                }
            }
        }
        ShaderOut { template: tpl, bucket, vectors, textures }
    }

    /// Meshes of a bone for its physics bound: `[COL]` meshes if any, else its render meshes at
    /// the highest-detail base level (L1, falling back to any level).
    fn bone_points(&self, bone: usize) -> Vec<Vec3> {
        let mut pts: Vec<Vec3> = Vec::new();
        for &n in &self.rig.bones[bone].collision_nodes {
            pts.extend(part_data(self.scene, n, Vec3::ZERO).pos);
        }
        if !pts.is_empty() {
            return pts;
        }
        let parts: Vec<_> = self.rig.parts.iter().filter(|p| p.bone == bone).collect();
        let level = self.eff[1].filter(|l| parts.iter().any(|p| p.level == *l)).or_else(|| parts.iter().map(|p| p.level).min());
        for p in parts.iter().filter(|p| Some(p.level) == level) {
            let child = self.is_wheel_child(p.bone);
            let d = &self.data[&(p.node, child)];
            let origin = if child { self.rig.bones[bone].world } else { Vec3::ZERO };
            pts.extend(d.pos.iter().map(|v| *v + origin));
        }
        pts
    }

    /// `[COL]` triangles of a bone (model space) with one material word per triangle: the
    /// ZModeler surface id of each polygon when the z3d has one, else the vanilla default for
    /// the part.
    fn col_input(&mut self, bone: usize) -> Option<ColInput> {
        let nodes = self.rig.bones[bone].collision_nodes.clone();
        let name = self.rig.bones[bone].name.clone();
        let def = collision::default_material(&name);
        let mut inp = ColInput::default();
        let (mut from_z, mut defaulted) = (0usize, 0usize);
        for n in nodes {
            let d = part_data(self.scene, n, Vec3::ZERO);
            if d.tris.is_empty() {
                continue;
            }
            let surf = self.scene.nodes[n]
                .props
                .iter()
                .find(|(k, _)| k == collision::COL_SURFACE_PROP)
                .and_then(|(_, v)| collision::decode_surface_runs(v))
                .filter(|s| s.len() == d.tris.len());
            let mats: Vec<u64> = (0..d.tris.len())
                .map(|i| match surf.as_ref().and_then(|s| collision::material_from_zm_surface(s[i])) {
                    Some(m) => {
                        from_z += 1;
                        m
                    }
                    None => {
                        defaulted += 1;
                        def
                    }
                })
                .collect();
            let tris: Vec<[u32; 3]> = d.tris.iter().map(|(t, _)| *t).collect();
            inp.push(&d.pos, &tris, &mats);
        }
        if inp.tris.is_empty() {
            return None;
        }
        if defaulted > 0 {
            self.rep.notes.push(format!("collision {name}: {defaulted} triangles without a z3d surface id -> vanilla default material {}", collision::material_id(def)));
        }
        let _ = from_z;
        Some(inp)
    }

    /// Geometry bound of a part from its `[COL]` meshes; without one, a 12-triangle box
    /// geometry around its render mesh (warning). None when the part has no mesh at all or
    /// the placeholder collision was requested.
    fn geometry_bound(&mut self, bone: usize) -> Option<BoundOut> {
        if self.opts.box_collision {
            return None;
        }
        let name = self.rig.bones[bone].name.clone();
        let origin = self.rig.bones[bone].world;
        let inp = match self.col_input(bone) {
            Some(i) => i,
            None => {
                let pts = self.bone_points(bone);
                if pts.is_empty() {
                    return None;
                }
                let (mn, mx) = pts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
                let mx = mx.max(mn + Vec3::splat(0.02));
                self.rep.warnings.push(format!("collision {name}: no [COL] mesh, box geometry from the render mesh AABB"));
                ColInput::aabb_box(mn, mx, collision::default_material(&name))
            }
        };
        match GeomBound::build(&inp, origin) {
            Ok(g) => {
                for n in &g.notes {
                    self.rep.notes.push(format!("collision {name}: {n}"));
                }
                Some(BoundOut::Geometry(std::sync::Arc::new(g)))
            }
            Err(e) => {
                self.rep.warnings.push(format!("collision {name}: {e}; box fallback"));
                None
            }
        }
    }

    /// `crJointData` record of a physics bone: its slide, else its rotation limit.
    /// Physics bones are written unrotated (below), so a slide along the part's own axis becomes
    /// one along the car axis it points at.
    fn joint_out(&mut self, b: usize) -> Option<JointOut> {
        let bone = &self.rig.bones[b];
        if let Some((l, off)) = bone.slide_unrotated() {
            if off > 5.0 {
                self.rep.warnings.push(format!("slide on {}: its axis points {off:.0} degrees away from the nearest car axis; it will slide straight along {}", bone.name, l.axis.letter()));
            }
            let (mn, mx) = l.metres();
            return Some(JointOut { bone: b, slide: true, min: Vec3::from(mn), max: Vec3::from(mx) });
        }
        let (mn, mx) = bone.joint().0?.radians();
        Some(JointOut { bone: b, slide: false, min: Vec3::from(mn), max: Vec3::from(mx) })
    }

    /// Plan the physics children (shared by both files): chassis box, one box per openable /
    /// breakable part from its mesh AABB, wheel discs, chassis_dummy box, windows under their
    /// doors; joint limits for doors/bonnet/boot (+ the vanilla LimitRotation bone flag).
    fn plan_physics(&mut self) {
        let aabb = |pts: &[Vec3]| pts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        // chassis box: [COL] meshes of chassis, else its render meshes, else everything
        let chassis = 0usize;
        let mut pts = self.bone_points(chassis);
        let mut how = if self.rig.bones[chassis].collision_nodes.is_empty() { "chassis render mesh AABB" } else { "chassis [COL] mesh AABB" };
        if pts.is_empty() {
            how = "whole model AABB";
            for d in self.data.values() {
                pts.extend(d.pos.iter().copied());
            }
        }
        let (mn, mx) = aabb(&pts);
        let half = ((mx - mn) * 0.5).max(Vec3::splat(0.05));
        let chassis_box = BoundOut::Box { center: (mn + mx) * 0.5, half };
        let zmass = |rig: &Rig, b: usize| rig.mass(b).map(|m| m * ZMOD_MASS_SCALE);
        let chassis_mass = zmass(&self.rig, chassis).unwrap_or(1500.0 * ZMOD_MASS_SCALE);
        let chassis_geom = self.geometry_bound(chassis);
        if chassis_geom.is_none() {
            self.rep.notes.push(format!("physics: chassis box from {how} ({:.2} x {:.2} x {:.2} m), mass {chassis_mass}", half.x * 2.0, half.y * 2.0, half.z * 2.0));
        }
        let mut phys = vec![PhysPart { bone: chassis, mass: chassis_mass, bound: chassis_geom.clone().unwrap_or_else(|| chassis_box.clone()), parent: None, material: 116, own_link: false, wheel_lf: false }];
        // wheel disc size from the wheel_lf mesh (highest-detail level) in bone space
        let wheel_lf = self.rig.find("wheel_lf");
        let (mut radius, mut hw) = (0.35f32, 0.12f32);
        let wheel_parts: Vec<_> = wheel_lf.map(|b| self.rig.parts.iter().filter(|p| p.bone == b && self.is_wheel_child(b)).cloned().collect()).unwrap_or_default();
        if let Some(p) = wheel_parts.iter().min_by_key(|p| p.level) {
            let (a, b) = aabb(&self.data[&(p.node, true)].pos);
            let s = b - a;
            radius = s.y.max(s.z) * 0.5;
            hw = s.x * 0.5;
        } else if wheel_lf.is_some() {
            self.rep.warnings.push("wheel_lf has no mesh: default disc r=0.35 w=0.24 and no wheel drawable".into());
        }
        let wheel_mass = wheel_lf.and_then(|b| zmass(&self.rig, b));
        let mut joints = Vec::new();
        let mut skipped = Vec::new();
        for &(name, def_mass, material, _parent, _vanilla_joint) in PARTS {
            let Some(b) = self.rig.find(name) else { continue };
            let (bound, mass) = if name.starts_with("wheel_") {
                (BoundOut::Disc { center: self.rig.bones[b].world, radius, half_width: hw }, zmass(&self.rig, b).or(wheel_mass).unwrap_or(def_mass))
            } else if name == "chassis_dummy" {
                // its own [COL] box when the rig has one (ZModeler reference car: 1.75 x 5.02 x 1.55 m),
                // else the chassis box
                // vanilla: always a Box (1542/1542), material 116
                let bound = if self.rig.bones[b].collision_nodes.is_empty() {
                    chassis_box.clone()
                } else {
                    let (mn, mx) = aabb(&self.bone_points(b));
                    BoundOut::Box { center: (mn + mx) * 0.5, half: ((mx - mn) * 0.5).max(Vec3::splat(0.02)) }
                };
                (bound, zmass(&self.rig, b).unwrap_or(chassis_mass))
            } else if name == "chassis_lowlod" {
                // vanilla (police: 2442.4 = chassis) and ZModeler both give chassis_lowlod a child
                // (a geometry bound in 1484/1484 vanilla files; chassis geometry without [COL])
                let pts = self.bone_points(b);
                let geom = if self.rig.bones[b].collision_nodes.is_empty() { chassis_geom.clone() } else { self.geometry_bound(b) };
                let bound = if let Some(g) = geom {
                    g
                } else if pts.is_empty() {
                    chassis_box.clone()
                } else {
                    let (mn, mx) = aabb(&pts);
                    BoundOut::Box { center: (mn + mx) * 0.5, half: ((mx - mn) * 0.5).max(Vec3::splat(0.02)) }
                };
                (bound, zmass(&self.rig, b).unwrap_or(chassis_mass))
            } else {
                let pts = self.bone_points(b);
                if pts.is_empty() {
                    skipped.push(name);
                    continue;
                }
                let bound = match self.geometry_bound(b) {
                    Some(g) => g,
                    None => {
                        let (mn, mx) = aabb(&pts);
                        BoundOut::Box { center: (mn + mx) * 0.5, half: ((mx - mn) * 0.5).max(Vec3::splat(0.02)) }
                    }
                };
                (bound, zmass(&self.rig, b).unwrap_or(def_mass))
            };
            let parent = None; // assigned from the bone hierarchy below
            // upfit.joint > ZModeler RotX/RotY/RotZ > vanilla default (doors/bonnet/boot)
            let joint = if name.starts_with("wheel_") || name.starts_with("chassis") { None } else { self.joint_out(b) };
            joints.extend(joint);
            phys.push(PhysPart { bone: b, mass, bound, parent, material, own_link: joint.is_some(), wheel_lf: Some(b) == wheel_lf });
        }
        // every other bone with a [COL] mesh gets a child too (ZModeler does this: the reference car's
        // misc_a/misc_b and the middle windows window_lm/window_rm)
        let planned: BTreeSet<usize> = phys.iter().map(|p| p.bone).collect();
        let mut extra = Vec::new();
        for b in 1..self.rig.bones.len() {
            if planned.contains(&b) || self.rig.bones[b].collision_nodes.is_empty() || self.rig.bones[b].child_drawable {
                continue;
            }
            let pts = self.bone_points(b);
            if pts.is_empty() {
                continue;
            }
            let (mn, mx) = aabb(&pts);
            let name = self.rig.bones[b].name.clone();
            let material = if name.starts_with("window_") { 120 } else { 116 };
            let mass = zmass(&self.rig, b).unwrap_or(1.0);
            extra.push(name);
            let bound = self.geometry_bound(b).unwrap_or(BoundOut::Box { center: (mn + mx) * 0.5, half: ((mx - mn) * 0.5).max(Vec3::splat(0.02)) });
            // a joint set on any other part (Rig panel / ZModeler options) makes it swing too
            let joint = self.joint_out(b);
            joints.extend(joint);
            phys.push(PhysPart { bone: b, mass, bound, parent: None, material, own_link: joint.is_some(), wheel_lf: false });
        }
        // explicit joints on bones without a physics child: vanilla writes such records too
        // (42 of 5,826, turrets/gear); the Rig panel warns that the part cannot move
        let with_joint: BTreeSet<usize> = joints.iter().map(|j| j.bone).collect();
        let planned2: BTreeSet<usize> = phys.iter().map(|p| p.bone).collect();
        for b in 1..self.rig.bones.len() {
            if with_joint.contains(&b) || planned2.contains(&b) {
                continue;
            }
            if let (Some(l), crate::rig::JointSource::Prop | crate::rig::JointSource::ZModeler) = self.rig.bones[b].joint() {
                let (jmn, jmx) = l.radians();
                joints.push(JointOut { bone: b, slide: false, min: Vec3::from(jmn), max: Vec3::from(jmx) });
                self.rep.warnings.push(format!("joint on {}: no physics child, the part cannot swing", self.rig.bones[b].name));
            } else if self.rig.bones[b].slide().is_some() {
                // vanilla: every sliding bone has a physics child (54/54)
                self.rep.warnings.push(format!("slide on {}: no physics child (give the part a [COL] mesh), the slide was left out", self.rig.bones[b].name));
            }
        }
        // corpus rule (665/665 base files): records in bone-index order; LimitRotation (0x8) is
        // set exactly on the bones with a record (5,826/5,826, no 0x8 bone without one)
        joints.sort_by_key(|j| j.bone);
        for j in &joints {
            let f = &mut self.rig.bones[j.bone].flags;
            // sliding: TransX/Y/Z + LimitTranslation 0x80, no LimitRotation (54/54, and 0x80 on no
            // other bone of the corpus)
            *f = if j.slide { (*f & !0x8) | upfit_scene::joint::SLIDE_BONE_FLAGS } else { *f | 0x8 };
        }
        if !extra.is_empty() {
            self.rep.notes.push(format!("physics: extra children for [COL] bones: {}", extra.join(", ")));
        }
        // group parent = nearest ancestor bone that is itself a root-level part (not chassis):
        // windows under their doors (vanilla), windscreen_r under boot when the rig says so
        // (ZModeler reference car: the tailgate glass hangs off the boot)
        let idx_of: HashMap<usize, usize> = phys.iter().enumerate().map(|(i, p)| (p.bone, i)).collect();
        let mut parents = vec![None; phys.len()];
        for (i, p) in phys.iter().enumerate().skip(1) {
            // vanilla default (window -> its door) when the rig hierarchy says nothing
            let name = self.rig.bones[p.bone].name.as_str();
            if let Some(pn) = PARTS.iter().find(|x| x.0 == name).and_then(|x| x.3) {
                parents[i] = phys.iter().position(|q| self.rig.bones[q.bone].name == pn);
            }
            let mut a = self.rig.bones[p.bone].parent;
            while let Some(ab) = a {
                if ab == chassis {
                    break;
                }
                if let Some(&j) = idx_of.get(&ab) {
                    parents[i] = Some(j);
                    break;
                }
                a = self.rig.bones[ab].parent;
            }
        }
        // keep one nesting level: a parent that is itself nested hands its children to its own parent
        for i in 0..phys.len() {
            while let Some(j) = parents[i] {
                match parents[j] {
                    Some(k) => parents[i] = Some(k),
                    None => break,
                }
            }
        }
        for (i, p) in phys.iter_mut().enumerate() {
            p.parent = parents[i];
        }
        // bones carrying physics parts or child drawables keep an axis-aligned frame (their
        // bounds/drawables are built in model axes); other bones keep the source orientation
        let mut reset = Vec::new();
        let phys_bones: BTreeSet<usize> = phys.iter().map(|p| p.bone).collect();
        for b in 0..self.rig.bones.len() {
            let bone = &mut self.rig.bones[b];
            if (phys_bones.contains(&b) || bone.child_drawable) && bone.rot != glam::Quat::IDENTITY {
                bone.rot = glam::Quat::IDENTITY;
                reset.push(bone.name.clone());
            }
        }
        if !reset.is_empty() {
            self.rep.notes.push(format!("bone orientation reset to identity (physics part / child drawable): {}", reset.join(", ")));
        }
        let oriented: Vec<String> = self.rig.bones.iter().filter(|b| b.rot != glam::Quat::IDENTITY).map(|b| b.name.clone()).collect();
        if !oriented.is_empty() {
            self.rep.notes.push(format!("bones with source orientation: {}", oriented.join(", ")));
        }
        // vanilla group order: every root-level group first, then nested groups (windows) sorted
        // by parent, so each group's child groups are contiguous
        let mut order: Vec<usize> = (0..phys.len()).filter(|&i| i == 0 || phys[i].parent.is_none()).collect();
        let mut nested: Vec<usize> = (0..phys.len()).filter(|&i| i != 0 && phys[i].parent.is_some()).collect();
        nested.sort_by_key(|&i| phys[i].parent);
        order.extend(nested);
        let new_of = |old: usize| order.iter().position(|&o| o == old);
        let ordered: Vec<PhysPart> = order
            .iter()
            .map(|&o| {
                let mut p = phys[o].clone();
                p.parent = p.parent.and_then(new_of);
                p
            })
            .collect();
        if !skipped.is_empty() {
            self.rep.notes.push(format!("physics: no mesh, no child for {}", skipped.join(", ")));
        }
        self.rep.notes.push(format!(
            "physics: {} children ({}), {} joint limits",
            ordered.len(),
            ordered.iter().map(|p| self.rig.bones[p.bone].name.as_str()).collect::<Vec<_>>().join(", "),
            joints.len()
        ));
        self.rep.collision = ordered
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match &p.bound {
                BoundOut::Geometry(g) => Some(CollisionSummary {
                    part: self.rig.bones[p.bone].name.clone(),
                    child: i,
                    bvh: g.is_bvh(),
                    origin: g.origin.to_array(),
                    margin: g.margin,
                    shrink: g.shrink,
                    volume: g.volume,
                    materials: g.materials.clone(),
                    verts_q: g.verts_q.clone(),
                    shrunk_q: g.shrunk_q.clone(),
                    tris: g.tris.clone(),
                    edges: g.edges.clone(),
                    tri_mat: g.tri_mat.clone(),
                    octant_counts: g.octants.as_ref().map(|o| std::array::from_fn(|k| o[k].len() as u32)),
                }),
                _ => None,
            })
            .collect();
        self.phys = ordered;
        self.joints = joints;
    }

    fn physics_children(&mut self, src: &[Option<u8>], shader_of: &dyn Fn(usize) -> u16, layout_of: &dyn Fn(u16) -> u32, id_alpha: &dyn Fn(u16) -> bool, stats: &mut FileStats) -> Vec<ChildOut> {
        let mut out = Vec::new();
        for p in self.phys.clone() {
            let mut drawable: [Option<Vec<GeoOut>>; 4] = Default::default();
            if p.wheel_lf {
                // child drawable slots High/Med/Low (vanilla wheel: no VLow)
                let wheel_parts: Vec<_> = self.rig.parts.iter().filter(|q| q.bone == p.bone && self.is_wheel_child(p.bone)).cloned().collect();
                for (i, lv) in src.iter().take(3).enumerate() {
                    let Some(lv) = lv else { continue };
                    let ps: Vec<(&PartData, u8)> = wheel_parts.iter().filter(|q| q.level == *lv).map(|q| (&self.data[&(q.node, true)], 0u8)).collect();
                    if ps.is_empty() {
                        continue;
                    }
                    let g = build_geometries(&ps, shader_of, layout_of, id_alpha, false, Grouping::PerShader);
                    stats.wheel_child_geometries += g.len();
                    drawable[i] = Some(g);
                }
            }
            let name = &self.rig.bones[p.bone].name;
            stats.physics_children.push(match &p.bound {
                BoundOut::Box { half, .. } => format!("{name} (box {:.2}x{:.2}x{:.2})", half.x * 2.0, half.y * 2.0, half.z * 2.0),
                BoundOut::Disc { radius, half_width, .. } => format!("{name} (disc r={radius:.3} w={:.3})", half_width * 2.0),
                BoundOut::Geometry(g) => format!(
                    "{name} ({} {}v {}t mats {:?} margin {} shrink {})",
                    if g.is_bvh() { "bvh" } else { "geometry" },
                    g.verts.len(),
                    g.tris.len(),
                    g.material_ids(),
                    g.margin,
                    g.shrink
                ),
            });
            out.push(ChildOut { bone: p.bone, mass: p.mass, bound: p.bound.clone(), drawable, parent: p.parent, material: p.material, own_link: p.own_link });
        }
        out
    }
}
