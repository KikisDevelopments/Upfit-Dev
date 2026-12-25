//! The new scene checks. Each function looks at one thing and pushes findings.

use std::collections::{BTreeMap, BTreeSet};

use glam::Vec3;
use upfit_meta::carcols::{SirenLight, SirenSetting};
use upfit_rage::validate::envelope::MAX_BONES;
use upfit_scene::{Scene, TextureSlot};

use super::run::{Ctx, F};
use crate::rig::Rig;

pub(crate) const PROP_SIRENS: &str = "upfit.carcols.sirens";
pub(crate) const PROP_LIGHTS: &str = "upfit.carcols.lights";
pub(crate) const PROP_VEHICLES: &str = "upfit.meta.vehicles";
pub(crate) const PROP_CARVARIATIONS: &str = "upfit.meta.carvariations";

// ------------------------------------------------------------------ shared facts --

/// What the exporter will write, gathered once per run.
pub(crate) struct Facts {
    pub rig: Rig,
    /// material index -> (node, level) of exported parts using it.
    pub mat_users: BTreeMap<usize, Vec<(usize, u8)>>,
    /// lower-case shader per material ("" = none).
    pub shader: Vec<String>,
}

pub(crate) fn facts(scene: &Scene) -> Facts {
    let rig = Rig::build(scene);
    let mut mat_users: BTreeMap<usize, Vec<(usize, u8)>> = BTreeMap::new();
    for p in &rig.parts {
        let Some(mi) = scene.nodes[p.node].mesh else { continue };
        let mut seen = BTreeSet::new();
        for sm in &scene.meshes[mi].submeshes {
            if sm.count > 0 && sm.material < scene.materials.len() && seen.insert(sm.material) {
                mat_users.entry(sm.material).or_default().push((p.node, p.level));
            }
        }
    }
    let shader = scene.materials.iter().map(|m| shader_name(m.shader.as_deref())).collect();
    Facts { rig, mat_users, shader }
}

pub(crate) fn shader_name(s: Option<&str>) -> String {
    let s = s.unwrap_or_default().trim().to_ascii_lowercase();
    s.strip_suffix(".sps").map(str::to_string).unwrap_or(s)
}

pub(crate) fn siren_setting(scene: &Scene) -> Option<SirenSetting> {
    scene.prop(PROP_SIRENS).and_then(|t| serde_json::from_str(t).ok())
}

pub(crate) fn light_setting(scene: &Scene) -> Option<upfit_meta::carcols::LightSetting> {
    scene.prop(PROP_LIGHTS).and_then(|t| serde_json::from_str(t).ok())
}

pub(crate) fn ssla(scene: &Scene) -> bool {
    upfit_library::sirens::limit(scene).adjuster()
}

/// Texture index a material reference points at (index, else by name, case-insensitive).
pub(crate) fn tex_of(scene: &Scene, r: &upfit_scene::TextureRef) -> Option<usize> {
    r.texture.filter(|&i| i < scene.textures.len()).or_else(|| {
        let n = r.name.trim();
        if n.is_empty() {
            return None;
        }
        let stem = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or(s).trim_end_matches(".dds").trim_end_matches(".DDS").to_ascii_lowercase();
        let want = stem(n);
        scene.textures.iter().position(|t| stem(&t.name) == want)
    })
}

/// Texture uses by exported materials: texture -> [(material, slot)].
fn tex_uses(scene: &Scene, fx: &Facts) -> BTreeMap<usize, Vec<(usize, TextureSlot)>> {
    let mut out: BTreeMap<usize, Vec<(usize, TextureSlot)>> = BTreeMap::new();
    for &m in fx.mat_users.keys() {
        for r in &scene.materials[m].textures {
            if let Some(t) = tex_of(scene, r) {
                out.entry(t).or_default().push((m, r.slot));
            }
        }
    }
    out
}

fn is_glass(s: &str) -> bool {
    s.contains("vehglass")
}

// ------------------------------------------------------------------ textures --

pub(crate) fn tex_count_4k(c: &mut Ctx, _fx: &Facts) {
    let big: Vec<&upfit_scene::Texture> = c.scene.textures.iter().filter(|t| t.width.max(t.height) >= 4096).collect();
    if big.len() > 4 {
        let names: Vec<String> = big.iter().map(|t| t.name.clone()).collect();
        let mut f = F::new("tex.count.4k", format!("{} textures are 4096 pixels or larger ({}); guides advise at most four.", big.len(), names.join(", "))).num(big.len() as f64, 4.0, "textures");
        for n in names {
            f = f.texture(n);
        }
        f.f.finding.subject = None;
        f.push(c);
    }
}

