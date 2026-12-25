//! Host API v1 context: the read-only [`VehicleContext`] scripts receive as `ctx`.

use upfit_meta::template;
use upfit_scene::{NodeKind, Scene};
use upfit_sdk::{ExtraInfo, MaterialInfo, NodeInfo, PackageInfo, SirenInfo, SirenSummary, VehicleContext};

const PROP_SIRENS: &str = "upfit.carcols.sirens";

/// Canonical `sirenN` -> N (same rule as `upfit_library::sirens::siren_number`).
pub fn siren_number(name: &str) -> Option<u32> {
    let l = name.to_ascii_lowercase();
    let rest = l.strip_prefix("siren")?;
    if rest.is_empty() || rest.starts_with('0') || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok().filter(|&n| n >= 1)
}

pub(crate) fn kind_name(k: &NodeKind) -> &'static str {
    match k {
        NodeKind::Layer => "layer",
        NodeKind::Group => "group",
        NodeKind::Dummy => "bone",
        NodeKind::Mesh => "mesh",
        NodeKind::Compound => "compound",
    }
}

fn pos(scene: &Scene, i: usize) -> [f32; 3] {
    let p = scene.world_transform(i).w_axis;
    [round(p.x), round(p.y), round(p.z)]
}

fn round(x: f32) -> f32 {
    (x * 10000.0).round() / 10000.0
}

fn descendants(scene: &Scene, i: usize, out: &mut Vec<usize>) {
    for &c in &scene.nodes[i].children {
        out.push(c);
        descendants(scene, c, out);
    }
}

fn xml_value(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let at = text.find(&open)? + open.len();
    let rest = &text[at..];
    if let Some(v) = rest.trim_start().strip_prefix("value=\"") {
        return v.split('"').next().map(str::to_string);
    }
    let body = rest.split_once('>')?.1;
    Some(body.split('<').next()?.trim().to_string())
}

/// What the package will call the car. Same sources as the package builder: the
/// project's meta file, else the police template; the siren id as
/// `PackageOptions::apply_scene_props` writes it.
pub fn identity(scene: &Scene) -> upfit_sdk::VehicleIdentity {
    use upfit_meta::{carcols, carvariations::CarVariationsMeta, vehicles as v};
    let meta = |file: &str| template::prop_key(file).and_then(|k| scene.prop(k));
    let own = meta(template::VEHICLES).and_then(|t| v::VehiclesMeta::parse(t).ok()).filter(|m| !m.items().is_empty());
    let from_template = own.is_none();
    let mut m = own.or_else(|| v::VehiclesMeta::parse(&v::police_template(&scene.name.to_ascii_lowercase())).ok());
    let i = m.as_ref().and_then(|m| v::model_index(m, &scene.name)).unwrap_or(0);
    let names = upfit_export::names::DisplayNames::from_props(&scene.props);
    if let (Some(n), Some(x)) = (&names, &m) {
        // the keys the package fills in for a project with display names
        let model = x.get(i, "modelName").unwrap_or_default();
        m = v::VehiclesMeta::parse(&upfit_export::names::plan(&x.to_string(), &model, n).vehicles).ok();
    }
    let names = names.unwrap_or_default();
    let get = |f: &str| m.as_ref().and_then(|m| m.get(i, f)).map(|t| t.trim().to_string()).unwrap_or_default();
    let model_name = get("modelName");
    let siren: Option<carcols::SirenSetting> = scene.prop(PROP_SIRENS).and_then(|s| serde_json::from_str(s).ok());
    let light: Option<carcols::LightSetting> = scene.prop("upfit.carcols.lights").and_then(|s| serde_json::from_str(s).ok());
    let siren_id = if siren.is_some() || light.is_some() {
        carcols::effective_ids(siren.as_ref(), light.as_ref(), &model_name, upfit_library::sirens::limit(scene).adjuster()).siren
    } else {
        let row = meta(template::CARVARIATIONS).and_then(|t| CarVariationsMeta::parse(t).ok()).and_then(|c| c.find(&model_name).and_then(|i| c.variation(i)));
        row.map(|r| r.siren_settings).unwrap_or(template::DEFAULT_SIREN_ID)
    };
    let game_name = get("gameName");
    upfit_sdk::VehicleIdentity {
        txd_name: get("txdName"),
        handling_id: get("handlingId"),
        make_name: get("vehicleMakeName"),
        audio_name_hash: get("audioNameHash"),
        vehicle_type: get("type"),
        vehicle_class: get("vehicleClass"),
        siren_id,
        from_template,
        game_name_problems: v::game_name_problems(&game_name).into_iter().map(|(code, message)| upfit_sdk::NameProblem { code: code.into(), message }).collect(),
        game_name,
        display_name: names.display,
        display_make: names.make,
        model_name,
    }
}

