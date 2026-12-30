//! Package builder vs `tools/make_install_layouts.py` (the Python tool stays the oracle),
//! project metadata in packages, and the install/uninstall/restore cycle on a fake game
//! folder (never the real one). Inputs (gitignored): out/mycar/mycar.* from
//! `upfit-cli export-vehicle`, docs/dev/reports/raw/vanilla for the Python templates; skipped when absent.

use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use upfit_export::game::{self, GameSettings};
use upfit_export::package::{build_package, PackageOptions};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

fn scratch(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pkg_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

const STREAM: [&str; 4] = ["mycar.yft", "mycar_hi.yft", "mycar.ytd", "mycar+hi.ytd"];

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

/// A copy of an exported car (or None when it is not on disk).
fn export_copy(tag: &str) -> Option<PathBuf> {
    let src = samples::file("car.export")?;
    let name = samples::name("car.export_name");
    let d = scratch(tag);
    for f in STREAM {
        std::fs::copy(src.join(f.replacen("mycar", &name, 1)), d.join(f)).unwrap();
    }
    Some(d)
}

fn python() -> Option<&'static str> {
    ["python", "python3", "py"].into_iter().find(|p| Command::new(p).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
}

#[test]
fn package_matches_python() {
    if !repo().join("docs/dev/reports/raw/vanilla/raw/update_update_common_data_handling.meta").is_file() {
        eprintln!("skip: vanilla corpus not on disk (the Python tool needs it)");
        return;
    }
    let Some(py) = python() else {
        eprintln!("skip: no python");
        return;
    };
    let (Some(a), Some(b)) = (export_copy("py"), export_copy("rs")) else { return };
    let out = Command::new(py).arg(repo().join("tools/make_install_layouts.py")).arg(&a).arg("mycar").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let rep = build_package(&PackageOptions::new(&b, "mycar")).unwrap();
    assert_eq!(rep.template_files.len(), 4);
    for kind in ["lml", "fivem"] {
        let pa = a.join(kind).join("mycar");
        let pb = b.join(kind).join("mycar");
        let mut compared = vec![];
        for f in ["data/vehicles.meta", "data/handling.meta", "data/carvariations.meta", "data/carcols.meta", "install.xml", "fxmanifest.lua"] {
            if !pa.join(f).exists() {
                continue;
            }
            let x = std::fs::read(pa.join(f)).unwrap();
            let y = std::fs::read(pb.join(f)).unwrap();
            assert!(x == y, "{kind}/{f} differs from the Python tool's");
            compared.push(f);
        }
        for f in STREAM {
            assert_eq!(std::fs::read(pa.join("stream").join(f)).unwrap(), std::fs::read(pb.join("stream").join(f)).unwrap());
        }
        // deliberate differences: CREDITS.txt + README.md in both layouts, the Upfit marker in lml
        let list = |p: &Path| {
            let mut v: Vec<String> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
            v.sort();
            v
        };
        let extra: Vec<String> = list(&pb).into_iter().filter(|f| !list(&pa).contains(f)).collect();
        let want: Vec<&str> = if kind == "lml" { vec![".upfit_package.json", "CREDITS.txt", "README.md"] } else { vec!["CREDITS.txt", "README.md"] };
        assert_eq!(extra, want, "{kind}");
        eprintln!("{kind}: byte-identical {compared:?}; extra {extra:?}");
    }
    assert_eq!(rep.preflight.0, 0, "{:?}", rep.preflight_lines);
    eprintln!("verdict {} | {} files {} bytes | preflight {:?}", rep.verdict(), rep.files.len(), rep.total_bytes(), rep.preflight);
    // a second build parks the first (never deletes)
    let rep2 = build_package(&PackageOptions::new(&b, "mycar")).unwrap();
    assert_eq!(rep2.parked.len(), 2);
    assert!(rep2.parked.iter().all(|p| p.join("stream").is_dir()));
}

#[test]
fn package_uses_project_metadata() {
    let Some(b) = export_copy("meta") else { return };
    let mut set = upfit_meta::template::police_set("mycar", 150);
    let mut v = upfit_meta::vehicles::VehiclesMeta::parse(&set["vehicles.meta"]).unwrap();
    v.set(0, "gameName", "CAR2020");
    set.insert("vehicles.meta".into(), v.to_string());
    let mut o = PackageOptions::new(&b, "mycar");
    o.metadata = set;
    o.author = "Kris".into();
    o.credits = vec!["model: author X".into()];
    let rep = build_package(&o).unwrap();
    assert_eq!(rep.template_files, vec!["carcols.meta"]);
    let d = rep.lml_dir.join("data");
    assert!(std::fs::read_to_string(d.join("vehicles.meta")).unwrap().contains("<gameName>CAR2020</gameName>"));
    // carcols fallback follows the project's sirenSettings
    assert!(std::fs::read_to_string(d.join("carcols.meta")).unwrap().contains("<id value=\"150\" />"));
    assert!(std::fs::read_to_string(rep.lml_dir.join("install.xml")).unwrap().contains("<Author>Kris</Author>"));
    assert!(std::fs::read_to_string(rep.fivem_dir.join("CREDITS.txt")).unwrap().contains("model: author X"));
    // broken dialect is refused before anything is written
    let mut bad = o.clone();
    bad.metadata.insert("carvariations.meta".into(), "<CVehicleModelInfoVariation><variationData><Item><modelName>mycar</modelName><colors><Item><indices>1 2 3 4</indices></Item></colors></Item></variationData></CVehicleModelInfoVariation>".into());
    let e = build_package(&bad).unwrap_err();
    assert!(e.contains("bare number list"), "{e}");
}

#[cfg(windows)]
fn fake_pkg(root: &Path, name: &str) -> PathBuf {
    let p = root.join("pkgs").join(name);
    std::fs::create_dir_all(p.join("stream")).unwrap();
    std::fs::write(p.join("install.xml"), format!("<EasyInstall><Name>Upfit {name}</Name></EasyInstall>")).unwrap();
    std::fs::write(p.join("stream").join(format!("{name}.yft")), b"x").unwrap();
    std::fs::write(p.join(game::MARKER), "{}").unwrap();
    p
}

#[cfg(windows)]
#[test]
fn install_uninstall_restore_on_a_fake_game() {
    let root = scratch("game");
    let gta = root.join("Grand Theft Auto V");
    std::fs::create_dir_all(gta.join("lml/other_mod")).unwrap();
    std::fs::create_dir_all(gta.join("lml/downloader")).unwrap();
    std::fs::write(gta.join("GTA5.exe"), b"").unwrap();
    let mods = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ModsManager>\r\n  <Mods>\r\n    <Mod folder=\"other_mod\">\r\n      <Name>Other</Name>\r\n      <Enabled>true</Enabled>\r\n      <Overwrite>false</Overwrite>\r\n      <DisabledGroups />\r\n    </Mod>\r\n  </Mods>\r\n</ModsManager>";
    std::fs::write(gta.join("lml/mods.xml"), mods).unwrap();
    let s = GameSettings { gta_dir: gta.clone(), rph_exe: None, park_dir: root.join("parked"), spawn_name: "a".into() };
    // an earlier Upfit test package from another session
    let old = fake_pkg(&root, "old_upfit");
    game::install(&s, &old, false, false).unwrap();
    std::fs::write(s.park_dir.join(game::STATE_FILE), "{}").unwrap(); // session lost
    let a = fake_pkg(&root, "pkg_a");
    // dry run changes nothing
    let dry = game::install(&s, &a, false, true).unwrap();
    assert!(dry.steps.iter().any(|x| x.contains("move out lml/old_upfit")), "{:?}", dry.steps);
    assert!(gta.join("lml/old_upfit").is_dir() && !gta.join("lml/pkg_a").exists());
    let rep = game::install(&s, &a, false, false).unwrap();
    assert!(!rep.warnings.is_empty(), "other_mod stays: one-package warning");
    let list = game::installed(&s);
    let names: Vec<(&str, bool, bool)> = list.iter().map(|m| (m.folder.as_str(), m.upfit, m.exists)).collect();
    assert!(names.contains(&("pkg_a", true, true)) && names.contains(&("other_mod", false, true)), "{names:?}");
    assert!(!gta.join("lml/old_upfit").exists());
    // second Upfit install parks pkg_a but keeps the original restore list
    let b = fake_pkg(&root, "pkg_b");
    game::install(&s, &b, true, false).unwrap();
    assert!(!gta.join("lml/other_mod").exists(), "park_others");
    let st = game::load_state(&s);
    assert_eq!(st.installed.as_deref(), Some("pkg_b"));
    let parked: Vec<&str> = st.parked.iter().map(|p| p.folder.as_str()).collect();
    assert_eq!(parked, vec!["old_upfit", "other_mod"]);
    // uninstall + restore -> lml back to the start (old_upfit + other_mod), mods.xml entries back
    game::uninstall(&s, true, false).unwrap();
    assert!(gta.join("lml/other_mod").is_dir() && gta.join("lml/old_upfit").is_dir());
    assert!(!gta.join("lml/pkg_b").exists() && !gta.join("lml/pkg_a").exists());
    let x = std::fs::read_to_string(gta.join("lml/mods.xml")).unwrap();
    assert!(x.contains("<Mod folder=\"other_mod\">\r\n      <Name>Other</Name>") && !x.contains("pkg_b"), "{x}");
    // nothing was deleted: every package is somewhere
    let parked_dirs = std::fs::read_dir(&s.park_dir).unwrap().count();
    assert!(parked_dirs >= 3, "{parked_dirs}");
}

/// Add-on files LML copied into the game folder leave with the package.
#[cfg(windows)]
#[test]
fn uninstall_parks_the_add_on_game_files() {
    let root = scratch("gamefiles");
    let gta = root.join("Grand Theft Auto V");
    let dls = gta.join("plugins/DLS");
    std::fs::create_dir_all(&dls).unwrap();
    std::fs::create_dir_all(gta.join("lml")).unwrap();
    std::fs::write(gta.join("GTA5.exe"), b"").unwrap();
    let s = GameSettings { gta_dir: gta.clone(), rph_exe: None, park_dir: root.join("parked"), spawn_name: "a".into() };
    let p = fake_pkg(&root, "pkg");
    std::fs::create_dir_all(p.join("gamefiles/plugins/DLS")).unwrap();
    for f in ["same.xml", "edited.xml", "never.xml"] {
        std::fs::write(p.join("gamefiles/plugins/DLS").join(f), b"ours").unwrap();
    }
    game::install(&s, &p, false, false).unwrap();
    // what LML does when the game starts; the user's own file and an edited one are there too
    for (f, t) in [("same.xml", "ours"), ("edited.xml", "mine now"), ("other.xml", "ours")] {
        std::fs::write(dls.join(f), t).unwrap();
    }
    let dry = game::uninstall(&s, false, true).unwrap();
    assert!(dls.join("same.xml").is_file() && dry.steps.iter().any(|x| x.contains("same.xml")));
    let r = game::uninstall(&s, false, false).unwrap();
    let left: Vec<String> = std::fs::read_dir(&dls).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(!left.contains(&"same.xml".to_string()));
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("edited.xml"), "{:?}", r.warnings);
    let kept = std::fs::read_dir(&s.park_dir).unwrap().filter_map(|e| e.ok()).find(|e| e.file_name().to_string_lossy().ends_with("_gamefiles")).unwrap();
    assert_eq!(std::fs::read(kept.path().join("plugins/DLS/same.xml")).unwrap(), b"ours");
}

