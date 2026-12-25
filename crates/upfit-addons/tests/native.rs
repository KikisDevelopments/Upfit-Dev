//! The mod kit builder as a native built-in add-on. Listing, default on, user and
//! project scope, the host's single "kits but add-on off" notice, the export decision.

use upfit_addons::native::{self, KitExport, MODKITS, OFF_CODE};
use upfit_addons::{project_enable_edit, AddonManager};
use upfit_meta::kits::{KitsData, ModKit, VisibleMod, NODE_PROP_MOD, PROP_KITS};
use upfit_scene::edit::SceneEdit;
use upfit_scene::{Node, NodeKind, Scene};

struct Tmp(std::path::PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tmp(tag: &str) -> Tmp {
    let d = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("upfit-native-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    Tmp(d)
}

/// Two kits, three options, two marked parts (one with a child that carries the flag too).
fn scene_with_kits() -> Scene {
    let mut a = ModKit::new("1500_car_modkit", 1500);
    a.visible_mods.push(VisibleMod::new("car_lbar1", "VMT_ROOF", "chassis"));
    a.visible_mods.push(VisibleMod::new("car_lbar2", "VMT_ROOF", "chassis"));
    let mut b = ModKit::new("1501_car_modkit", 1501);
    b.visible_mods.push(VisibleMod::new("car_pbar1", "VMT_BUMPER_F", "chassis"));
    let data = KitsData { format: 1, kits: vec![a, b] };
    let mut s = Scene::default();
    s.props.push((PROP_KITS.into(), data.to_prop()));
    let mut lbar = Node::new("lbar", NodeKind::Dummy);
    lbar.props.push((NODE_PROP_MOD.into(), "car_lbar1".into()));
    let mut lbar_l0 = Node::new("lbar_L0", NodeKind::Dummy);
    lbar_l0.parent = Some(0);
    lbar_l0.props.push((NODE_PROP_MOD.into(), "car_lbar1".into()));
    let mut pbar = Node::new("pbar", NodeKind::Dummy);
    pbar.props.push((NODE_PROP_MOD.into(), "car_pbar1".into()));
    s.nodes = vec![lbar, lbar_l0, pbar];
    s
}

fn apply(s: &mut Scene, e: SceneEdit) {
    if let SceneEdit::SetSceneProp { key, to, .. } = e {
        s.props.retain(|(k, _)| *k != key);
        if let Some(v) = to {
            s.props.push((key, v));
        }
    } else {
        panic!("expected a scene prop edit");
    }
}

#[test]
fn listed_as_native_builtin_on_by_default() {
    let t = tmp("list");
    let mut m = AddonManager::open(&t.0).unwrap();
    let e = m.get(MODKITS).expect("Mod kits listed").clone();
    assert!(e.native && e.enabled && e.is_ok());
    assert_eq!(e.source, upfit_addons::Source::BuiltIn);
    assert_eq!(e.manifest.name, "Mod kits");
    assert!(!e.manifest.description.is_empty());
    assert!(m.load(MODKITS).is_err(), "no script to load");
    assert!(m.files(MODKITS).is_err());
    let s = scene_with_kits();
    assert!(m.is_enabled_for(MODKITS, &s));
    // a native built-in contributes no Lua forms / package files
    assert!(m.forms_for(&s).iter().all(|f| f.id != MODKITS));
    assert!(m.contributor(&s).is_empty());
    // user switch: stored in addons.json, read back without the manager
    assert_eq!(native::user_flag(&t.0, MODKITS), None);
    m.set_enabled(MODKITS, false).unwrap();
    assert_eq!(native::user_flag(&t.0, MODKITS), Some(false));
    assert!(!m.is_enabled_for(MODKITS, &s));
    assert!(!native::enabled_for(MODKITS, native::user_flag(&t.0, MODKITS), Some(&s)));
    // reopening keeps it
    let m2 = AddonManager::open(&t.0).unwrap();
    assert!(!m2.get(MODKITS).unwrap().enabled);
}

#[test]
fn project_override_wins_and_never_touches_kit_data() {
    let mut s = scene_with_kits();
    let kits_before = s.prop(PROP_KITS).unwrap().to_string();
    let nodes_before = s.nodes.iter().map(|n| n.props.clone()).collect::<Vec<_>>();
    assert!(native::enabled_for(MODKITS, None, Some(&s)), "on by default");
    // off -> on -> off for this project
    let set = |s: &mut Scene, v: Option<bool>| {
        let e = project_enable_edit(s, MODKITS, v).unwrap();
        apply(s, e);
    };
    set(&mut s, Some(false));
    assert!(!native::enabled_for(MODKITS, Some(true), Some(&s)), "project off beats user on");
    set(&mut s, Some(true));
    // a project is a file from somebody else: it cannot bring back what the user switched off (S12)
    assert!(!native::enabled_for(MODKITS, Some(false), Some(&s)), "user off beats project on");
    set(&mut s, Some(false));
    assert!(!native::enabled_for(MODKITS, None, Some(&s)));
    assert_eq!(s.prop(PROP_KITS).unwrap(), kits_before, "kit data byte-identical");
    assert_eq!(s.nodes.iter().map(|n| n.props.clone()).collect::<Vec<_>>(), nodes_before, "mod part flags untouched");
    // back to following the user: the enable prop goes away entirely
    set(&mut s, None);
    assert!(s.prop(upfit_sdk::PROJECT_ENABLE_PROP).is_none());
}

#[test]
fn notice_appears_exactly_once_and_only_when_off_with_kits() {
    let s = scene_with_kits();
    let sum = native::kit_summary(&s).unwrap();
    assert_eq!((sum.kits, sum.options, sum.mod_parts), (2, 3, 2));
    let f: Vec<_> = native::off_finding(&s, false).into_iter().collect();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].code, OFF_CODE);
    assert_eq!(f[0].severity, upfit_sdk::Severity::Info);
    assert!(f[0].message.starts_with("This project has 2 mod kits with 3 options"), "{}", f[0].message);
    assert!(f[0].message.contains("but the Mod kits add-on is off"));
    assert!(native::off_finding(&s, true).is_none(), "no notice while on");
    assert!(native::off_finding(&Scene::default(), false).is_none(), "no notice without kits");
    assert!(native::kit_summary(&Scene::default()).is_none());
}