pub(crate) fn tex_liveries(c: &mut Ctx, _fx: &Facts) {
    let names: Vec<String> = c.scene.textures.iter().filter(|t| !crate::ytd::is_shared(&t.dictionary)).map(|t| crate::ytd::tex_name(&t.name)).collect();
    let sets = crate::liveries::sets(names.iter().map(String::as_str));
    let model = c.model();
    let asked = c
        .scene
        .prop(PROP_CARVARIATIONS)
        .and_then(|t| upfit_meta::carvariations::CarVariationsMeta::parse(t).ok())
        .and_then(|m| m.find(&model).and_then(|i| m.variation(i)))
        .map_or(0, |v| crate::liveries::asked(&v));
    for (stem, text) in crate::liveries::missing(&sets, asked) {
        let mut f = F::new("tex.livery_incomplete", format!("{}{}.", text[..1].to_uppercase(), &text[1..])).subject(format!("{stem}_N"));
        for n in names.iter().filter(|n| crate::liveries::split(n).is_some_and(|(s, _)| s.eq_ignore_ascii_case(&stem))) {
            f = f.texture(n.clone());
        }
        f.push(c);
    }
}

// ------------------------------------------------------------------ materials --

pub(crate) fn mat_placeholder(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    for (&m, users) in &fx.mat_users {
        let mat = &s.materials[m];
        let sh = &fx.shader[m];
        let name_l = mat.name.trim().to_ascii_lowercase();
        let why = if sh.is_empty() {
            Some("has no GTA shader".to_string())
        } else if name_l == "default material" || name_l == "default" || name_l.starts_with("default material") {
            Some("is ZModeler's default material".to_string())
        } else {
            None
        };
        if let Some(why) = why {
            let mut f = F::new("mat.placeholder", format!("Material '{}' {why}; {} part(s) use it, exported as plain vehicle_mesh.", mat.name, users.len())).material(m).subject(mat.name.clone());
            for (n, _) in users.iter().take(8) {
                f = f.node(s, *n);
            }
            f.push(c);
        }
    }
}

pub(crate) fn mat_dirt(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let uses = tex_uses(s, fx);
    for (t, u) in uses {
        let dirt: Vec<usize> = u.iter().filter(|(_, sl)| *sl == TextureSlot::Dirt).map(|(m, _)| *m).collect();
        let diffuse = u.iter().any(|(_, sl)| matches!(sl, TextureSlot::Diffuse | TextureSlot::Diffuse2));
        let big = s.textures[t].width.max(s.textures[t].height) >= 64;
        if !dirt.is_empty() && diffuse && big {
            let name = &s.textures[t].name;
            let mut f = F::new("mat.dirt_reuses_diffuse", format!("Texture '{name}' is both a colour map and the dirt map of '{}'.", s.materials[dirt[0]].name)).texture(name.clone());
            for m in dirt {
                f = f.material(m);
            }
            f.push(c);
        }
    }
}

/// Highest value a dirt channel may have and still count as empty (weakest in the game: 41).
const DIRT_EMPTY: u8 = 8;

/// What is in the dirt map's channels (guide 15: red = dry, green = shine, blue = wet).
pub(crate) fn mat_dirt_channels(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    for (t, u) in tex_uses(s, fx) {
        let dirt: Vec<usize> = u.iter().filter(|(_, sl)| *sl == TextureSlot::Dirt).map(|(m, _)| *m).collect();
        let tx = &s.textures[t];
        // tiny ones are the "no dirt here" placeholders
        if dirt.is_empty() || tx.width.max(tx.height) < 64 {
            continue;
        }
        let Some(p) = super::pixels::channel_stats(tx) else { continue };
        let near = |v: f32, w: f32| (v - w).abs() < 24.0;
        let what = if p.mean[2] > 200.0 && near(p.mean[0], 128.0) && near(p.mean[1], 128.0) {
            "looks like a normal map, not a dirt map".to_string()
        } else {
            let empty = [(0, "red (dirt on dry roads)"), (2, "blue (dirt on wet roads)")].iter().filter(|(k, _)| p.max[*k] <= DIRT_EMPTY).map(|x| x.1).collect::<Vec<_>>();
            if empty.is_empty() {
                continue;
            }
            format!("has nothing in {}", empty.join(" and "))
        };
        let mut f = F::new("mat.dirt_channels", format!("Dirt map '{}' of '{}' {what}.", tx.name, s.materials[dirt[0]].name)).texture(tx.name.clone());
        for m in dirt {
            f = f.material(m);
        }
        f.push(c);
    }
}

/// Shaders whose vertices carry one UV channel only, dirt included (measured, shader_rules.json).
const ONE_UV: [&str; 3] = ["vehicle_paint2", "vehicle_paint2_enveff", "vehicle_decal2"];

/// Dirt is read through UV 2, the exporter repeats UV 1 when a mesh has no second set.
pub(crate) fn mat_dirt_uv(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let mut parts: BTreeMap<usize, usize> = BTreeMap::new();
    for (&m, users) in &fx.mat_users {
        if ONE_UV.contains(&fx.shader[m].as_str()) {
            continue;
        }
        // a placeholder dirt map shows no dirt, so its mapping does not matter
        let real = s.materials[m].textures.iter().filter(|r| r.slot == TextureSlot::Dirt && !r.name.trim().is_empty()).any(|r| tex_of(s, r).is_none_or(|t| s.textures[t].width.max(s.textures[t].height) >= 64));
        if !real {
            continue;
        }
        for &(n, l) in users {
            if l == 0 && s.nodes[n].mesh.is_some_and(|x| s.meshes[x].uvs.len() < 2) {
                parts.entry(n).or_insert(m);
            }
        }
    }
    for (n, m) in parts {
        F::new("mat.dirt_uv", format!("{}: only one UV channel, so the dirt of '{}' follows the paint's mapping.", s.nodes[n].name, s.materials[m].name)).node(s, n).material(m).push(c);
    }
}

