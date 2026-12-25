//! One-click fixes: each returns ONE existing journaled edit (`SetSceneProp`, `SetNodeProp`,
//! `SetMaterial` + `SetSubmeshMaterial` in a `Batch`, collision `generate_edit`). No new edit
//! variants (those would belong to upfit-scene / upfit-project).

use std::collections::BTreeSet;

use upfit_meta::carcols::SirenSetting;
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use super::scene::{self as sc, PROP_SIRENS, PROP_VEHICLES};
use super::{CheckContext, CheckFinding, Fix};

fn siren_edit(scene: &Scene, st: &SirenSetting) -> Option<SceneEdit> {
    let from = scene.prop(PROP_SIRENS).map(str::to_string);
    let to = Some(serde_json::to_string(st).ok()?);
    (from != to).then(|| SceneEdit::SetSceneProp { key: PROP_SIRENS.into(), from, to })
}

/// The siren id [`fix_for`] picks for `siren.id.*` / `63/K19` (other cars' ids from the context).
pub fn pick_siren_id(scene: &Scene, cx: &CheckContext) -> Option<u32> {
    let used: BTreeSet<u32> = cx.other_siren_ids.iter().flatten().map(|(i, _)| *i).collect();
    upfit_meta::carcols::free_siren_id(&used, sc::ssla(scene), &seed(scene, cx))
}

fn seed(scene: &Scene, cx: &CheckContext) -> String {
    cx.model.clone().unwrap_or_else(|| scene.name.clone())
}

/// Give kit `k` a free id single player can use. A name that starts with the old id follows, also
/// in the project's carvariations (kits are linked by name).
fn kit_id_fix(scene: &Scene, k: usize, cx: &CheckContext) -> Option<Fix> {
    use upfit_meta::kits::{free_kit_id_single_player, KitsData, PROP_KITS};
    let from = scene.prop(PROP_KITS).map(str::to_string);
    let mut d = KitsData::from_prop(from.as_deref()).ok()?;
    let used: BTreeSet<u32> = d.kits.iter().map(|x| x.id).chain(cx.other_kit_ids.iter().flatten().copied()).collect();
    let id = free_kit_id_single_player(&used, &seed(scene, cx))?;
    let kit = d.kits.get_mut(k)?;
    let (old, old_name) = (kit.id, kit.kit_name.clone());
    kit.id = id;
    if let Some(rest) = old_name.strip_prefix(&format!("{old}_")) {
        kit.kit_name = format!("{id}_{rest}");
    }
    let name = kit.kit_name.clone();
    let mut edits = vec![SceneEdit::SetSceneProp { key: PROP_KITS.into(), from, to: Some(d.to_prop()) }];
    if let Some(t) = scene.prop(sc::PROP_CARVARIATIONS) {
        let to = t.replace(&format!(">{old_name}<"), &format!(">{name}<"));
        if to != t {
            edits.push(SceneEdit::SetSceneProp { key: sc::PROP_CARVARIATIONS.into(), from: Some(t.to_string()), to: Some(to) });
        }
    }
    let label = format!("Use free kit id {id} (was {old})");
    Some(Fix { edit: SceneEdit::Batch { label: label.clone(), edits }, label })
}

pub(crate) fn fix_for(scene: &Scene, f: &CheckFinding, cx: &CheckContext) -> Option<Fix> {
    match f.check.as_str() {
        "siren.id.vanilla" | "siren.id.byte_range" | "63/K19" => {
            let mut st = sc::siren_setting(scene)?;
            let id = pick_siren_id(scene, cx)?;
            let old = st.id;
            st.id = id;
            Some(Fix { label: format!("Use free siren id {id} (was {old})"), edit: siren_edit(scene, &st)? })
        }
        "light.id.vanilla" => {
            let mut l = sc::light_setting(scene)?;
            let old = l.id;
            l.id = upfit_meta::carcols::free_light_id(&BTreeSet::new(), &seed(scene, cx))?;
            let from = scene.prop(sc::PROP_LIGHTS).map(str::to_string);
            let edit = SceneEdit::SetSceneProp { key: sc::PROP_LIGHTS.into(), from, to: Some(serde_json::to_string(&l).ok()?) };
            Some(Fix { label: format!("Use free light id {} (was {old})", l.id), edit })
        }
        "63/K21" => {
            let field = &f.meta.iter().find(|m| m.field.starts_with("kits["))?.field;
            kit_id_fix(scene, field[5..].split(']').next()?.parse().ok()?, cx)
        }
        "siren.fields.risky" => {
            let mut st = sc::siren_setting(scene)?;
            let (v, _) = upfit_meta::carcols::vanilla_presets();
            let p = v.iter().find(|s| s.id == 13)?;
            st.light_inner_cone_angle = p.light_inner_cone_angle;
            st.light_outer_cone_angle = p.light_outer_cone_angle;
            st.light_offset = p.light_offset;
            st.texture_name = p.texture_name.clone();
            Some(Fix { label: "Set cone angles, light offset and light texture to the vanilla police values".into(), edit: siren_edit(scene, &st)? })
        }
        "tint.diffuse_tint_grey" => {
            let model = cx.model.clone().unwrap_or_else(|| scene.name.clone());
            let (_, [a, r, g, b]) = sc::diffuse_tint(scene, &model)?;
            let y = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32).round().clamp(0.0, 255.0) as u8;
            let val = format!("0x{a:02X}{y:02X}{y:02X}{y:02X}");
            let t = scene.prop(PROP_VEHICLES)?;
            let mut v = upfit_meta::vehicles::VehiclesMeta::parse(t).ok()?;
            let names = v.model_names();
            let i = names.iter().position(|m| m.eq_ignore_ascii_case(&model)).or(if names.len() == 1 { Some(0) } else { None })?;
            if !v.set(i, "diffuseTint", &val) {
                return None;
            }
            let to = v.to_string();
            Some(Fix { label: format!("Set diffuseTint to grey {val}"), edit: SceneEdit::SetSceneProp { key: PROP_VEHICLES.into(), from: Some(t.to_string()), to: Some(to) } })
        }
        "siren.light_id_leftover" => {
            let node = f.targets.nodes.first()?.node;
            light_id_clear(scene, node)
        }
        "joint.no_collision" => {
            let bone = f.finding.subject.clone()?;
            let (e, msg) = crate::collision_edit::generate_edit(scene, &bone, upfit_scene::edit_collision::GenMode::Hull, 64).ok()?;
            Some(Fix { label: format!("Generate [COL] for {bone}: {msg}"), edit: e })
        }
        "mat.emissive_below_glass" => {
            let (&e, &g) = (f.targets.materials.first()?, f.targets.materials.get(1)?);
            swap_materials(scene, e, g).map(|edit| Fix { label: format!("Move '{}' above '{}' in the material list", scene.materials[e].name, scene.materials[g].name), edit })
        }
        _ => None,
    }
}

