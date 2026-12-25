//! Structural validator for vehicle `.yft` files: rules measured on the
//! game's files, checked on a parsed [`Yft`].
//!
//! Used by the exporter tests, `upfit-cli validate` and the app's Preflight panel. Each finding
//! names the rule it checks. Rule families:
//! * `R1`..`R15`, "bone tags", "physics", ... - structural rules (this file);
//! * `19/R1`..`19/R14` - shader/material rules against the embedded vanilla catalogue
//!   ([`catalog`], generated from `docs/dev/reports/raw/shader_catalog.json`; [`shaders`]);
//! * `12/...` envelope and `14/...` rig rules ([`envelope`]);
//! * `26/G1`..`26/G4` - breakable-glass (`VehicleGlassWindows`) rules ([`glass`]);
//! * "shader param reserve" / "drawable regions" / "models block size" - layout rules.

pub mod catalog;
pub mod envelope;
pub mod glass;
pub mod joints;
pub mod rig;
pub mod shaders;

pub use shaders::TexContext;

use serde::Serialize;

use crate::bounds::BoundKind;
use crate::common::joaat;
use crate::drawable::{DrawableBase, Model};
use crate::Yft;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Severity {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub severity: Severity,
    pub rule: &'static str,
    pub message: String,
    /// What the finding is about (for click-to-select in the app).
    pub target: Target,
}

/// The object a finding refers to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Target {
    /// The file as a whole.
    File,
    /// Shader `i` of the main drawable's shader group (= one exported material).
    Shader(usize),
    /// Main-drawable geometry: LOD slot, model, geometry index, shader index.
    Geometry { lod: u8, model: usize, geom: usize, shader: usize },
    /// Skeleton bone by name.
    Bone(String),
    /// Texture by name.
    Texture(String),
}

/// Which vehicle file this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YftKind {
    /// `<name>.yft`: High/Med/Low/VLow.
    Base,
    /// `<name>_hi.yft`: High only.
    Hi,
}

impl YftKind {
    pub fn from_file_name(n: &str) -> YftKind {
        if n.to_ascii_lowercase().ends_with("_hi.yft") {
            YftKind::Hi
        } else {
            YftKind::Base
        }
    }
}

const SEM_BW: u32 = 0x2;
const SEM_BI: u32 = 0x4;

/// (shader name, required semantic mask, render bucket), from the police cars.
const SHADER_RULES: &[(&str, u32, u8)] = &[
    ("vehicle_badges", 0x405F, 1),
    ("vehicle_dash_emissive", 0x5F, 1),
    ("vehicle_dash_emissive_opaque", 0x5F, 0),
    ("vehicle_detail2", 0xDF, 0),
    ("vehicle_interior2", 0x5F, 0),
    ("vehicle_licenseplate", 0x40DF, 0),
    ("vehicle_lightsemissive", 0xDF, 1),
    ("vehicle_mesh", 0x40DF, 0),
    ("vehicle_paint1", 0xDF, 0),
    ("vehicle_paint3", 0xDF, 0),
    ("vehicle_shuts", 0x405F, 0),
    ("vehicle_tire", 0x40DF, 0),
    ("vehicle_vehglass", 0x1DF, 1),
    ("vehicle_vehglass_inner", 0xDF, 1),
];

/// Bones present in vanilla police that a car normally has (rule 13: warn only).
const EXPECTED_BONES: &[&str] = &[
    "chassis", "bodyshell", "bonnet", "boot", "door_dside_f", "door_pside_f", "wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr",
    "headlight_l", "headlight_r", "taillight_l", "taillight_r", "brakelight_l", "brakelight_r", "windscreen", "seat_dside_f",
    "steeringwheel", "engine", "exhaust", "chassis_dummy",
];

/// Vanilla bone tag of a non-root bone name (matches every vanilla bone, see corpus_stats).
pub fn bone_tag(name: &str) -> u16 {
    let mut h: u32 = 0;
    for c in name.to_ascii_uppercase().bytes() {
        h = (h << 4).wrapping_add(c as u32);
        let g = h & 0xF000_0000;
        if g != 0 {
            h ^= g >> 24;
        }
        h &= !g;
    }
    ((h % 0xFE8F) + 0x170) as u16
}

struct V {
    out: Vec<Finding>,
}

impl V {
    fn f(&mut self, severity: Severity, rule: &'static str, message: String) {
        self.out.push(Finding { severity, rule, message, target: Target::File });
    }
    fn ft(&mut self, severity: Severity, rule: &'static str, message: String, target: Target) {
        self.out.push(Finding { severity, rule, message, target });
    }
}

