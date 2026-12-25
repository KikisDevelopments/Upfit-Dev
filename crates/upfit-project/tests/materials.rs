//! Materials editor persistence: edited material blocks, presets, duplicates and
//! sub-mesh assignment are journaled ops, survive save/reopen and a crash (journal replay), and
//! undo through the persisted stack.

mod common;
use common::*;
use upfit_project::*;
use upfit_scene::edit::SceneEdit;
use upfit_scene::{ParamValue, ShaderParam};

fn edited(p: &Project, i: usize, spec: f32) -> upfit_scene::Material {
    let mut m = p.scene().materials[i].clone();
    m.shader = Some("vehicle_paint1".into());
    m.preset = Some("nosplash".into());
    m.shader_params = Some(vec![
        ShaderParam { name: "DiffuseSampler".into(), value: ParamValue::Texture(Some("vehicle_generic_smallspecmap".into())) },
        ShaderParam { name: "specularIntensityMult".into(), value: ParamValue::Vectors(vec![[spec, 0.0, 0.0, 0.0]]) },
        ShaderParam { name: "matDiffuseColor".into(), value: ParamValue::Vectors(vec![[2.0, 2.0, 2.0, 0.0]]) },
    ]);
    m
}

#[test]
fn material_edits_persist_replay_and_undo() {
    let dir = tmp("materials.upfit");
    let mut p = Project::create(&dir, synthetic("m")).unwrap();
    let original = canonical(&p);
    // 1. edit material 0 (block + preset), journaled via the scene-edit conversion
    let e = SceneEdit::SetMaterial { index: 0, from: Box::new(p.scene().materials[0].clone()), to: Box::new(edited(&p, 0, 0.77)) };
    p.execute(Op::from_scene_edit(&e)).unwrap();
    // 2. duplicate material 1 and assign it to the first sub-mesh that uses material 1
    let n = p.scene().materials.len();
    let mut dup = p.scene().materials[1].clone();
    dup.name.push_str(" (copy)");
    let (mi, si) = p
        .scene()
        .meshes
        .iter()
        .enumerate()
        .find_map(|(mi, m)| m.submeshes.iter().position(|s| s.material == 1).map(|si| (mi, si)))
        .expect("a sub-mesh using material 1");
    let e = SceneEdit::Batch {
        label: "Duplicate glass".into(),
        edits: vec![SceneEdit::AddMaterial { index: n, material: Box::new(dup) }, SceneEdit::SetSubmeshMaterial { mesh: mi, submesh: si, from: 1, to: n }],
    };
    p.execute(Op::from_scene_edit(&e)).unwrap();
    let after = canonical(&p);
    assert!(after.contains("specularIntensityMult") && after.contains("nosplash"));
    // stale precondition is refused
    let stale = Op::SetMaterial { material: 0, from: Box::new(doc::MaterialDoc::from_material(&upfit_scene::Material::named("x"))), to: Box::new(doc::MaterialDoc::from_material(&upfit_scene::Material::named("y"))) };
    assert!(p.execute(stale).is_err());
    // removing a referenced material is refused
    let rm = Op::RemoveMaterial { index: n, material: Box::new(doc::MaterialDoc::from_material(&p.scene().materials[n])) };
    assert!(p.execute(rm).is_err());
    std::mem::forget(p); // crash without saving

    // journal replay restores both edits and the undo stack
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 2, "{rep:?}");
    assert_eq!(canonical(&q), after);
    assert_eq!(q.scene().materials[0].param_vec("specularIntensityMult"), Some([0.77, 0.0, 0.0, 0.0]));
    assert_eq!(q.scene().materials[0].preset.as_deref(), Some("nosplash"));
    assert_eq!(q.scene().meshes[mi].submeshes[si].material, n);
    // explicit save + clean reopen keeps the edited block bit-exact
    q.save().unwrap();
    drop(q);
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!(canonical(&q), after);
    assert_eq!(q.scene().materials[0].shader_params, edited_block());
    // the persisted stack undoes both steps
    assert_eq!(q.undo_label().as_deref(), Some("Duplicate glass"));
    assert!(q.undo().unwrap());
    assert!(q.undo().unwrap());
    assert_eq!(canonical(&q), original);
    assert!(q.redo().unwrap());
    assert!(q.scene().materials[0].shader_params.is_some());
}

fn edited_block() -> Option<Vec<ShaderParam>> {
    Some(vec![
        ShaderParam { name: "DiffuseSampler".into(), value: ParamValue::Texture(Some("vehicle_generic_smallspecmap".into())) },
        ShaderParam { name: "specularIntensityMult".into(), value: ParamValue::Vectors(vec![[0.77, 0.0, 0.0, 0.0]]) },
        ShaderParam { name: "matDiffuseColor".into(), value: ParamValue::Vectors(vec![[2.0, 2.0, 2.0, 0.0]]) },
    ])
}

#[test]
fn old_scene_json_without_editor_fields_loads() {
    // a v1 material doc written in older versions has no shader_params/preset keys
    let json = r#"{"name":"paint","shader":"vehicle_paint1","bucket":"unassigned"}"#;
    let d: doc::MaterialDoc = serde_json::from_str(json).unwrap();
    let m = d.to_material();
    assert!(m.shader_params.is_none() && m.preset.is_none());
    // and an unedited material writes no new keys (old readers see the same JSON)
    let s = serde_json::to_string(&doc::MaterialDoc::from_material(&m)).unwrap();
    assert!(!s.contains("shader_params") && !s.contains("preset"), "{s}");
}
