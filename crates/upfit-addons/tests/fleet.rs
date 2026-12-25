//! `export_fleet` (one set of single-player files for all cars of a batch export),
//! `ctx.seats`, and their use in the LSPDFR backup add-on.

mod common;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use upfit_addons::{AddonBatch, AddonManager, InstallOptions, LoadedAddon};
use upfit_export::batch::{run_batch, BatchInput, BatchInputKind, BatchItemResult, BatchOptions, BatchReport, BatchStatus};
use upfit_project::Project;
use upfit_scene::{Node, NodeKind, Scene};

const BACKUP: &str = "lspdfr_backup";

fn car(name: &str) -> Scene {
    let mut s = common::police_scene(name);
    let dds = upfit_bake::image::encode_dds(&upfit_bake::image::RgbaImage::new(4, 4, [200, 0, 0, 255]));
    s.textures.push(upfit_scene::Texture { name: format!("{name}_t"), dds: Some(dds), width: 4, height: 4, mip_levels: 1, format: "D3D:A8R8G8B8".into(), dictionary: String::new(), source_id: None });
    s.materials[0].textures.push(upfit_scene::TextureRef { slot: upfit_scene::TextureSlot::Diffuse, texture: Some(0), name: format!("{name}_t") });
    for (f, t) in upfit_meta::template::police_set(name, 130) {
        s.props.push((upfit_meta::template::prop_key(&f).unwrap().to_string(), t));
    }
    s
}

fn save(dir: &Path, name: &str, form: Option<Value>) -> BatchInput {
    let mut s = car(name);
    if let Some(form) = form {
        let mut d = json!({ "backup": {} });
        d["backup"] = form;
        s.props.push((upfit_sdk::data_prop_key(BACKUP), d.to_string()));
    }
    let path = dir.join(format!("{name}.upfit"));
    Project::create(&path, s).unwrap().save().unwrap();
    BatchInput { path, kind: BatchInputKind::Project, name: None }
}

fn manager() -> AddonManager {
    let mut m = AddonManager::open(common::tmp("fleet_root")).unwrap();
    m.set_enabled(BACKUP, true).unwrap();
    m
}

fn batch(inputs: &[BatchInput], out: &Path, m: AddonManager) -> BatchReport {
    run_batch(inputs, &BatchOptions { addons: Some(AddonBatch::hook(m)), ..BatchOptions::new(out) }, &|_| {})
}

/// The single-player files add-ons put into a car's package.
fn addon_files(i: &BatchItemResult) -> BTreeMap<String, String> {
    fn rec(base: &Path, d: PathBuf, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                rec(base, e.path(), out);
            } else if let Ok(t) = std::fs::read_to_string(e.path()) {
                out.insert(e.path().strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"), t);
            }
        }
    }
    let root = i.out_dir.join("lml").join(&i.name);
    let mut out = BTreeMap::new();
    for d in ["gamefiles", "backup_setup"] {
        rec(&root, root.join(d), &mut out);
    }
    out
}

fn built(r: &BatchReport) {
    assert!(r.items.iter().all(|i| matches!(i.status, BatchStatus::Ok | BatchStatus::Warnings)), "{:#?}", r.items);
}

#[test]
fn one_backup_file_for_the_fleet() {
    let d = common::tmp("fleet");
    let lead = |on: bool| json!({ "whole_fleet": on });
    let cars = [save(&d, "alpha", Some(json!({ "livery": 3 }))), save(&d, "bravo", Some(lead(true))), save(&d, "swat1", Some(json!({ "unit_type": "swat" }))), save(&d, "civil", None)];
    let r = batch(&cars, &d.join("out"), manager());
    built(&r);
    let files: Vec<_> = r.items.iter().map(addon_files).collect();
    assert!(files[0].is_empty() && files[2].is_empty() && files[3].is_empty(), "{files:?}");
    let agency = &files[1]["gamefiles/lspdfr/data/custom/agency_upfit_bravo.xml"];
    upfit_meta::xml::Document::parse(agency).unwrap();
    let low = agency.to_lowercase();
    assert!(["alpha", "bravo", "swat1"].iter().all(|n| low.contains(n)) && !low.contains("civil"), "{agency}");
    // unchanged cars are skipped; a change in one car rebuilds the package that names it
    let again = batch(&cars, &d.join("out"), manager());
    assert!(again.items.iter().all(|i| i.status == BatchStatus::Skipped), "{:#?}", again.items);
    let cars2 = [save(&common::tmp("fleet_b"), "alpha", Some(json!({ "livery": 5 }))), cars[1].clone(), cars[2].clone(), cars[3].clone()];
    let changed = batch(&cars2, &d.join("out"), manager());
    let status: Vec<bool> = changed.items.iter().map(|i| i.status == BatchStatus::Skipped).collect();
    assert_eq!(status, [false, false, true, true]);
}

/// Without the tick nothing changes: every car has the files `export` writes.
#[test]
fn nobody_asks_nothing_changes() {
    let d = common::tmp("fleet_off");
    let cars = [save(&d, "alpha", Some(json!({}))), save(&d, "bravo", Some(json!({ "whole_fleet": false })))];
    let both = batch(&cars, &d.join("both"), manager());
    built(&both);
    for (i, c) in both.items.iter().zip(&cars) {
        let alone = batch(std::slice::from_ref(c), &d.join("alone"), manager());
        assert_eq!(addon_files(i), addon_files(&alone.items[0]));
        assert!(!addon_files(i).is_empty());
    }
}

