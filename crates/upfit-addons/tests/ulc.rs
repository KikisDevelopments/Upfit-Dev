//! ULC built-in add-on: defaults, golden ulc.lua (valid Lua), validators, preview states,
//! importer round trip, packages (FiveM only; byte-identical without add-on data / disabled),
//! zip-installed copy behaves exactly like the built-in.

mod common;

use std::sync::Arc;

use serde_json::{json, Value};
use upfit_addons::{project_enable_edit, AddonManager, InstallOptions, LoadedAddon, Source};
use upfit_export::package::{build_package, Contributors, PackageContributor, PackageOptions};
use upfit_scene::Scene;
use upfit_sdk::{Layout, Severity};

fn ulc() -> LoadedAddon {
    AddonManager::open(common::tmp("ulc_root")).unwrap().load("ulc").unwrap()
}

fn sample_data(a: &LoadedAddon, s: &Scene) -> Value {
    let mut d = a.data(s);
    let u = &mut d["ulc"];
    u["buttons"] = json!([
        { "label": "STG 1", "key": 1, "extra": 1, "color": "amber", "off": [2], "stage": true, "default_on": true },
        { "label": "STG 2", "key": 2, "extra": 2, "color": "red", "linked": [1], "stage": true },
        { "label": "TKD", "key": 3, "extra": 10, "color": "blue", "repair": true },
    ]);
    u["use_stages"] = json!(true);
    u["use_defaults"] = json!(true);
    u["use_park"] = json!(true);
    u["use_sync"] = json!(true);
    u["sync_with"] = json!("police2, police3");
    u["park_extras"] = json!([2]);
    u["drive_extras"] = json!([1]);
    u["use_horn"] = json!(true);
    u["horn_extras"] = json!([10]);
    u["horn_custom_delay"] = json!(true);
    u["horn_press_delay"] = json!(150);
    u["use_brakes"] = json!(true);
    u["brake_speed"] = json!(2.5);
    u["brake_extras"] = json!([5]);
    u["use_doors"] = json!(true);
    u["driver_off"] = json!([1, 2]);
    d
}

fn with_data(a: &LoadedAddon, mut s: Scene, d: &Value) -> Scene {
    a.set_data_edit(&s, d).unwrap().unwrap().apply(&mut s).unwrap();
    s
}

#[test]
fn builtin_embeds_exactly_the_repo_folder() {
    let disk = upfit_addons::runtime::read_dir_files(&common::ulc_dir()).unwrap();
    let emb = upfit_addons::builtin::get("ulc").unwrap().file_map();
    assert_eq!(emb.keys().collect::<Vec<_>>(), disk.keys().collect::<Vec<_>>(), "add new addons/ulc files to builtin.rs");
    for (k, v) in &disk {
        assert_eq!(emb[k].replace("\r\n", "\n"), v.replace("\r\n", "\n"), "{k}");
    }
}

#[test]
fn form_defaults() {
    let a = ulc();
    assert_eq!(a.forms().len(), 1);
    let d = a.defaults();
    let u = &d["ulc"];
    assert_eq!(u["names"], "");
    assert_eq!(u["location"], "root");
    assert_eq!(u["buttons"], json!([]));
    assert_eq!(u["brake_speed"], json!(3));
    assert_eq!(u["use_park"], false);
    let f = &a.forms()[0];
    let b = f.field("buttons").unwrap();
    assert_eq!(b.new_item()["color"], "green");
    assert_eq!(b.new_item()["key"], 1);
}

#[test]
fn golden_ulc_lua_is_valid_lua() {
    let a = ulc();
    let base = common::police_scene("upfcar");
    let s = with_data(&a, base, &sample_data(&a, &common::police_scene("upfcar")));
    let files = a.export_files(&s, Layout::Fivem).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "ulc.lua");
    assert!(files[0].fxmanifest.is_empty(), "ULC's loader reads the file itself: no fxmanifest entry");
    let text = &files[0].contents;
    let golden = common::repo().join("crates/upfit-addons/tests/golden/ulc_basic.lua");
    if std::env::var_os("UPFIT_BLESS").is_some() {
        std::fs::write(&golden, text).unwrap();
    }
    let want = std::fs::read_to_string(&golden).unwrap().replace("\r\n", "\n");
    assert_eq!(text, &want, "generated ulc.lua differs from the golden file (UPFIT_BLESS=1 to update)");
    // valid Lua: parses, and evaluates (as data) to one config table with the keys ULC reads
    a.check_lua_syntax(text).unwrap();
    let cfg = a.eval(&format!("return upfit.eval_data({})", lua_long_string(text))).unwrap();
    let c = &cfg[0];
    assert_eq!(c["names"], json!(["upfcar"]));
    assert_eq!(c["stages"]["stageKeys"], json!([1, 2]));
    assert_eq!(c["doorConfig"]["driverSide"]["disable"], json!([1, 2]));
    assert_eq!(c["buttons"][2]["repair"], json!(true));
    assert_eq!(c["hornConfig"]["hornPressDelay"], json!(150));
    assert_eq!(c["brakeConfig"]["speedThreshold"], json!(2.5));
    assert!(a.export_files(&s, Layout::Lml).unwrap().is_empty(), "nothing for LML");
}