/// An option of the LSPDFR backup add-on switched off leaves no file behind that LSPDFR
/// keeps reading. Only the add-on's own files of this model move, and they move, not vanish.
#[cfg(windows)]
#[test]
fn reinstall_parks_stale_backup_files() {
    let root = scratch("stale");
    let gta = root.join("Grand Theft Auto V");
    let custom = gta.join("lspdfr/data/custom");
    std::fs::create_dir_all(&custom).unwrap();
    std::fs::create_dir_all(gta.join("lml")).unwrap();
    std::fs::write(gta.join("GTA5.exe"), b"").unwrap();
    let s = GameSettings { gta_dir: gta.clone(), rph_exe: None, park_dir: root.join("parked"), spawn_name: "mycar".into() };
    let agency = "<Agencies><Agency><ScriptName>upfit_mycar</ScriptName></Agency></Agencies>";
    let backup = "<BackupUnits><LocalPatrol><LosSantosCity><Agency>upfit_mycar</Agency></LosSantosCity></LocalPatrol></BackupUnits>";
    let build = |files: &[(&str, &str)]| {
        let p = fake_pkg(&root.join(format!("build{}", files.len())), "mycar_pkg");
        let c = p.join("gamefiles/lspdfr/data/custom");
        std::fs::create_dir_all(&c).unwrap();
        std::fs::create_dir_all(p.join("data")).unwrap();
        std::fs::write(p.join("data/vehicles.meta"), "<CVehicleModelInfo__InitDataList><InitDatas><Item><modelName>mycar</modelName></Item></InitDatas></CVehicleModelInfo__InitDataList>").unwrap();
        for (f, t) in files {
            std::fs::write(c.join(f), t).unwrap();
        }
        p
    };
    let there = || {
        let mut v: Vec<String> = std::fs::read_dir(&custom).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        v.sort();
        v
    };
    // the user's own files: other names, another car of ours, and our file name without our marker
    let own = [
        ("agency_mycar.xml", agency),
        ("backup.xml", backup),
        ("backup_upfit_mycar2.xml", "<BackupUnits><Agency>upfit_mycar2</Agency></BackupUnits>"),
        ("backup_upfit_mycar_old.xml", backup),
        ("outfits_upfit_mycar.xml", "<Outfits><Outfit><ScriptName>my_own</ScriptName></Outfit></Outfits>"),
    ];
    for (f, t) in own {
        std::fs::write(custom.join(f), t).unwrap();
    }
    let both = build(&[("agency_upfit_mycar.xml", agency), ("backup_upfit_mycar.xml", backup)]);
    game::install(&s, &both, false, false).unwrap();
    // what LML does when the game starts
    let lml_copies = |p: &Path| {
        for e in std::fs::read_dir(p.join("gamefiles/lspdfr/data/custom")).unwrap().flatten() {
            std::fs::copy(e.path(), custom.join(e.file_name())).unwrap();
        }
    };
    lml_copies(&both);
    assert_eq!(there().len(), 7);
    // parked packages are named by the second
    let next_second = || std::thread::sleep(std::time::Duration::from_millis(1100));
    next_second();
    // the same options again: nothing is stale
    let r = game::install(&s, &both, false, false).unwrap();
    assert!(!r.steps.iter().any(|x| x.contains("lspdfr")) && there().len() == 7, "{:?}", r.steps);

    // "normal calls" switched off
    let one = build(&[("agency_upfit_mycar.xml", agency)]);
    let dry = game::install(&s, &one, false, true).unwrap();
    assert!(dry.steps.iter().any(|x| x.contains("backup_upfit_mycar.xml")), "{:?}", dry.steps);
    assert_eq!(there().len(), 7, "a dry run moves nothing");
    next_second();
    let r = game::install(&s, &one, false, false).unwrap();
    assert!(!custom.join("backup_upfit_mycar.xml").exists(), "LSPDFR would still read it");
    assert_eq!(r.steps.iter().filter(|x| x.contains("lspdfr")).count(), 1, "{:?}", r.steps);
    let parked = |f: &str| {
        let d = std::fs::read_dir(&s.park_dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("stale_files_"));
        d.map(|p| p.join("lspdfr/data/custom").join(f)).filter(|p| p.is_file()).collect::<Vec<_>>()
    };
    let kept = parked("backup_upfit_mycar.xml");
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), backup);

    // uninstall: a leftover of an install before this fix goes too, the package's own file as before
    std::fs::write(custom.join("backup_upfit_mycar.xml"), backup).unwrap();
    let r = game::uninstall(&s, false, false).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(parked("backup_upfit_mycar.xml").len(), 2);
    let mut want: Vec<String> = own.iter().map(|o| o.0.to_string()).collect();
    want.sort();
    assert_eq!(there(), want, "the user's files stay");
    for (f, t) in own {
        assert_eq!(std::fs::read_to_string(custom.join(f)).unwrap(), t);
    }
}

