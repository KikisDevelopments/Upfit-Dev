//! Presets: save from a project -> apply to another as ONE undo step (undo
//! byte-identical, redo, crash replay from the journal, save/reopen), dry run == actual changes,
//! conflicts (siren limit, missing bones, missing metadata), zip round trip, texture dedupe.
//! Synthetic scenes always run; the sample-based round trip is skipped when samples are absent.

use std::path::{Path, PathBuf};
use upfit_library::presets::*;
use upfit_library::*;
use upfit_project::{Op, Project};
use upfit_scene::{Material, Node, NodeKind, Scene, Texture, TextureRef, TextureSlot};

fn tmp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-presets").join(format!("{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn doc(p: &mut Project) -> String {
    p.save().unwrap();
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(p.root().join("scene.json")).unwrap()).unwrap();
    let o = v.as_object_mut().unwrap();
    o.remove("state");
    o.remove("next_node_id");
    serde_json::to_string_pretty(&v).unwrap()
}

fn fake_dds(seed: u8, n: usize) -> Vec<u8> {
    let mut b = b"DDS ".to_vec();
    b.resize(128, 0);
    b.extend((0..n).map(|i| (i as u8).wrapping_mul(seed)));
    b
}

/// A small car-like scene: chassis with doors, an extra, two sirens, two textured materials.
fn scene(name: &str, bones: &[&str], seed: u8) -> Scene {
    let mut s = Scene { name: name.into(), ..Default::default() };
    let root = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
    for b in bones {
        s.add_node(Node::new(*b, NodeKind::Dummy), Some(root));
    }
    s.textures.push(Texture { name: format!("{name}_paint"), dds: Some(fake_dds(seed, 256)), width: 8, height: 8, mip_levels: 1, format: "DXT1".into(), dictionary: String::new(), source_id: None });
    s.textures.push(Texture { name: "shared_nrml".into(), dds: Some(fake_dds(3, 256)), width: 8, height: 8, mip_levels: 1, format: "DXT5".into(), dictionary: String::new(), source_id: None });
    let mut m = Material::named("body");
    m.shader = Some("vehicle_paint1".into());
    m.params = vec![("matDiffuseColor".into(), "2,1,1,1".into())];
    m.textures = vec![TextureRef { slot: TextureSlot::Diffuse, texture: Some(0), name: format!("{name}_paint") }, TextureRef { slot: TextureSlot::Normal, texture: Some(1), name: "shared_nrml".into() }];
    s.materials.push(m);
    let mut g = Material::named("glass");
    g.shader = Some("vehicle_vehglass".into());
    s.materials.push(g);
    s
}

fn credit() -> Credits {
    Credits { author: "Tester".into(), credit_line: "Preset by Tester".into(), terms: vec![LicenseTerm::Free], ..Default::default() }
}

fn draft(name: &str) -> PresetDraft {
    PresetDraft { name: name.into(), credits: credit(), tags: vec!["Police".into()], ..Default::default() }
}

fn set_prop(p: &mut Project, k: &str, v: &str) {
    let from = p.scene().prop(k).map(str::to_string);
    p.execute(Op::SetSceneProp { key: k.into(), from, to: Some(v.into()) }).unwrap();
}

