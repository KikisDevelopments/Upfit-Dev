//! Core tests: vanilla `<Kits>` round trip (skips without the local corpus), edits
//! + journal (undo / redo / crash replay / save-reopen byte-identical), naming, every
//! validation finding once, preview visibility, id scan on a fixture folder.
//! Temporary folders live under CARGO_TARGET_TMPDIR and are deleted when the test ends.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use upfit_kits::edit::{self, KitHeader, MarkRequest};
use upfit_kits::validate::{validate, ValidateContext};
use upfit_kits::*;
use upfit_meta::carcols::CarcolsFile;
use upfit_mesh::create::{add_primitive, PrimitiveOptions, PrimitiveShape};
use upfit_project::{OpenOptions, Project};
use upfit_scene::edit::SceneEdit;
use upfit_scene::glam::{Mat4, Vec3};
use upfit_scene::{Node, NodeKind, Scene};

/// Per-test scratch folder, removed on drop (also when the test panics).
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("upfit-kits-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Layer > chassis > bodyshell, misc_a (stock bumper), lbar, lens, pbar (boxes).
fn test_scene() -> Scene {
    let mut s = Scene { name: "kittest".into(), ..Default::default() };
    let mut layer = Node::new("Layer 0", NodeKind::Layer);
    layer.children = vec![1];
    let mut ch = Node::new("chassis", NodeKind::Dummy);
    ch.parent = Some(0);
    s.nodes = vec![layer, ch];
    s.roots = vec![0];
    for (name, y, z) in [("bodyshell", 0.5, 0.0), ("misc_a", 0.3, -2.0), ("lbar", 1.5, 0.0), ("lens", 1.6, 0.0), ("pbar", 0.4, -2.3)] {
        let mut o = PrimitiveOptions::new(PrimitiveShape::Box { size: Vec3::new(1.0, 0.1, 0.2), segments: [1; 3] }, Some(1));
        o.transform = Mat4::from_translation(Vec3::new(0.0, y, z));
        o.name = Some(name.into());
        let c = add_primitive(&s, &o).unwrap();
        c.edit.apply(&mut s).unwrap();
    }
    s
}

fn node(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap_or_else(|| panic!("no node {n}"))
}

fn doc(s: &Scene) -> String {
    let mut o = format!("props {:?}\n", s.props);
    for n in &s.nodes {
        o += &format!("{} {:?} {:?}\n", n.name, n.parent, n.props);
    }
    o
}

#[test]
fn vanilla_kits_round_trip() {
    let dir = repo().join("docs/dev/reports/raw/vanilla/kits/carcols");
    if !dir.is_dir() {
        eprintln!("SKIP: {} not present (local vanilla extraction)", dir.display());
        return;
    }
    let (mut files, mut kits_n, mut entries, mut links, mut rerendered_same, mut dup_ids) = (0, 0, 0, 0, 0, 0);
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.to_string_lossy().ends_with(".carcols.meta")).collect();
    paths.sort();
    for p in paths {
        let text = String::from_utf8(std::fs::read(&p).unwrap()).unwrap();
        let f = CarcolsFile::parse(&text).unwrap();
        assert_eq!(f.to_string(), text, "{}: DOM round trip", p.display());
        let ks = f.kits().unwrap();
        files += 1;
        let mut g = f.clone();
        let mut ids = std::collections::BTreeMap::new();
        for k in &ks {
            *ids.entry(k.id).or_insert(0) += 1;
        }
        for k in &ks {
            kits_n += 1;
            entries += k.visible_mods.len();
            links += k.link_mods.len();
            // unchanged kit -> no change at all (a file that repeats an id cannot be upserted by id)
            if ids[&k.id] == 1 {
                assert!(!g.upsert_kit(k), "{} kit {}", p.display(), k.id);
            } else {
                dup_ids += 1;
            }
            // fresh rendering (no source) re-parses to the same content
            let mut k2 = k.clone();
            k2.source = None;
            let back = ModKit::from_xml(&k2.to_element().to_xml()).unwrap();
            assert!(back.same_content(&k2), "{} kit {}", p.display(), k.id);
            rerendered_same += 1;
            // project storage (JSON) round trip keeps the source bytes
            let j = serde_json::to_string(k).unwrap();
            assert_eq!(&serde_json::from_str::<ModKit>(&j).unwrap(), k);
        }
        assert_eq!(g.to_string(), text, "{}: upsert of unchanged kits is byte-identical", p.display());
    }
    eprintln!("vanilla carcols.meta: {files} files, {kits_n} kits, {entries} visible mods, {links} link mods; {rerendered_same} kits re-rendered from fields with identical content; all files byte-identical after re-upsert; {dup_ids} kits share an id with another kit of the same file");
    assert!(kits_n > 0);
}