/// Another Upfit car is installed: the add-on files of the one before leave the game folder
/// too. The user's own files, changed files, files the new car needs and the files of a car that was put
/// beside it by hand stay.
#[cfg(windows)]
#[test]
fn installing_another_car_parks_the_files_of_the_one_before() {
    let root = scratch("previous");
    let gta = root.join("Grand Theft Auto V");
    std::fs::create_dir_all(gta.join("lml")).unwrap();
    std::fs::write(gta.join("GTA5.exe"), b"").unwrap();
    let s = GameSettings { gta_dir: gta.clone(), rph_exe: None, park_dir: root.join("parked"), spawn_name: "one".into() };
    let agency = |m: &str| format!("<Agencies><Agency><ScriptName>upfit_{m}</ScriptName></Agency></Agencies>");
    let dls = |m: &str| format!("<!-- DLS 2 VEHICLE CONFIGURATION FILE - generated by Upfit (DLS add-on) --><Model vehicles=\"{m}\"/>");
    let build = |m: &str, files: &[(String, String)]| {
        let p = fake_pkg(&root.join(format!("build_{m}")), &format!("{m}_pkg"));
        std::fs::create_dir_all(p.join("data")).unwrap();
        std::fs::write(p.join("data/vehicles.meta"), format!("<CVehicleModelInfo__InitDataList><InitDatas><Item><modelName>{m}</modelName></Item></InitDatas></CVehicleModelInfo__InitDataList>")).unwrap();
        for (f, t) in files {
            let f = p.join("gamefiles").join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        }
        p
    };
    let custom = |m: &str| format!("lspdfr/data/custom/agency_upfit_{m}.xml");
    let put = |rel: &str, t: &str| {
        let f = gta.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    };
    // what LML does when the game starts
    let lml_copies = |files: &[(String, String)]| files.iter().for_each(|(f, t)| put(f, t));
    let one: Vec<(String, String)> = vec![
        (custom("one"), agency("one")),
        ("plugins/DLS/one.xml".into(), dls("one")),
        ("plugins/DLS/one_edited.xml".into(), dls("one")),
        ("plugins/other/one.txt".into(), "no mark in it".into()),
        ("plugins/DLS/shared.xml".into(), dls("one, two")),
    ];
    let a = build("one", &one);
    game::install(&s, &a, false, false).unwrap();
    lml_copies(&one);
    // the user's own: a similar name, and our file name with other content
    let own = [("lspdfr/data/custom/agency_one.xml", agency("one")), ("lspdfr/data/custom/agency_upfit_one2.xml", agency("one2")), ("plugins/DLS/one_mine.xml", dls("one")), ("plugins/DLS/one_edited.xml", dls("one") + "<!-- my change -->")];
    own.iter().for_each(|(f, t)| put(f, t));
    // an option that was switched off before this fix left this one behind
    put("lspdfr/data/custom/backup_upfit_one.xml", "<BackupUnits><Agency>upfit_one</Agency></BackupUnits>");

    let two: Vec<(String, String)> = vec![(custom("two"), agency("two")), ("plugins/DLS/shared.xml".into(), dls("one, two"))];
    let b = build("two", &two);
    let all = || {
        let mut v = vec![];
        let mut todo = vec![gta.join("plugins"), gta.join("lspdfr")];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() {
                    todo.push(e.path());
                } else {
                    v.push(e.path().strip_prefix(&gta).unwrap().display().to_string().replace('\\', "/"));
                }
            }
        }
        v.sort();
        v
    };
    let before = all();
    let gone = [custom("one"), "lspdfr/data/custom/backup_upfit_one.xml".into(), "plugins/DLS/one.xml".into()];
    let dry = game::install(&s, &b, false, true).unwrap();
    assert!(gone.iter().all(|g| dry.steps.iter().any(|x| x.contains(&format!("move out {g} ->")))), "{:?}", dry.steps);
    assert_eq!(all(), before, "a dry run moves nothing");

    std::thread::sleep(std::time::Duration::from_millis(1100)); // parked packages are named by the second
    let r = game::install(&s, &b, false, false).unwrap();
    assert_eq!(all(), before.iter().filter(|f| !gone.contains(f)).cloned().collect::<Vec<_>>(), "{:?}", r.steps);
    assert!(gone.iter().all(|g| r.steps.iter().any(|x| x.contains(&format!("move out {g} ->")))), "listed in the summary: {:?}", r.steps);
    for (f, t) in &own {
        assert_eq!(&std::fs::read_to_string(gta.join(f)).unwrap(), t);
    }
    for (f, why) in [("one_edited.xml", "was changed"), ("one.txt", "no mark")] {
        assert!(r.warnings.iter().any(|w| w.contains(f) && w.contains(why)), "{:?}", r.warnings);
    }
    // moved, not deleted
    let parked = |f: &str| std::fs::read_dir(&s.park_dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("stale_files_")).map(|e| e.path().join(f)).find(|p| p.is_file());
    assert_eq!(std::fs::read_to_string(parked("plugins/DLS/one.xml").unwrap()).unwrap(), dls("one"));
    assert!(gone.iter().all(|g| parked(g).is_some()));

    // two cars side by side: "three" was copied into lml by hand, "two" is the one Upfit installed.
    // Installing "four" is a change from "two" only.
    lml_copies(&two);
    let three: Vec<(String, String)> = vec![(custom("three"), agency("three")), ("plugins/DLS/shared.xml".into(), dls("one, two"))];
    let c = build("three", &three);
    std::fs::create_dir_all(gta.join("lml/three_pkg/gamefiles")).unwrap();
    std::fs::copy(c.join(game::MARKER), gta.join("lml/three_pkg").join(game::MARKER)).unwrap();
    for (f, t) in &three {
        let f = gta.join("lml/three_pkg/gamefiles").join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    }
    lml_copies(&three);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let r = game::install(&s, &build("four", &[]), false, false).unwrap();
    assert!(!gta.join(custom("two")).exists());
    assert!(gta.join(custom("three")).exists() && gta.join("plugins/DLS/shared.xml").exists(), "{:?}", r.steps);
    assert!(r.warnings.iter().any(|w| w.contains("three_pkg") && w.contains("stay")), "{:?}", r.warnings);
}

