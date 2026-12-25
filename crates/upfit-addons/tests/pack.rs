//! Add-ons in a batch export: every package as `package` writes it, one combined set
//! for a pack of several cars. Needs no sample (a small car is exported for real).

mod common;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use upfit_addons::{AddonBatch, AddonManager};
use upfit_export::batch::{run_batch, BatchInput, BatchInputKind, BatchOptions, BatchReport, BatchStatus};
use upfit_export::package::{build_package, Contributors, PackageOptions};
use upfit_project::Project;
use upfit_scene::Scene;

fn manager() -> AddonManager {
    let mut m = AddonManager::open(common::tmp("pack_root")).unwrap();
    for id in ["fivem_register", "lvc"] {
        m.set_enabled(id, true).unwrap();
    }
    m
}

fn put(m: &AddonManager, s: &mut Scene, id: &str, form: &str, set: Value) {
    let a = m.load(id).unwrap();
    let mut d = a.data(s);
    for (k, v) in set.as_object().unwrap() {
        d[form][k] = v.clone();
    }
    a.set_data_edit(s, &d).unwrap().unwrap().apply(s).unwrap();
}

/// Police car with a vehicles.meta: model `name`, gameName `game`.
fn car(name: &str, game: &str) -> Scene {
    let mut s = common::police_scene(name);
    // the package needs a .ytd
    let dds = upfit_bake::image::encode_dds(&upfit_bake::image::RgbaImage::new(4, 4, [200, 0, 0, 255]));
    s.textures.push(upfit_scene::Texture { name: format!("{name}_t"), dds: Some(dds), width: 4, height: 4, mip_levels: 1, format: "D3D:A8R8G8B8".into(), dictionary: String::new(), source_id: None });
    s.materials[0].textures.push(upfit_scene::TextureRef { slot: upfit_scene::TextureSlot::Diffuse, texture: Some(0), name: format!("{name}_t") });
    for (f, t) in upfit_meta::template::police_set(name, 130) {
        let mut t = t;
        if f == "vehicles.meta" {
            let mut v = upfit_meta::vehicles::VehiclesMeta::parse(&t).unwrap();
            v.set(0, "gameName", game);
            t = v.to_string();
        }
        s.props.push((upfit_meta::template::prop_key(&f).unwrap().to_string(), t));
    }
    s
}

fn full(m: &AddonManager, name: &str, game: &str, label: &str, grade: u32) -> Scene {
    let mut s = car(name, game);
    put(m, &mut s, "ulc", "ulc", json!({"buttons": [{"label": label, "key": 1, "extra": 1}]}));
    put(m, &mut s, "lvc", "lvc", json!({}));
    put(m, &mut s, "fivem_register", "register", json!({"name": label, "brand": "Acme", "price": 45000, "sold": "yes", "grade": grade}));
    s
}

fn save(dir: &Path, name: &str, s: Scene) -> BatchInput {
    let path = dir.join(format!("{name}.upfit"));
    let mut p = Project::create(&path, s).unwrap();
    p.save().unwrap();
    BatchInput { path, kind: BatchInputKind::Project, name: None }
}

fn batch(inputs: &[BatchInput], out: &Path, addons: Option<AddonManager>) -> BatchReport {
    run_batch(inputs, &BatchOptions { fivem_pack: Some("City Pack".into()), addons: addons.map(AddonBatch::hook), ..BatchOptions::new(out) }, &|_| {})
}

