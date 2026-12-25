//! Library parts that carry add-on data (ULC / ELS / DLS), and `readonly` form fields.

mod common;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use upfit_addons::{AddonManager, LoadedAddon, PartMerge};
use upfit_library::{AddonFragment, AssetDraft, AssetId, Attach, InsertOptions, Library};
use upfit_project::Project;
use upfit_scene::Scene;

fn put(m: &AddonManager, s: &mut Scene, id: &str, form: &str, set: Value) {
    let a = m.load(id).unwrap();
    let mut d = a.data(s);
    for (k, v) in set.as_object().unwrap() {
        assert!(d[form].get(k).is_some(), "no field {k}");
        d[form][k] = v.clone();
    }
    a.set_data_edit(s, &d).unwrap().unwrap().apply(s).unwrap();
}

fn node(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap()
}

fn hash(p: &Project) -> String {
    format!("{:?} {:?}", p.scene().props, p.scene().nodes.iter().map(|n| (&n.name, n.parent)).collect::<Vec<_>>())
}

/// Source car: the part is extra_1 { siren1, siren2 } with data for all three add-ons.
fn source(m: &AddonManager) -> Scene {
    let mut s = common::police_scene("donor");
    put(m, &mut s, "ulc", "ulc", json!({
        "use_brakes": true, "brake_speed": 7.0, "brake_extras": [1, 2], "use_horn": true, "horn_extras": [2], "use_stages": true,
        "buttons": [
            {"label": "FRONT", "key": 1, "extra": 1, "color": "blue", "linked": [2], "off": [], "opposite": [], "required": [], "stage": true},
            {"label": "REAR", "key": 2, "extra": 2, "color": "red", "linked": [], "off": [1], "opposite": [], "required": []},
        ]}));
    let els = m.load("els").unwrap();
    let mut rows = els.defaults()["els"]["extras"].clone();
    for (i, c) in [(0, "blue"), (1, "red")] {
        rows[i]["controlled"] = json!(true);
        rows[i]["color"] = json!(c);
    }
    rows[0]["at"] = json!("siren2");
    let mut presets = els.defaults()["els"]["prml_presets"].clone();
    presets[0]["enabled"] = json!(true);
    presets[0]["pattern"] = json!("07");
    put(m, &mut s, "els", "els", json!({"extras": rows, "prml_presets": presets, "description": "whole car"}));
    let mut st = m.load("dls").unwrap().defaults()["dls"]["stages"].clone();
    st[0]["lit"] = json!("1-3");
    st[1]["source"] = json!("vanilla");
    st[1]["vanilla"] = json!("1");
    put(m, &mut s, "dls", "dls", json!({"stages": st, "ta_type": "three", "ta_l": 1, "ta_c": 2, "ta_r": 3}));
    s
}

struct Setup {
    m: AddonManager,
    lib: Library,
    id: AssetId,
}

fn setup() -> Setup {
    let mut m = AddonManager::open(common::tmp("parts")).unwrap();
    for id in ["els", "dls"] {
        m.set_enabled(id, true).unwrap();
    }
    let s = source(&m);
    let lib = Library::create(common::tmp("partlib").join("library"), "test").unwrap();
    let part = [node(&s, "extra_1")];
    let d = m.part_data(&s, &part, "Bar");
    assert_eq!(d.fragments.keys().collect::<Vec<_>>(), ["dls", "els", "ulc"], "{:?}", d.notes);
    let u = &d.fragments["ulc"];
    assert_eq!((&u.extras, &u.sirens, u.name.as_str()), (&vec![1], &vec![], "ULC (FiveM)"));
    assert_eq!(u.data["ulc"]["buttons"].as_array().unwrap().len(), 1);
    assert_eq!((&u.data["ulc"]["buttons"][0]["linked"], &u.data["ulc"]["brake_extras"]), (&json!([]), &json!([1])));
    assert!(u.data["ulc"].get("use_horn").is_none() && u.data["ulc"].get("names").is_none(), "only what belongs to the part");
    assert!(d.notes.iter().any(|n| n.0 == "ulc" && n.1.starts_with("2 reference(s)")), "{:?}", d.notes);
    let e = &d.fragments["els"];
    assert_eq!((&e.extras, &e.nodes, e.data["els"]["extras"].as_array().unwrap().len()), (&vec![1], &vec!["siren2".to_string()], 1));
    let l = &d.fragments["dls"];
    assert_eq!((&l.sirens, &l.data["dls"]["stages"][0]["lit"], l.data["dls"].get("ta_type")), (&vec![1, 2], &json!("1, 2"), None));
    let id = lib.save_part_with(&s, &part, draft(), &d.fragments).unwrap().id;
    assert_eq!(lib.addon_data(&id).unwrap(), d.fragments);
    Setup { m, lib, id }
}