fn lua_long_string(s: &str) -> String {
    format!("[==[{s}]==]")
}

#[test]
fn location_data_folder() {
    let a = ulc();
    let mut d = a.defaults();
    d["ulc"]["location"] = json!("data");
    let s = with_data(&a, common::police_scene("x"), &d);
    assert_eq!(a.export_files(&s, Layout::Fivem).unwrap()[0].path, "data/ulc.lua");
}

fn codes(f: &[upfit_sdk::Finding]) -> Vec<String> {
    let mut v: Vec<String> = f.iter().map(|x| x.code.clone()).collect();
    v.sort();
    v
}

#[test]
fn validators_fire() {
    let a = ulc();
    // clean config except the loose siren5 and the unused light extra_5
    let s = with_data(&a, common::police_scene("x"), &sample_data(&a, &common::police_scene("x")));
    let f = a.validate(&s).unwrap();
    assert_eq!(codes(&f), ["ULC/W6"], "{f:#?}");
    // extra_5 has lights; sample data uses it for brakes. Drop that -> W5
    let mut d = sample_data(&a, &s);
    d["ulc"]["brake_extras"] = json!([]);
    d["ulc"]["use_brakes"] = json!(false);
    let s2 = with_data(&a, common::police_scene("x"), &d);
    assert!(codes(&a.validate(&s2).unwrap()).contains(&"ULC/W5".to_string()));
    // missing extras, duplicate keys / extras, required extra managed by ULC, long label
    let mut d = a.defaults();
    d["ulc"]["buttons"] = json!([
        { "label": "STAGE ONE LIGHTS ON", "key": 1, "extra": 1 },
        { "label": "B", "key": 1, "extra": 1, "required": [2] },
        { "label": "C", "key": 4, "extra": 9, "linked": [2] },
    ]);
    d["ulc"]["use_stages"] = json!(true);
    d["ulc"]["use_horn"] = json!(true);
    let s3 = with_data(&a, common::police_scene("x"), &d);
    let f = a.validate(&s3).unwrap();
    let c = codes(&f);
    for want in ["ULC/E1", "ULC/E2", "ULC/E3", "ULC/E4", "ULC/W1", "ULC/W2", "ULC/W3"] {
        assert!(c.contains(&want.to_string()), "{want} missing in {c:?}");
    }
    let e1 = f.iter().find(|x| x.code == "ULC/E1").unwrap();
    assert_eq!(e1.severity, Severity::Error);
    assert_eq!((e1.field.as_deref(), e1.item), (Some("buttons"), Some(2)));
    assert!(e1.message.contains("extra 9"));
    // host form checks: key out of range
    d["ulc"]["buttons"] = json!([{ "label": "X", "key": 12, "extra": 1 }]);
    let s4 = with_data(&a, common::police_scene("x"), &d);
    assert!(codes(&a.validate(&s4).unwrap()).contains(&"HOST/FORM".to_string()));
}

#[test]
fn preview_states_per_button_and_trigger() {
    let a = ulc();
    let s = with_data(&a, common::police_scene("x"), &sample_data(&a, &common::police_scene("x")));
    let ps = a.preview_states(&s).unwrap();
    let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["off", "button_1", "button_2", "button_3", "park", "brake", "horn", "door_driver"]);
    let st2 = &ps[2];
    assert_eq!(st2.label, "STG 2 (Num2)");
    assert_eq!(st2.extras_on, vec![2, 1]);
    assert_eq!(st2.sirens_lit, vec![1, 2, 3], "sirens under extra_1 + extra_2");
    let st1 = &ps[1];
    assert_eq!((st1.extras_on.clone(), st1.extras_off.clone()), (vec![1], vec![2]));
    assert_eq!(ps[3].sirens_lit, vec![4], "extra_ten holds siren4");
    assert_eq!(ps[0].extras_off, vec![1, 2, 5, 10]);
    assert!(ps[0].extras_on.is_empty());
}