/// The tick alone (one car) changes nothing; two cars that ask are told.
#[test]
fn one_car_and_two_askers() {
    let d = common::tmp("fleet_two");
    let on = || Some(json!({ "whole_fleet": true }));
    let cars = [save(&d, "alpha", on()), save(&d, "bravo", on())];
    let one = batch(&cars[..1], &d.join("one"), manager());
    assert!(addon_files(&one.items[0]).contains_key("gamefiles/lspdfr/data/custom/agency_upfit_alpha.xml"));
    let two = batch(&cars, &d.join("two"), manager());
    assert!(two.items[0].warnings.iter().any(|w| w.contains("BAK/W23") && w.contains("alpha, bravo")), "{:?}", two.items[0].warnings);
    assert!(addon_files(&two.items[1]).is_empty());
}

/// The hook of a user add-on: held to the same file rules; a wrong answer or an error leaves every
/// car its own files.
#[test]
fn hook_rules() {
    let toml = "id = \"flt\"\nname = \"F\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [\"forms\", \"export\"]\n";
    let run = |body: &str| {
        let mut m = AddonManager::open(common::tmp("fleet_user")).unwrap();
        let lua = format!("return {{ forms = {{ {{ id = 'f', title = 'F', sections = {{ {{ id = 's', title = 'S', fields = {{ {{ id = 'a', label = 'A', type = 'bool' }} }} }} }} }} }}, export = function(ctx) return {{ {{ path = 'own.txt', contents = ctx.model_name }} }} end, export_fleet = function(fleet, cars, layout) {body} end }}");
        m.install_files(BTreeMap::from([("addon.toml".to_string(), toml.to_string()), ("main.lua".to_string(), lua)]), InstallOptions::default()).unwrap();
        let d = common::tmp("fleet_cars");
        let inputs: Vec<BatchInput> = ["alpha", "bravo"]
            .iter()
            .map(|n| {
                let mut s = car(n);
                s.props.push((upfit_sdk::data_prop_key("flt"), "{}".into()));
                let path = d.join(format!("{n}.upfit"));
                Project::create(&path, s).unwrap().save().unwrap();
                BatchInput { path, kind: BatchInputKind::Project, name: None }
            })
            .collect();
        let r = batch(&inputs, &d.join("out"), m);
        built(&r);
        let own: Vec<bool> = r.items.iter().map(|i| i.out_dir.join("lml").join(&i.name).join("own.txt").is_file()).collect();
        assert!(!d.join("evil.txt").exists() && !d.join("out/evil.txt").exists());
        (own, r)
    };
    let (own, r) = run("return { car = 'bravo', files = { { path = 'all.txt', contents = table.concat(fleet.cars, ' ') .. ' ' .. #cars .. ' ' .. layout .. ' ' .. cars[1].ctx.model_name }, { path = '../../../evil.txt', contents = 'x' }, { path = 'gamefiles/scripts/evil.cs', contents = 'x' } } }");
    assert_eq!(own, [false, false]);
    let root = r.items[1].out_dir.join("lml/bravo");
    assert_eq!(std::fs::read_to_string(root.join("all.txt")).unwrap(), "alpha bravo 2 lml alpha");
    assert!(!root.join("gamefiles").exists());
    assert!(r.items[1].warnings.iter().any(|w| w.contains("evil.txt")), "{:?}", r.items[1].warnings);
    for bad in ["error('no')", "return { car = 'nobody', files = {} }", "return 7", "while true do end"] {
        let (own, r) = run(bad);
        assert_eq!(own, [true, true], "{bad}");
        assert!(r.items[0].warnings.iter().any(|w| w.contains("every car has its own")), "{bad}: {:?}", r.items[0].warnings);
    }
    assert_eq!(run("return nil").0, [true, true]);
}

/// A pack hook that answers with something else than a table is an error, not a crash of Upfit
/// (found in the re-review).
#[test]
fn wrong_answers_of_the_pack_hook() {
    let toml = "id = \"flt\"\nname = \"F\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [\"export\"]\n";
    for bad in ["7", "'x'", "true", "{ files = 7 }", "{ files = { 7 } }", "{ files = { { path = 'a.txt', contents = 'x', fxmanifest = 7 } } }", "{ 1, 2 }"] {
        let a = LoadedAddon::from_files(BTreeMap::from([("addon.toml".to_string(), toml.to_string()), ("main.lua".to_string(), format!("return {{ export_pack = function() return {bad} end }}"))]), Default::default()).unwrap();
        assert!(a.export_pack(&Default::default(), &[], upfit_sdk::Layout::Fivem).is_err(), "{bad}");
    }
}

#[test]
fn seats() {
    let mut s = common::police_scene("x");
    assert_eq!(upfit_addons::context::build(&s).seats, None);
    for n in ["seat_dside_f", "SEAT_PSIDE_F", "seat_dside_r", "seat_pside_r1", "seat_dside_f001", "seat_dside_r12", "seat_f", "myseat_dside_f"] {
        s.add_node(Node::new(n, NodeKind::Dummy), None);
    }
    assert_eq!(upfit_addons::context::build(&s).seats, Some(4));
    // the backup add-on compares the crew with it
    let a = LoadedAddon::from_dir(&common::repo().join("addons").join(BACKUP), Default::default()).unwrap();
    let mut codes = |pax: u32| {
        let mut d = a.defaults();
        d["backup"]["pax"] = json!(pax);
        let mut t = s.clone();
        if let Some(e) = a.set_data_edit(&s, &d).unwrap() {
            e.apply(&mut t).unwrap();
        }
        a.validate(&t).unwrap().into_iter().any(|f| f.code == "BAK/W22")
    };
    assert!(!codes(3) && codes(4));
}