fn draft() -> AssetDraft {
    AssetDraft { name: "Bar".into(), attach: Some(Attach { bone: "chassis".into(), ..Default::default() }), ..Default::default() }
}

fn report<'a>(r: &'a [PartMerge], id: &str) -> &'a PartMerge {
    r.iter().find(|r| r.addon == id).unwrap()
}

fn said(n: &[upfit_sdk::MergeNote]) -> Vec<&str> {
    n.iter().map(|n| n.message.as_str()).collect()
}

#[test]
fn merged_with_new_numbers_in_one_step() {
    let Setup { m, lib, id } = setup();
    // the target uses extras 1, 2, 5, 10 and sirens 1 to 5, and has data of its own
    let mut s = common::police_scene("target");
    put(&m, &mut s, "ulc", "ulc", json!({"use_brakes": true, "brake_speed": 5.0, "brake_extras": [2], "buttons": [{"label": "MINE", "key": 1, "extra": 1}]}));
    let mut st = m.load("dls").unwrap().defaults()["dls"]["stages"].clone();
    st[0]["lit"] = json!("1-5");
    put(&m, &mut s, "dls", "dls", json!({"stages": st}));
    put(&m, &mut s, "els", "els", json!({"description": "mine"}));
    let mut p = Project::create(common::tmp("target").join("t.upfit"), s).unwrap();
    let (before, depth) = (hash(&p), p.undo_depth());
    let (r, rep) = m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &[]).unwrap();
    assert_eq!((r.map.extras[&1], r.map.sirens[&1], r.map.sirens[&2]), (Some(3), 6, 7));
    assert_eq!(r.map.nodes["siren2"], "siren7");
    assert_eq!(p.undo_depth(), depth + 1, "one undo step");
    assert!(rep.iter().all(|r| r.error.is_none()), "{rep:?}");
    let s = p.scene();
    assert!(s.nodes.iter().any(|n| n.name == "extra_3"));

    let d = &m.load("ulc").unwrap().data(s)["ulc"];
    assert_eq!(d["brake_extras"], json!([2, 3]));
    assert_eq!(d["brake_speed"], json!(5.0), "the user's value stays");
    let b = &d["buttons"];
    assert_eq!((b.as_array().unwrap().len(), &b[1]["extra"], &b[1]["key"], &b[1]["label"]), (2, &json!(3), &json!(2), &json!("FRONT")));
    assert_eq!(d["use_stages"], json!(true));
    let u = report(&rep, "ulc");
    assert!(said(&u.filled).contains(&"Button 'FRONT': extra 3, key 2 instead of 1, which you use"), "{u:?}");
    assert_eq!(said(&u.conflicts), ["Speed threshold: kept 5.0, the part has 7.0"]);

    let d = &m.load("els").unwrap().data(s)["els"];
    assert_eq!((&d["extras"][2]["slot"], &d["extras"][2]["color"], &d["extras"][2]["at"]), (&json!("Extra03"), &json!("blue"), &json!("siren7")));
    assert_eq!((&d["extras"][0]["controlled"], &d["description"], &d["prml_presets"][0]["pattern"]), (&json!(false), &json!("mine"), &json!("07")));

    let d = &m.load("dls").unwrap().data(s)["dls"];
    assert_eq!(d["stages"][0]["lit"], "1, 2, 3, 4, 5, 6, 7");
    assert_eq!((&d["stages"][1]["source"], &d["stages"][1]["lit"]), (&json!("vanilla"), &json!("")));

    // everything the exporters write is still valid
    for x in ["ulc", "els", "dls"] {
        let f = m.load(x).unwrap().check_data(&m.load(x).unwrap().data(s));
        assert!(f.is_empty(), "{x}: {f:?}");
    }
    p.undo().unwrap();
    assert_eq!(hash(&p), before);
    p.redo().unwrap();
    // the same part again: free numbers again, a second button
    let (r, _) = m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &[]).unwrap();
    assert_eq!(r.map.extras[&1], Some(4));
    assert_eq!(m.load("ulc").unwrap().data(p.scene())["ulc"]["buttons"].as_array().unwrap().len(), 3);
}

#[test]
fn an_empty_project_gets_the_parts_data() {
    let Setup { m, lib, id } = setup();
    let mut s = Scene { name: "bare".into(), ..Default::default() };
    s.add_node(upfit_scene::Node::new("chassis", upfit_scene::NodeKind::Dummy), None);
    let mut p = Project::create(common::tmp("bare").join("t.upfit"), s).unwrap();
    let (r, rep) = m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &["els".to_string()]).unwrap();
    assert_eq!((r.map.extras[&1], rep.len()), (Some(1), 2), "els left out");
    let d = m.load("dls").unwrap().data(p.scene());
    assert_eq!(d["dls"]["stages"][0]["lit"], "1, 2");
    assert!(p.scene().prop("upfit.addon.els").is_none());
    assert!(p.scene().prop("upfit.addon.ulc").is_some_and(|t| t.contains("FRONT")));
}