#[test]
fn edits_journal_undo_replay_reopen() {
    let t = Tmp::new("journal");
    let dir = t.0.join("k.upfit");
    let s0 = test_scene();
    let mut p = Project::create(&dir, s0).unwrap();
    let mut docs = vec![doc(p.scene())];
    macro_rules! run {
        ($e:expr) => {{
            let e: SceneEdit = $e;
            let d = p.undo_depth();
            p.execute_scene_edit(&e).unwrap();
            assert_eq!(p.undo_depth(), d + 1, "one undo step: {}", e.label());
            docs.push(doc(p.scene()));
        }};
    }
    // metadata first so the carvariations link can be written
    let me = upfit_project::meta::init_edit(p.scene(), "kittest", 200).unwrap();
    run!(me);
    let id = free_id(&BTreeSet::new(), scan::default_range(), "kittest").unwrap();
    run!(edit::add_kit(p.scene(), edit::new_kit("kittest", id)).unwrap());
    assert!(matches!(edit::add_kit(p.scene(), edit::new_kit("kittest", id)), Err(KitError::DuplicateId(_))));
    let s = p.scene();
    let req = MarkRequest {
        kit: 0,
        nodes: vec![node(s, "lbar")],
        vehicle: "kittest".into(),
        mod_type: "VMT_ROOF".into(),
        bone: "chassis".into(),
        label: "LIGHTBAR".into(),
        slot_word: Some("lbar".into()),
        turn_off_bones: vec![],
        linked: vec![node(s, "lens")],
        ..Default::default()
    };
    let (e, m) = edit::mark_as_mod(s, &req).unwrap();
    assert_eq!(m, "kittest_lbar1");
    run!(e);
    let s = p.scene();
    assert_eq!(mod_of(s, node(s, "lbar")), Some("kittest_lbar1"));
    assert_eq!(mod_of(s, node(s, "lens")), Some("kittest_lbar1_l1"));
    let req2 = MarkRequest { nodes: vec![node(s, "pbar")], mod_type: "VMT_BUMPER_F".into(), label: "PUSHBAR".into(), slot_word: Some("pbar".into()), turn_off_bones: vec!["misc_a".into()], linked: vec![], ..req.clone() };
    let (e, m2) = edit::mark_as_mod(s, &req2).unwrap();
    assert_eq!(m2, "kittest_pbar1");
    run!(e);
    // refusals
    let s = p.scene();
    assert!(matches!(edit::mark_as_mod(s, &MarkRequest { nodes: vec![node(s, "pbar")], ..req2.clone() }), Err(KitError::AlreadyMod { .. })));
    assert!(matches!(edit::mark_as_mod(s, &MarkRequest { nodes: vec![node(s, "bodyshell")], bone: "nosuchbone".into(), ..req2.clone() }), Err(KitError::BadBone(..))));
    assert!(matches!(edit::mark_as_mod(s, &MarkRequest { nodes: vec![node(s, "bodyshell")], mod_type: "VMT_ENGINE".into(), ..req2.clone() }), Err(KitError::BadType(_))));
    assert!(matches!(edit::mark_as_mod(s, &MarkRequest { nodes: vec![node(s, "bodyshell")], model_name: Some("Bad-Name".into()), ..req2.clone() }), Err(KitError::BadName(..))));
    // set fields, reorder, header, link
    let mut vm = kits(s).unwrap().kits[0].visible_mods[1].clone();
    vm.mod_shop_label = "PUSH BAR".into();
    vm.weight = "30".into();
    run!(edit::set_entry(p.scene(), 0, 1, vm).unwrap());
    run!(edit::move_entry(p.scene(), 0, 1, 0).unwrap());
    run!(edit::set_kit_header(p.scene(), 0, &KitHeader { kit_name: upfit_meta::kits::kit_name_for(id, "kittest"), id, kit_type: "MKT_SPECIAL".into() }).unwrap());
    run!(edit::link_edit(p.scene(), "kittest").unwrap());
    // a second kit, moved first, then removed
    run!(edit::add_kit(p.scene(), edit::new_kit("kittest", id + 1)).unwrap());
    run!(edit::move_kit(p.scene(), 1, 0).unwrap());
    run!(edit::remove_kit(p.scene(), 0).unwrap());
    // unmark the push bar (entry removed with it), keeps byte-identical undo
    let s = p.scene();
    run!(edit::unmark(s, &[node(s, "pbar")]).unwrap());
    assert_eq!(kits(p.scene()).unwrap().kits[0].visible_mods.len(), 1);
    assert_eq!(mod_of(p.scene(), node(p.scene(), "pbar")), None);
    let last = docs.last().unwrap().clone();
    // crash replay (no save)
    drop(p);
    let (mut p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert!(doc(p.scene()) == last, "journal replay differs");
    // undo all -> every intermediate state, then redo all
    for i in (0..docs.len() - 1).rev() {
        p.undo().unwrap();
        assert!(doc(p.scene()) == docs[i], "undo to step {i} differs");
    }
    for d in docs.iter().skip(1) {
        p.redo().unwrap();
        assert!(&doc(p.scene()) == d, "redo differs");
    }
    p.save().unwrap();
    drop(p);
    let (p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert!(doc(p.scene()) == last, "save + reopen differs");
}

#[test]
fn preview_and_findings() {
    let mut s = test_scene();
    let apply = |s: &mut Scene, e: SceneEdit| e.apply(s).unwrap();
    let e = edit::add_kit(&s, edit::new_kit("kittest", 1500)).unwrap();
    apply(&mut s, e);
    let base = MarkRequest { kit: 0, vehicle: "kittest".into(), mod_type: "VMT_ROOF".into(), bone: "chassis".into(), label: "LIGHTBAR".into(), ..Default::default() };
    let (e, _) = edit::mark_as_mod(&s, &MarkRequest { nodes: vec![node(&s, "lbar")], linked: vec![node(&s, "lens")], ..base.clone() }).unwrap();
    apply(&mut s, e);
    let (e, _) = edit::mark_as_mod(&s, &MarkRequest { nodes: vec![node(&s, "pbar")], mod_type: "VMT_BUMPER_F".into(), turn_off_bones: vec!["misc_a".into()], ..base.clone() }).unwrap();
    apply(&mut s, e);
    let kit = kits(&s).unwrap().kits[0].clone();
    // stock: mod parts hidden, misc_a shown
    let st = preview::preview_stock(&s, &kit);
    for (n, v) in [("lbar", false), ("lens", false), ("pbar", false), ("misc_a", true), ("bodyshell", true)] {
        assert_eq!(st.visible[node(&s, n)], v, "stock {n}");
    }
    // push bar fitted: pbar shown, misc_a hidden; light bar fitted: lens (linked) shown too
    let mut ch = ModChoice::new();
    ch.insert("VMT_BUMPER_F".into(), 0);
    ch.insert("VMT_ROOF".into(), 0);
    ch.insert("VMT_SPOILER".into(), 3);
    let st = preview_visibility(&s, &kit, &ch);
    for (n, v) in [("lbar", true), ("lens", true), ("pbar", true), ("misc_a", false), ("bodyshell", true)] {
        assert_eq!(st.visible[node(&s, n)], v, "fitted {n}");
    }
    assert_eq!(st.hidden_bones, vec!["misc_a"]);
    assert_eq!(st.ignored, vec!["VMT_SPOILER #3"]);
    assert!(validate(&s, &ValidateContext { model: Some("kittest"), ..Default::default() }).iter().all(|f| f.severity != validate::Severity::Error), "clean kit has no errors");
    // info helpers
    assert_eq!(info::entry_of_node(&s, node(&s, "lens")).map(|x| (x.0, x.1)), Some((0, 0)));
    assert!(info::attach_bones(&s).contains(&"chassis".to_string()));
    assert!(edit::check_model_name_in(&s, "kittest_roof1", None).is_some());
    assert!(edit::check_model_name_in(&s, "kittest_roof1", Some("kittest_roof1")).is_none());
    assert!(edit::check_model_name_in(&s, "kittest_roof9", None).is_none());

    // ---- every finding once: break things one by one on copies
    let codes = |s: &Scene, ctx: &ValidateContext| validate(s, ctx).into_iter().map(|f| f.code).collect::<BTreeSet<_>>();
    let set_kits = |s: &mut Scene, f: &dyn Fn(&mut KitsData)| {
        let mut d = kits(s).unwrap();
        f(&mut d);
        let cur = s.prop(PROP_KITS).map(str::to_string);
        SceneEdit::SetSceneProp { key: PROP_KITS.into(), from: cur, to: Some(d.to_prop()) }.apply(s).unwrap();
    };
    let ctx = ValidateContext { model: Some("kittest"), ..Default::default() };
    let mut c = s.clone();
    SceneEdit::SetSceneProp { key: PROP_KITS.into(), from: c.prop(PROP_KITS).map(str::to_string), to: Some("{bad".into()) }.apply(&mut c).unwrap();
    assert!(codes(&c, &ctx).contains("63/K01"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits.push(ModKit::new("x", 1500)));
    assert!(codes(&c, &ctx).contains("63/K02"));
    let mut c = s.clone();
    // a game car's id warns, a free one below 1000 does not, one above 1023 needs FiveM
    for (id, k03, k21) in [(507, true, false), (999, true, false), (700, false, false), (1023, false, false), (1024, false, true), (65534, false, true)] {
        set_kits(&mut c, &|d| d.kits[0].id = id);
        let got = codes(&c, &ctx);
        assert_eq!((got.contains("63/K03"), got.contains("63/K21")), (k03, k21), "{id}");
    }
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].kit_name = "whatever".into());
    assert!(codes(&c, &ctx).contains("63/K05"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].visible_mods.push(VisibleMod::new("kittest_ghost1", "VMT_GRILL", "chassis")));
    assert!(codes(&c, &ctx).contains("63/K06"));
    let files = vec!["kittest_roof1.yft".to_string()];
    assert!(codes(&s, &ValidateContext { package_files: Some(&files), ..ctx.clone() }).contains("63/K07"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].visible_mods[0].bone = "misc_q".into());
    assert!(codes(&c, &ctx).contains("63/K08"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].visible_mods[0].turn_off_bones = vec!["misc_z".into()]);
    assert!(codes(&c, &ctx).contains("63/K09"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].visible_mods[0].mod_shop_label.clear());
    assert!(codes(&c, &ctx).contains("63/K10"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| {
        for i in 0..47 {
            let mut v = VisibleMod::new(&format!("kittest_liv{i}"), "VMT_LIVERY_MOD", "chassis");
            v.mod_shop_label = "L".into();
            d.kits[0].visible_mods.push(v);
        }
    });
    assert!(codes(&c, &ctx).contains("63/K11"));
    let mut c = s.clone();
    let e = upfit_project::meta::init_edit(&c, "kittest", 200).unwrap();
    apply(&mut c, e);
    assert!(codes(&c, &ctx).contains("63/K12"));
    let mut c = s.clone();
    let b = node(&c, "bodyshell");
    SceneEdit::SetNodeProp { node: b, key: NODE_PROP_MOD.into(), from: None, to: Some("kittest_orphan".into()) }.apply(&mut c).unwrap();
    assert!(codes(&c, &ctx).contains("63/K13"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| {
        let v = d.kits[0].visible_mods[0].clone();
        d.kits[0].visible_mods.push(v);
    });
    assert!(codes(&c, &ctx).contains("63/K14"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].visible_mods[0].model_name = "Bad Name".into());
    assert!(codes(&c, &ctx).contains("63/K15"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].visible_mods[0].mod_type = "VMT_ENGINE".into());
    assert!(codes(&c, &ctx).contains("63/K16"));
    let mut c = s.clone();
    set_kits(&mut c, &|d| d.kits[0].link_mods.clear());
    assert!(codes(&c, &ctx).contains("63/K17"));
    // id scan findings K04 / K18 / K19 / K20
    let t = Tmp::new("findings");
    std::fs::write(t.0.join("a.meta"), "<CVehicleModelInfoVarGlobal><Kits><Item><kitName>1500_other_modkit</kitName><id value=\"1500\" /></Item></Kits><Sirens><Item><id value=\"200\" /></Item></Sirens></CVehicleModelInfoVarGlobal>").unwrap();
    std::fs::write(t.0.join("b.meta"), "<CVehicleModelInfoVarGlobal><Kits><Item><kitName>1500_third_modkit</kitName><id value=\"1500\" /></Item></Kits></CVehicleModelInfoVarGlobal>").unwrap();
    std::fs::write(t.0.join("c.meta"), "<CVehicleModelInfoVarGlobal><Kits><broken></CVehicleModelInfoVarGlobal>").unwrap();
    let sc = scan_ids(&t.0).unwrap();
    let all = codes(&s, &ValidateContext { scan: Some(&sc), siren_id: Some(200), ..ctx.clone() });
    for k in ["63/K04", "63/K18", "63/K19", "63/K20"] {
        assert!(all.contains(k), "{k} in {all:?}");
    }
}

#[test]
fn scan_fixture_folder() {
    let t = Tmp::new("scan");
    let sub = t.0.join("resources").join("[cars]").join("car1").join("data");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("carcols.meta"), "<?xml version=\"1.0\"?>\n<CVehicleModelInfoVarGlobal>\n <Kits>\n  <Item>\n   <kitName>1000_car1_modkit</kitName>\n   <id value=\"1000\" />\n  </Item>\n  <Item>\n   <kitName>1001_car1b_modkit</kitName>\n   <id value=\"1001\" />\n  </Item>\n </Kits>\n <Sirens>\n  <Item>\n   <id value=\"150\" />\n  </Item>\n </Sirens>\n</CVehicleModelInfoVarGlobal>\n").unwrap();
    std::fs::write(t.0.join("vehicles.meta"), "<CVehicleModelInfo__InitDataList />").unwrap();
    std::fs::write(t.0.join("notes.txt"), "1002").unwrap();
    let sc = scan_ids(&t.0).unwrap();
    assert_eq!(sc.files.len(), 1);
    assert_eq!(sc.kit_ids(), [1000, 1001].into_iter().collect());
    assert_eq!(sc.siren_ids(), [150].into_iter().collect());
    assert!(sc.kit_clashes().is_empty());
    assert_eq!(free_id(&sc.kit_ids(), 1000..=1005, ""), Some(1002));
    let j = serde_json::to_string(&sc).unwrap();
    assert_eq!(serde_json::from_str::<IdScan>(&j).unwrap(), sc);
    assert!(scan_ids(&t.0.join("missing")).is_err());
}

#[test]
fn import_and_assign() {
    let mut s = test_scene();
    let carcols = "<CVehicleModelInfoVarGlobal>\n <Kits>\n  <Item>\n   <kitName>1700_kittest_modkit</kitName>\n   <id value=\"1700\" />\n   <kitType>MKT_SPECIAL</kitType>\n   <visibleMods>\n    <Item>\n     <modelName>lbar</modelName>\n     <modShopLabel>LB</modShopLabel>\n     <linkedModels />\n     <turnOffBones />\n     <type>VMT_ROOF</type>\n     <bone>chassis</bone>\n     <collisionBone>chassis</collisionBone>\n     <cameraPos>VMCP_DEFAULT</cameraPos>\n     <audioApply value=\"1.000000\" />\n     <weight value=\"20\" />\n     <turnOffExtra value=\"false\" />\n     <disableBonnetCamera value=\"false\" />\n     <allowBonnetSlide value=\"true\" />\n    </Item>\n   </visibleMods>\n   <linkMods />\n   <statMods />\n   <slotNames />\n   <liveryNames />\n  </Item>\n </Kits>\n</CVehicleModelInfoVarGlobal>\n";
    let pv = info::import_preview(&s, carcols).unwrap();
    assert_eq!(pv.kits[0].entries[0].2, Some(node(&s, "lbar")));
    let e = edit::import_carcols(&s, carcols, None).unwrap();
    e.apply(&mut s).unwrap();
    assert!(matches!(edit::import_carcols(&s, carcols, None), Err(KitError::DuplicateId(1700))));
    let e = edit::assign_parts(&s, "lbar", &[node(&s, "lbar")]).unwrap();
    e.apply(&mut s).unwrap();
    assert_eq!(mod_of(&s, node(&s, "lbar")), Some("lbar"));
    // the imported kit re-exports byte-identical to its source item
    let k = &kits(&s).unwrap().kits[0];
    let out = upfit_meta::kits::merge_kits(carcols, &kits(&s).unwrap()).unwrap();
    assert_eq!(out, carcols);
    assert!(k.source.is_some());
    // several marks as one step
    let base = MarkRequest { kit: 0, vehicle: "kittest".into(), mod_type: "VMT_CHASSIS".into(), bone: "chassis".into(), label: "X".into(), ..Default::default() };
    let (e, names) = edit::mark_many(&s, &[MarkRequest { nodes: vec![node(&s, "pbar")], ..base.clone() }, MarkRequest { nodes: vec![node(&s, "lens")], ..base.clone() }]).unwrap();
    assert_eq!(names, vec!["kittest_cage1", "kittest_cage2"]);
    let before = doc(&s);
    e.apply(&mut s).unwrap();
    e.invert().apply(&mut s).unwrap();
    assert!(doc(&s) == before, "mark_many undo differs");
}