#[cfg(windows)]
#[test]
fn launch_dry_run_prints_commands() {
    let s = GameSettings { gta_dir: PathBuf::from(r"C:\Games\Grand Theft Auto V"), rph_exe: None, park_dir: PathBuf::from("x"), spawn_name: "mycar".into() };
    let r = game::launch(&s, true, true).unwrap();
    assert!(r.dry_run);
    assert!(r.steps.iter().any(|x| x.contains("steam://rungameid/271590")), "{:?}", r.steps);
    let k = game::kill_game(true);
    assert_eq!(k.steps, vec!["taskkill /IM GTA5.exe /F", "taskkill /IM RAGEPluginHook.exe /F"]);
    let c = game::auto_spawn_command(&repo(), Path::new("out/mycar/lml/mycar"), "mycar", "t1");
    assert!(c[1].ends_with("tools/gta_run_test.sh") && c[4] == "t1");
}

#[test]
fn package_takes_lighting_editor_carcols_from_scene_props() {
    use upfit_meta::carcols::{self, CarcolsFile};
    let Some(b) = export_copy("props") else { return };
    let (sirens, _lights) = carcols::vanilla_presets();
    let mut s = sirens.into_iter().find(|s| s.id == 13).expect("vanilla siren 13");
    s.sequencer_bpm = 333;
    s.id = 0; // automatic: the package id
    let mut props: Vec<(String, String)> = upfit_meta::template::police_set("mycar", 113)
        .into_iter()
        .map(|(f, t)| (upfit_meta::template::prop_key(&f).unwrap().to_string(), t))
        .collect();
    props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&s).unwrap()));
    props.push((upfit_meta::template::PROP_AUTHOR.into(), "Kris".into()));
    let mut o = PackageOptions::new(&b, "mycar");
    let notes = o.apply_scene_props(&props);
    let ids = carcols::package_ids("mycar", false);
    assert!(notes.iter().any(|n| n.contains("lighting editor")), "{notes:?}");
    let rep = build_package(&o).unwrap();
    assert!(rep.template_files.is_empty(), "{:?}", rep.template_files);
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    let d = rep.lml_dir.join("data");
    let cc = CarcolsFile::parse(&std::fs::read_to_string(d.join("carcols.meta")).unwrap()).unwrap();
    let got = cc.siren(ids.siren).expect("siren under the package id");
    assert_eq!(got.sequencer_bpm, 333);
    let cv = std::fs::read_to_string(d.join("carvariations.meta")).unwrap();
    assert!(cv.contains(&format!("<sirenSettings value=\"{}\" />", ids.siren)), "{cv}");
    // light id kept from the template (vanilla light setting 1) when the project has none
    assert!(cv.contains("<lightSettings value=\"1\" />"));
    assert!(std::fs::read_to_string(rep.lml_dir.join("install.xml")).unwrap().contains("<Author>Kris</Author>"));
}