#[test]
fn export_decision_is_conservative() {
    let s = scene_with_kits();
    assert_eq!(native::kit_export(&s, true, false), KitExport::Normal);
    assert_eq!(native::kit_export(&s, true, true), KitExport::Normal, "on: the flag changes nothing");
    match native::kit_export(&s, false, false) {
        KitExport::Refused(m) => assert!(m.contains("Export anyway as a plain car") && m.contains("Switch Mod kits on"), "{m}"),
        x => panic!("off + kits must refuse, got {x:?}"),
    }
    match native::kit_export(&s, false, true) {
        KitExport::PlainCar(n) => assert!(n.contains("2 mod parts were left out") && n.contains("no kits written"), "{n}"),
        x => panic!("{x:?}"),
    }
    // no kit data: off builds exactly like on
    assert_eq!(native::kit_export(&Scene::default(), false, false), KitExport::Normal);
}

#[test]
fn user_addon_cannot_take_the_native_id() {
    let t = tmp("clash");
    let mut m = AddonManager::open(&t.0).unwrap();
    let mut files = std::collections::BTreeMap::new();
    files.insert("addon.toml".to_string(), "id = \"modkits\"\nname = \"x\"\nversion = \"1.0.0\"\nupfit_api = \"1\"\n".to_string());
    files.insert("main.lua".to_string(), "return {}".to_string());
    let r = m.install_files(files, Default::default());
    assert!(r.is_err(), "{r:?}");
    assert!(m.get(MODKITS).unwrap().native);
}