#[test]
fn presets_material_one_undo_step_and_textures_dedupe() {
    let d = tmp("mat");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let a = Project::create(d.join("A.upfit"), scene("cara", &["door_dside_f"], 7)).unwrap();
    let meta = lib.save_preset_from_project(&a, PresetKind::Material, &PresetSelection::default(), draft("Body paint")).unwrap();
    assert_eq!(meta.kind, PresetKind::Material);
    assert_eq!(meta.format, PRESET_FORMAT);
    let dir = d.join("lib/presets/material").join(&meta.id.0);
    assert!(dir.join(PRESET_FILE).is_file());
    let texdir = d.join("lib/presets/textures");
    assert_eq!(std::fs::read_dir(&texdir).unwrap().count(), 2);
    // second preset with the same textures: no new texture files (content-addressed)
    lib.save_preset_from_project(&a, PresetKind::Material, &PresetSelection { materials: vec![0], ..Default::default() }, draft("Body only")).unwrap();
    assert_eq!(std::fs::read_dir(&texdir).unwrap().count(), 2, "textures deduped across presets");
    let preset = lib.get_preset(&meta.id).unwrap().preset;
    assert_eq!(preset.meta.credits, credit());
    assert_eq!(lib.list_presets(Some(PresetKind::Material)).len(), 2);
    assert_eq!(lib.search_presets(&PresetQuery { text: "paint tester".into(), ..Default::default() }).len(), 1);

    // apply to B (B has its own "body" + "glass": replaced by name; shared_nrml reused by hash)
    let mut b = Project::create(d.join("B.upfit"), scene("carb", &["door_dside_f"], 9)).unwrap();
    let before = doc(&mut b);
    let n_tex = b.scene().textures.len();
    let prev = lib.preview_apply(&b, &preset, &ApplyOptions::default()).unwrap();
    assert!(!prev.is_blocked());
    assert_eq!(prev.changes.iter().filter(|c| c.target_kind == "texture").count(), 1, "{:?}", prev.changes);
    assert!(prev.warnings.iter().any(|w| w.contains("reused")));
    // preview wrote nothing
    assert_eq!(doc(&mut b), before);
    let depth = b.undo_depth();
    let r = lib.apply_preset(&mut b, &preset, &ApplyOptions::default()).unwrap();
    assert_eq!(r.preview.changes, prev.changes, "dry run == actual changes");
    assert_eq!((r.undo_depth_before, r.undo_depth_after), (depth, depth + 1), "one undo step");
    assert_eq!(b.scene().textures.len(), n_tex + 1);
    assert_eq!(b.scene().materials.len(), 2, "replaced by name, nothing added");
    let body = &b.scene().materials[0];
    assert_eq!(body.name, "body");
    assert_eq!(body.textures[0].texture, Some(n_tex), "points at the imported texture");
    assert_eq!(body.textures[1].texture, Some(1), "shared normal reused");
    let applied = doc(&mut b);
    // undo -> byte-identical scene doc; redo -> applied again
    assert!(b.undo().unwrap());
    assert_eq!(doc(&mut b), before);
    assert!(b.redo().unwrap());
    assert_eq!(doc(&mut b), applied);
    // crash replay: apply on a fresh copy, drop without saving, reopen = applied
    let mut c = Project::create(d.join("C.upfit"), scene("carb", &["door_dside_f"], 9)).unwrap();
    lib.apply_preset(&mut c, &preset, &ApplyOptions::default()).unwrap();
    let c_doc = {
        let s = serde_json::to_string(&upfit_project::doc::MaterialDoc::from_material(&c.scene().materials[0])).unwrap();
        drop(c);
        s
    };
    let (mut c2, rep) = Project::open_with(d.join("C.upfit"), upfit_project::OpenOptions::default()).unwrap();
    assert!(rep.replayed > 0, "journal replayed");
    assert_eq!(serde_json::to_string(&upfit_project::doc::MaterialDoc::from_material(&c2.scene().materials[0])).unwrap(), c_doc);
    assert!(c2.undo().unwrap());
    assert_eq!(c2.scene().textures.len(), n_tex);
    // save / reopen
    let mut b2 = Project::open(d.join("B.upfit")).unwrap();
    assert_eq!(doc(&mut b2), applied);
    // AddNew mode adds materials with unique names
    let r = lib.apply_preset(&mut b2, &preset, &ApplyOptions { material_mode: MaterialMode::AddNew, ..Default::default() }).unwrap();
    assert_eq!(b2.scene().materials.len(), 4);
    assert!(r.preview.changes.iter().filter(|c| c.target_kind == "material").all(|c| c.from.is_none()));
    assert_ne!(b2.scene().materials[2].name, "body");
    // applying a preset to its own source: every texture reused, nothing new
    let mut a = a;
    let r = lib.apply_preset(&mut a, &preset, &ApplyOptions::default()).unwrap();
    assert!(r.preview.changes.iter().all(|c| c.target_kind != "texture"));
    assert!(r.label.is_empty() && r.undo_depth_after == r.undo_depth_before, "no-op apply records no step");
}

fn siren_setting(rows: usize, id: u32) -> String {
    let mut s = upfit_meta::carcols::SirenSetting { id, name: format!("set{id}"), ..Default::default() };
    s.resize(rows.max(20));
    for (i, r) in s.sirens.iter_mut().enumerate().take(rows) {
        r.flashiness.sequencer = 0xAAAA_0000 | i as u32;
        r.color = 0xFF00_00FF;
    }
    serde_json::to_string(&s).unwrap()
}

