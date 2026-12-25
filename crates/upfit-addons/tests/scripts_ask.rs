//! What the question about add-on scripts is built from. The answer must be known before
//! a build, be the same as what the build then does, and write nothing.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use upfit_addons::{AddonBatch, AddonManager, InstallOptions};
use upfit_export::batch::{run_batch, scripts_left_out, BatchInput, BatchInputKind, BatchOptions};
use upfit_export::package::Contributors;
use upfit_project::Project;
use upfit_scene::Scene;

const LUA: &str = "return { forms = { { id = 'f', title = 'F', sections = { { id = 's', title = 'S', fields = { { id = 'a', label = 'A', type = 'bool' } } } } } }, export = function(ctx, data, layout) if layout == 'lml' then return { { path = 'gamefiles/scripts/x.cs', contents = 'x' }, { path = 'x.txt', contents = 'x' } } end return { { path = 'cl.lua', contents = 'x', fxmanifest = { \"client_script 'cl.lua'\" } }, { path = 'x.sql', contents = 'x' } } end }";

fn root(asks: bool) -> std::path::PathBuf {
    let r = common::tmp("scripts_root");
    let mut m = AddonManager::open(&r).unwrap();
    let caps = if asks { "\"forms\", \"export\", \"export.scripts\"" } else { "\"forms\", \"export\"" };
    let toml = format!("id = \"scr\"\nname = \"S\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [{caps}]\n");
    m.install_files(BTreeMap::from([("addon.toml".to_string(), toml), ("main.lua".to_string(), LUA.to_string())]), InstallOptions::default()).unwrap();
    r
}

fn car(name: &str) -> Scene {
    let mut s = common::police_scene(name);
    let dds = upfit_bake::image::encode_dds(&upfit_bake::image::RgbaImage::new(4, 4, [200, 0, 0, 255]));
    s.textures.push(upfit_scene::Texture { name: format!("{name}_t"), dds: Some(dds), width: 4, height: 4, mip_levels: 1, format: "D3D:A8R8G8B8".into(), dictionary: String::new(), source_id: None });
    s.materials[0].textures.push(upfit_scene::TextureRef { slot: upfit_scene::TextureSlot::Diffuse, texture: Some(0), name: format!("{name}_t") });
    for (f, t) in upfit_meta::template::police_set(name, 130) {
        s.props.push((upfit_meta::template::prop_key(&f).unwrap().to_string(), t));
    }
    s.props.push((upfit_sdk::data_prop_key("scr"), "{}".into()));
    s
}

fn cars(d: &Path) -> Vec<BatchInput> {
    ["alpha", "bravo"]
        .iter()
        .map(|n| {
            let path = d.join(format!("{n}.upfit"));
            Project::create(&path, car(n)).unwrap().save().unwrap();
            BatchInput { path, kind: BatchInputKind::Project, name: None }
        })
        .collect()
}

const ALL: [&str; 4] = ["client_script 'cl.lua'", "gamefiles/scripts/x.cs", "cl.lua", "x.sql"];

fn names(v: &[upfit_export::contrib::ScriptUse]) -> Vec<&str> {
    let mut v: Vec<&str> = v.iter().map(|u| u.what.as_str()).collect();
    v.sort_unstable();
    v
}

fn all() -> Vec<&'static str> {
    let mut v = ALL.to_vec();
    v.sort_unstable();
    v
}

#[test]
fn one_car_before_the_build() {
    let r = root(true);
    let ask = |m: &AddonManager| upfit_export::package::scripts_left_out(&Contributors(m.contributor(&car("alpha"))), "alpha");
    let mut m = AddonManager::open(&r).unwrap();
    assert_eq!(names(&ask(&m)), all());
    m.set_script_consent("scr", true).unwrap();
    assert!(ask(&m).is_empty(), "allowed: nothing to ask");
    m.set_script_consent("scr", false).unwrap();
    assert_eq!(ask(&m).len(), ALL.len(), "taken back: asked again");
}

/// Two cars and a pack: every file is named once, nothing is written, and it is what the run leaves out.
#[test]
fn a_batch_before_the_run() {
    let r = root(true);
    let d = common::tmp("scripts_cars");
    let inputs = cars(&d);
    let opts = |out: &str| BatchOptions { fivem_pack: Some("pack".into()), addons: Some(AddonBatch::hook(AddonManager::open(&r).unwrap())), ..BatchOptions::new(d.join(out)) };
    let left = scripts_left_out(&inputs, &opts("out"));
    assert_eq!(names(&left), all());
    assert!(!d.join("out").exists(), "asking writes nothing");
    let rep = run_batch(&inputs, &opts("out"), &|_| {});
    for i in &rep.items {
        for f in ["gamefiles/scripts/x.cs", "cl.lua", "x.sql"] {
            assert!(i.warnings.iter().any(|w| w.contains(f)), "{f}: {:?}", i.warnings);
        }
    }
    let pack = rep.fivem_pack.unwrap();
    assert!(pack.left_out.iter().all(|u| left.contains(u)) && pack.scripts.is_empty() && !pack.left_out.is_empty());

    AddonManager::open(&r).unwrap().set_script_consent("scr", true).unwrap();
    assert!(scripts_left_out(&inputs, &opts("out2")).is_empty());
    let rep = run_batch(&inputs, &opts("out2"), &|_| {});
    assert!(rep.items.iter().all(|i| i.out_dir.join("lml").join(&i.name).join("gamefiles/scripts/x.cs").is_file()));
}

/// An add-on that never asks for the permission is named too: the user cannot allow it.
#[test]
fn without_the_capability_it_is_still_named() {
    let r = root(false);
    let m = AddonManager::open(&r).unwrap();
    let left = upfit_export::package::scripts_left_out(&Contributors(m.contributor(&car("alpha"))), "alpha");
    assert_eq!(left.len(), ALL.len());
    assert!(!m.needs_script_consent("scr"), "nothing to allow");
}

/// Built-in add-ons are never in the question.
#[test]
fn built_in_add_ons_are_not_asked() {
    let mut s = car("alpha");
    s.props.retain(|p| p.0 != upfit_sdk::data_prop_key("scr"));
    let mut m = AddonManager::open(common::tmp("scripts_builtin")).unwrap();
    for id in ["ulc", "fivem_register", "lvc"] {
        m.set_enabled(id, true).unwrap();
        s.props.push((upfit_sdk::data_prop_key(id), "{}".into()));
    }
    let c = m.contributor(&s);
    assert_eq!(c.len(), 3);
    assert!(upfit_export::package::scripts_left_out(&Contributors(c), "alpha").is_empty());
}