pub(crate) fn mat_emissive_order(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let mut flagged = BTreeSet::new();
    for p in &fx.rig.parts {
        let Some(mi) = s.nodes[p.node].mesh else { continue };
        let mats: BTreeSet<usize> = s.meshes[mi].submeshes.iter().filter(|x| x.count > 0 && x.material < s.materials.len()).map(|x| x.material).collect();
        let em: Vec<usize> = mats.iter().copied().filter(|&m| fx.shader[m] == "vehicle_lightsemissive").collect();
        let gl: Vec<usize> = mats.iter().copied().filter(|&m| is_glass(&fx.shader[m])).collect();
        for &e in &em {
            if let Some(&g) = gl.iter().find(|&&g| g < e) {
                if flagged.insert((e, g)) {
                    F::new("mat.emissive_below_glass", format!("{}: light material '{}' comes after its glass material '{}' in the material list.", s.nodes[p.node].name, s.materials[e].name, s.materials[g].name))
                        .node(s, p.node)
                        .material(e)
                        .material(g)
                        .num(e as f64, g as f64, "material index")
                        .push(c);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ glass / tint --

/// `0xAARRGGBB` -> bytes.
pub(crate) fn parse_argb(v: &str) -> Option<[u8; 4]> {
    let t = v.trim();
    let h = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"))?;
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8, n as u8])
}

pub(crate) fn diffuse_tint(scene: &Scene, model: &str) -> Option<(String, [u8; 4])> {
    let t = scene.prop(PROP_VEHICLES)?;
    let v = upfit_meta::vehicles::VehiclesMeta::parse(t).ok()?;
    let i = v.model_names().iter().position(|m| m.eq_ignore_ascii_case(model)).or(if v.model_names().len() == 1 { Some(0) } else { None })?;
    let raw = v.get(i, "diffuseTint")?;
    Some((raw.clone(), parse_argb(&raw)?))
}

pub(crate) fn tint_checks(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let model = c.model();
    let Some((raw, [a, r, g, b])) = diffuse_tint(s, &model) else { return };
    let spread = r.max(g).max(b) - r.min(g).min(b);
    if a > 0 && spread > 8 {
        F::new("tint.diffuse_tint_grey", format!("diffuseTint {raw} is not grey (red {r}, green {g}, blue {b}): every tinted window gets that colour.")).num(spread as f64, 8.0, "channel spread").meta("vehicles", "diffuseTint", None).push(c);
    }
    if a > 0 {
        // tint shows on vehglass polygons whose vertex alpha is not black
        let mut glass_nodes = 0;
        let mut any_open = false;
        for (&m, users) in &fx.mat_users {
            if fx.shader[m] != "vehicle_vehglass" {
                continue;
            }
            for (n, _) in users {
                let Some(mi) = s.nodes[*n].mesh else { continue };
                glass_nodes += 1;
                let mesh = &s.meshes[mi];
                let alpha_open = match mesh.colors.first() {
                    None => true, // exporter writes white
                    Some(col) => {
                        let mut idx = BTreeSet::new();
                        for sm in mesh.submeshes.iter().filter(|x| x.material == m) {
                            idx.extend(mesh.indices[sm.start as usize..(sm.start + sm.count) as usize].iter().copied());
                        }
                        idx.iter().any(|&v| col.get(v as usize).is_some_and(|c| c[3] > 0))
                    }
                };
                any_open |= alpha_open;
            }
        }
        if glass_nodes > 0 && !any_open {
            F::new("tint.no_tint_glass", format!("diffuseTint {raw} asks for tinted windows, but all {glass_nodes} vehicle_vehglass mesh(es) have vertex alpha 0, which turns tint off.")).meta("vehicles", "diffuseTint", None).push(c);
        }
    }
}

// ------------------------------------------------------------------ lights --

fn siren_bones(fx: &Facts) -> BTreeMap<u32, usize> {
    fx.rig.bones.iter().enumerate().filter_map(|(i, b)| upfit_library::sirens::siren_number(&b.name).map(|n| (n, i))).collect()
}

pub(crate) fn lights_dim(c: &mut Ctx, fx: &Facts) {
    if !siren_bones(fx).is_empty() || c.scene.prop(PROP_SIRENS).is_some() {
        F::new("lights.dim_note", "Emergency lights usually look dimmer in an unmodded game than in screenshots; bright packs rely on visualsettings.dat or a graphics mod.").push(c);
    }
}

pub(crate) fn lights_emissive_dark(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    for (&m, users) in &fx.mat_users {
        if fx.shader[m] != "vehicle_lightsemissive" {
            continue;
        }
        for (n, _) in users {
            let Some(mi) = s.nodes[*n].mesh else { continue };
            let mesh = &s.meshes[mi];
            let Some(col) = mesh.colors.first() else { continue };
            let mut idx = BTreeSet::new();
            for sm in mesh.submeshes.iter().filter(|x| x.material == m) {
                idx.extend(mesh.indices[sm.start as usize..(sm.start + sm.count) as usize].iter().copied());
            }
            if idx.len() < 3 {
                continue;
            }
            let dark = idx.iter().filter(|&&v| col.get(v as usize).is_some_and(|c| c[0].max(c[1]).max(c[2]) < 16)).count();
            if dark * 10 >= idx.len() * 9 {
                F::new("lights.emissive_dark", format!("{}: {dark} of {} light vertices are near black, so '{}' will barely glow.", s.nodes[*n].name, idx.len(), s.materials[m].name)).node(s, *n).material(m).num(dark as f64 / idx.len() as f64, 0.9, "share").push(c);
            }
        }
    }
}

pub(crate) fn budget_bones(c: &mut Ctx, fx: &Facts) {
    let n = fx.rig.bones.len();
    if n > MAX_BONES {
        F::new("budget.bones_128", format!("The model has {n} bones; guides name {MAX_BONES} as the limit.")).num(n as f64, MAX_BONES as f64, "bones").push(c);
    }
}

// ------------------------------------------------------------------ sirens / ids --

pub(crate) fn siren_ids(c: &mut Ctx, _fx: &Facts) {
    let s = c.scene;
    let Some(st) = siren_setting(s) else { return };
    let ssla = ssla(s);
    if upfit_meta::carcols::VANILLA_SIREN_IDS.contains(&st.id) && st.id != 0 {
        F::new("siren.id.vanilla", format!("Siren setting id {} is a base-game id (used by {}).", st.id, upfit_meta::carcols::VANILLA_SIREN_USERS[st.id as usize].1)).num(st.id as f64, 20.0, "id").meta("carcols", "id", None).push(c);
    }
    if st.id > 255 && !ssla {
        F::new("siren.id.byte_range", format!("Siren setting id {} is above 255 but the project uses the vanilla 20-siren limit (no limit adjuster): the id wraps to {}.", st.id, st.id & 0xFF)).num(st.id as f64, 255.0, "id").meta("carcols", "id", None).push(c);
    }
    if let Some(cv) = s.prop(PROP_CARVARIATIONS) {
        let model = c.model();
        if let Ok(meta) = upfit_meta::carvariations::CarVariationsMeta::parse(cv) {
            if meta.find(&model).is_none() {
                F::new("siren.id.carvariations_missing", format!("carvariations.meta has no entry for '{model}', so the siren setting cannot be linked to the car.")).meta("carvariations", "modelName", None).subject(model).push(c);
            }
        }
    }
}

/// Asked of the texts a package would get, so it follows every rule the export has for the ids.
pub(crate) fn siren_id_errors(c: &mut Ctx, _fx: &Facts) {
    if c.scene.prop(PROP_CARVARIATIONS).is_none() && c.scene.prop(crate::own_metas::PROP_CARCOLS).is_none() && siren_setting(c.scene).is_none() {
        return;
    }
    let mut o = crate::package::PackageOptions::new("", &c.model());
    o.apply_scene_props(&c.scene.props);
    for (check, text) in crate::package::siren_id_errors(&o.name, &crate::package::data_texts(&o), o.siren_limit) {
        F::new(check, text).meta("carvariations", "sirenSettings", None).push(c);
    }
}

pub(crate) fn no_author(c: &mut Ctx, _fx: &Facts) {
    if c.scene.prop(upfit_meta::template::PROP_AUTHOR).is_none_or(|a| a.trim().is_empty()) {
        F::new("pkg.no_author", crate::package::NO_AUTHOR).push(c);
    }
}

pub(crate) fn light_id(c: &mut Ctx, _fx: &Facts) {
    let Some(l) = light_setting(c.scene) else { return };
    // 0 = automatic (the package picks one)
    if l.id != 0 && upfit_meta::carcols::is_game_light_id(l.id) {
        F::new("light.id.vanilla", format!("Light setting id {} belongs to a car of the game, so this package would change that car's lights too.", l.id)).num(l.id as f64, 217.0, "id").meta("carcols", "lights.id", None).push(c);
    }
}

/// Distinct values of the vanilla siren settings' light fields.
pub(crate) fn vanilla_light_fields() -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<String>) {
    let (sirens, _) = upfit_meta::carcols::vanilla_presets();
    let mut a = vec![];
    let mut b = vec![];
    let mut o = vec![];
    let mut t: Vec<String> = vec![];
    for s in &sirens {
        a.push(s.light_inner_cone_angle);
        b.push(s.light_outer_cone_angle);
        o.push(s.light_offset);
        if !t.iter().any(|x| x.eq_ignore_ascii_case(&s.texture_name)) {
            t.push(s.texture_name.clone());
        }
    }
    (a, b, o, t)
}

pub(crate) fn siren_risky(c: &mut Ctx, _fx: &Facts) {
    let Some(st) = siren_setting(c.scene) else { return };
    let (a, b, o, t) = vanilla_light_fields();
    let near = |v: f32, set: &[f32]| set.iter().any(|x| (x - v).abs() < 1e-3);
    let mut bad = vec![];
    if !near(st.light_inner_cone_angle, &a) {
        bad.push(("lightInnerConeAngle", format!("{}", st.light_inner_cone_angle)));
    }
    if !near(st.light_outer_cone_angle, &b) {
        bad.push(("lightOuterConeAngle", format!("{}", st.light_outer_cone_angle)));
    }
    if !near(st.light_offset, &o) {
        bad.push(("lightOffset", format!("{}", st.light_offset)));
    }
    if !t.iter().any(|x| x.eq_ignore_ascii_case(&st.texture_name)) {
        bad.push(("textureName", format!("'{}'", st.texture_name)));
    }
    if !bad.is_empty() {
        let mut f = F::new("siren.fields.risky", format!("Siren setting fields no vanilla setting uses: {}.", bad.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join(", ")));
        for (k, _) in &bad {
            f = f.meta("carcols", *k, None);
        }
        f.push(c);
    }
}

/// Rows the car uses: rows of siren bones when there are any, else all rows with a pattern.
fn rows_in_use(st: &SirenSetting, bones: &BTreeMap<u32, usize>) -> Vec<usize> {
    if bones.is_empty() {
        (0..st.sirens.len()).filter(|&i| st.sirens[i].pattern() != 0).collect()
    } else {
        bones.keys().map(|n| *n as usize - 1).filter(|&i| i < st.sirens.len()).collect()
    }
}

fn node_scale(scene: &Scene, n: usize) -> f32 {
    let (s, _, _) = scene.world_transform(n).to_scale_rotation_translation();
    s.x.abs().min(s.y.abs()).min(s.z.abs())
}

pub(crate) fn siren_scale(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let Some(st) = siren_setting(s) else { return };
    for (n, b) in siren_bones(fx) {
        let Some(node) = fx.rig.bones[b].node else { continue };
        let i = n as usize - 1;
        let Some(l) = st.sirens.get(i) else { continue };
        let sc = node_scale(s, node);
        if sc >= 0.9 || sc <= 0.0 {
            continue;
        }
        let want = 1.0 / sc;
        let ok = l.scale && (l.scale_factor as f32 - want).abs() <= want * 0.15 + 0.5;
        if !ok {
            F::new("siren.scale_factor", format!("siren{n} is scaled to {sc:.3} but its scaleFactor is {}{} (expected about {:.0}).", l.scale_factor, if l.scale { "" } else { " and 'scale' is off" }, want))
                .node(s, node)
                .num(sc as f64 * l.scale_factor as f64, 1.0, "scale x scaleFactor")
                .meta("carcols", format!("sirens[{i}].scaleFactor"), Some(i))
                .push(c);
        }
    }
}

/// Facing of a bone in vehicle space: (forward component, left component) of its local +Y.
fn facing(fx: &Facts, b: usize) -> (f32, f32) {
    let d = fx.rig.bones[b].rot * Vec3::Y;
    (d.y, -d.x)
}

fn wrap(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    let mut x = a % t;
    if x > std::f32::consts::PI {
        x -= t;
    }
    if x <= -std::f32::consts::PI {
        x += t;
    }
    x
}

pub(crate) fn siren_facing(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let Some(st) = siren_setting(s) else { return };
    for (n, b) in siren_bones(fx) {
        let i = n as usize - 1;
        let Some(l) = st.sirens.get(i) else { continue };
        if l.rotate {
            continue; // rotators sweep; delta is their start angle
        }
        let (fwd, left) = facing(fx, b);
        let delta = wrap(l.flashiness.delta);
        let d_front = delta.abs() < 0.3;
        let d_rear = delta.abs() > std::f32::consts::PI - 0.3;
        let node = fx.rig.bones[b].node;
        // only bones the author turned: an unturned bone is the vanilla style (delta alone aims)
        if fwd < -0.9 && d_front {
            let mut f = F::new("siren.facing_delta", format!("siren{n} faces the rear but its carcols delta is {delta:.3} (front)."));
            if let Some(nd) = node {
                f = f.node(s, nd);
            }
            f.meta("carcols", format!("sirens[{i}].flashiness.delta"), Some(i)).num(delta as f64, std::f64::consts::PI, "radians").push(c);
        } else if left.abs() > 0.9 {
            let side = if left > 0.0 { "left" } else { "right" };
            let mut f = F::new("siren.facing_side_note", format!("siren{n} faces {side}; delta is {delta:.3}. Guides disagree on which sign means left, so this is not judged."));
            if let Some(nd) = node {
                f = f.node(s, nd);
            }
            f.meta("carcols", format!("sirens[{i}].flashiness.delta"), Some(i)).push(c);
        } else if fwd > 0.9 && d_rear && fx.rig.bones[b].rot.angle_between(glam::Quat::IDENTITY) > 0.3 {
            let mut f = F::new("siren.facing_delta", format!("siren{n} was turned to face the front but its carcols delta is {delta:.3} (rear)."));
            if let Some(nd) = node {
                f = f.node(s, nd);
            }
            f.meta("carcols", format!("sirens[{i}].flashiness.delta"), Some(i)).num(delta as f64, 0.0, "radians").push(c);
        }
    }
}

/// Exported light ids of a part on a light shader: vertex ids, else the bone's light id prop.
pub(crate) fn part_light_ids(scene: &Scene, fx: &Facts, node: usize, bone: usize) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let Some(mi) = scene.nodes[node].mesh else { return out };
    let mesh = &scene.meshes[mi];
    let id_mats: BTreeSet<usize> = mesh.submeshes.iter().filter(|x| x.count > 0 && x.material < scene.materials.len() && crate::mesh::alpha_is_id(&fx.shader[x.material])).map(|x| x.material).collect();
    if id_mats.is_empty() {
        return out;
    }
    let vids = scene.nodes[node].props.iter().find(|(k, _)| k == crate::mesh::VERTEX_ID_PROP).and_then(|(_, v)| crate::collision::decode_surface_runs(v)).filter(|v| v.len() == mesh.positions.len());
    match vids {
        Some(v) => {
            for sm in mesh.submeshes.iter().filter(|x| id_mats.contains(&x.material)) {
                for &i in &mesh.indices[sm.start as usize..(sm.start + sm.count) as usize] {
                    out.insert(v[i as usize]);
                }
            }
        }
        None => {
            if let Some(id) = fx.rig.bones[bone].prop(upfit_scene::edit_rig::PROP_LIGHT_ID).and_then(|v| v.trim().parse::<u32>().ok()) {
                out.insert(id);
            }
        }
    }
    out
}

pub(crate) fn siren_light_ids(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let bones = siren_bones(fx);
    let by_bone: BTreeMap<usize, u32> = bones.iter().map(|(n, b)| (*b, *n)).collect();
    for p in &fx.rig.parts {
        let Some(&n) = by_bone.get(&p.bone) else { continue };
        let ids: Vec<u32> = part_light_ids(s, fx, p.node, p.bone).into_iter().filter(|&i| (1..=18).contains(&i)).collect();
        if !ids.is_empty() {
            let names: Vec<String> = ids.iter().map(|&i| light_name(i).to_string()).collect();
            F::new("siren.light_id_leftover", format!("{} (siren{n}) still carries light id {} ({}), so it also switches with that lamp.", s.nodes[p.node].name, ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", "), names.join(", ")))
                .node(s, p.node)
                .level(p.level)
                .num(ids[0] as f64, 0.0, "light id")
                .push(c);
        }
    }
}