#[test]
fn presets_lighting_conflicts_and_ids() {
    let d = tmp("light");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let mut a = Project::create(d.join("A.upfit"), scene("cara", &["siren1", "siren2"], 7)).unwrap();
    set_prop(&mut a, "upfit.siren_limit", "32");
    set_prop(&mut a, "upfit.carcols.sirens", &siren_setting(24, 4242));
    set_prop(&mut a, "upfit.siren_grid.layout", "1,2,0,3,24");
    let meta = lib.save_preset_from_project(&a, PresetKind::Lighting, &PresetSelection::all(), draft("24 lights")).unwrap();
    let preset = lib.get_preset(&meta.id).unwrap().preset;
    let PresetBody::Lighting(lp) = &preset.body else { panic!() };
    assert_eq!(lp.siren_limit, Some(32));

    let mut b = Project::create(d.join("B.upfit"), scene("carb", &["siren1"], 9)).unwrap();
    set_prop(&mut b, "upfit.carcols.sirens", &siren_setting(3, 77));
    let names: Vec<String> = b.scene().nodes.iter().map(|n| n.name.clone()).collect();
    let before = doc(&mut b);
    // 24 used rows vs limit 20: refused, nothing changes
    let prev = lib.preview_apply(&b, &preset, &ApplyOptions::default()).unwrap();
    assert!(prev.is_blocked());
    assert!(prev.conflicts.iter().any(|c| c.kind == "siren_limit" && c.blocking && c.message.contains("24")));
    assert!(matches!(lib.apply_preset(&mut b, &preset, &ApplyOptions::default()), Err(Error::Refused(_))));
    assert_eq!(doc(&mut b), before);
    // allow: rows dropped, own id kept (77), numbering / nodes untouched
    let opts = ApplyOptions { allow_over_limit: true, ..Default::default() };
    let prev = lib.preview_apply(&b, &preset, &opts).unwrap();
    let r = lib.apply_preset(&mut b, &preset, &opts).unwrap();
    assert_eq!(r.preview, prev);
    assert_eq!(r.undo_depth_after, r.undo_depth_before + 1);
    let st: upfit_meta::carcols::SirenSetting = serde_json::from_str(b.scene().prop("upfit.carcols.sirens").unwrap()).unwrap();
    assert_eq!(st.id, 77, "the project's siren setting id is kept");
    assert_eq!(st.sirens.len(), 20);
    assert_eq!(st.sirens[2].flashiness.sequencer, 0xAAAA_0002);
    assert_eq!(b.scene().nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>(), names, "no bone renumbering");
    assert_eq!(b.scene().prop("upfit.siren_grid.layout"), Some("1,2,0,3,24"));
    assert!(r.preview.conflicts.iter().any(|c| c.kind == "siren_limit" && !c.blocking && c.message.contains("[24]")));
    assert!(b.undo().unwrap());
    assert_eq!(doc(&mut b), before, "undo byte-identical");
    // into a 32-limit project with no setting: applies cleanly, id 0 = automatic package id
    let mut c = Project::create(d.join("C.upfit"), scene("carc", &[], 5)).unwrap();
    set_prop(&mut c, "upfit.siren_limit", "32");
    let r = lib.apply_preset(&mut c, &preset, &ApplyOptions::default()).unwrap();
    assert!(r.preview.conflicts.is_empty(), "{:?}", r.preview.conflicts);
    let st: upfit_meta::carcols::SirenSetting = serde_json::from_str(c.scene().prop("upfit.carcols.sirens").unwrap()).unwrap();
    assert_eq!((st.id, st.sirens.len()), (0, 24));
}

/// A project of a newer Upfit: read as the largest known limit, and the text in the project stays,
/// through edits and saving.
#[test]
fn a_newer_siren_limit_is_kept() {
    let d = tmp("newer_limit");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    for (text, reads_as, noted) in [("20", 20, false), ("32", 32, false), ("40", 32, true), ("48", 32, true), ("abc", 20, false)] {
        let root = d.join(format!("p{text}.upfit"));
        let mut p = Project::create(&root, scene("car", &["siren1"], 7)).unwrap();
        set_prop(&mut p, "upfit.siren_limit", text);
        set_prop(&mut p, "upfit.carcols.sirens", &siren_setting(24, 0));
        p.save().unwrap();
        drop(p);
        let mut p = Project::open(&root).unwrap();
        assert_eq!(upfit_library::sirens::siren_limit(p.scene()), reads_as, "{text}");
        assert_eq!(upfit_library::sirens::limit_note(p.scene()).is_some(), noted, "{text}");
        // 24 lights fit into every limit above 20
        let meta = lib.save_preset_from_project(&p, PresetKind::Lighting, &PresetSelection::all(), draft(&format!("lights {text}"))).unwrap();
        let preset = lib.get_preset(&meta.id).unwrap().preset;
        let r = lib.apply_preset(&mut p, &preset, &ApplyOptions::default());
        assert_eq!(r.is_ok(), reads_as == 32, "{text}");
        set_prop(&mut p, "upfit.siren_grid.layout", "1,2");
        p.save().unwrap();
        drop(p);
        assert_eq!(Project::open(&root).unwrap().scene().prop("upfit.siren_limit"), Some(text));
    }
}

