//! Health implementation: facts from a scene / an export / files, then graded findings.

use super::measure::{measure_yft, measure_ytd, texture_health};
use super::*;
use std::collections::BTreeSet;
use upfit_meta::SirenLimit;

fn r(value: f64, source: &str) -> Reference {
    Reference { value, source: source.into() }
}

fn env(v: &serde_json::Value, key: &str, stat: &str) -> f64 {
    v["envelope"][key][stat].as_f64().unwrap_or(0.0)
}

pub(super) fn default_thresholds() -> Thresholds {
    let v: serde_json::Value = serde_json::from_str(VANILLA_TABLE).expect("data/health_vanilla.json parses");
    let src = v["source"].as_str().unwrap_or("").to_string();
    let classes: Vec<ClassMedians> = serde_json::from_value(v["classes"].clone()).expect("classes");
    let corpus = |what: &str| format!("vanilla corpus {what} (data/health_vanilla.json, {} cars)", v["cars"]);
    Thresholds {
        lod_source: src,
        classes,
        lod_warn_ratio: 1.5,
        lod_severe_ratio: 3.0,
        vertex_buffer_bytes: r(262_144.0, &format!("vertex buffer per geometry < 256 KiB; {} max {} B", corpus("measured"), env(&v, "max_vertex_buffer_bytes", "max"))),
        index_buffer_bytes: r(env(&v, "max_index_buffer_bytes", "max"), &corpus("max index buffer per geometry")),
        shaders_vanilla_max: r(env(&v, "shaders", "max"), &corpus("max shaders per drawable (37, bruiser3_hi)")),
        shaders_proven_max: r(46.0, "an add-on car with 46 shaders in game (largest proven)"),
        geometries_max: r(env(&v, "geometries_l0", "max"), &corpus("max geometries in the L0 drawable")),
        bones_max: r(env(&v, "bones", "max"), &corpus("max bones per skeleton")),
        extras_max: r(13.0, "vehicles.meta extras: extra_1..extra_12 + extra_ten"),
        sirens_default_limit: r(20.0, "vanilla siren limit 20, 32 with the SirenSetting Limit Adjuster (project setting upfit.siren_limit)"),
        ytd_bytes: r(16.0 * 1024.0 * 1024.0, &format!("base .ytd <= 16 MB; {} max {:.1} MB", corpus("measured"), env(&v, "ytd_bytes", "max") / 1e6)),
        texture_bytes_warn: r(env(&v, "texture_bytes", "max"), &corpus("max texture memory (.ytd + +hi.ytd)")),
        texture_bytes_severe: r(140.0 * 1024.0 * 1024.0, "largest texture set proven in game = +hi.ytd of an add-on car (134 MB); above is unproven"),
        texture_max_dim: r(env(&v, "max_texture_dim", "max"), &corpus("largest texture edge")),
        collision_polys_max: r(env(&v, "collision_polygons", "max"), &corpus("max collision polygons (physics LOD 1)")),
        stutter_l0_triangles: 1.0,
        stutter_texture_bytes: 1.0,
        stutter_shaders: 1.0,
        stutter_limit: 1.5,
    }
}

/// Everything measured, before grading.
#[derive(Default)]
struct Facts {
    name: String,
    class: String,
    lods: Vec<LodHealth>,
    materials: usize,
    shaders: usize,
    shader_source: &'static str,
    geometries: Option<usize>,
    bones: Vec<String>,
    sirens: usize,
    siren_limit: usize,
    collision: CollisionHealth,
    textures: Vec<TextureHealth>,
    buffers: Vec<BufferHealth>,
    files: Vec<(String, u64)>,
    exported: bool,
    notes: Vec<Finding>,
    /// Per level: (mesh node, name, triangles) of the scene's LOD meshes.
    level_meshes: Vec<Vec<(usize, String, usize)>>,
    /// Per level: parts (bone with an L0 mesh) without a mesh at that level: (L0 node, name, L0 tris).
    missing_parts: Vec<Vec<(usize, String, usize)>>,
}

fn dds_payload(dds: &[u8]) -> u64 {
    let header = if dds.len() >= 148 && &dds[84..88] == b"DX10" { 148 } else { 128 };
    dds.len().saturating_sub(header) as u64
}