/// `ctx` for a package that is built as `name`. `props` = a scene with the project's
/// name and properties only.
pub(crate) fn for_package(ctx: &VehicleContext, props: &Scene, name: &str) -> VehicleContext {
    let mut c = ctx.clone();
    c.package.name = Some(name.to_string());
    if !name.eq_ignore_ascii_case(&c.model_name) {
        c.model_name = name.to_ascii_lowercase();
        c.model_name_original = Some(name.to_string());
        c.identity = Some(identity(&Scene { name: name.to_string(), props: props.props.clone(), ..Default::default() }));
    }
    c
}

/// The text a `readonly` form field shows: `path` in `ctx` (`identity.game_name`). Empty when
/// there is no such value.
pub fn read_only(ctx: &VehicleContext, path: &str) -> String {
    let v = serde_json::to_value(ctx).unwrap_or_default();
    match path.split('.').try_fold(&v, |v, k| v.get(k)) {
        Some(serde_json::Value::String(s)) => s.clone(),
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::Array(a)) => a.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string)).collect::<Vec<_>>().join(", "),
        Some(v) => v.to_string(),
    }
}

/// Seats of the model: `seat_dside_f`, `seat_pside_r3` ... each counted once. Copies ZModeler numbers
/// (`seat_dside_f001`) are no seats of their own.
fn seats(scene: &Scene) -> Option<u32> {
    let is_seat = |n: &str| {
        let row = n.strip_prefix("seat_dside_").or_else(|| n.strip_prefix("seat_pside_"));
        row.is_some_and(|r| r == "f" || r.strip_prefix('r').is_some_and(|x| x.is_empty() || (x.len() == 1 && matches!(x.as_bytes()[0], b'1'..=b'9'))))
    };
    let names: std::collections::BTreeSet<String> = scene.nodes.iter().map(|n| n.name.to_ascii_lowercase()).filter(|n| is_seat(n)).collect();
    (!names.is_empty()).then_some(names.len() as u32)
}