#[test]
fn presets_rig_extras_meta_and_missing_bones() {
    let d = tmp("rig");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let mut a = Project::create(d.join("A.upfit"), scene("cara", &["door_dside_f", "door_pside_f", "extra_1", "extra_2"], 7)).unwrap();
    let id = |p: &Project, n: &str| p.node_id(p.scene().nodes.iter().position(|x| x.name == n).unwrap()).unwrap();
    for (n, k, v) in [("door_dside_f", "upfit.joint", "rz -72 0"), ("door_pside_f", "upfit.joint", "rz 0 72"), ("door_pside_f", "upfit.bone_flags", "0x1"), ("extra_1", "upfit.extra_flags", "strong")] {
        let node = id(&a, n);
        a.execute(Op::SetNodeProp { node, key: k.into(), from: None, to: Some(v.into()) }).unwrap();
    }
    assert!(a.ensure_metadata("cara", 130).unwrap());
    let meta_rig = lib.save_preset_from_project(&a, PresetKind::Rig, &PresetSelection::default(), draft("Doors")).unwrap();
    let rig = lib.get_preset(&meta_rig.id).unwrap().preset;
    let PresetBody::Rig(rp) = &rig.body else { panic!() };
    assert_eq!(rp.bones.len(), 2);
    // B lacks door_pside_f: skipped with a warning, never a panic
    let mut b = Project::create(d.join("B.upfit"), scene("carb", &["door_dside_f", "extra_1"], 9)).unwrap();
    let before = doc(&mut b);
    let r = lib.apply_preset(&mut b, &rig, &ApplyOptions::default()).unwrap();
    assert!(r.preview.conflicts.iter().any(|c| c.kind == "missing_bone" && !c.blocking && c.message.contains("door_pside_f")));
    assert_eq!(r.preview.changes.len(), 1);
    let n = b.scene().nodes.iter().find(|x| x.name == "door_dside_f").unwrap();
    assert_eq!(n.props, vec![("upfit.joint".to_string(), "rz -72 0".to_string())]);
    assert!(b.undo().unwrap());
    assert_eq!(doc(&mut b), before);
    // a rig preset naming only missing bones: zero changes, no step, no panic
    let ghost = Preset { meta: rig.meta.clone(), body: PresetBody::Rig(RigPreset { bones: vec![BoneProps { bone: "nope".into(), props: vec![("upfit.joint".into(), "x".into())] }] }) };
    let r = lib.apply_preset(&mut b, &ghost, &ApplyOptions::default()).unwrap();
    assert!(r.preview.changes.is_empty() && r.undo_depth_after == r.undo_depth_before);

    // extras: bone flags + vehicles.meta tokens (B has no metadata -> missing_meta warning)
    {
        let set = upfit_project::meta::metadata(a.scene());
        let mut v = upfit_meta::vehicles::VehiclesMeta::parse(&set["vehicles.meta"]).unwrap();
        let mut f = v.flags(0);
        f.push("FLAG_EXTRAS_ONLY_BREAK_WHEN_DESTROYED".into());
        v.set_flags(0, &f);
        v.set(0, "requiredExtras", "EXTRA_1");
        assert!(a.set_metadata("vehicles.meta", &v.to_string()).unwrap());
    }
    let ex = lib.save_preset_from_project(&a, PresetKind::Extras, &PresetSelection::default(), draft("Extras")).unwrap();
    let ex = lib.get_preset(&ex.id).unwrap().preset;
    let PresetBody::Extras(ep) = &ex.body else { panic!() };
    assert!(ep.flags.contains(&"FLAG_EXTRAS_ONLY_BREAK_WHEN_DESTROYED".to_string()) && ep.flags.iter().all(|f| f.starts_with("FLAG_EXTRAS")), "{:?}", ep.flags);
    assert_eq!(ep.required_extras, vec!["EXTRA_1".to_string()]);
    let r = lib.apply_preset(&mut b, &ex, &ApplyOptions::default()).unwrap();
    assert!(r.preview.conflicts.iter().any(|c| c.kind == "missing_meta"));
    assert!(r.preview.conflicts.iter().any(|c| c.kind == "missing_bone" && c.message.contains("extra_2")));
    assert_eq!(b.scene().nodes.iter().find(|x| x.name == "extra_1").unwrap().props, vec![("upfit.extra_flags".to_string(), "strong".to_string())]);
    b.undo().unwrap();
    assert!(b.ensure_metadata("carb", 131).unwrap());
    let r = lib.apply_preset(&mut b, &ex, &ApplyOptions::default()).unwrap();
    assert!(r.preview.changes.iter().any(|c| c.target_kind == "meta_field"));
    let set = upfit_project::meta::metadata(b.scene());
    let v = upfit_meta::vehicles::VehiclesMeta::parse(&set["vehicles.meta"]).unwrap();
    assert!(v.flags(0).contains(&"FLAG_EXTRAS_ONLY_BREAK_WHEN_DESTROYED".to_string()));
    assert_eq!(v.get(0, "requiredExtras").as_deref(), Some("EXTRA_1"));

    // meta: handling fMass from A to B
    {
        let set = upfit_project::meta::metadata(a.scene());
        let mut h = upfit_meta::handling::HandlingMeta::parse(&set["handling.meta"]).unwrap();
        assert!(h.set(0, "fMass", "2345.000000"));
        a.set_metadata("handling.meta", &h.to_string()).unwrap();
    }
    let mm = lib.save_preset_from_project(&a, PresetKind::Meta, &PresetSelection { meta_fields: vec![("handling.meta".into(), "fMass".into()), ("vehicles.meta".into(), "vehicleClass".into())], ..Default::default() }, draft("Heavy")).unwrap();
    let mm = lib.get_preset(&mm.id).unwrap().preset;
    let before = doc(&mut b);
    let prev = lib.preview_apply(&b, &mm, &ApplyOptions::default()).unwrap();
    let r = lib.apply_preset(&mut b, &mm, &ApplyOptions::default()).unwrap();
    assert_eq!(prev, r.preview);
    assert_eq!(r.preview.changes.len(), 1, "{:?}", r.preview.changes);
    let set = upfit_project::meta::metadata(b.scene());
    let h = upfit_meta::handling::HandlingMeta::parse(&set["handling.meta"]).unwrap();
    assert_eq!(h.get(0, "fMass").as_deref(), Some("2345.000000"));
    b.undo().unwrap();
    assert_eq!(doc(&mut b), before);
    // default selection works too
    let all = lib.save_preset_from_project(&a, PresetKind::Meta, &PresetSelection::default(), draft("All meta")).unwrap();
    let PresetBody::Meta(m) = lib.get_preset(&all.id).unwrap().preset.body else { panic!() };
    assert!(m.fields.len() > 10);
}