/// Id contract: a siren / light id typed in the Lighting tab wins over the automatic
/// package id (`carcols::effective_ids`).
#[test]
fn package_uses_edited_lighting_ids() {
    use upfit_meta::carcols::{self, CarcolsFile};
    let Some(b) = export_copy("ids") else { return };
    let (sirens, lights) = carcols::vanilla_presets();
    let mut s = sirens.into_iter().find(|s| s.id == 13).expect("vanilla siren 13");
    s.id = 201;
    let mut l = lights.into_iter().next().expect("a vanilla light setting");
    l.id = 199;
    let mut props: Vec<(String, String)> = upfit_meta::template::police_set("mycar", 113)
        .into_iter()
        .map(|(f, t)| (upfit_meta::template::prop_key(&f).unwrap().to_string(), t))
        .collect();
    props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&s).unwrap()));
    props.push(("upfit.carcols.lights".into(), serde_json::to_string(&l).unwrap()));
    let mut o = PackageOptions::new(&b, "mycar");
    let notes = o.apply_scene_props(&props);
    assert!(notes.iter().any(|n| n.contains("siren id 201, light id 199")), "{notes:?}");
    let auto = carcols::package_ids("mycar", false);
    assert_ne!((auto.siren, auto.light), (201, 199));
    let rep = build_package(&o).unwrap();
    let d = rep.lml_dir.join("data");
    let cc = CarcolsFile::parse(&std::fs::read_to_string(d.join("carcols.meta")).unwrap()).unwrap();
    assert!(cc.siren(201).is_some(), "siren setting written under the edited id");
    assert!(cc.siren(auto.siren).is_none());
    let cv = std::fs::read_to_string(d.join("carvariations.meta")).unwrap();
    assert!(cv.contains("<sirenSettings value=\"201\" />") && cv.contains("<lightSettings value=\"199\" />"), "{cv}");
}

