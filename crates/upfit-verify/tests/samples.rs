//! The public packs (known faults) and the add-ons' own files (known good).
//! Both are local reference files, never committed; without them the tests say SKIP.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::raw;
use upfit_verify::{verify, verify_scan, Finding, Options, Platform, Report, Scan, Severity};

fn of<'a>(r: &'a Report, id: &str) -> Vec<&'a Finding> {
    r.findings.iter().filter(|f| f.check == id).collect()
}

#[test]
fn the_public_packs_show_their_known_faults() {
    let Some(p) = raw("verify106/packs") else { return };
    let run = |n: &str, platform| verify(&[p.join(n)], &Options { platform, ..Default::default() }).unwrap();
    let (police, addon, free) = (run("Cars-Police", None), run("FiveM-AddOnCars", None), run("free-modpack", None));

    // two files a strict parser refuses: one with a damaged tree, one with a left-over tag at the end
    let t = of(&addon, "file.tree_loose");
    assert!(t.len() == 1 && t[0].file.ends_with("FerrariLaFerrari/data/carcols.meta") && t[0].line == 1005);
    let t = of(&free, "file.not_strict");
    assert!(t.len() == 1 && t[0].file.ends_with("pdmod/handling.meta") && t[0].line == 74);
    // two flags nobody uses
    let flags: Vec<_> = of(&police, "meta.flag").iter().map(|f| f.message.clone()).collect();
    assert!(flags.len() == 2 && flags[0].contains("FLAG_HAS_LIVERIES") && flags[1].contains("FLAG_IS_LAW_ENFORCEMENT"), "{flags:?}");
    // the kit that is missing; the missing handling came from dropping pdmod's file whole
    assert!(of(&addon, "link.kit").len() == 1 && of(&addon, "link.kit")[0].message.contains("938_laferrari_modkit"));
    assert!([&police, &addon, &free].iter().all(|r| of(r, "link.handling").is_empty()));
    // 16 kit ids above 1023, one of them too high for FiveM too
    let high: usize = ["Cars-Police", "FiveM-AddOnCars", "free-modpack"].iter().map(|n| of(&run(n, Some(Platform::Sp)), "id.kit.range_sp").len()).sum();
    assert_eq!(high, 16);
    let e: Vec<_> = [&police, &addon, &free].iter().flat_map(|r| &r.findings).filter(|f| f.severity == Severity::Error).collect();
    assert!(e.len() == 1 && e[0].check == "id.kit.range_fivem" && e[0].message.contains("808080"), "{e:#?}");
}

/// A copy of one sample in memory, under the name the plugin wants.
fn one(name: &str, text: &str) -> Report {
    let mut s = Scan::default();
    s.add(name, text.as_bytes().to_vec());
    verify_scan(&s, &Options::default())
}
fn read(p: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(p).unwrap()).into_owned()
}
fn loud(r: &Report) -> Vec<&Finding> {
    r.findings.iter().filter(|f| f.severity > Severity::Info).collect()
}

#[test]
fn the_add_ons_own_files_pass() {
    let Some(a) = raw("addons") else { return };
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut dirs: Vec<PathBuf> = ["backup/installed", "backup/ultimate-backup/shipped", "backup/policing-redefined/shipped", "dls", "els/samples", "_repos/DLS", "_repos/luxart-vehicle-control"].iter().map(|d| a.join(d)).collect();
    dirs.extend(raw("verify106/sources/DLSv2"));
    for d in dirs {
        let r = verify(&[d.clone()], &Options::default()).unwrap();
        assert!(loud(&r).is_empty(), "{}: {:#?}", d.display(), loud(&r));
        assert!(!r.checked.is_empty(), "{}", d.display());
        r.checked.iter().for_each(|f| *kinds.entry(format!("{:?}", f.kind)).or_default() += 1);
    }
    let ulc = one("r/ulc.lua", &read(&a.join("ulc/samples/example.ulc.lua")));
    assert!(loud(&ulc).is_empty() && ulc.checked.len() == 1, "{:#?}", ulc.findings);
    println!("{kinds:?}");
}

/// Real files with one thing broken: the right check must notice.
#[test]
fn damaged_copies_are_noticed() {
    let Some(a) = raw("addons") else { return };
    let lspdfr = |file: &str, from: &str, to: &str| {
        let mut s = Scan::default();
        for e in std::fs::read_dir(a.join("backup/installed")).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let mut t = read(&e.path());
            if n == file {
                assert!(t.contains(from), "{file}: {from}");
                t = t.replacen(from, to, 1);
            }
            s.add(&format!("g/lspdfr/data/{n}"), t.into_bytes());
        }
        verify_scan(&s, &Options::default())
    };
    let has = |r: &Report, id: &str| assert!(r.findings.iter().any(|f| f.check == id), "{id}: {:#?}", r.findings);
    let cases = [("agency.xml", ">police2<", ">polcie2<", "lspdfr.model"), ("agency.xml", "outfit=\"lspd_cop.m_base\"", "outfit=\"lspd_cop.m_bas\"", "lspdfr.links"), ("backup.xml", "<Agency>lssd<", "<Agency>lsd<", "lspdfr.links"), ("inventory.xml", "WEAPON_COMBATPISTOL", "WEAPON_COMBATPISTL", "lspdfr.links"), ("duty_selection.xml", "agencyRef=\"lspd\"", "agencyRef=\"lpsd\"", "lspdfr.links"), ("regions.xml", "</Zones>", "</Zone>", "file.tree_loose")];
    for (f, from, to, id) in cases {
        has(&lspdfr(f, from, to), id);
    }

    let edit = |file: &str, name: &str, from: &str, to: &str, id: &str| {
        let t = read(&a.join(file));
        assert!(t.contains(from), "{file}: {from}");
        has(&one(name, &t.replacen(from, to, 1)), id);
    };
    let ub = "backup/ultimate-backup/shipped/UltimateBackup/Plugins/LSPDFR/UltimateBackup/";
    edit(&format!("{ub}DefaultRegions.xml"), "p/ub.xml", "</Vehicles>", "", "ub.file");
    edit(&format!("{ub}CustomRegions.xml"), "p/ub.xml", "<Zone>CANNY</Zone>", "<Zone>AIRP</Zone>", "ub.file");
    edit(&format!("{ub}SpecialUnits.xml"), "p/ub.xml", "code2=", "code_2=", "backup.attr");
    let pr = "backup/policing-redefined/shipped/PolicingRedefined V1.0.0.5/! GTAV MAIN DIRECTORY/plugins/LSPDFR/PolicingRedefined/";
    edit(&format!("{pr}Backup/DefaultRegions.xml"), "p/pr.xml", ">WEAPON_CARBINERIFLE<", "><", "pr.weapon");
    edit(&format!("{pr}Loadouts.xml"), "p/pr.xml", "WEAPON_PISTOL", "WEAPON_PISTL", "pr.weapon");
    edit("dls/samples/police.xml", "p/plugins/DLS/police.xml", "</StageSettings>", "", "dls.file");
    edit("els/samples/POLICE.xml", "r/vcf/POLICE.xml", "</EOVERRIDE>", "", "els.file");
    edit("ulc/samples/example.ulc.lua", "r/ulc.lua", "useTime = false,", "useTime = false", "ulc.config");
    edit("ulc/samples/example.ulc.lua", "r/ulc.lua", "parkConfig", "parkConfg", "ulc.config");
    edit("_repos/luxart-vehicle-control/SIRENS.lua", "r/lvc/SIRENS.lua", "['DEFAULT']", "['DEFALT']", "lvc.key");
}