fn class_of(scene: &Scene) -> Option<String> {
    let set = upfit_meta::template::from_props(&scene.props);
    let v = upfit_meta::vehicles::VehiclesMeta::parse(set.get(upfit_meta::template::VEHICLES)?).ok()?;
    v.get(0, "vehicleClass").filter(|c| !c.trim().is_empty())
}

fn siren_number(name: &str) -> Option<u32> {
    upfit_library::sirens::siren_number(name)
}

fn is_extra(name: &str) -> bool {
    upfit_meta::vehicles::extra_index(name).is_some() || name.to_ascii_lowercase().starts_with("extra_")
}

pub(super) fn from_scene(scene: &Scene, export: Option<&crate::ExportOutput>, opts: &HealthOptions) -> HealthReport {
    let th = opts.thresholds.clone().unwrap_or_default();
    let rig = crate::rig::Rig::build(scene);
    let mut f = Facts {
        name: export.map(|_| String::new()).unwrap_or_default(),
        class: opts.class.clone().or_else(|| class_of(scene)).unwrap_or_else(|| "VC_EMERGENCY".into()),
        materials: scene.materials.len(),
        bones: rig.bones.iter().map(|b| b.name.clone()).collect(),
        sirens: upfit_library::sirens::used_sirens(scene).len(),
        siren_limit: upfit_library::sirens::siren_limit(scene) as usize,
        ..Default::default()
    };
    f.name = scene.name.clone();
    let mut shaders: BTreeSet<String> = BTreeSet::new();
    for k in 0..5u8 {
        let mut l = LodHealth { level: k, ..Default::default() };
        for p in rig.parts.iter().filter(|p| p.level == k) {
            let Some(m) = scene.nodes[p.node].mesh.and_then(|m| scene.meshes.get(m)) else { continue };
            l.present = true;
            l.meshes += 1;
            l.triangles += m.triangle_count();
            l.vertices += m.vertex_count();
            if k == 0 {
                for s in &m.submeshes {
                    if let Some(mat) = scene.materials.get(s.material) {
                        shaders.insert(mat.shader.clone().unwrap_or_else(|| "vehicle_generic".into()).to_ascii_lowercase());
                    }
                }
            }
        }
        f.lods.push(l);
        f.level_meshes.push(rig.parts.iter().filter(|p| p.level == k).filter_map(|p| scene.nodes[p.node].mesh.and_then(|m| scene.meshes.get(m)).map(|m| (p.node, scene.nodes[p.node].name.clone(), m.triangle_count()))).collect());
    }
    for k in 0..5u8 {
        let mut miss = Vec::new();
        if k > 0 {
            // child-drawable wheels have 3 LOD slots in the export (no L4)
            for p0 in rig.parts.iter().filter(|p| p.level == 0 && !(k == 4 && rig.bones[p.bone].child_drawable)) {
                // parts the auto-LOD rules drop on purpose at this level
                let dropped = scene.nodes[p0.node].props.iter().any(|(key, v)| key == "upfit.lod.dropped" && v.split(',').any(|x| x.trim() == k.to_string()));
                if !dropped && !rig.parts.iter().any(|p| p.bone == p0.bone && p.level == k) {
                    let t = scene.nodes[p0.node].mesh.and_then(|m| scene.meshes.get(m)).map(|m| m.triangle_count()).unwrap_or(0);
                    miss.push((p0.node, scene.nodes[p0.node].name.clone(), t));
                }
            }
        }
        f.missing_parts.push(miss);
    }
    f.shaders = shaders.len();
    f.shader_source = "distinct shaders on L0 materials";
    for b in &rig.bones {
        for &n in &b.collision_nodes {
            if let Some(m) = scene.nodes[n].mesh.and_then(|m| scene.meshes.get(m)) {
                f.collision.bounds += 1;
                f.collision.polygons += m.triangle_count();
            }
        }
    }
    f.textures = scene.textures.iter().map(|t| texture_health(&t.name, t.width, t.height, &t.format, t.mip_levels, t.dds.as_deref().map(dds_payload).unwrap_or(0))).collect();
    if let Some(x) = export {
        apply_export(&mut f, &x.files.iter().map(|(n, b)| (n.clone(), b.clone())).collect::<Vec<_>>());
    }
    finish(f, &th)
}