fn text(p: PathBuf) -> String {
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn built(r: &BatchReport) {
    assert!(r.items.iter().all(|i| i.status != BatchStatus::Skipped && i.out_dir.join("fivem").join(&i.name).is_dir()), "{:#?}", r.items);
}

#[test]
fn one_combined_set_per_pack() {
    let m = manager();
    let d = common::tmp("two");
    let inputs = [save(&d, "carone", full(&m, "carone", "CARONE", "ALPHA", 0)), save(&d, "cartwo", full(&m, "cartwo", "CARTWO", "BRAVO", 2))];
    let r = batch(&inputs, &d.join("out"), Some(manager()));
    built(&r);
    let p = r.fivem_pack.as_ref().unwrap();
    assert!(p.clashes.iter().all(|c| !c.contains("add-on")), "{:?}", p.clashes);
    let ulc = text(p.dir.join("ulc.lua"));
    let a = m.load("ulc").unwrap();
    let v = a.eval(&format!("local v = upfit.eval_data({}) return {{ n = #v, a = v[1].names[1], b = v[2].names[1], l = v[2].buttons[1].label }}", serde_json::to_string(&ulc).unwrap().replace("\\/", "/"))).unwrap();
    assert_eq!(v, json!({"n": 2, "a": "carone", "b": "cartwo", "l": "BRAVO"}));
    let fx = text(p.dir.join("fxmanifest.lua"));
    assert!(!fx.contains("server_setup") && !fx.contains("lvc_addon"));

    let lvc = text(p.dir.join("lvc_addon/PLUGINS/upfit_city_pack/cl_upfit_city_pack.lua"));
    a.check_lua_syntax(&lvc).unwrap();
    assert!(lvc.contains("SIREN_ASSIGNMENTS['CARONE'] = { 1, 2, 3, 4 }") && lvc.contains("SIREN_ASSIGNMENTS['CARTWO'] = { 1, 2, 3, 4 }"), "{lvc}");
    let sql = text(p.dir.join("server_setup/esx.sql"));
    assert_eq!((sql.matches("INSERT INTO `vehicles`").count(), sql.matches("-- Run it once").count()), (2, 1), "{sql}");
    assert_eq!(text(p.dir.join("server_setup/qbcore_vehicles_snippet.lua")).matches("model = 'car").count(), 2);
    // another grade = another place to paste to = a file of its own
    assert!(text(p.dir.join("server_setup/qbcore_policejob_snippet.lua")).contains("AuthorizedVehicles[0]"));
    assert!(text(p.dir.join("server_setup/qbcore_policejob_snippet_2.lua")).contains("AuthorizedVehicles[2]"));
    let readme = text(p.dir.join("server_setup/README.md"));
    assert!(readme.contains("qbcore_policejob_snippet_2.lua` | ") && readme.contains("| `carone` | Acme ALPHA |"), "{readme}");
    assert!(text(p.dir.join("server_setup/vmenu.md")).contains("\"vehicles\": [\"carone\", \"cartwo\"]"));
    assert_eq!(p.addon_files.iter().filter(|f| f.contains("lvc_addon")).count(), 2);

    // each car's own package: the bytes `package` writes
    let one = d.join("out/carone");
    let mut o = PackageOptions::new(&one, "carone");
    o.out_dir = common::tmp("single");
    let scene = Project::open(&inputs[0].path).unwrap().into_scene();
    o.apply_scene_props(&scene.props);
    o.contributors = Contributors(m.contributor(&scene));
    build_package(&o).unwrap();
    assert!(common::tree(&one.join("fivem")) == common::tree(&o.out_dir.join("fivem")) && common::tree(&one.join("lml")) == common::tree(&o.out_dir.join("lml")));
    assert!(text(one.join("fivem/carone/ulc.lua")).contains("carone"));
}

#[test]
fn without_add_on_data_nothing_changes() {
    let d = common::tmp("plain");
    let inputs = [save(&d, "carone", car("carone", "CARONE")), save(&d, "cartwo", car("cartwo", "CARTWO"))];
    let (a, b) = (batch(&inputs, &d.join("a"), None), batch(&inputs, &d.join("b"), Some(manager())));
    built(&a);
    let files = |p: &str| -> BTreeMap<String, Vec<u8>> { common::tree(&d.join(p)).into_iter().filter(|f| !f.0.ends_with(".json")).collect() };
    assert!(files("a") == files("b"));
    assert_eq!(a.items.iter().map(|i| &i.hash).collect::<Vec<_>>(), b.items.iter().map(|i| &i.hash).collect::<Vec<_>>());
    assert!(!a.to_json().contains("addon_files"));
}

#[test]
fn clashes_and_left_out_cars_are_reported() {
    let m = manager();
    let d = common::tmp("clash");
    let mut two = full(&m, "cartwo", "CARONE", "BRAVO", 0);
    put(&m, &mut two, "ulc", "ulc", json!({"names": "cartwo, carone"}));
    put(&m, &mut two, "fivem_register", "register", json!({"price": 0}));
    let r = batch(&[save(&d, "carone", full(&m, "carone", "CARONE", "ALPHA", 0)), save(&d, "cartwo", two)], &d.join("out"), Some(manager()));
    let p = r.fivem_pack.unwrap();
    assert!(!p.ok);
    let has = |l: &[String], t: &str| assert!(l.iter().any(|x| x.contains(t)), "{t}: {l:#?}");
    has(&p.clashes, "LVC/P1: carone and cartwo have the same gameName");
    has(&p.clashes, "ULC/P1: the model name carone is in the configs of carone and cartwo");
    has(&p.warnings, "FREG/P2: cartwo is left out");
    has(&p.warnings, "carone, cartwo share the gameName CARONE");
}

fn tiny(body: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("addon.toml".to_string(), "id = \"tiny\"\nname = \"Tiny\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [\"forms\", \"export\"]\n".to_string()),
        ("main.lua".to_string(), format!("return {{ forms = {{ {{ id = 'f', title = 'F', sections = {{ {{ id = 's', title = 'S', fields = {{ {{ id = 'a', label = 'A', type = 'text' }} }} }} }} }} }}, export = function(ctx, data, layout) {body} end }}")),
    ])
}