fn used(id: &str, name: &str, section: upfit_library::Section, c: upfit_library::Credits) -> upfit_library::UsedAsset {
    upfit_library::UsedAsset { asset_id: upfit_library::AssetId(id.into()), name: name.into(), section, version: 1, content_hash: format!("h{id}"), credits: c, ..Default::default() }
}

fn credit(author: &str, line: &str, terms: &[upfit_library::LicenseTerm]) -> upfit_library::Credits {
    upfit_library::Credits { author: author.into(), credit_line: line.into(), source_url: format!("https://example.com/{}", author.replace(' ', "")), terms: terms.to_vec(), ..Default::default() }
}

/// Library provenance props: base (Alice) + parts by Bob and Alice (Alice deduped), a part with
/// no credits, a permission-required part without permission, a no-FiveM part.
fn credit_props() -> Vec<(String, String)> {
    use upfit_library::{LicenseTerm as T, Section as S};
    let base = used("car-1", "Acme Cruiser", S::Base, credit("Alice", "Base model by Alice (alice.example) — please credit as written", &[T::Free]));
    let mut perm = credit("Carol", "Carol's pushbar", &[T::PermissionRequired]);
    perm.permission_obtained = String::new();
    let mut ok_perm = credit("Bob", "Spotlight: Bob", &[T::PermissionRequired, T::Donation]);
    ok_perm.permission_obtained = "2026-12-01".into();
    ok_perm.permission_note = "Discord DM".into();
    ok_perm.donation_url = "https://ko-fi.com/bob".into();
    let parts = vec![
        used("bar-1", "Legacy lightbar", S::Universal, credit("Bob", "Lightbar by Bob", &[T::Free, T::NoReupload])),
        used("radio-1", "Radio", S::Universal, credit("alice", "Radio by Alice", &[T::Free])),
        used("bar-1", "Legacy lightbar", S::Universal, credit("Bob", "Lightbar by Bob", &[T::Free, T::NoReupload])),
        used("spot-1", "Spotlight", S::Universal, ok_perm),
        used("mystery-1", "Antenna", S::Universal, upfit_library::Credits::default()),
        used("push-1", "Pushbar", S::Vehicle, perm),
        used("cons-1", "Console", S::Universal, credit("Dan", "Console by Dan", &[T::NoFivem])),
    ];
    vec![
        (upfit_library::PROP_BASE.into(), serde_json::to_string(&base).unwrap()),
        (upfit_library::PROP_PARTS.into(), serde_json::to_string(&parts).unwrap()),
        (upfit_meta::template::PROP_AUTHOR.into(), "Kris".into()),
    ]
}