#[test]
fn full_refused_or_switched_off() {
    let Setup { mut m, lib, id } = setup();
    // no free extra: the bone stops being an extra, its button cannot be used
    let mut s = common::police_scene("full");
    for n in [3, 4, 6, 7, 8, 9, 11, 12] {
        s.add_node(upfit_scene::Node::new(format!("extra_{n}"), upfit_scene::NodeKind::Dummy), Some(0));
    }
    let mut p = Project::create(common::tmp("full").join("t.upfit"), s).unwrap();
    m.set_enabled("dls", false).unwrap();
    let (r, rep) = m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &[]).unwrap();
    assert_eq!(r.map.extras[&1], None);
    assert!(r.warnings.iter().any(|w| w.contains("no free number")), "{:?}", r.warnings);
    assert_eq!(said(&report(&rep, "ulc").skipped), ["Button 'FRONT': its extra has no number in this project"]);
    assert_eq!(said(&report(&rep, "els").skipped)[0], "Extra 1 of the part has no number in this project");
    assert!(report(&rep, "dls").error.as_ref().unwrap().contains("switched off"));
    assert!(p.scene().prop("upfit.addon.dls").is_none());
    // a refused insert (sirens over the limit) changes nothing
    let mut s = common::police_scene("sirens");
    for n in 6..=20 {
        s.add_node(upfit_scene::Node::new(format!("siren{n}"), upfit_scene::NodeKind::Dummy), Some(0));
    }
    let mut p = Project::create(common::tmp("sirens").join("t.upfit"), s).unwrap();
    let before = hash(&p);
    assert!(m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &[]).is_err());
    assert_eq!((hash(&p), p.undo_depth()), (before, 0));
}

/// Without fragments nothing is new: same files in the library, same project after the insert.
#[test]
fn parts_without_data_are_as_before() {
    let Setup { m, lib, id } = setup();
    let s = common::police_scene("plain");
    let part = [node(&s, "extra_1")];
    let d = m.part_data(&s, &part, "Bar");
    assert_eq!(d, Default::default());
    let plain = lib.save_part_with(&s, &part, draft(), &d.fragments).unwrap();
    let dir = lib.get(&plain.id).unwrap().dir;
    assert!(!dir.join(upfit_library::ADDON_DATA_FILE).exists() && !std::fs::read_to_string(dir.join("asset.json")).unwrap().contains("ulc"));
    let run = |with: bool| {
        let mut p = Project::create(common::tmp("same").join("t.upfit"), common::police_scene("target")).unwrap();
        if with {
            let (_, rep) = m.insert_part(&lib, &mut p, &plain.id, &InsertOptions::default(), &[]).unwrap();
            assert!(rep.is_empty());
        } else {
            lib.insert_asset(&mut p, &plain.id, &InsertOptions::default()).unwrap();
        }
        // the credits record holds the time of the insert
        p.scene().nodes.iter().map(|n| n.name.clone()).chain(p.scene().props.iter().filter(|x| x.0 != upfit_library::PROP_PARTS).map(|x| format!("{x:?}"))).collect::<Vec<_>>()
    };
    assert_eq!(run(true), run(false));
    // re-saving a part without asking about add-on data keeps what it has, and zips carry it
    let src = source(&m);
    let again = lib.save_part(&src, &[node(&src, "extra_1")], AssetDraft { replace: Some(id.clone()), ..draft() }).unwrap();
    assert_eq!(again.version, 1);
    let have = lib.addon_data(&id).unwrap();
    assert_eq!(have.len(), 3);
    let zip = common::tmp("zip").join("bar.zip");
    lib.export_zip(&id, &zip).unwrap();
    let other = Library::create(common::tmp("partlib2").join("library"), "other").unwrap();
    let got = other.import_zip(&zip, false).unwrap();
    assert_eq!(other.addon_data(&got.id).unwrap(), have);
}