/// Clear vehicle light ids on a siren part: its light-shader vertex ids 1..=18 -> 0 and the
/// bone light id prop on the node (one Batch of SetNodeProp).
fn light_id_clear(scene: &Scene, node: usize) -> Option<Fix> {
    let rig = crate::rig::Rig::build(scene);
    let part = rig.parts.iter().find(|p| p.node == node)?;
    let mut edits = vec![];
    let n = &scene.nodes[node];
    let mesh = &scene.meshes[n.mesh?];
    if let Some((_, raw)) = n.props.iter().find(|(k, _)| k == crate::mesh::VERTEX_ID_PROP) {
        if let Some(mut v) = crate::collision::decode_surface_runs(raw).filter(|v| v.len() == mesh.positions.len()) {
            let shader = |m: usize| sc::shader_name(scene.materials.get(m).and_then(|x| x.shader.as_deref()));
            for sm in mesh.submeshes.iter().filter(|x| crate::mesh::alpha_is_id(&shader(x.material))) {
                for &i in &mesh.indices[sm.start as usize..(sm.start + sm.count) as usize] {
                    if (1..=18).contains(&v[i as usize]) {
                        v[i as usize] = 0;
                    }
                }
            }
            let to = upfit_scene::edit_collision::encode_runs(&v);
            if &to != raw {
                edits.push(SceneEdit::SetNodeProp { node, key: crate::mesh::VERTEX_ID_PROP.into(), from: Some(raw.clone()), to: Some(to) });
            }
        }
    }
    let b = &rig.bones[part.bone];
    for &pn in b.prop_nodes.iter().chain(b.node.iter()).collect::<BTreeSet<_>>() {
        if let Some((_, v)) = scene.nodes[pn].props.iter().find(|(k, _)| k == upfit_scene::edit_rig::PROP_LIGHT_ID) {
            if v.trim().parse::<u32>().ok().is_some_and(|x| (1..=18).contains(&x)) {
                edits.push(SceneEdit::SetNodeProp { node: pn, key: upfit_scene::edit_rig::PROP_LIGHT_ID.into(), from: Some(v.clone()), to: None });
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    Some(Fix { label: format!("Clear the light id on {}", n.name), edit: SceneEdit::Batch { label: format!("clear light id on {}", n.name), edits } })
}

/// Swap two materials' places in the list (content + every sub-mesh reference), so `a` ends up
/// where `b` was. One Batch; its inverse restores the scene exactly.
pub(crate) fn swap_materials(scene: &Scene, a: usize, b: usize) -> Option<SceneEdit> {
    if a == b || a >= scene.materials.len() || b >= scene.materials.len() {
        return None;
    }
    let (ma, mb) = (scene.materials[a].clone(), scene.materials[b].clone());
    let mut edits = vec![
        SceneEdit::SetMaterial { index: a, from: Box::new(ma.clone()), to: Box::new(mb.clone()) },
        SceneEdit::SetMaterial { index: b, from: Box::new(mb), to: Box::new(ma) },
    ];
    for (mi, m) in scene.meshes.iter().enumerate() {
        for (si, s) in m.submeshes.iter().enumerate() {
            let to = if s.material == a { b } else if s.material == b { a } else { continue };
            edits.push(SceneEdit::SetSubmeshMaterial { mesh: mi, submesh: si, from: s.material, to });
        }
    }
    Some(SceneEdit::Batch { label: "reorder materials".into(), edits })
}