/// Validate a vehicle fragment (structure, shader rules, envelope and rig rules).
/// Texture names are only checked against the shared vanilla dictionaries; use
/// [`validate_yft_with`] / [`validate_package`] to also resolve the vehicle's own `.ytd`.
pub fn validate_yft(y: &Yft, kind: YftKind) -> Vec<Finding> {
    validate_yft_with(y, kind, None, None)
}

/// [`validate_yft`] with the file stem (`police`, `police_hi`) and the texture context for R9.
pub fn validate_yft_with(y: &Yft, kind: YftKind, stem: Option<&str>, tex: Option<&TexContext>) -> Vec<Finding> {
    let mut v = V { out: Vec::new() };
    // 6 vanilla placeholder fragments have an unskinned `stub` root: not drivable vehicles.
    if let Some(fd) = y.fragment.drawable.as_ref() {
        if fd.base.bones().first().is_some_and(|b| b.name == "stub") {
            v.f(Severity::Info, "placeholder", "skeleton root is 'stub': placeholder fragment, not a drivable vehicle - vehicle rules skipped".into());
            return v.out;
        }
    }
    let mut out = validate_core(y, kind);
    v.out.append(&mut out);
    if let Some(fd) = y.fragment.drawable.as_ref() {
        let d = &fd.base;
        let emb = d.shader_group.as_ref().is_some_and(|s| s.texture_dictionary.as_ref().is_some_and(|t| !t.textures.is_empty()));
        shaders::check_shaders(&mut v, d.shaders(), emb, tex);
        shaders::check_geometries(&mut v, d, kind);
    }
    envelope::check_envelope(&mut v, y);
    envelope::check_rig(&mut v, y, stem);
    joints::check_joints(&mut v, y);
    rig::check(&mut v, y);
    glass::check_glass(&mut v, y, kind);
    v.out
}