#[test]
fn importer_round_trip_and_tolerant_spellings() {
    let a = ulc();
    let s0 = common::police_scene("upfcar");
    let data = a.complete(&sample_data(&a, &s0));
    let s = with_data(&a, s0, &data);
    let text = a.export_files(&s, Layout::Fivem).unwrap().remove(0).contents;
    let back = a.import("ulc_lua", &text, &s).unwrap();
    assert_eq!(back, a.data(&s), "generated file -> import -> same data");
    // docs spellings driveSide / stagesKeys and the deprecated single `name`
    let alt = text.replace("driverSide", "driveSide").replace("stageKeys", "stagesKeys").replace("names = {\"upfcar\"}", "name = \"other\"");
    let b2 = a.import("ulc_lua", &alt, &s).unwrap();
    assert_eq!(b2["ulc"]["driver_off"], json!([1, 2]));
    assert_eq!(b2["ulc"]["buttons"][1]["stage"], json!(true));
    assert_eq!(b2["ulc"]["names"], json!("other"));
    // multi-config file: first block, warning logged
    let two = "return {names = {'a'}, buttons = {{label = 'X', key = 1, extra = 1}}}, {names = {'b'}, buttons = {}}";
    let b3 = a.import("ulc_lua", two, &s).unwrap();
    assert_eq!(b3["ulc"]["names"], "a");
    assert!(a.logs().iter().any(|l| l.contains("2 config blocks")));
    // garbage is an error, not a panic
    assert!(a.import("ulc_lua", "return {", &s).is_err());
    assert!(a.import("ulc_lua", "os.execute('x')", &s).is_err());
    // the research agent's official template (gitignored), when present
    let tpl = common::repo().join("docs/dev/reports/raw/addons/ulc/samples/example.ulc.lua");
    if let Ok(t) = std::fs::read_to_string(&tpl) {
        let d = a.import("ulc_lua", &t, &s).unwrap();
        assert_eq!(d["ulc"]["buttons"], json!([]));
        assert_eq!(d["ulc"]["brake_speed"], json!(3));
    } else {
        eprintln!("skip: {} not on disk", tpl.display());
    }
}

fn package(scene: &Scene, mgr: Option<&AddonManager>, tag: &str) -> (std::path::PathBuf, upfit_export::package::PackageReport) {
    let exp = common::fake_export("upfcar");
    let mut o = PackageOptions::new(&exp, "upfcar");
    o.out_dir = common::tmp(tag);
    if let Some(m) = mgr {
        o.contributors = Contributors(m.contributor(scene));
    }
    let rep = build_package(&o).unwrap();
    (o.out_dir, rep)
}

fn trees_equal(a: &std::path::Path, b: &std::path::Path) {
    for kind in ["lml", "fivem"] {
        let (x, y) = (common::tree(&a.join(kind)), common::tree(&b.join(kind)));
        assert_eq!(x.iter().map(|f| &f.0).collect::<Vec<_>>(), y.iter().map(|f| &f.0).collect::<Vec<_>>(), "{kind} file list");
        assert!(x == y, "{kind} bytes differ");
    }
}

#[test]
fn package_fivem_gets_ulc_lua_lml_does_not() {
    let mgr = AddonManager::open(common::tmp("pkg_root")).unwrap();
    let a = mgr.load("ulc").unwrap();
    let s = with_data(&a, common::police_scene("upfcar"), &sample_data(&a, &common::police_scene("upfcar")));
    let (out, rep) = package(&s, Some(&mgr), "pkg_on");
    let f = out.join("fivem/upfcar/ulc.lua");
    assert!(f.is_file());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), a.export_files(&s, Layout::Fivem).unwrap()[0].contents);
    assert!(!out.join("lml/upfcar/ulc.lua").exists());
    assert!(rep.warnings.iter().any(|w| w.starts_with("add-on ulc: warning ULC/W6")), "{:?}", rep.warnings);
    assert!(!rep.files.iter().any(|(p, _)| p.contains("ulc")));
    // the core files are the same as a build without contributors
    let (plain, _) = package(&s, None, "pkg_plain");
    for kind in ["lml", "fivem"] {
        let x: Vec<_> = common::tree(&plain.join(kind)).into_iter().collect();
        let y: Vec<_> = common::tree(&out.join(kind)).into_iter().filter(|f| !f.0.ends_with("ulc.lua")).collect();
        assert!(x == y, "{kind}: add-on changed core files");
    }
}

