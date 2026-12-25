//! Manager: discovery, install from folder / zip, enable / disable (user + project),
//! uninstall parks, malformed / incompatible add-ons, project data journaling.

mod common;

use std::collections::BTreeMap;

use serde_json::json;
use upfit_addons::{project_enable_edit, AddonError, AddonManager, InstallOptions, Source, Status};
use upfit_project::Project;

fn copy_dir(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            std::fs::copy(&p, dst.join(p.file_name().unwrap())).unwrap();
        }
    }
}

fn zip_of(dir: &std::path::Path, top: &str, out: &std::path::Path) {
    let files = upfit_addons::runtime::read_dir_files(dir).unwrap();
    upfit_addons::zipio::write_zip(out, top, &files).unwrap();
}

/// Looking creates nothing, and the built-in add-ons do not need the folder.
#[test]
fn a_missing_root_still_has_the_builtins() {
    let root = common::tmp("mgr_missing").join("addons");
    let mut m = AddonManager::open_read(&root).unwrap();
    assert!(!root.exists());
    let ids = |m: &AddonManager| m.list().iter().map(|a| a.id().to_string()).collect::<Vec<_>>();
    let missing = ids(&m);
    assert!(missing.contains(&"tool_light_flash".to_string()), "{missing:?}");
    // a switch is a reason to create it
    m.set_enabled("ulc", false).unwrap();
    assert!(root.join("addons.json").is_file());
    assert_eq!(missing, ids(&AddonManager::open(&root).unwrap()));
}

#[test]
fn builtins_listed_and_root_created() {
    let root = common::tmp("mgr_root").join("addons");
    let m = AddonManager::open(&root).unwrap();
    assert!(root.is_dir());
    let ulc = m.get("ulc").unwrap();
    assert_eq!(ulc.source, Source::BuiltIn);
    assert!(ulc.enabled && ulc.is_ok());
    let m2 = AddonManager::open_with(&root, false).unwrap();
    assert!(m2.list().is_empty());
}

#[test]
fn install_folder_enable_disable_uninstall_parks() {
    let root = common::tmp("mgr_install");
    let mut m = AddonManager::open(&root).unwrap();
    let info = m.install(&common::example_dir(), InstallOptions::default()).unwrap();
    assert_eq!(info.manifest.id, "hello");
    assert_eq!(info.source, Source::User);
    assert!(root.join("hello/addon.toml").is_file() && root.join("hello/main.lua").is_file());
    assert!(!root.join(".staging").read_dir().unwrap().any(|_| true), "staging left behind");
    // same id again needs replace
    assert!(matches!(m.install(&common::example_dir(), InstallOptions::default()), Err(AddonError::Install(_))));
    m.set_enabled("hello", false).unwrap();
    assert!(!AddonManager::open(&root).unwrap().get("hello").unwrap().enabled, "user setting persisted");
    m.set_enabled("hello", true).unwrap();
    // replace parks the previous copy
    m.install(&common::example_dir(), InstallOptions { replace: true, ..Default::default() }).unwrap();
    assert!(root.join("parked/hello_1/addon.toml").is_file());
    // uninstall = park, never delete
    let p = m.uninstall("hello").unwrap();
    assert_eq!(p, root.join("parked/hello_2"));
    assert!(p.join("main.lua").is_file());
    assert!(m.get("hello").is_none());
    assert!(matches!(m.uninstall("ulc"), Err(AddonError::Install(_))), "built-ins cannot be uninstalled");
    assert!(matches!(m.uninstall("nope"), Err(AddonError::NotFound(_))));
}

#[test]
fn downgrade_needs_permission() {
    let root = common::tmp("mgr_down");
    let src = common::tmp("mgr_down_src");
    copy_dir(&common::example_dir(), &src);
    let mut m = AddonManager::open(&root).unwrap();
    m.install(&src, InstallOptions::default()).unwrap();
    let t = std::fs::read_to_string(src.join("addon.toml")).unwrap().replace("1.0.0", "0.9.0");
    std::fs::write(src.join("addon.toml"), t).unwrap();
    assert!(matches!(m.install(&src, InstallOptions { replace: true, allow_downgrade: false }), Err(AddonError::Install(_))));
    assert_eq!(m.install(&src, InstallOptions { replace: true, allow_downgrade: true }).unwrap().manifest.version, "0.9.0");
}