fn light_name(id: u32) -> &'static str {
    match id {
        1 => "headlight_l",
        2 => "headlight_r",
        3 => "taillight_l",
        4 => "taillight_r",
        5 => "indicator_lf",
        6 => "indicator_rf",
        7 => "indicator_lr",
        8 => "indicator_rr",
        9 => "brakelight_l",
        10 => "brakelight_r",
        11 => "brakelight_m",
        12 => "reversinglight_l",
        13 => "reversinglight_r",
        14 => "extralight_1",
        15 => "extralight_2",
        16 => "extralight_3",
        17 => "extralight_4",
        18 => "taxi",
        _ => "?",
    }
}

/// Known siren colours (0xAARRGGBB): WildFyr LED + halogen tables, McGinlay's
/// sheet, and every colour the vanilla siren settings use.
pub fn colour_presets() -> Vec<(u32, String)> {
    let mut v: Vec<(u32, String)> = [
        (0xFFFF0000, "red (LED)"),
        (0xFF00FF00, "green (LED)"),
        (0xFF0000FF, "blue (LED)"),
        (0xFFFFFF00, "yellow (LED) / amber (McGinlay)"),
        (0xFFFFFFFF, "white (LED)"),
        (0xFFFF00FF, "purple (LED)"),
        (0xFFFF5000, "amber (LED, WildFyr)"),
        (0xFFE86AB9, "pink (LED)"),
        (0xFFFF1405, "red (halogen)"),
        (0xFF80FF00, "green (halogen)"),
        (0xFF2130FF, "blue (halogen)"),
        (0xFFCCCC00, "yellow (halogen)"),
        (0xFFCAB444, "white (halogen)"),
        (0xFFA500FF, "purple (halogen)"),
        (0xFFFFA500, "amber (halogen)"),
        (0xFFFF69B4, "pink (halogen)"),
        (0xFFFF6400, "amber (McGinlay, community suggested)"),
    ]
    .iter()
    .map(|(c, n)| (*c, n.to_string()))
    .collect();
    for st in upfit_meta::carcols::vanilla_presets().0 {
        for l in &st.sirens {
            if !v.iter().any(|(c, _)| *c == l.color) {
                v.push((l.color, format!("vanilla siren setting {}", st.id)));
            }
        }
    }
    v
}