/// The texture "hash" in a preset is a text from somebody else. It is no path, neither
/// in a zip nor in a preset folder that was copied into the library.
#[test]
fn a_texture_hash_is_never_a_path() {
    use std::io::{Read, Write};
    let d = tmp("hashpath");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let a = Project::create(d.join("A.upfit"), scene("cara", &[], 7)).unwrap();
    let meta = lib.save_preset_from_project(&a, PresetKind::Material, &PresetSelection::default(), draft("P")).unwrap();
    let good = lib.export_preset_zip(&meta.id, d.join("p.zip")).unwrap();
    let hash = std::fs::read_dir(d.join("lib/presets/textures")).unwrap().next().unwrap().unwrap().path().file_stem().unwrap().to_string_lossy().into_owned();
    // a file the path would reach
    std::fs::copy(d.join("lib/presets/textures").join(format!("{hash}.dds")), d.join("outside.dds")).unwrap();
    let outside = d.join("outside").to_string_lossy().replace('\\', "/");
    for bad in [outside.as_str(), "../../../outside", "//localhost/share/x", ""] {
        let mut z = zip::ZipArchive::new(std::fs::File::open(&good).unwrap()).unwrap();
        let p = d.join("bad.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        for i in 0..z.len() {
            let mut e = z.by_index(i).unwrap();
            let name = e.name().unwrap().into_owned();
            let mut b = vec![];
            e.read_to_end(&mut b).unwrap();
            if name.ends_with(PRESET_FILE) {
                let mut p: Preset = serde_json::from_str(&String::from_utf8(b).unwrap().replace(&hash, bad)).unwrap();
                p.meta.content_hash = upfit_project::BlobHash::of(&serde_json::to_vec(&p.body).unwrap()).hex();
                b = serde_json::to_vec(&p).unwrap();
            }
            w.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(&b).unwrap();
        }
        w.finish().unwrap();
        let other = Library::create(d.join("lib2"), "t2").unwrap_or_else(|_| Library::open(d.join("lib2")).unwrap());
        let e = other.import_preset_zip(&p, false).unwrap_err().to_string();
        assert!(e.contains("not a content hash"), "{bad}: {e}");
        assert!(other.list_presets(None).is_empty());
        // the same text in a preset that is already in the library
        let mut preset = lib.get_preset(&meta.id).unwrap().preset;
        let PresetBody::Material(m) = &mut preset.body else { panic!("material preset") };
        for t in m.textures.iter_mut().filter(|t| t.blob.as_deref() == Some(&hash)) {
            t.blob = Some(bad.into());
        }
        let mut b = Project::create(d.join(format!("B{}.upfit", bad.len())), scene("carb", &[], 9)).unwrap();
        let r = lib.apply_preset(&mut b, &preset, &ApplyOptions::default());
        assert!(r.is_err_and(|e| e.to_string().contains("not a content hash")), "{bad}");
    }
}