/// Models repeat names: a mesh `extra_1` below the bone `extra_2` is not extra 1.
#[test]
fn meshes_named_like_an_extra_do_not_count() {
    let Setup { m, lib, .. } = setup();
    let mut s = source(&m);
    let e2 = node(&s, "extra_2");
    for n in ["extra_1", "extra_2"] {
        s.add_node(upfit_scene::Node { mesh: Some(1), ..upfit_scene::Node::new(n, upfit_scene::NodeKind::Mesh) }, Some(e2));
    }
    let d = m.part_data(&s, &[e2], "Rear");
    assert_eq!(d.fragments["ulc"].extras, [2]);
    assert_eq!(d.fragments["ulc"].data["ulc"]["buttons"].as_array().unwrap().len(), 1);
    let id = lib.save_part_with(&s, &[e2], draft(), &d.fragments).unwrap().id;
    let mut p = Project::create(common::tmp("twins").join("t.upfit"), common::police_scene("t")).unwrap();
    let (r, _) = m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &[]).unwrap();
    assert_eq!((r.map.extras.clone(), r.map.nodes["extra_2"].as_str()), (BTreeMap::from([(2, Some(3))]), "extra_3"));
    let mut empty = Scene::default();
    empty.add_node(upfit_scene::Node::new("chassis", upfit_scene::NodeKind::Dummy), None);
    let mut p = Project::create(common::tmp("twins").join("t.upfit"), empty).unwrap();
    let (r, _) = m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &[]).unwrap();
    assert_eq!((r.map.extras[&2], r.map.nodes["extra_2"].as_str()), (Some(2), "extra_2"));
}

fn tiny(id: &str, body: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("addon.toml".to_string(), format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [\"forms\"]\n")),
        ("main.lua".to_string(), format!("return {{ forms = {{ {{ id = 'f', title = 'F', sections = {{ {{ id = 's', title = 'S', fields = {{ {{ id = 'a', label = 'A', type = 'text' }}, {{ id = 'g', label = 'Game name', type = 'readonly', value = 'identity.game_name' }}, {{ id = 'n', label = 'Name', type = 'readonly', value = 'model_name_original' }}, {{ id = 'l', label = 'Liveries', type = 'readonly', value = 'livery_count' }} }} }} }} }} }}, {body} }}")),
    ])
}

#[test]
fn add_ons_without_the_hook_are_skipped_with_a_note() {
    let Setup { mut m, lib, id } = setup();
    m.install_files(tiny("quiet", ""), Default::default()).unwrap();
    m.install_files(tiny("loud", "part_data = function() return { f = { a = 'x' } } end, merge_part = function() error('no') end"), Default::default()).unwrap();
    let mut s = source(&m);
    put(&m, &mut s, "quiet", "f", json!({"a": "1"}));
    put(&m, &mut s, "loud", "f", json!({"a": "1"}));
    let part = [node(&s, "extra_1")];
    let mut d = m.part_data(&s, &part, "Bar");
    assert!(d.notes.contains(&("quiet".into(), "quiet cannot store its data with a part".into())), "{:?}", d.notes);
    assert!(!d.fragments.contains_key("quiet"));
    d.fragments.insert("quiet".into(), AddonFragment { data: json!({"f": {"a": "1"}}), ..Default::default() });
    d.fragments.insert("gone".into(), AddonFragment { name: "Gone".into(), ..Default::default() });
    lib.save_part_with(&s, &part, AssetDraft { replace: Some(id.clone()), ..draft() }, &d.fragments).unwrap();
    assert_eq!(lib.get(&id).unwrap().meta.version, 2, "other add-on data = a new version");
    let mut p = Project::create(common::tmp("t").join("t.upfit"), common::police_scene("t")).unwrap();
    let (_, rep) = m.insert_part(&lib, &mut p, &id, &InsertOptions::default(), &[]).unwrap();
    assert!(report(&rep, "quiet").error.as_ref().unwrap().contains("cannot merge"));
    assert!(report(&rep, "gone").error.as_ref().unwrap().contains("not installed"));
    assert!(report(&rep, "loud").error.as_ref().unwrap().contains("no"));
    assert!(p.scene().prop("upfit.addon.loud").is_none() && p.scene().prop("upfit.addon.ulc").is_some());
}

#[test]
fn readonly_fields_show_and_are_never_stored() {
    let mut m = AddonManager::open(common::tmp("ro")).unwrap();
    m.install_files(tiny("ro", ""), Default::default()).unwrap();
    let mut s = common::police_scene("MyCar");
    let v = upfit_meta::vehicles::police_template("MyCar").replace("<gameName>MYCAR", "<gameName>PATROL");
    s.props.push(("upfit.meta.vehicles".into(), v));
    let f = m.forms_for(&s).into_iter().find(|f| f.id == "ro").unwrap();
    assert_eq!(f.data, json!({"f": {"a": ""}}));
    let id = upfit_addons::context::identity(&s);
    assert_eq!((f.read_only["f/g"].as_str(), f.read_only["f/n"].as_str(), f.read_only["f/l"].as_str()), (id.game_name.as_str(), id.model_name.as_str(), "0"));
    assert!(!id.game_name.is_empty());
    let a: LoadedAddon = m.load("ro").unwrap();
    let e = a.set_data_edit(&s, &json!({"f": {"a": "x", "g": "stale"}})).unwrap().unwrap();
    e.apply(&mut s).unwrap();
    assert_eq!(s.prop("upfit.addon.ro"), Some("{\"f\":{\"a\":\"x\"}}"));
    assert!(a.check_data(&a.data(&s)).is_empty());
}