/// Build the host API v1 view of `scene`.
pub fn build(scene: &Scene) -> VehicleContext {
    let meta = |file: &str| template::prop_key(file).and_then(|k| scene.prop(k));
    let vehicles = meta(template::VEHICLES);
    let model_name = vehicles.and_then(|t| xml_value(t, "modelName")).filter(|s| !s.is_empty()).unwrap_or_else(|| scene.name.clone());
    let vehicle_class = vehicles.and_then(|t| xml_value(t, "vehicleClass")).unwrap_or_default();
    let nodes: Vec<NodeInfo> = scene
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| NodeInfo { name: n.name.clone(), parent: n.parent.map(|p| scene.nodes[p].name.clone()), position: pos(scene, i), kind: kind_name(&n.kind).into() })
        .collect();
    let mut extras: Vec<ExtraInfo> = vec![];
    for (i, n) in scene.nodes.iter().enumerate() {
        let Some(num) = upfit_library::addon_data::extra_of(n) else { continue };
        if extras.iter().any(|e| e.number == num) {
            continue;
        }
        let mut d = vec![];
        descendants(scene, i, &mut d);
        let light_mesh = |c: usize| scene.nodes[c].mesh.is_some_and(|m| scene.meshes[m].submeshes.iter().any(|s| scene.materials.get(s.material).and_then(|x| x.shader.as_deref()).is_some_and(|sh| sh.contains("emissive") || sh.contains("lights"))));
        let has_light = d.iter().any(|&c| light_mesh(c)) || d.iter().any(|&c| siren_number(&scene.nodes[c].name).is_some());
        // v1.1 per-extra metadata: sirens below it + centre of its light meshes (world)
        let mut ext_sirens: Vec<u32> = d.iter().filter_map(|&c| siren_number(&scene.nodes[c].name)).collect();
        ext_sirens.sort_unstable();
        ext_sirens.dedup();
        let (mut mn, mut mx) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
        for &c in d.iter().filter(|&&c| light_mesh(c)) {
            let m = scene.world_transform(c);
            if let Some(b) = scene.nodes[c].mesh.and_then(|k| scene.meshes[k].bounds()) {
                for corner in 0..8 {
                    let p = glam::Vec3::new(if corner & 1 == 0 { b.0[0] } else { b.1[0] }, if corner & 2 == 0 { b.0[1] } else { b.1[1] }, if corner & 4 == 0 { b.0[2] } else { b.1[2] });
                    let w = m.transform_point3(p);
                    mn = mn.min(w);
                    mx = mx.max(w);
                }
            }
        }
        let light_center = (mn.x <= mx.x).then(|| {
            let c = (mn + mx) * 0.5;
            [round(c.x), round(c.y), round(c.z)]
        });
        extras.push(ExtraInfo { number: num, bone: n.name.clone(), position: pos(scene, i), children: d.iter().map(|&c| scene.nodes[c].name.clone()).collect(), has_light, sirens: ext_sirens, light_center });
    }
    extras.sort_by_key(|e| e.number);
    let setting: Option<upfit_meta::carcols::SirenSetting> = scene.prop(PROP_SIRENS).and_then(|s| serde_json::from_str(s).ok());
    let limit = upfit_library::sirens::siren_limit(scene);
    let mut sirens: Vec<SirenInfo> = vec![];
    for (i, n) in scene.nodes.iter().enumerate() {
        if let Some(k) = siren_number(&n.name) {
            if !sirens.iter().any(|s| s.number == k) {
                sirens.push(SirenInfo { number: k, color: None, position: Some(pos(scene, i)), has_bone: true, in_setting: false });
            }
        }
    }
    if let Some(s) = &setting {
        for (j, l) in s.sirens.iter().enumerate() {
            let k = j as u32 + 1;
            let col = format!("#{:06X}", l.color & 0xFF_FFFF);
            match sirens.iter_mut().find(|x| x.number == k) {
                Some(x) => {
                    x.color = Some(col);
                    x.in_setting = true;
                }
                None => sirens.push(SirenInfo { number: k, color: Some(col), position: None, has_bone: false, in_setting: true }),
            }
        }
    }
    sirens.sort_by_key(|s| s.number);
    let mut materials: Vec<MaterialInfo> = scene.materials.iter().map(|m| MaterialInfo { name: m.name.clone(), shader: m.shader.clone().unwrap_or_default(), uses: 0 }).collect();
    for m in &scene.meshes {
        for s in &m.submeshes {
            if let Some(x) = materials.get_mut(s.material) {
                x.uses += 1;
            }
        }
    }
    let carvar = meta(template::CARVARIATIONS);
    let package = PackageInfo {
        title: scene.prop(template::PROP_TITLE).unwrap_or("").to_string(),
        author: scene.prop(template::PROP_AUTHOR).unwrap_or("").to_string(),
        meta_files: template::PROP_FILES.iter().filter(|(_, k)| scene.prop(k).is_some()).map(|(f, _)| f.to_string()).chain(setting.as_ref().map(|_| template::CARCOLS.to_string())).collect(),
        siren_id: carvar.and_then(|t| xml_value(t, "sirenSettings")).and_then(|v| v.parse().ok()),
        name: None,
    };
    let livery_count = carvar.and_then(|t| upfit_meta::carvariations::CarVariationsMeta::parse(t).ok()).and_then(|c| c.find(&model_name).and_then(|i| c.variation(i))).map_or(0, |v| v.livery_count() as u32);
    VehicleContext {
        livery_count: Some(livery_count),
        model_name_original: Some(model_name.clone()),
        seats: seats(scene),
        pack: None,
        api: 1,
        api_minor: upfit_sdk::API_MINOR,
        siren_setting_full: setting.as_ref().and_then(|s| serde_json::to_value(s).ok()),
        project_name: scene.name.clone(),
        model_name: model_name.to_ascii_lowercase(),
        vehicle_class,
        nodes,
        extras,
        sirens,
        siren_setting: setting.as_ref().map(|s| SirenSummary { id: s.id, name: s.name.clone(), count: s.sirens.len() as u32, bpm: Some(s.sequencer_bpm), limit }),
        materials,
        package,
        identity: Some(identity(scene)),
    }
}