pub(crate) fn siren_colours(c: &mut Ctx, fx: &Facts) {
    let Some(st) = siren_setting(c.scene) else { return };
    let presets = colour_presets();
    let bones = siren_bones(fx);
    for i in rows_in_use(&st, &bones) {
        let col = st.sirens[i].color | 0xFF00_0000;
        if !presets.iter().any(|(p, _)| *p | 0xFF00_0000 == col) {
            F::new("siren.colour_preset", format!("Siren {} colour 0x{:08X} is not a known preset.", i + 1, st.sirens[i].color)).meta("carcols", format!("sirens[{i}].color"), Some(i)).push(c);
        }
    }
}

/// Known rotator speed patterns (rotation sequencer): WildFyr's four named speeds
/// (slowest 2147516416, slow 2155905152, fast 2290649224, fastest 2863311530), always-on
/// 4294967295, and every rotator sequencer vanilla siren settings use.
pub fn rotator_presets() -> Vec<(u32, String)> {
    let mut v: Vec<(u32, String)> = vec![
        (2147516416, "slowest (WildFyr)".into()),
        (2155905152, "slow (WildFyr)".into()),
        (2290649224, "fast (WildFyr)".into()),
        (2863311530, "fastest (WildFyr)".into()),
        (4294967295, "always on".into()),
    ];
    for st in upfit_meta::carcols::vanilla_presets().0 {
        for l in st.sirens.iter().filter(|l| l.rotate) {
            if !v.iter().any(|(c, _)| *c == l.rotation.sequencer) {
                v.push((l.rotation.sequencer, format!("vanilla siren setting {}", st.id)));
            }
        }
    }
    v
}