/// Replace scene estimates with measurements of exported files `(file name, bytes)`.
fn apply_export(f: &mut Facts, files: &[(String, Vec<u8>)]) {
    f.exported = true;
    let mut tex: Vec<TextureHealth> = vec![];
    let mut have_tex = false;
    let mut shaders = 0;
    for (n, b) in files {
        f.files.push((n.clone(), b.len() as u64));
        let ln = n.to_ascii_lowercase();
        if ln.ends_with(".yft") {
            let Ok(m) = measure_yft(b, n) else {
                f.notes.push(finding("export.unreadable", Severity::Severe, format!("{n} does not parse back"), 0.0, 0.0, "", "upfit_rage reader", None));
                continue;
            };
            shaders = shaders.max(m.shaders);
            f.buffers.extend(m.buffers.clone());
            if ln.ends_with("_hi.yft") {
                let l = &mut f.lods[0];
                l.geometries = Some(m.slots[0].2);
                if l.triangles == 0 {
                    (l.triangles, l.vertices) = (m.slots[0].0, m.slots[0].1);
                }
            } else {
                for i in 0..4 {
                    let l = &mut f.lods[i + 1];
                    l.geometries = Some(m.slots[i].2);
                    if l.triangles == 0 && !l.present {
                        (l.triangles, l.vertices) = (m.slots[i].0, m.slots[i].1);
                    }
                }
                f.collision = m.collision.clone();
                if f.bones.is_empty() {
                    f.bones = m.bones.clone();
                }
            }
        } else if ln.ends_with(".ytd") {
            if let Ok(t) = measure_ytd(b, n) {
                have_tex = true;
                tex.extend(t);
            }
        }
    }
    if have_tex {
        f.textures = tex;
    }
    f.shaders = shaders;
    f.shader_source = "max shaders per exported drawable";
    f.geometries = f.lods[0].geometries;
}

pub(super) fn from_files(dir: &Path, name: &str, opts: &HealthOptions) -> Result<HealthReport, String> {
    crate::safe_path::safe_file_name(name).map_err(|e| format!("model name: {e}"))?;
    let th = opts.thresholds.clone().unwrap_or_default();
    let base = dir.join(format!("{name}.yft"));
    if !base.is_file() {
        return Err(format!("{} not found", base.display()));
    }
    let mut files = vec![];
    for suf in [".yft", "_hi.yft", ".ytd", "+hi.ytd"] {
        let p = dir.join(format!("{name}{suf}"));
        if let Ok(b) = std::fs::read(&p) {
            files.push((format!("{name}{suf}"), b));
        }
    }
    let mut f = Facts { name: name.to_string(), class: opts.class.clone().unwrap_or_else(|| "VC_EMERGENCY".into()), ..Default::default() };
    f.lods = (0..5).map(|k| LodHealth { level: k, ..Default::default() }).collect();
    apply_export(&mut f, &files);
    let has_hi = files.iter().any(|x| x.0.ends_with("_hi.yft"));
    for l in &mut f.lods {
        l.present = l.geometries.unwrap_or(0) > 0;
        if l.level == 0 && !has_hi {
            // no _hi: the game shows the base High drawable up close
            l.present = false;
        }
    }
    f.materials = f.shaders;
    f.sirens = f.bones.iter().filter_map(|b| siren_number(b)).collect::<BTreeSet<_>>().len();
    let highest = f.bones.iter().filter_map(|b| siren_number(b)).max().unwrap_or(0);
    f.siren_limit = SirenLimit::at_least(highest as usize).unwrap_or(SirenLimit::LARGEST).rows() as usize;
    Ok(finish(f, &th))
}

#[allow(clippy::too_many_arguments)]
fn finding(id: &str, severity: Severity, message: String, measured: f64, reference: f64, unit: &str, source: &str, subject: Option<String>) -> Finding {
    Finding { id: id.into(), severity, message, measured, reference, unit: unit.into(), source: source.into(), subject }
}

fn mb(b: f64) -> String {
    format!("{:.1} MB", b / 1e6)
}