#[test]
fn install_from_zip_root_or_top_folder() {
    let root = common::tmp("mgr_zip");
    let z1 = root.parent().unwrap().join(format!("{}_a.zip", root.file_name().unwrap().to_string_lossy()));
    zip_of(&common::example_dir(), "hello-1.0.0", &z1);
    let mut m = AddonManager::open(&root).unwrap();
    assert_eq!(m.install(&z1, InstallOptions::default()).unwrap().manifest.id, "hello");
    let z2 = root.parent().unwrap().join(format!("{}_b.zip", root.file_name().unwrap().to_string_lossy()));
    zip_of(&common::example_dir(), "", &z2);
    m.install(&z2, InstallOptions { replace: true, ..Default::default() }).unwrap();
    assert!(m.load("hello").is_ok());
}

#[test]
fn malformed_and_incompatible_are_rejected_or_flagged() {
    let root = common::tmp("mgr_bad");
    let mut m = AddonManager::open_with(&root, false).unwrap();
    let mk = |files: &[(&str, &str)]| -> BTreeMap<String, String> { files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
    let ok_main = "return {}";
    let cases: Vec<(BTreeMap<String, String>, &str)> = vec![
        (mk(&[("main.lua", ok_main)]), "no manifest"),
        (mk(&[("addon.toml", "id = \"x1\"\nname = \"X\"\nversion = \"1.0.0\"\nupfit_api = \"3\"\n"), ("main.lua", ok_main)]), "api 3"),
        (mk(&[("addon.toml", "id = \"x1\"\nname = \"X\"\nversion = \"1.0.0\"\nupfit_api = \"1\"\n")]), "no entry"),
        (mk(&[("addon.toml", "id = [\nbroken"), ("main.lua", ok_main)]), "toml syntax"),
        (mk(&[("addon.json", "{\"id\": \"x1\", \"name\": \"X\", \"version\": \"1\"}"), ("main.lua", ok_main)]), "json missing api"),
        (mk(&[("addon.toml", "id = \"x1\"\nname = \"X\"\nversion = \"1.0.0\"\nupfit_api = \"1\"\n"), ("main.lua", "return {")]), "lua syntax"),
    ];
    for (files, what) in cases {
        let r = m.install_files(files, InstallOptions::default());
        assert!(r.is_err(), "{what} was accepted");
    }
    assert!(m.list().is_empty(), "nothing landed in the root");
    // a broken / incompatible folder copied in by hand is listed, not loaded, never enabled
    std::fs::create_dir_all(root.join("old")).unwrap();
    std::fs::write(root.join("old/addon.toml"), "id = \"old\"\nname = \"Old\"\nversion = \"1.0.0\"\nupfit_api = \"0\"\n").unwrap();
    std::fs::create_dir_all(root.join("junk")).unwrap();
    std::fs::write(root.join("junk/addon.toml"), "this is not toml = = =").unwrap();
    m.rescan().unwrap();
    assert!(matches!(m.get("old").unwrap().status, Status::Incompatible(_)));
    assert!(matches!(m.get("junk").unwrap().status, Status::Broken(_)));
    let s = common::police_scene("p");
    assert!(!m.is_enabled_for("old", &s) && !m.is_enabled_for("junk", &s));
    assert!(m.load("old").is_err());
    assert!(m.forms_for(&s).is_empty());
}

#[test]
fn project_override_wins_over_user_flag() {
    let root = common::tmp("mgr_proj");
    let m = AddonManager::open(&root).unwrap();
    let mut s = common::police_scene("p");
    assert!(m.is_enabled_for("ulc", &s));
    let e = project_enable_edit(&s, "ulc", Some(false)).unwrap();
    e.apply(&mut s).unwrap();
    assert!(!m.is_enabled_for("ulc", &s));
    assert!(project_enable_edit(&s, "ulc", Some(false)).is_none(), "no-op edit");
    project_enable_edit(&s, "ulc", None).unwrap().apply(&mut s).unwrap();
    assert!(s.prop(upfit_sdk::PROJECT_ENABLE_PROP).is_none());
    assert!(m.is_enabled_for("ulc", &s));
}

/// scene.json without its save-state stamp (journal seq / time), as bytes.
fn scene_json(dir: &std::path::Path) -> Vec<u8> {
    let t = std::fs::read_to_string(dir.join("scene.json")).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&t).unwrap();
    v.as_object_mut().unwrap().remove("state");
    serde_json::to_vec(&v).unwrap()
}