#[test]
fn credits_aggregate_base_first_grouped_by_author() {
    let mut o = PackageOptions::new("unused", "mycar");
    o.title = "Test".into();
    let notes = o.apply_scene_props(&credit_props());
    assert!(notes.iter().any(|n| n.contains("credits:")), "{notes:?}");
    let c = o.library_credits.clone().unwrap();
    let authors: Vec<&str> = c.authors.iter().map(|a| a.author.as_str()).collect();
    assert_eq!(authors, vec!["Alice", "Bob", "Unknown author", "Carol", "Dan"], "base author first, then first appearance");
    assert!(c.authors[0].base);
    assert_eq!(c.authors[0].assets, vec!["Acme Cruiser", "Radio"]);
    assert_eq!(c.authors[1].credit_lines, vec!["Lightbar by Bob", "Spotlight: Bob"], "dedupe, verbatim");
    assert_eq!(c.parts.len(), 6, "same asset inserted twice credited once");
    let w = upfit_export::package::credit_warnings(&o, true);
    assert!(w.iter().any(|x| x.contains("\"Antenna\" has no credit info")), "{w:?}");
    assert!(w.iter().any(|x| x.contains("\"Pushbar\" by Carol requires permission")), "{w:?}");
    assert!(!w.iter().any(|x| x.contains("Spotlight")), "permission recorded: no warning {w:?}");
    assert!(w.iter().any(|x| x.contains("Console is marked no-FiveM")), "{w:?}");
    assert!(!upfit_export::package::credit_warnings(&o, false).iter().any(|x| x.contains("no-FiveM")));
    let txt = upfit_export::package::credits_txt(&o);
    eprintln!("---- CREDITS.txt\n{txt}");
    let pos = |s: &str| txt.find(s).unwrap_or_else(|| panic!("{s:?} missing in\n{txt}"));
    assert!(pos("Alice  [base model]") < pos("\n  Bob\n") && pos("\n  Bob\n") < pos("Carol"));
    assert!(txt.contains("Base model by Alice (alice.example) — please credit as written"), "verbatim");
    assert_eq!(txt.matches("Lightbar by Bob").count(), 1);
    assert!(txt.contains("Permission obtained for Spotlight: 2026-12-01 (Discord DM)"));
    assert!(txt.contains("Terms: Free (credit required); No re-upload; Permission required; Donation link"), "{txt}");
    let md = upfit_export::package::readme_md(&o);
    eprintln!("---- README.md\n{md}");
    assert!(md.contains("### Alice (base model)") && md.contains("> Base model by Alice (alice.example) — please credit as written"));
    assert!(md.find("### Alice").unwrap() < md.find("### Bob").unwrap());
    let fb = upfit_export::package::forum_block(&o);
    eprintln!("---- forum (BBCode)\n{}\n---- forum (plain)\n{}", fb.bbcode, fb.plain);
    assert!(fb.bbcode.starts_with("[b]Credits[/b]\n[list]\n[*][b]Alice[/b] (base model: Acme Cruiser, Radio)"));
    assert!(fb.bbcode.contains("[url=https://ko-fi.com/bob]donate[/url]"));
    assert!(fb.plain.contains("- Bob (Legacy lightbar, Spotlight) - Lightbar by Bob / Spotlight: Bob"));
}