#[test]
fn package_byte_identical_when_disabled_or_unused() {
    let mgr = AddonManager::open(common::tmp("pkg_root2")).unwrap();
    let a = mgr.load("ulc").unwrap();
    let plain_scene = common::police_scene("upfcar");
    let (base, _) = package(&plain_scene, None, "pkg_base");
    // enabled but the project has no ULC data -> no contributor at all
    assert!(mgr.contributor(&plain_scene).is_empty());
    let (unused, _) = package(&plain_scene, Some(&mgr), "pkg_unused");
    trees_equal(&base, &unused);
    // data present but disabled for this project
    let mut s = with_data(&a, common::police_scene("upfcar"), &sample_data(&a, &plain_scene));
    project_enable_edit(&s, "ulc", Some(false)).unwrap().apply(&mut s).unwrap();
    assert!(mgr.contributor(&s).is_empty());
    let (off, _) = package(&s, Some(&mgr), "pkg_off");
    trees_equal(&base, &off);
    // user-level disable too
    let mut mgr2 = AddonManager::open(common::tmp("pkg_root3")).unwrap();
    mgr2.set_enabled("ulc", false).unwrap();
    let s2 = with_data(&a, common::police_scene("upfcar"), &sample_data(&a, &plain_scene));
    assert!(mgr2.contributor(&s2).is_empty());
}

#[test]
fn zip_installed_ulc_matches_builtin() {
    let root = common::tmp("ulc_zip_root");
    let zip = root.join("ulc-addon.zip");
    let files = upfit_addons::runtime::read_dir_files(&common::ulc_dir()).unwrap();
    upfit_addons::zipio::write_zip(&zip, "ulc", &files).unwrap();
    let addons = root.join("addons");
    let mut m = AddonManager::open(&addons).unwrap();
    let builtin = m.load("ulc").unwrap();
    let info = m.install(&zip, InstallOptions::default()).unwrap();
    assert_eq!(info.source, Source::User);
    assert!(info.shadows_builtin);
    let user = m.load("ulc").unwrap();
    let s = with_data(&builtin, common::police_scene("x"), &sample_data(&builtin, &common::police_scene("x")));
    assert_eq!(builtin.export_files(&s, Layout::Fivem).unwrap(), user.export_files(&s, Layout::Fivem).unwrap());
    assert_eq!(builtin.validate(&s).unwrap(), user.validate(&s).unwrap());
    assert_eq!(builtin.preview_states(&s).unwrap(), user.preview_states(&s).unwrap());
    // uninstall the user copy -> the built-in is back
    m.uninstall("ulc").unwrap();
    assert_eq!(m.get("ulc").unwrap().source, Source::BuiltIn);
}

#[test]
fn broken_contributor_is_a_warning_not_a_failure() {
    struct Bad;
    impl PackageContributor for Bad {
        fn label(&self) -> String {
            "bad".into()
        }
        fn contribute(&self, _: &PackageOptions) -> Result<upfit_export::package::Contribution, String> {
            Err("exploded".into())
        }
    }
    let exp = common::fake_export("upfcar");
    let mut o = PackageOptions::new(&exp, "upfcar");
    o.out_dir = common::tmp("pkg_bad");
    o.contributors = Contributors(vec![Arc::new(Bad)]);
    let rep = build_package(&o).unwrap();
    assert!(rep.warnings.iter().any(|w| w == "add-on bad failed: exploded"));
}

#[test]
fn sample_car_sample_context() {
    let Some(p) = common::sample("car.z3d") else { return };
    let z = upfit_z3d::Z3dFile::read(&p).unwrap();
    let scene = upfit_scene::Scene::from(&z);
    let ctx = upfit_addons::context::build(&scene);
    assert!(!ctx.nodes.is_empty());
    // extras that are ZModeler compounds count, under their own number
    assert_eq!(ctx.extras.iter().map(|e| (e.number, e.bone.as_str())).collect::<Vec<_>>(), [(1, "extra_1"), (2, "extra_2"), (3, "extra_3")]);
    let a = ulc();
    let mut d = a.defaults();
    if let Some(e) = ctx.extras.first() {
        d["ulc"]["buttons"] = json!([{ "label": "STG 1", "key": 1, "extra": e.number }]);
    }
    let s = with_data(&a, scene, &d);
    let files = a.export_files(&s, Layout::Fivem).unwrap();
    a.check_lua_syntax(&files[0].contents).unwrap();
    eprintln!("sample car: {} nodes, extras {:?}, sirens {}", ctx.nodes.len(), ctx.extras.iter().map(|e| e.number).collect::<Vec<_>>(), ctx.sirens.len());
}
