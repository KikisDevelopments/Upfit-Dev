//! Packed archives (`.rpf`) are checked like the folder they would unpack to. The archives are built here with the
//! writer of `upfit-rpf`; no game file, no key.

use std::path::{Path, PathBuf};

use upfit_rpf::{ArchiveWriter, Content, Existing, Store};
use upfit_verify::{apply_fixes, fix, plan_fixes, verify, verify_with, Control, FixOptions, FixResult, Options, PackKind, Report, Scan, AES_CLOSED};

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn scratch(tag: &str) -> Tmp {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("archives_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Tmp(d)
}

const SETUP: &str = "<SSetupData>\n <deviceName>dlc_rescue</deviceName>\n <datFile>content.xml</datFile>\n <nameHash>rescue</nameHash>\n <contentChangeSetGroups>\n  <Item>\n   <NameHash>GROUP_STARTUP</NameHash>\n   <ContentChangeSets>\n    <Item>rescue_AUTOGEN</Item>\n   </ContentChangeSets>\n  </Item>\n </contentChangeSetGroups>\n <type>EXTRACONTENT_COMPAT_PACK</type>\n <order value=\"9\" />\n</SSetupData>\n";
/// Names a file that is in the archive inside, and one that is nowhere.
fn content() -> String {
    let files = ["data/carcols.meta", "data/carvariations.meta", "%PLATFORM%/vehicles.rpf", "data/gone.meta"];
    let item = |f: &&str| format!("  <Item>\n   <filename>dlc_rescue:/{f}</filename>\n   <fileType>{}</fileType>\n   <disabled value=\"true\" />\n  </Item>\n", if f.ends_with("rpf") { "RPF_FILE" } else if f.contains("carcols") { "CARCOLS_FILE" } else { "VEHICLE_VARIATION_FILE" });
    let on: String = files.iter().map(|f| format!("    <Item>dlc_rescue:/{f}</Item>\n")).collect();
    format!("<CDataFileMgr__ContentsOfDataFileXml>\n <dataFiles>\n{} </dataFiles>\n <contentChangeSets>\n  <Item>\n   <changeSetName>rescue_AUTOGEN</changeSetName>\n   <filesToEnable>\n{on}   </filesToEnable>\n  </Item>\n </contentChangeSets>\n</CDataFileMgr__ContentsOfDataFileXml>\n", files.iter().map(item).collect::<String>())
}
/// The siren id is one of the game's own: a finding that can be repaired in a loose file.
const CARCOLS: &str = "<CVehicleModelInfoVarGlobal>\n <Sirens>\n  <Item>\n   <id value=\"7\" />\n   <name>rescue bar</name>\n   <sequencerBpm value=\"450\" />\n  </Item>\n </Sirens>\n</CVehicleModelInfoVarGlobal>\n";
const VARIATIONS: &str = "<CVehicleModelInfoVariation>\n <variationData>\n  <Item>\n   <modelName>rescue</modelName>\n   <lightSettings value=\"1\" />\n   <sirenSettings value=\"7\" />\n  </Item>\n </variationData>\n</CVehicleModelInfoVariation>\n";
/// A broken tag, in an archive inside the archive.
const HANDLING: &str = "<CHandlingDataMgr>\n <HandlingData>\n  <Item type=\"CHandlingData\">\n   <handlingName>RESCUE</handlingNam>\n  </Item>\n </HandlingData>\n</CHandlingDataMgr>\n";

fn files() -> Vec<(&'static str, Vec<u8>)> {
    let car = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car/poccar.yft")).unwrap();
    vec![
        ("setup2.xml", SETUP.into()),
        ("content.xml", content().into_bytes()),
        ("data/carcols.meta", CARCOLS.into()),
        ("data/carvariations.meta", VARIATIONS.into()),
        ("x64/vehicles.rpf/rescue.yft", car),
        ("x64/vehicles.rpf/more/handling.meta", HANDLING.into()),
        ("x64/data/lang/americandlc.rpf/global.gxt2", b"2TXG".to_vec()),
    ]
}
fn archive(at: &Path, files: &[(&str, Vec<u8>)]) {
    let mut w = ArchiveWriter::new();
    for (p, b) in files {
        w.add(p, Content::Bytes(b.clone()), Store::Auto).unwrap();
    }
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    w.write_to(at, Existing::Replace).unwrap();
}
fn check(p: &Path) -> Report {
    verify(&[p.to_path_buf()], &Options::default()).unwrap()
}
/// Everything but the word that says whether it can be repaired.
fn found(r: &Report) -> Vec<String> {
    r.findings.iter().map(|f| format!("{} {} {}:{}:{} [{}] {} {} {}", f.severity.label(), f.check, f.file, f.line, f.column, f.pack, f.message, f.effect, f.hint)).collect()
}

/// The oracle: the same files loose in folders called `dlc.rpf` and `vehicles.rpf`.
#[test]
fn an_archive_is_checked_like_its_folder() {
    let t = scratch("same");
    archive(&t.0.join("a/rescue/dlc.rpf"), &files());
    for (p, b) in files() {
        let to = t.0.join("b/rescue/dlc.rpf").join(p);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, b).unwrap();
    }
    let (a, b) = (check(&t.0.join("a/rescue")), check(&t.0.join("b/rescue")));
    assert_eq!(found(&a), found(&b));
    let has = |check: &str, file: &str| a.findings.iter().any(|f| f.check == check && f.file == file);
    assert!(has("file.tree_strict", "rescue/dlc.rpf/x64/vehicles.rpf/more/handling.meta") && has("id.siren.game", "rescue/dlc.rpf/data/carcols.meta") && has("dlc.file_absent", "rescue/dlc.rpf/content.xml"), "{:#?}", found(&a));
    assert_eq!(a.findings.iter().filter(|f| f.check == "dlc.file_absent").count(), 1, "vehicles.rpf is there");
    // one pack, no archive in the list of what was not read
    assert_eq!(a.packs.iter().map(|p| (p.name.as_str(), p.kind)).collect::<Vec<_>>(), [("rescue", PackKind::DlcPack)]);
    assert!(a.not_read.iter().all(|n| !n.reason.contains(".rpf")), "{:?}", a.not_read);
    assert!(a.notes.iter().all(|n| !n.contains("not read")), "{:?}", a.notes);
    // the archive by itself: links are judged, as in a folder
    let alone = check(&t.0.join("a/rescue/dlc.rpf"));
    assert_eq!(found(&alone), found(&a));
}