fn finish(mut f: Facts, th: &Thresholds) -> HealthReport {
    let mut out: Vec<Finding> = std::mem::take(&mut f.notes);
    let cm = th.class(&f.class).cloned();
    let class_used = cm.as_ref().map(|c| c.class.clone()).unwrap_or_else(|| f.class.clone());
    let src_lod = |what: &str| format!("{what} of {} vanilla {} (examples/health_corpus)", cm.as_ref().map(|c| c.samples).unwrap_or(0), class_used);
    // ---- LODs
    for l in &mut f.lods {
        let k = l.level as usize;
        if let Some(c) = &cm {
            l.median_triangles = c.triangles[k];
            l.median_vertices = c.vertices[k];
        }
        let id = format!("lod.l{k}.triangles");
        if !l.present {
            if k == 0 {
                out.push(finding("lod.l0.missing", Severity::Severe, "no L0 (full detail) geometry: there is nothing to show up close".into(), 0.0, l.median_triangles, "triangles", &src_lod("median L0"), None));
            } else {
                out.push(finding(
                    &format!("lod.l{k}.missing"),
                    Severity::Warning,
                    format!("no L{k} meshes: the exporter reuses a neighbouring level, so the car costs full price at distance (generate L{k} with Auto-LOD)"),
                    0.0,
                    l.median_triangles,
                    "triangles",
                    &src_lod(&format!("median L{k}")),
                    None,
                ));
            }
            continue;
        }
        if k > 0 {
            if let Some(miss) = f.missing_parts.get(k).filter(|m| !m.is_empty()) {
                out.push(finding(
                    &format!("lod.l{k}.partial"),
                    Severity::Info,
                    format!("{} part(s) have no L{k} mesh and disappear at that distance (generate them with Auto-LOD)", miss.len()),
                    miss.len() as f64,
                    0.0,
                    "parts",
                    "exporter LOD rule: a level that exists for some parts is emitted without the others",
                    None,
                ));
            }
        }
        let Some(c) = &cm else { continue };
        let t = l.triangles as f64;
        let (med, max) = (c.triangles[k], c.triangles_max[k]);
        if max > 0.0 && t > max * th.lod_severe_ratio {
            out.push(finding(&id, Severity::Severe, format!("L{k} has {:.1}x the triangles of the heaviest vanilla {class_used}: expect frame drops when several spawn", t / max), t, max, "triangles", &src_lod(&format!("max L{k}")), None));
        } else if max > 0.0 && t > max {
            out.push(finding(&id, Severity::Warning, format!("L{k} is heavier than every vanilla {class_used} ({:.1}x the median)", t / med.max(1.0)), t, max, "triangles", &src_lod(&format!("max L{k}")), None));
        } else if med > 0.0 && t > med * th.lod_warn_ratio {
            out.push(finding(&id, Severity::Info, format!("L{k} is {:.1}x the vanilla median for {class_used} (still inside the vanilla range)", t / med), t, med, "triangles", &src_lod(&format!("median L{k}")), None));
        } else {
            out.push(finding(&id, Severity::Info, format!("L{k} triangle count is in the normal vanilla range"), t, med, "triangles", &src_lod(&format!("median L{k}")), None));
        }
    }
    // ---- buffers
    if f.exported {
        let vb = &th.vertex_buffer_bytes;
        let ib = &th.index_buffer_bytes;
        for b in &f.buffers {
            if b.vertex_bytes as f64 >= vb.value {
                out.push(finding("vb.size", Severity::Severe, "A vertex buffer reaches 256 KiB. No car of the game does, and our crash tests point at buffers this large. Split or simplify this mesh.".into(), b.vertex_bytes as f64, vb.value, "bytes", &vb.source, Some(b.geometry.clone())));
            }
            if ib.value > 0.0 && b.index_bytes as f64 > ib.value {
                out.push(finding("ib.size", Severity::Warning, "index buffer larger than any vanilla geometry's".into(), b.index_bytes as f64, ib.value, "bytes", &ib.source, Some(b.geometry.clone())));
            }
        }
        let max_vb = f.buffers.iter().map(|b| b.vertex_bytes).max().unwrap_or(0) as f64;
        if max_vb < vb.value {
            out.push(finding("vb.size", Severity::Info, format!("largest vertex buffer {:.1} KiB, under the 256 KiB limit", (max_vb / 102.4).floor() / 10.0), max_vb, vb.value, "bytes", &vb.source, None));
        }
    } else {
        out.push(finding("vb.size", Severity::Info, "vertex/index buffer sizes are measured on an export (the exporter splits geometries at 256 KiB); run health with --export".into(), 0.0, th.vertex_buffer_bytes.value, "bytes", &th.vertex_buffer_bytes.source, None));
    }
    // ---- shaders / geometries / bones / extras / sirens / collision
    let s = f.shaders as f64;
    let (sv, sp) = (&th.shaders_vanilla_max, &th.shaders_proven_max);
    if s > sp.value {
        out.push(finding("shaders.count", Severity::Severe, format!("{} shaders ({}): above the largest count tried in game. The export now merges materials, which can change how they look. Merge some yourself to decide which.", f.shaders, f.shader_source), s, sp.value, "shaders", &sp.source, None));
    } else if s > sv.value {
        out.push(finding("shaders.count", Severity::Warning, format!("{} shaders ({}): more than any vanilla car, proven OK up to {}", f.shaders, f.shader_source, sp.value), s, sv.value, "shaders", &sv.source, None));
    } else {
        out.push(finding("shaders.count", Severity::Info, format!("{} shaders ({}), {} material(s)", f.shaders, f.shader_source, f.materials), s, sv.value, "shaders", &sv.source, None));
    }
    if let Some(g) = f.geometries {
        let gm = &th.geometries_max;
        let sev = if gm.value > 0.0 && g as f64 > gm.value { Severity::Warning } else { Severity::Info };
        out.push(finding("geometries.count", sev, format!("{g} geometries in the L0 drawable (each one is a draw call)"), g as f64, gm.value, "geometries", &gm.source, None));
    }
    let bm = &th.bones_max;
    let nb = f.bones.len() as f64;
    out.push(finding("bones.count", if bm.value > 0.0 && nb > bm.value { Severity::Warning } else { Severity::Info }, format!("{} bones", f.bones.len()), nb, bm.value, "bones", &bm.source, None));
    let extras: Vec<String> = f.bones.iter().filter(|b| is_extra(b)).cloned().collect();
    let em = &th.extras_max;
    let bad_extra: Vec<&String> = extras.iter().filter(|e| upfit_meta::vehicles::extra_index(e).is_none()).collect();
    for e in &bad_extra {
        out.push(finding("extras.name", Severity::Warning, format!("{e} is not an extra the game knows (extra_1..12, extra_ten)"), extras.len() as f64, em.value, "extras", &em.source, Some((*e).clone())));
    }
    out.push(finding("extras.count", if extras.len() as f64 > em.value { Severity::Warning } else { Severity::Info }, format!("{} extra(s)", extras.len()), extras.len() as f64, em.value, "extras", &em.source, None));
    let limit = if f.siren_limit == 0 { th.sirens_default_limit.value as usize } else { f.siren_limit };
    let sl_src = th.sirens_default_limit.source.clone();
    if f.sirens > limit {
        out.push(finding("sirens.count", Severity::Severe, format!("{} sirens but the siren limit is {limit}: sirens above it never light", f.sirens), f.sirens as f64, limit as f64, "sirens", &sl_src, None));
    } else {
        out.push(finding("sirens.count", Severity::Info, format!("{} of {limit} siren slots used", f.sirens), f.sirens as f64, limit as f64, "sirens", &sl_src, None));
    }
    let cp = &th.collision_polys_max;
    if f.collision.bounds == 0 {
        out.push(finding("collision.missing", Severity::Warning, "no collision meshes: the exporter falls back to boxes".into(), 0.0, cp.value, "polygons", &cp.source, None));
    } else {
        let p = f.collision.polygons as f64;
        out.push(finding("collision.polygons", if cp.value > 0.0 && p > cp.value { Severity::Warning } else { Severity::Info }, format!("{} collision polygons in {} bound(s)", f.collision.polygons, f.collision.bounds), p, cp.value, "polygons", &cp.source, None));
    }
    // ---- textures
    let tmax = th.texture_max_dim.value as u32;
    for t in &mut f.textures {
        t.oversized = tmax > 0 && t.width.max(t.height) > tmax;
        if t.oversized {
            let side = t.width.max(t.height);
            let kept = crate::ytd::MAX_SIZE;
            let what = if side > kept && t.mips > 1 {
                format!("{}x{} is too big: the export cuts it to {kept} pixels, the largest size known to work in the game. Make it {kept} or smaller yourself to choose how it looks", t.width, t.height)
            } else {
                format!("{}x{} is bigger than any vanilla vehicle texture", t.width, t.height)
            };
            out.push(finding("tex.oversized", Severity::Warning, what, side as f64, tmax as f64, "pixels", &th.texture_max_dim.source, Some(t.name.clone())));
        }
        if t.non_power_of_two {
            out.push(finding("tex.npot", Severity::Warning, format!("{}x{} is not a power of two: mips and compression misbehave", t.width, t.height), 0.0, 0.0, "count", "vanilla corpus: 0 of 7,791 vehicle textures are non-power-of-two (data/health_vanilla.json)", Some(t.name.clone())));
        }
        if t.no_mips {
            out.push(finding("tex.no_mips", Severity::Info, "compressed texture without mips: shimmers at distance and costs full memory".into(), t.mips as f64, 1.0, "levels", "vanilla corpus: 216 of 7,791 compressed textures are single-level too (data/health_vanilla.json)", Some(t.name.clone())));
        }
    }
    let total: u64 = f.textures.iter().map(|t| t.bytes).sum();
    let (tw, ts) = (&th.texture_bytes_warn, &th.texture_bytes_severe);
    let tb = total as f64;
    if ts.value > 0.0 && tb > ts.value {
        out.push(finding("tex.memory", Severity::Severe, format!("{} of textures: more than any texture set proven in game", mb(tb)), tb, ts.value, "bytes", &ts.source, None));
    } else if tw.value > 0.0 && tb > tw.value {
        out.push(finding("tex.memory", Severity::Warning, format!("{} of textures: more than any vanilla car ({})", mb(tb), mb(tw.value)), tb, tw.value, "bytes", &tw.source, None));
    } else {
        out.push(finding("tex.memory", Severity::Info, format!("{} of textures in {} texture(s)", mb(tb), f.textures.len()), tb, tw.value, "bytes", &tw.source, None));
    }
    if let Some((n, b)) = f.files.iter().find(|(n, _)| n.ends_with(".ytd") && !n.ends_with("+hi.ytd")) {
        let y = &th.ytd_bytes;
        if *b as f64 > y.value {
            out.push(finding("ytd.size", Severity::Warning, format!("{n} is {}: above the vanilla base .ytd envelope (move 4K maps to +hi.ytd)", mb(*b as f64)), *b as f64, y.value, "bytes", &y.source, Some(n.clone())));
        }
    }
    // ---- grade + heuristic
    let severe = out.iter().filter(|x| x.severity == Severity::Severe).count();
    let warns = out.iter().filter(|x| x.severity == Severity::Warning).count();
    let grade = if severe > 0 {
        Grade::D
    } else if warns >= 3 {
        Grade::C
    } else if warns > 0 {
        Grade::B
    } else {
        Grade::A
    };
    let l0 = f.lods.first().map(|l| l.triangles as f64).unwrap_or(0.0);
    let l0_ref = cm.as_ref().map(|c| c.triangles_max[0]).filter(|v| *v > 0.0).unwrap_or(75_000.0);
    let tex_ref = if tw.value > 0.0 { tw.value } else { 34e6 };
    let sh_ref = if sv.value > 0.0 { sv.value } else { 37.0 };
    let wsum = th.stutter_l0_triangles + th.stutter_texture_bytes + th.stutter_shaders;
    let score = if wsum > 0.0 { (th.stutter_l0_triangles * l0 / l0_ref + th.stutter_texture_bytes * tb / tex_ref + th.stutter_shaders * s / sh_ref) / wsum } else { 0.0 };
    let stutter = StutterHeuristic {
        score: (score * 100.0).round() / 100.0,
        likely: score > th.stutter_limit,
        explanation: format!(
            "heuristic: weighted mean of L0 triangles / heaviest vanilla {class_used} ({:.2}), texture memory / heaviest vanilla car ({:.2}), shaders / vanilla max ({:.2}); 1.0 = as heavy as the heaviest vanilla car, above {} = likely to stutter on low-end PCs when several spawn. Not measured in game.",
            l0 / l0_ref,
            tb / tex_ref,
            s / sh_ref,
            th.stutter_limit
        ),
    };
    out.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.id.cmp(&b.id)));
    let targets = targets_of(&out, &f);
    HealthReport {
        name: f.name,
        class: f.class,
        lods: f.lods,
        materials: f.materials,
        shaders: f.shaders,
        geometries: f.geometries.unwrap_or(0),
        bones: f.bones.len(),
        extras,
        sirens: f.sirens,
        siren_limit: limit,
        collision: f.collision,
        texture_bytes: total,
        textures: f.textures,
        buffers: f.buffers,
        files: f.files,
        findings: out,
        grade,
        stutter,
        targets,
    }
}