pub(crate) fn siren_rotator(c: &mut Ctx, fx: &Facts) {
    let Some(st) = siren_setting(c.scene) else { return };
    let presets = rotator_presets();
    let bones = siren_bones(fx);
    for i in rows_in_use(&st, &bones) {
        let l = &st.sirens[i];
        if l.rotate && !presets.iter().any(|(p, _)| *p == l.rotation.sequencer) {
            F::new("siren.rotator_preset", format!("Siren {} rotates with sequencer {}, which is not one of the known rotator speeds.", i + 1, l.rotation.sequencer)).meta("carcols", format!("sirens[{i}].rotation.sequencer"), Some(i)).push(c);
        }
    }
}

pub(crate) fn siren_rows(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    let Some(st) = siren_setting(s) else { return };
    let bones = siren_bones(fx);
    if bones.is_empty() {
        return; // no model (siren-only project): rows are not tied to bones yet
    }
    let orphan: Vec<usize> = st.sirens.iter().enumerate().filter(|(i, l)| lit_pattern(l) && !bones.contains_key(&(*i as u32 + 1))).map(|(i, _)| i).collect();
    if !orphan.is_empty() {
        let list = orphan.iter().map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ");
        let mut f = F::new("siren.pattern_no_bone", format!("Siren rows {list} have a flash pattern but the model has no siren bone with that number.")).num(orphan.len() as f64, 0.0, "rows");
        for &i in &orphan {
            f = f.meta("carcols", format!("sirens[{i}]"), Some(i));
        }
        f.push(c);
    }
    for (&n, &b) in &bones {
        let i = n as usize - 1;
        let why = match st.sirens.get(i) {
            None => format!("the siren setting has only {} rows", st.sirens.len()),
            Some(l) if !lit_pattern(l) => "its pattern is empty, so it never lights".to_string(),
            _ => continue,
        };
        let mut f = F::new("siren.bone_no_pattern", format!("siren{n}: {why}."));
        if let Some(nd) = fx.rig.bones[b].node {
            f = f.node(s, nd);
        }
        f.meta("carcols", format!("sirens[{i}]"), Some(i)).push(c);
    }
}