fn validate_core(y: &Yft, kind: YftKind) -> Vec<Finding> {
    let mut v = V { out: Vec::new() };
    let Some(fd) = y.fragment.drawable.as_ref() else {
        v.f(Severity::Error, "drawable", "fragment has no main drawable".into());
        return v.out;
    };
    let d = &fd.base;
    let nb = d.bones().len();
    let shaders = d.shaders();
    let names: Vec<Option<&str>> = shaders
        .iter()
        .map(|s| SHADER_RULES.iter().find(|r| joaat(r.0) == s.name_hash).map(|r| r.0))
        .collect();

    // rule 3: buckets
    for (i, s) in shaders.iter().enumerate() {
        // Bucket 1 (alpha) membership is the verified rule; opaque shaders vary in vanilla
        // (vehicle_paint1 uses 0, 4 and 5 across the 1548 files) so only "1 vs not 1" is checked.
        if let Some(r) = SHADER_RULES.iter().find(|r| joaat(r.0) == s.name_hash) {
            if (s.render_bucket == 1) != (r.2 == 1) {
                v.f(Severity::Error, "R3 render bucket", format!("shader {i} {}: bucket {} (rule: {})", r.0, s.render_bucket, r.2));
            }
        }
    }
    // rule 6 / 11 / 10: LOD population, flags, distances
    let want_flags: [u8; 4] = if kind == YftKind::Hi { [3, 0, 0, 0] } else { [3, 3, 3, 3] };
    for i in 0..4 {
        let pop = !d.lod_models(i).is_empty();
        let should = want_flags[i] != 0;
        if pop != should {
            let sev = if kind == YftKind::Hi && pop { Severity::Error } else { Severity::Warn };
            v.f(sev, "R6 LOD slots", format!("LOD slot {i}: populated={pop}, expected {should} for {kind:?}"));
        }
        if pop {
            if d.lod_flags(i) != want_flags[i] {
                // vanilla: 440 slots in 234 files differ from police's 3 -> convention only
                v.f(Severity::Info, "R11 LOD flags", format!("LOD slot {i}: flags {} (vanilla {})", d.lod_flags(i), want_flags[i]));
            }
            if d.lod_dist[i] != 9998.0 {
                // vanilla: 353 slots differ (real distances live in vehicles.meta)
                v.f(Severity::Info, "R10 LodDist", format!("LOD slot {i}: LodDist {} (vanilla 9998)", d.lod_dist[i]));
            }
        }
    }
    // rules 1/2/5/7/8/9 per model
    for i in 0..4 {
        let ms = d.lod_models(i);
        if ms.len() > 1 {
            v.f(Severity::Error, "R5 one model per LOD", format!("LOD slot {i}: {} models", ms.len()));
        }
        for m in ms {
            check_model(&mut v, m, &format!("main LOD{i}"), shaders.len(), &names, Some(nb));
        }
    }
    // models-blocks-size word (+0x9A): vanilla == rule for 43,294/43,294 drawables.
    // 0 (ZModeler) is accepted; a non-zero value below the rule under-sizes the engine's copy.
    let mbs = |v: &mut V, b: &crate::drawable::DrawableBase, at: &str| {
        let want = b.models_blocks_size_rule();
        let have = b.models_blocks_size as u32 * 16;
        if have != 0 && have != want && want != 0 {
            let sev = if have < want { Severity::Error } else { Severity::Warn };
            v.f(sev, "models block size", format!("{at}: +0x9A = {have} bytes, vanilla rule {want}"));
        }
    };
    mbs(&mut v, d, "main drawable");
    // child drawables (wheels): unskinned models, shader indices into the main group
    if let Some(pg) = &y.fragment.physics {
        for (li, l) in pg.lods.iter().enumerate() {
            let Some(l) = l else { continue };
            for (ci, c) in l.children.iter().enumerate() {
                if let Some(cd) = &c.drawable1 {
                    mbs(&mut v, &cd.base, &format!("phys LOD{} child {ci} drawable", li + 1));
                    for i in 0..4 {
                        for m in cd.base.lod_models(i) {
                            check_model(&mut v, m, &format!("phys LOD{} child {ci} LOD{i}", li + 1), shaders.len(), &names, None);
                        }
                    }
                }
            }
        }
    }
    // layout: the engine fills a zeroed reserve behind every shader-parameter
    // block when the drawable is instantiated. Anything packed there is overwritten: in the
    // crashing reference car _hi it was the High model's geometry-pointer array (moving only that array
    // out flipped CRASHED -> ALIVE in game). Reserve free in 25,073/25,073
    // vanilla shaders and in the author's ZModeler export. Region contiguity (models block,
    // shader-group block) is vanilla/CodeWalker shape but ZModeler scatters it and works: Warn.
    match crate::graph::region_violations(&y.resource) {
        Ok(found) => {
            for m in found {
                if m.contains("reserve") {
                    v.f(Severity::Error, "shader param reserve", m);
                } else {
                    v.f(Severity::Warn, "drawable regions", m);
                }
            }
        }
        Err(e) => v.f(Severity::Warn, "drawable regions", format!("layout not checked: {e}")),
    }
    // rule 12: skeleton
    let bones = d.bones();
    if bones.is_empty() {
        v.f(Severity::Error, "R12 skeleton", "no skeleton".into());
    }
    let mut tags = std::collections::HashMap::new();
    for (i, b) in bones.iter().enumerate() {
        if b.index as usize != i {
            v.f(Severity::Error, "R12 skeleton", format!("bone {i} {} has index {}", b.name, b.index));
        }
        if i == 0 {
            if b.name != "chassis" || b.tag != 0 || b.parent != -1 {
                v.f(Severity::Error, "R12 skeleton", format!("root is '{}' tag {} parent {} (expected chassis, 0, -1)", b.name, b.tag, b.parent));
            }
        } else {
            if b.parent < 0 || b.parent as usize >= i {
                v.f(Severity::Error, "R12 skeleton", format!("bone {i} {}: parent {} not < index", b.name, b.parent));
            }
            if b.tag != bone_tag(&b.name) {
                // 23,874/23,874 vanilla non-root bones; the game resolves bones by this hash
                v.ft(Severity::Error, "14/bone tag hash", format!("bone {} tag {} != ElfHash rule {} (the game looks bones up by name hash)", b.name, b.tag, bone_tag(&b.name)), Target::Bone(b.name.clone()));
            }
        }
        if let Some(prev) = tags.insert(b.tag, b.name.clone()) {
            v.f(Severity::Error, "bone tags", format!("tag {} shared by {} and {}", b.tag, prev, b.name));
        }
        if d.skeleton.as_ref().and_then(|s| s.bone_by_tag(b.tag as u32)) != Some(i as u32) {
            v.f(Severity::Error, "bone tags", format!("tag table does not resolve {} ({}) to bone {i}", b.name, b.tag));
        }
    }
    // bone count: see `envelope::check_rig` (14/bone count, limit 128)
    // rule 13 (warn), rule 14 (sirens)
    let missing: Vec<&str> = EXPECTED_BONES.iter().filter(|n| !bones.iter().any(|b| b.name == **n)).copied().collect();
    if !missing.is_empty() {
        v.f(Severity::Info, "R13 usual car bones", format!("absent: {}", missing.join(", ")));
    }
    let mut sirens: Vec<u32> = bones.iter().filter_map(|b| b.name.strip_prefix("siren")?.parse().ok()).collect();
    sirens.sort();
    if let Some(&mx) = sirens.last() {
        if mx > 20 {
            v.f(Severity::Warn, "R14 sirens", format!("siren{mx} > siren20 (needs a limit adjuster)"));
        }
        if sirens != (1..=sirens.len() as u32).collect::<Vec<_>>() {
            // vanilla: 66 files (buzzard2, duster, ...) number sirens sparsely
            v.f(Severity::Info, "R14 sirens", format!("siren bones not contiguous: {sirens:?}"));
        }
    }
    // physics structure
    match y.fragment.physics.as_ref().and_then(|p| p.lods[0].as_ref()) {
        None => v.f(Severity::Error, "physics", "no physics LOD1".into()),
        Some(l) => {
            if l.groups.len() != l.children.len() && l.children.is_empty() {
                v.f(Severity::Error, "physics", "no physics children".into());
            }
            for c in &l.children {
                if !bones.iter().any(|b| b.tag == c.bone_tag) {
                    v.f(Severity::Error, "physics", format!("child bone tag {} not in skeleton", c.bone_tag));
                }
                if c.group_index as usize >= l.groups.len() {
                    v.f(Severity::Error, "physics", format!("child group index {} >= {}", c.group_index, l.groups.len()));
                }
            }
            match l.bound.as_ref().map(|b| &b.kind) {
                Some(BoundKind::Composite { children, bvh }) => {
                    if children.len() != l.children.len() {
                        // vanilla cloth vehicles (barracks, dune, marquis) carry one extra bound
                        v.f(Severity::Info, "physics", format!("composite has {} children, physics LOD {}", children.len(), l.children.len()));
                    }
                    if bvh.is_none() {
                        v.f(Severity::Warn, "physics", "composite without BVH (every vanilla vehicle has one)".into());
                    }
                }
                _ => v.f(Severity::Error, "physics", "physics LOD1 bound is not a composite".into()),
            }
            if l.archetype1.is_none() {
                v.f(Severity::Error, "physics", "no archetype".into());
            }
            v.f(Severity::Info, "physics", format!("{} groups: {}", l.groups.len(), l.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
    // rule 15: windows -> the rules in `glass::check_glass`
    winding(&mut v, d);
    v.out
}

fn check_model(v: &mut V, m: &Model, at: &str, nshaders: usize, names: &[Option<&str>], skinned_bones: Option<usize>) {
    let mut last = 0u16;
    if let Some(nb) = skinned_bones {
        if m.has_skin() != 1 || m.bone_index() != 0 || m.matrix_count() as usize != nb {
            v.f(
                Severity::Error,
                "R5 skinned model",
                format!("{at}: has_skin {} bone_index {} matrix_count {} (bones {nb})", m.has_skin(), m.bone_index(), m.matrix_count()),
            );
        }
    }
    for (gi, g) in m.geometries.iter().enumerate() {
        let si = g.shader_index;
        if si as usize >= nshaders {
            v.f(Severity::Error, "R1 shader index", format!("{at} geometry {gi}: shader index {si} >= {nshaders}"));
            continue;
        }
        if si < last {
            // vanilla: 204 out-of-order geometries in 124 files
            v.f(Severity::Info, "R2 sorted by shader", format!("{at} geometry {gi}: shader {si} after {last}"));
        }
        last = si;
        let Some(vb) = &g.vertex_buffer else {
            v.f(Severity::Error, "geometry", format!("{at} geometry {gi}: no vertex buffer"));
            continue;
        };
        let flags = vb.decl.flags;
        if vb.decl.type_name() != "GTAV1" {
            v.f(Severity::Warn, "R7 layout", format!("{at} geometry {gi}: declaration {}", vb.decl.type_name()));
        }
        if vb.decl.computed_stride() != vb.stride as usize {
            v.f(Severity::Error, "geometry", format!("{at} geometry {gi}: stride {} != layout {}", vb.stride, vb.decl.computed_stride()));
        }
        if let Some(name) = names[si as usize] {
            let mut req = SHADER_RULES.iter().find(|r| r.0 == name).map(|r| r.1).unwrap_or(0);
            if skinned_bones.is_none() {
                req &= !(SEM_BW | SEM_BI);
            }
            if flags & req != req {
                v.f(Severity::Error, "R7 layout", format!("{at} geometry {gi} ({name}): layout {flags:#x} lacks {:#x}", req & !flags));
            }
        }
        if let Some(nb) = skinned_bones {
            if flags & (SEM_BW | SEM_BI) != (SEM_BW | SEM_BI) {
                v.f(Severity::Error, "R8 skinned vertices", format!("{at} geometry {gi}: no blend weights/indices"));
            }
            if g.bone_ids.len() != nb {
                v.f(Severity::Error, "R5 bone palette", format!("{at} geometry {gi}: palette {} != bones {nb}", g.bone_ids.len()));
            }
            if let Some(bi) = vb.read_bytes4(2) {
                if bi.iter().any(|x| x.iter().any(|&b| b as usize >= nb.max(1))) {
                    v.f(Severity::Error, "R8 skinned vertices", format!("{at} geometry {gi}: blend index >= bone count"));
                }
            }
        }
        let nv = vb.vertex_count as usize;
        if nv > 65535 {
            v.f(Severity::Error, "R9 16-bit indices", format!("{at} geometry {gi}: {nv} vertices"));
        }
        if let Some(ib) = &g.index_buffer {
            if ib.indices.iter().any(|&i| i as usize >= nv) {
                v.f(Severity::Error, "R9 16-bit indices", format!("{at} geometry {gi}: index out of range"));
            }
            if ib.indices.len() % 3 != 0 {
                v.f(Severity::Error, "geometry", format!("{at} geometry {gi}: index count {} not a triangle list", ib.indices.len()));
            }
        }
        // positions inside the stored AABB, unit normals
        if let (Some(bb), Some(pos)) = (g.aabb, vb.read_attribute(0)) {
            let eps = 1e-3;
            if pos.iter().any(|p| (0..3).any(|k| p[k] < bb[0][k] - eps || p[k] > bb[1][k] + eps)) {
                v.f(Severity::Error, "geometry", format!("{at} geometry {gi}: vertex outside its AABB"));
            }
        }
        if let Some(n) = vb.read_attribute(3) {
            if n.iter().any(|x| ((x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt() - 1.0).abs() > 0.02) {
                // vanilla: 901 geometries in 619 files carry some non-unit normals
                v.f(Severity::Info, "geometry", format!("{at} geometry {gi}: non-unit normals"));
            }
        }
    }
}

/// Share of triangles whose geometric normal (right-hand rule on the stored order) agrees with
/// the averaged vertex normal - vanilla police scores 1.000 (base) and 0.999 (_hi) (`winding_share`).
pub fn winding_share(d: &DrawableBase) -> Option<f32> {
    let (mut agree, mut total) = (0usize, 0usize);
    for m in d.lod_models(0) {
        for g in &m.geometries {
            let (Some(vb), Some(ib)) = (&g.vertex_buffer, &g.index_buffer) else { continue };
            let (Some(p), Some(n)) = (vb.read_attribute(0), vb.read_attribute(3)) else { continue };
            for t in ib.indices.chunks_exact(3) {
                let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
                // an index past the vertices is reported by R9; such a triangle has no winding
                let top = a.max(b).max(c);
                if top >= p.len() || top >= n.len() {
                    continue;
                }
                let e1 = [p[b][0] - p[a][0], p[b][1] - p[a][1], p[b][2] - p[a][2]];
                let e2 = [p[c][0] - p[a][0], p[c][1] - p[a][1], p[c][2] - p[a][2]];
                let fnm = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                let vn = [0, 1, 2].map(|k| n[a][k] + n[b][k] + n[c][k]);
                let dot = fnm[0] * vn[0] + fnm[1] * vn[1] + fnm[2] * vn[2];
                if dot != 0.0 {
                    total += 1;
                    agree += (dot > 0.0) as usize;
                }
            }
        }
    }
    (total > 0).then(|| agree as f32 / total as f32)
}

fn winding(v: &mut V, d: &DrawableBase) {
    if let Some(s) = winding_share(d) {
        let sev = if s < 0.5 { Severity::Error } else { Severity::Info };
        v.f(sev, "winding", format!("{:.1} % of High-LOD triangles face along their vertex normals (vanilla police: 100 % / 99.9 % hi)", s * 100.0));
    }
}

/// Count findings by severity: (errors, warnings, infos).
pub fn summary(f: &[Finding]) -> (usize, usize, usize) {
    (
        f.iter().filter(|x| x.severity == Severity::Error).count(),
        f.iter().filter(|x| x.severity == Severity::Warn).count(),
        f.iter().filter(|x| x.severity == Severity::Info).count(),
    )
}

/// Findings for one file of a package.
#[derive(Clone, Debug, Serialize)]
pub struct FileReport {
    pub file: String,
    pub findings: Vec<Finding>,
}

impl FileReport {
    pub fn counts(&self) -> (usize, usize, usize) {
        summary(&self.findings)
    }
}

fn base_stem(file: &str) -> (String, bool) {
    let n = file.rsplit(['/', '\\']).next().unwrap_or(file).to_ascii_lowercase();
    let n = n.trim_end_matches(".yft").trim_end_matches(".ytd").to_string();
    if let Some(s) = n.strip_suffix("_hi") {
        (s.to_string(), true)
    } else if let Some(s) = n.strip_suffix("+hi") {
        (s.to_string(), true)
    } else {
        (n, false)
    }
}

/// Validate an export package held in memory: every `.yft` (with its own `<name>.ytd` /
/// `<name>+hi.ytd` from the same set for texture resolution, rule 19/R9) and every `.ytd`.
/// This is what the app's Preflight panel and the future Export gate run.
pub fn validate_package(files: &[(String, Vec<u8>)]) -> Vec<FileReport> {
    let mut ytds: Vec<(String, bool, crate::Ytd)> = Vec::new();
    let mut out = Vec::new();
    for (name, bytes) in files.iter().filter(|f| f.0.to_ascii_lowercase().ends_with(".ytd")) {
        let (stem, hi) = base_stem(name);
        // a .ytd with a .yft of the same stem is the vehicle's own dictionary; others are shared
        let vehicle = files.iter().any(|f| f.0.to_ascii_lowercase().ends_with(".yft") && base_stem(&f.0).0 == stem);
        match crate::Ytd::read(bytes) {
            Ok(y) => {
                out.push(FileReport { file: name.clone(), findings: envelope::check_ytd(&y, hi, vehicle) });
                ytds.push((stem, hi, y));
            }
            Err(e) => out.push(FileReport {
                file: name.clone(),
                findings: vec![Finding { severity: Severity::Error, rule: "parse", message: format!("not a readable .ytd: {e}"), target: Target::File }],
            }),
        }
    }
    for (name, bytes) in files.iter().filter(|f| f.0.to_ascii_lowercase().ends_with(".yft")) {
        let (stem, hi) = base_stem(name);
        let mut tex = TexContext::default();
        for (s, h, y) in &ytds {
            if *s == stem && (!*h || hi) {
                tex.have_own = true;
                tex.own.extend(y.dictionary.textures.iter().map(|t| t.name().to_ascii_lowercase()));
            }
        }
        let findings = match Yft::read(bytes) {
            Ok(y) => {
                let file_stem = name.rsplit(['/', '\\']).next().unwrap_or(name).trim_end_matches(".yft").to_string();
                let file_stem = file_stem.split_once("__").map(|x| x.1.to_string()).unwrap_or(file_stem);
                validate_yft_with(&y, YftKind::from_file_name(name), Some(&file_stem), Some(&tex))
            }
            Err(e) => vec![Finding { severity: Severity::Error, rule: "parse", message: format!("not a readable .yft: {e}"), target: Target::File }],
        };
        out.push(FileReport { file: name.clone(), findings });
    }
    out
}

/// Validate files on disk. Each `.yft` also picks up its sibling `<name>.ytd` / `<name>+hi.ytd`.
pub fn validate_paths(paths: &[std::path::PathBuf]) -> std::io::Result<Vec<FileReport>> {
    let mut set: Vec<std::path::PathBuf> = paths.to_vec();
    for p in paths {
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("yft")) {
            let (stem, _) = base_stem(&p.to_string_lossy());
            if let Some(dir) = p.parent() {
                for n in [format!("{stem}.ytd"), format!("{stem}+hi.ytd")] {
                    let q = dir.join(n);
                    if q.exists() && !set.iter().any(|x| x == &q) {
                        set.push(q);
                    }
                }
            }
        }
    }
    let mut files = Vec::new();
    for p in &set {
        files.push((p.to_string_lossy().replace('\\', "/"), std::fs::read(p)?));
    }
    Ok(validate_package(&files))
}