#[test]
fn nothing_in_an_archive_is_repaired() {
    let t = scratch("fix");
    let at = t.0.join("rescue/dlc.rpf");
    archive(&at, &files());
    let before = std::fs::read(&at).unwrap();
    let r = check(&at);
    assert!(r.findings.iter().all(|f| !f.fixable) && r.notes.iter().any(|n| n.contains("does not repair files inside a packed archive")), "{:?}", r.notes);
    let (_, done) = fix(std::slice::from_ref(&t.0), &Options::default(), &FixOptions::default()).unwrap();
    assert!(done.written.is_empty() && done.changes.is_empty());

    // a loose carcols.meta whose car lies in an archive of the same pack: a new id would part them
    let loose = t.0.join("mixed");
    std::fs::create_dir_all(loose.join("data")).unwrap();
    std::fs::write(loose.join("data/carcols.meta"), CARCOLS).unwrap();
    archive(&loose.join("vehicles.rpf"), &[("carvariations.meta", VARIATIONS.into())]);
    let (r, plan) = plan_fixes(&Scan::from_paths(std::slice::from_ref(&loose)).unwrap(), &Options::default());
    assert!(r.findings.iter().any(|f| f.check == "id.siren.game" && f.fixable));
    assert!(plan.files.is_empty() && plan.refused.iter().any(|x| x.contains("inside a packed archive")), "{:?} {:?}", plan.changes, plan.refused);
    apply_fixes(&plan, &FixOptions::default(), &mut FixResult::default()).unwrap();
    assert_eq!(std::fs::read_to_string(loose.join("data/carcols.meta")).unwrap(), CARCOLS);
    assert_eq!(std::fs::read(&at).unwrap(), before);
}

#[test]
fn an_archive_that_stays_closed_is_listed_with_the_reason() {
    let t = scratch("closed");
    let at = t.0.join("p/dlc.rpf");
    archive(&at, &files());
    let open = std::fs::read(&at).unwrap();
    let mark = |m: u32| {
        let mut b = open.clone();
        b[12..16].copy_from_slice(&m.to_le_bytes());
        b
    };
    for (bytes, why) in [(mark(0x0FFF_FFF9), AES_CLOSED), (mark(0x0FEF_FFFF), "(NG): not read"), (b"RPF7".to_vec(), "damaged, or no GTA V archives"), (open[..100].to_vec(), "damaged")] {
        std::fs::write(&at, bytes).unwrap();
        let r = check(&t.0.join("p"));
        assert!(r.findings.is_empty() && r.not_read.len() == 1, "{why}: {:?} {:?}", found(&r), r.not_read);
        assert!(r.not_read[0].reason.contains(why) && r.not_read[0].reason.starts_with("packed archives (.rpf)") && r.not_read[0].examples == ["p/dlc.rpf"], "{:?}", r.not_read);
        assert!(r.notes.iter().any(|n| n.contains("may be inside them")));
    }
    // an encrypted archive inside an open one: the rest is read
    let mut v = files();
    v.push(("x64/data/lang/germandlc.rpf", mark(0x0FEF_FFFF)));
    archive(&at, &v);
    let r = check(&t.0.join("p"));
    assert!(r.findings.len() >= 3);
    assert_eq!(r.not_read.iter().find(|n| n.reason.contains("NG")).map(|n| n.examples.clone()), Some(vec!["p/dlc.rpf/x64/data/lang/germandlc.rpf".to_string()]));
}

/// An open copy of `update.rpf` in a `mods` folder holds the game's own ids: they are not clashes.
#[test]
fn copies_of_the_games_archives_are_left_out_of_a_folder() {
    let t = scratch("own");
    let own = ["mods/update/update.rpf", "mods/x64a.rpf", "mods/update/x64/dlcpacks/mpheist/dlc.rpf"];
    for p in own.iter().chain(&["mods/update/x64/dlcpacks/rescue/dlc.rpf"]) {
        archive(&t.0.join("gta").join(p), &files());
    }
    let r = check(&t.0.join("gta"));
    assert!(!r.findings.is_empty() && r.findings.iter().all(|f| f.file.starts_with("gta/mods/update/x64/dlcpacks/rescue/dlc.rpf/")), "{:#?}", found(&r));
    assert_eq!(r.not_read.iter().find(|n| n.reason.contains("of the game itself")).map(|n| n.count), Some(3));
    // given by itself it is read
    assert!(!check(&t.0.join("gta").join(own[0])).findings.is_empty());
}

#[test]
fn a_cancelled_run_stops_at_an_archive() {
    let t = scratch("cancel");
    let at = t.0.join("dlc.rpf");
    archive(&at, &files());
    let ctl = Control::default();
    ctl.cancel();
    assert!(verify_with(&[at], &Options::default(), &ctl).unwrap().is_none());
}