/// The light lights at some step (flashers: flashiness; rotators: rotation; steady: always).
fn lit_pattern(l: &SirenLight) -> bool {
    if l.flash {
        l.flashiness.sequencer != 0
    } else if l.rotate {
        l.rotation.sequencer != 0
    } else {
        true
    }
}

/// Rows of the siren setting above the project's limit, and a limit only a newer Upfit knows.
pub(crate) fn siren_row_limit(c: &mut Ctx, _fx: &Facts) {
    use upfit_library::sirens;
    if let Some(n) = sirens::limit_note(c.scene) {
        F::new("siren.limit.newer", n.replacen("this", "This", 1) + ".").push(c);
    }
    let Some(st) = siren_setting(c.scene) else { return };
    let limit = sirens::limit(c.scene);
    let (rows, max) = (st.sirens.len(), limit.rows() as usize);
    if rows <= max {
        return;
    }
    let over = rows - max;
    let which = if over == 1 { format!("row {rows} is") } else { format!("rows {} to {rows} are", max + 1) };
    // what happens to them is known only for the game alone
    let then = if limit.adjuster() { "What the limit adjuster does with them is not known." } else { "Without the SirenSetting Limit Adjuster these lights do not work." };
    let mut f = F::new("siren.rows.over_limit", format!("The siren setting has {rows} rows but the project's siren limit is {limit}: {which} above it ({over} too many). {then}")).num(rows as f64, max as f64, "rows");
    for i in max..rows.min(max + 32) {
        f = f.meta("carcols", format!("sirens[{i}]"), Some(i));
    }
    f.push(c);
}

// ------------------------------------------------------------------ joints --

pub(crate) fn joint_collision(c: &mut Ctx, fx: &Facts) {
    use crate::rig::JointSource as JS;
    let s = c.scene;
    let listed = crate::build::physics_part_names();
    for (i, b) in fx.rig.bones.iter().enumerate().skip(1) {
        let (lim, src) = b.joint();
        let slide = b.slide();
        if slide.is_none() && (lim.is_none() || !matches!(src, JS::Prop | JS::ZModeler)) {
            continue;
        }
        let what = slide.map(|l| l.format()).or(lim.map(|l| l.format())).unwrap_or_default();
        let geo = fx.rig.parts.iter().any(|p| p.bone == i);
        let script_driven = ["turret", "gear", "weapon", "flap", "aileron", "elevator", "rudder", "prop", "rotor", "airbrake"].iter().any(|p| b.name.to_ascii_lowercase().starts_with(p));
        if script_driven || listed.contains(&b.name.as_str()) || !b.collision_nodes.is_empty() || !geo || b.child_drawable {
            continue; // listed parts get a physics child from their mesh; no geometry = 30/joint
        }
        let mut f = F::new("joint.no_collision", format!("{} has a joint ({}) but no [COL] collision mesh, so it gets no physics piece and will not move.", b.name, what)).subject(b.name.clone());
        if let Some(n) = b.node {
            f = f.node(s, n);
        }
        f.push(c);
    }
}