#[test]
fn presets_zip_round_trip_and_park() {
    let d = tmp("zip");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let a = Project::create(d.join("A.upfit"), scene("cara", &[], 7)).unwrap();
    let meta = lib.save_preset_from_project(&a, PresetKind::Material, &PresetSelection::default(), draft("Shareable")).unwrap();
    let zip = lib.export_preset_zip(&meta.id, d.join("share/p.zip")).unwrap();
    let other = Library::create(d.join("lib2"), "t2").unwrap();
    let m2 = other.import_preset_zip(&zip, false).unwrap();
    assert_eq!(m2, meta);
    assert_eq!(other.get_preset(&meta.id).unwrap().preset, lib.get_preset(&meta.id).unwrap().preset);
    assert_eq!(std::fs::read_dir(d.join("lib2/presets/textures")).unwrap().count(), 2);
    // again: no-op
    assert_eq!(other.import_preset_zip(&zip, false).unwrap(), meta);
    assert_eq!(other.list_presets(None).len(), 1);
    // the imported preset applies in the other library
    let mut b = Project::create(d.join("B.upfit"), scene("carb", &[], 9)).unwrap();
    let p = other.find_preset("shareable").unwrap().preset;
    other.apply_preset(&mut b, &p, &ApplyOptions::default()).unwrap();
    // metadata edit + park (never deleted)
    let mut m = meta.clone();
    m.name = "Renamed".into();
    m.credits.credit_line = "new line".into();
    let u = lib.update_preset_meta(&m).unwrap();
    assert_eq!((u.name.as_str(), u.content_hash.as_str()), ("Renamed", meta.content_hash.as_str()));
    let parked = lib.park_preset(&meta.id).unwrap();
    assert!(parked.join(PRESET_FILE).is_file());
    assert!(lib.list_presets(None).is_empty());
}

#[test]
fn presets_sample_materials_round_trip() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    if !p.join("basevertex.z3d").is_file() || !p.join("radio.z3d").is_file() {
        eprintln!("SKIP: samples not present");
        return;
    }
    let load = |n: &str| {
        let z = upfit_z3d::Z3dFile::read(p.join(n)).unwrap();
        let pr = upfit_z3d::Project::load(&z);
        upfit_z3d::project_to_scene(&z, &pr)
    };
    let d = tmp("sample");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let a = Project::create(d.join("A.upfit"), load("basevertex.z3d")).unwrap();
    let meta = lib.save_preset_from_project(&a, PresetKind::Material, &PresetSelection::default(), draft("Lightbar mats")).unwrap();
    let preset = lib.get_preset(&meta.id).unwrap().preset;
    let mut b = Project::create(d.join("B.upfit"), load("radio.z3d")).unwrap();
    let before = doc(&mut b);
    let prev = lib.preview_apply(&b, &preset, &ApplyOptions::default()).unwrap();
    let r = lib.apply_preset(&mut b, &preset, &ApplyOptions::default()).unwrap();
    assert_eq!(prev.changes, r.preview.changes);
    assert_eq!(r.undo_depth_after, r.undo_depth_before + 1);
    assert!(b.undo().unwrap());
    assert_eq!(doc(&mut b), before);
}