#[test]
fn form_commit_is_one_undo_step_with_replay_and_reopen() {
    let root = common::tmp("mgr_undo");
    let m = AddonManager::open(&root).unwrap();
    let dir = common::tmp("proj").join("car.upfit");
    let mut p = Project::create(&dir, common::police_scene("car")).unwrap();
    p.save().unwrap();
    let before = scene_json(&dir);
    let a = m.load("ulc").unwrap();
    let depth = p.undo_depth();
    let mut data = a.data(p.scene());
    data["ulc"]["buttons"] = json!([{ "label": "STG 1", "key": 1, "extra": 1 }, { "label": "STG 2", "key": 2, "extra": 2, "linked": [1] }]);
    data["ulc"]["use_park"] = json!(true);
    assert!(a.commit_data(&mut p, &data).unwrap());
    assert_eq!(p.undo_depth(), depth + 1, "one undo step per form commit");
    assert!(!a.commit_data(&mut p, &data).unwrap(), "unchanged data = no step");
    assert_eq!(p.undo_depth(), depth + 1);
    let stored = a.data(p.scene());
    assert_eq!(stored["ulc"]["buttons"][1]["linked"], json!([1]));
    assert_eq!(stored["ulc"]["buttons"][0]["color"], json!("green"), "row defaults filled");
    // undo -> byte-identical scene doc
    assert!(p.undo().unwrap());
    p.save().unwrap();
    assert_eq!(scene_json(&dir), before, "undo restores the scene doc byte for byte");
    assert!(p.redo().unwrap());
    assert_eq!(a.data(p.scene()), stored);
    // crash: no save, no destructors -> reopen replays the journal
    std::mem::forget(p);
    let p2 = Project::open(&dir).unwrap();
    assert_eq!(a.data(p2.scene()), stored, "journal replay restores the add-on data");
    let mut p2 = p2;
    p2.save().unwrap();
    drop(p2);
    let p3 = Project::open(&dir).unwrap();
    assert_eq!(a.data(p3.scene()), stored, "save / reopen");
    assert!(p3.scene().prop("upfit.addon.ulc").is_some());
}

#[test]
fn forms_for_lists_enabled_addons() {
    let root = common::tmp("mgr_forms");
    let mut m = AddonManager::open(&root).unwrap();
    m.install(&common::example_dir(), InstallOptions::default()).unwrap();
    let s = common::police_scene("p");
    let f = m.forms_for(&s);
    let ids: Vec<&str> = f.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["hello", "ulc"]);
    assert!(f.iter().all(|x| x.error.is_none() && !x.forms.is_empty()));
    assert_eq!(f[0].data["hello"]["greeting"], "Hello");
    m.set_enabled("hello", false).unwrap();
    assert_eq!(m.forms_for(&s).len(), 1);
}

#[test]
fn example_action_import_preview_export() {
    let a = upfit_addons::LoadedAddon::from_dir(&common::example_dir(), Default::default()).unwrap();
    let mut s = common::police_scene("demo");
    let mut d = a.data(&s);
    d["hello"]["greeting"] = json!("Howdy");
    d["hello"]["lamp"] = json!(7);
    a.set_data_edit(&s, &d).unwrap().unwrap().apply(&mut s).unwrap();
    let f = a.validate(&s).unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].code, "HELLO/E1");
    let r = a.run_action("reset", &s).unwrap();
    assert_eq!(r.data.unwrap()["hello"]["greeting"], "Hello");
    assert_eq!(r.messages[0].message, "greeting reset");
    let imp = a.import("txt", "Ahoy\n", &s).unwrap();
    assert_eq!(imp["hello"]["greeting"], "Ahoy");
    assert_eq!(imp["hello"]["loud"], false, "import result completed with defaults");
    let ps = a.preview_states(&s).unwrap();
    assert_eq!(ps[0].extras_on, vec![7]);
    let files = a.export_files(&s, upfit_sdk::Layout::Fivem).unwrap();
    assert_eq!(files[0].path, "hello/hello.txt");
    assert_eq!(files[0].contents, "Howdy, demo!\n");
    assert_eq!(files[0].fxmanifest, vec!["-- hello add-on was here".to_string()]);
    // host-side form checks
    d["hello"]["greeting"] = json!("x".repeat(41));
    let bad = a.check_data(&d);
    assert_eq!(bad.len(), 1, "{bad:?}");
}