#[test]
fn package_writes_library_credits() {
    let Some(b) = export_copy("credits") else { return };
    let mut o = PackageOptions::new(&b, "mycar");
    o.apply_scene_props(&credit_props());
    let rep = build_package(&o).unwrap();
    for dir in [&rep.lml_dir, &rep.fivem_dir] {
        let txt = std::fs::read_to_string(dir.join("CREDITS.txt")).unwrap();
        assert!(txt.contains("Alice  [base model]") && txt.contains("Lightbar by Bob"), "{txt}");
        let md = std::fs::read_to_string(dir.join("README.md")).unwrap();
        assert!(md.contains("### Bob"));
    }
    assert!(rep.files.iter().any(|f| f.0 == "README.md"));
    for want in ["has no credit info", "requires permission", "no-FiveM"] {
        assert!(rep.warnings.iter().any(|w| w.contains(want)), "{want}: {:?}", rep.warnings);
    }
    assert_eq!(rep.verdict(), "WARNINGS");
    // data files are untouched by credits: same as a build without library props
    let Some(c) = export_copy("credits_plain") else { return };
    let plain = build_package(&PackageOptions::new(&c, "mycar")).unwrap();
    for f in ["vehicles.meta", "handling.meta", "carvariations.meta", "carcols.meta"] {
        assert_eq!(std::fs::read(rep.lml_dir.join("data").join(f)).unwrap(), std::fs::read(plain.lml_dir.join("data").join(f)).unwrap(), "{f}");
    }
    assert!(plain.warnings.iter().all(|w| !w.contains("credits")), "{:?}", plain.warnings);
}