/// No pack hook: the cars' own files side by side, the same path twice is a clash. The scripts see
/// the final package name and the pack.
#[test]
fn add_ons_without_the_hook_and_the_package_name() {
    let body = "local p = ctx.pack and (ctx.pack.name .. #ctx.pack.cars) or 'single'
        return { { path = 'x/' .. ctx.package.name .. '.txt', contents = p .. ' ' .. ctx.model_name .. ' ' .. ctx.identity.model_name .. ' ' .. ctx.model_name_original, fxmanifest = { \"file 'x/*'\" } }, { path = 'same.txt', contents = data.f.a }, { path = 'equal.txt', contents = 'e' } }";
    let mk = || {
        let mut m = manager();
        m.install_files(tiny(body), Default::default()).unwrap();
        m
    };
    let m = mk();
    let d = common::tmp("nohook");
    let mut cars = vec![];
    for n in ["carone", "cartwo"] {
        let mut s = car(n, &n.to_uppercase());
        put(&m, &mut s, "tiny", "f", json!({"a": n}));
        cars.push(save(&d, n, s));
    }
    let r = batch(&cars, &d.join("out"), Some(mk()));
    let p = r.fivem_pack.unwrap();
    assert_eq!(text(p.dir.join("x/cartwo.txt")), "City Pack2 cartwo cartwo cartwo");
    assert_eq!(text(d.join("out/cartwo/fivem/cartwo/x/cartwo.txt")), "single cartwo cartwo cartwo");
    assert_eq!(text(p.dir.join("fxmanifest.lua")).matches("file 'x/*'").count(), 1);
    assert!(p.clashes.iter().any(|c| c.contains("carone and cartwo both write same.txt")) && !p.clashes.iter().any(|c| c.contains("equal.txt")), "{:?}", p.clashes);
    // `package --name new_name` of a project without a vehicles.meta
    let mut s = common::police_scene("old");
    put(&m, &mut s, "tiny", "f", json!({"a": "1"}));
    let mut o = PackageOptions::new(common::fake_export("new_name"), "new_name");
    o.out_dir = common::tmp("named");
    o.contributors = Contributors(m.contributor(&s));
    let rep = build_package(&o).unwrap();
    assert_eq!(text(rep.fivem_dir.join("x/new_name.txt")), "single new_name new_name new_name");
}