/// ZModeler slide options (`SlideX/Y/Z`, `TransX/Y/Z`) are not converted: no file shows which
/// way and in which axes ZModeler writes them. Quiet once the part has a slide of its own.
pub(crate) fn joint_slide(c: &mut Ctx, fx: &Facts) {
    let s = c.scene;
    for (i, n) in s.nodes.iter().enumerate() {
        if fx.rig.bones.iter().any(|b| b.slide().is_some() && (b.node == Some(i) || b.prop_nodes.contains(&i))) {
            continue;
        }
        if let Some((k, v)) = n.props.iter().find(|(k, _)| {
            let l = k.to_ascii_lowercase();
            l.len() == 6 && (l.starts_with("slide") || l.starts_with("trans")) && matches!(l.as_bytes()[5], b'x' | b'y' | b'z')
        }) {
            F::new("joint.slide_not_exported", format!("{} has the ZModeler slide option {k} = {v}; Upfit does not convert it, so the part will not slide in game until you give it a slide joint (upfit.joint = \"slide Y,-0.5,0\": axis, metres).", n.name)).node(s, i).push(c);
        }
    }
}

// ------------------------------------------------------------------ meta --

/// Seat layouts used by base-game cars (base + update vehicles.meta; names only).
pub(crate) const VANILLA_LAYOUTS: &str = include_str!("../../data/vanilla_layouts.txt");

pub(crate) fn meta_layout(c: &mut Ctx, _fx: &Facts) {
    let s = c.scene;
    let Some(t) = s.prop(PROP_VEHICLES) else { return };
    let Ok(v) = upfit_meta::vehicles::VehiclesMeta::parse(t) else { return };
    let model = c.model();
    let names = v.model_names();
    let Some(i) = names.iter().position(|m| m.eq_ignore_ascii_case(&model)).or(if names.len() == 1 { Some(0) } else { None }) else { return };
    let Some(layout) = v.get(i, "layout") else { return };
    let l = layout.trim();
    if !VANILLA_LAYOUTS.lines().any(|x| x.trim().eq_ignore_ascii_case(l)) {
        F::new("meta.layout_unknown", format!("vehicles.meta layout '{l}' is not a layout base-game cars use.")).meta("vehicles", "layout", None).subject(l.to_string()).push(c);
    }
}

/// Rules in [`upfit_meta::vehicles::game_name_problems`]. A project without its own
/// vehicles.meta gets the template's upper-cased model name and is not judged here.
pub(crate) fn meta_game_name(c: &mut Ctx, _fx: &Facts) {
    use upfit_meta::vehicles as v;
    let Some(Ok(m)) = c.scene.prop(PROP_VEHICLES).map(v::VehiclesMeta::parse) else { return };
    let Some(i) = v::model_index(&m, &c.model()) else { return };
    let name = m.get(i, "gameName").unwrap_or_default();
    for (_, why) in v::game_name_problems(&name) {
        F::new("meta.game_name", format!("{why}.")).meta("vehicles", "gameName", None).subject(if name.trim().is_empty() { c.model() } else { name.clone() }).push(c);
    }
}

pub(crate) fn pkg_parity(c: &mut Ctx, _fx: &Facts) {
    let Some((lml, fivem)) = c.cx.package_dirs.clone() else { return };
    let list = |d: &std::path::Path| -> BTreeMap<String, Vec<u8>> {
        let mut m = BTreeMap::new();
        for sub in ["stream", "data"] {
            if let Ok(rd) = std::fs::read_dir(d.join(sub)) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_file() {
                        let bytes = if sub == "data" { std::fs::read(&p).unwrap_or_default() } else { std::fs::metadata(&p).map(|m| m.len().to_le_bytes().to_vec()).unwrap_or_default() };
                        m.insert(format!("{sub}/{}", e.file_name().to_string_lossy()), bytes);
                    }
                }
            }
        }
        m
    };
    let a = list(&lml);
    let b = list(&fivem);
    let mut diff = vec![];
    for k in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
        match (a.get(k), b.get(k)) {
            (Some(x), Some(y)) if x == y => {}
            (Some(_), Some(_)) => diff.push(format!("{k} differs")),
            (Some(_), None) => diff.push(format!("{k} only in single-player")),
            (None, Some(_)) => diff.push(format!("{k} only in FiveM")),
            _ => {}
        }
    }
    if !diff.is_empty() {
        F::new("pkg.layout_parity", format!("The single-player and FiveM packages differ: {}.", diff.join("; "))).num(diff.len() as f64, 0.0, "files").push(c);
    }
}