/// Structured targets: per-LOD triangle findings list the top meshes of that level
/// with their share; missing / partial LOD findings list the parts without that level (heaviest
/// L0 first); texture findings name their texture.
fn targets_of(out: &[Finding], f: &Facts) -> Vec<FindingTargets> {
    const TOP: usize = 8;
    let level_of = |id: &str| -> Option<u8> { id.strip_prefix("lod.l")?.split('.').next()?.parse().ok() };
    let mut v = Vec::new();
    for (i, x) in out.iter().enumerate() {
        let mut t = FindingTargets { finding: i, id: x.id.clone(), ..Default::default() };
        if let Some(k) = level_of(&x.id) {
            t.level = Some(k);
            let list: Vec<(usize, String, usize)> = if x.id.ends_with(".triangles") {
                f.level_meshes.get(k as usize).cloned().unwrap_or_default()
            } else if x.id.ends_with(".missing") || x.id.ends_with(".partial") {
                f.missing_parts.get(k as usize).cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            let total: usize = list.iter().map(|e| e.2).sum();
            let mut list = list;
            list.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
            t.nodes = list.into_iter().take(TOP).map(|(node, name, triangles)| TargetNode { node, name, triangles, share: if total > 0 { triangles as f64 / total as f64 } else { 0.0 } }).collect();
        } else if x.id.starts_with("tex.") {
            if let Some(s) = &x.subject {
                t.textures.push(s.clone());
            }
        }
        if !t.nodes.is_empty() || !t.textures.is_empty() || t.level.is_some() {
            v.push(t);
        }
    }
    v
}

pub(super) fn text(h: &HealthReport) -> String {
    let mut s = format!(
        "health {}: grade {:?} | {} error(s), {} warning(s), {} note(s) | class {}\n",
        if h.name.is_empty() { "-" } else { &h.name },
        h.grade,
        h.count(Severity::Severe),
        h.count(Severity::Warning),
        h.count(Severity::Info),
        h.class
    );
    for l in &h.lods {
        s.push_str(&format!(
            "  L{} {:>8} tris {:>8} verts{}  (vanilla median {:.0} tris){}\n",
            l.level,
            l.triangles,
            l.vertices,
            l.geometries.map(|g| format!(" {g:>3} geoms")).unwrap_or_default(),
            l.median_triangles,
            if l.present { "" } else { "  MISSING" }
        ));
    }
    s.push_str(&format!(
        "  shaders {} | materials {} | bones {} | extras {} | sirens {}/{} | collision {} bounds {} polys | textures {} = {:.1} MB\n",
        h.shaders,
        h.materials,
        h.bones,
        h.extras.len(),
        h.sirens,
        h.siren_limit,
        h.collision.bounds,
        h.collision.polygons,
        h.textures.len(),
        h.texture_bytes as f64 / 1e6
    ));
    for (n, b) in &h.files {
        s.push_str(&format!("  file {n} {b} bytes\n"));
    }
    for f in &h.findings {
        let tag = match f.severity {
            Severity::Severe => "ERROR  ",
            Severity::Warning => "warning",
            Severity::Info => "note   ",
        };
        s.push_str(&format!("  [{tag}] {}{}: {} (measured {} vs {} {}; source: {})\n", f.id, f.subject.as_ref().map(|x| format!(" {x}")).unwrap_or_default(), f.message, f.measured, f.reference, f.unit, f.source));
    }
    s.push_str(&format!("  low-end stutter: {} (score {}) - {}\n", if h.stutter.likely { "LIKELY" } else { "unlikely" }, h.stutter.score, h.stutter.explanation));
    s
}
