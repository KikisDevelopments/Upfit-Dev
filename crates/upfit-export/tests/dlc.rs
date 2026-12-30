//! The add-on pack made of a finished package, read back with the importer.

use std::path::{Path, PathBuf};

use upfit_export::dlc::{build, content_xml, setup2_xml, target, Existing, LANGUAGES};
use upfit_export::names::DisplayNames;
use upfit_import::pack::{import_from_pack, Pack};
use upfit_import::{ImportOptions, Progress};
use upfit_rage::common::joaat;

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("dlc_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A package folder with the box car in it.
fn package(t: &Tmp) -> PathBuf {
    let lml = t.0.join("lml/poccar");
    std::fs::create_dir_all(lml.join("stream")).unwrap();
    std::fs::create_dir_all(lml.join("data")).unwrap();
    let car = Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car");
    for f in ["poccar.yft", "poccar_hi.yft"] {
        std::fs::copy(car.join(f), lml.join("stream").join(f)).unwrap();
    }
    std::fs::copy(car.join("poccar.yft"), lml.join("stream/part.yft")).unwrap();
    let vehicles = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CVehicleModelInfo__InitDataList><InitDatas><Item><modelName>poccar</modelName><txdName>poccar</txdName><handlingId>POCCAR</handlingId></Item></InitDatas></CVehicleModelInfo__InitDataList>";
    for (f, text) in [("vehicles.meta", vehicles), ("carcols.meta", "<CVehicleModelInfoVarGlobal/>"), ("extra.meta", "<x/>")] {
        std::fs::write(lml.join("data").join(f), text).unwrap();
    }
    for f in ["install.xml", "README.md", "CREDITS.txt", ".upfit_package.json", "from_addon.lua"] {
        std::fs::write(lml.join(f), "x").unwrap();
    }
    lml
}

#[test]
fn a_package_becomes_a_pack() {
    let t = Tmp::new("build");
    let lml = package(&t);
    let done = build(&lml, &t.0, "poccar", &["part.yft".into()], None, Existing::Refuse).unwrap();
    assert_eq!(done.path, t.0.join("dlc/poccar/dlcpacks/poccar/dlc.rpf"));
    let a = upfit_rpf::Archive::open(&done.path).unwrap();
    let mut files: Vec<&str> = a.entries().iter().filter(|e| e.is_file()).map(|e| e.path.as_str()).collect();
    files.sort();
    assert_eq!(
        files,
        [
            "content.xml",
            "data/carcols.meta",
            "data/vehicles.meta",
            "setup2.xml",
            "x64/vehiclemods/poccar_mods.rpf",
            "x64/vehiclemods/poccar_mods.rpf/part.yft",
            "x64/vehicles.rpf",
            "x64/vehicles.rpf/poccar.yft",
            "x64/vehicles.rpf/poccar_hi.yft"
        ]
    );
    let text = |p: &str| String::from_utf8(a.read(a.find(p).unwrap()).unwrap()).unwrap();
    let content = text("content.xml");
    // every file that is listed is in the pack, and every one is switched on
    let names = |tag: &str| content.split(&format!("<{tag}>dlc_poccar:/")).skip(1).map(|s| s.split('<').next().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names("filename"), ["data/vehicles.meta", "data/carcols.meta", "%PLATFORM%/vehicles.rpf", "%PLATFORM%/vehiclemods/poccar_mods.rpf"]);
    assert_eq!(names("filename"), names("Item"));
    for n in names("filename") {
        assert!(a.find(&n.replace("%PLATFORM%", "x64")).is_some(), "{n}");
    }
    assert!(content.contains("<changeSetName>poccar_AUTOGEN</changeSetName>") && text("setup2.xml").contains("<Item>poccar_AUTOGEN</Item>"));
    assert_eq!(a.read(a.find("x64/vehicles.rpf/poccar.yft").unwrap()).unwrap(), std::fs::read(lml.join("stream/poccar.yft")).unwrap());
    let notes = done.notes.join("\n");
    assert!(notes.contains("data/extra.meta is not in the pack") && notes.contains("from_addon.lua") && notes.contains("no display name"), "{notes}");
    let readme = std::fs::read_to_string(t.0.join("dlc/poccar/README.md")).unwrap();
    assert!(readme.contains("Tried in story mode on one PC: the packs loaded and the cars spawned.") && readme.contains("<Item>dlcpacks:/poccar/</Item>"));

    // and it opens again; the part of the mod kit is not a car
    let pack = Pack::open(&done.path, None, &Progress::none()).unwrap().unwrap();
    assert_eq!(pack.cars().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["poccar"]);
    assert!(import_from_pack(&pack, pack.car("poccar").unwrap(), &[], &ImportOptions::default(), &Progress::none()).is_ok());
}

fn entries(a: &upfit_rpf::Archive) -> Vec<(String, Vec<u8>)> {
    a.entries().iter().filter(|e| e.is_file() && !e.path.ends_with(".rpf")).map(|e| (e.path.clone(), a.read(e).unwrap())).collect()
}

/// The texts are where the game's own packs have them, for every language, under the keys of vehicles.meta.
#[test]
fn a_pack_carries_the_names() {
    let t = Tmp::new("names");
    let lml = package(&t);
    let names = |d: &str, m: &str| DisplayNames { display: d.into(), make: m.into() };
    let meta = std::fs::read_to_string(lml.join("data/vehicles.meta")).unwrap();
    std::fs::write(lml.join("data/vehicles.meta"), meta.replace("</txdName>", "</txdName><gameName>POCCAR</gameName><vehicleMakeName>ACME</vehicleMakeName>")).unwrap();
    let make = |n: Option<&DisplayNames>| {
        let done = build(&lml, &t.0, "poccar", &[], n, Existing::Replace).unwrap();
        (upfit_rpf::Archive::open(&done.path).unwrap(), std::fs::read(&done.path).unwrap(), done.notes.join("\n"))
    };
    let (plain, plain_bytes, _) = make(None);
    let (a, _, notes) = make(Some(&names("Cruiser Utility", "Acme Motors")));
    let have = entries(&a);
    let langs: Vec<&(String, Vec<u8>)> = have.iter().filter(|f| f.0.ends_with("dlc.rpf/global.gxt2")).collect();
    assert_eq!(langs.len(), 13);
    for l in LANGUAGES {
        let (_, bytes) = langs.iter().find(|f| f.0 == format!("x64/data/lang/{l}dlc.rpf/global.gxt2")).unwrap_or_else(|| panic!("{l}"));
        let mut got = upfit_export::gxt2::read(bytes).unwrap();
        got.sort_by(|a, b| b.1.cmp(&a.1));
        assert_eq!(got, [(joaat("poccar"), "Cruiser Utility".to_string()), (joaat("acme"), "Acme Motors".to_string())]);
    }
    let text = |p: &str| String::from_utf8(a.read(a.find(p).unwrap()).unwrap()).unwrap();
    assert!(text("data/dlctext.meta").contains("<hasGlobalTextFile value=\"true\" />"));
    let content = text("content.xml");
    assert!(content.contains("<filename>dlc_poccar:/data/dlctext.meta</filename>\n      <fileType>TEXTFILE_METAFILE</fileType>"), "{content}");
    assert!(content.contains("<Item>dlc_poccar:/data/dlctext.meta</Item>") && !content.contains("lang"), "{content}");
    assert!(notes.contains("POCCAR is shown as \"Cruiser Utility\", ACME is shown as \"Acme Motors\"") && !notes.contains("no display name"), "{notes}");
    // every other file is the one of the pack without names
    let same = |f: &(String, Vec<u8>)| f.0 != "content.xml" && f.0 != "data/dlctext.meta" && !f.0.contains("/lang/");
    assert_eq!(have.iter().filter(|f| same(f)).collect::<Vec<_>>(), entries(&plain).iter().filter(|f| f.0 != "content.xml").collect::<Vec<_>>());

    // nothing to write: the make is one of the game's own
    std::fs::write(lml.join("data/vehicles.meta"), meta.replace("</txdName>", "</txdName><gameName>POCCAR</gameName><vehicleMakeName>ACME</vehicleMakeName>").replace("ACME", "VAPID")).unwrap();
    let (_, without, _) = make(None);
    let (_, with, notes) = make(Some(&names("", "Vapid")));
    assert!(without == with && notes.contains("no display name"), "{notes}");
    assert_ne!(plain_bytes, without, "the two keys differ");
}

/// Without names the archive is byte for byte what Beta 3 built: these files and nothing else.
#[test]
fn a_pack_without_names_has_nothing_extra() {
    let t = Tmp::new("same");
    let lml = package(&t);
    let list = [("data/vehicles.meta".into(), "VEHICLE_METADATA_FILE"), ("data/carcols.meta".into(), "CARCOLS_FILE"), ("x64/vehicles.rpf".into(), "RPF_FILE")];
    let mut w = upfit_rpf::ArchiveWriter::new();
    let mut add = |p: &str, c| w.add(p, c, upfit_rpf::Store::Auto).unwrap();
    for (to, from) in [("data/vehicles.meta", "data/vehicles.meta"), ("data/carcols.meta", "data/carcols.meta"), ("x64/vehicles.rpf/part.yft", "stream/part.yft"), ("x64/vehicles.rpf/poccar.yft", "stream/poccar.yft"), ("x64/vehicles.rpf/poccar_hi.yft", "stream/poccar_hi.yft")] {
        add(to, upfit_rpf::Content::File(lml.join(from)));
    }
    add("content.xml", upfit_rpf::Content::Bytes(content_xml("poccar", &list).into_bytes()));
    add("setup2.xml", upfit_rpf::Content::Bytes(setup2_xml("poccar").into_bytes()));
    w.write_to(t.0.join("want.rpf"), Existing::Refuse).unwrap();
    let done = build(&lml, &t.0, "poccar", &[], None, Existing::Refuse).unwrap();
    assert!(std::fs::read(done.path).unwrap() == std::fs::read(t.0.join("want.rpf")).unwrap());
}

#[test]
fn a_pack_is_replaced_only_when_told() {
    let t = Tmp::new("replace");
    let lml = package(&t);
    let at = target(&t.0, "poccar").unwrap();
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, "somebody's pack").unwrap();
    assert!(build(&lml, &t.0, "poccar", &[], None, Existing::Refuse).is_err());
    assert_eq!(std::fs::read(&at).unwrap(), b"somebody's pack");
    // a file that cannot be packed: the old one stays, also with the permission
    std::fs::write(lml.join("stream/bad.yft"), "no model").unwrap();
    assert!(build(&lml, &t.0, "poccar", &[], None, Existing::Replace).is_err());
    assert_eq!(std::fs::read(&at).unwrap(), b"somebody's pack");
    std::fs::remove_file(lml.join("stream/bad.yft")).unwrap();
    build(&lml, &t.0, "poccar", &[], None, Existing::Replace).unwrap();
    assert!(upfit_rpf::Archive::open(&at).is_ok());
    for bad in ["", "../x", "My Car", "con"] {
        assert!(target(&t.0, bad).is_err(), "{bad}");
    }
}

/// Both lists are XML, also for a pack without files.
#[test]
fn the_two_lists_are_xml() {
    for s in [setup2_xml("a_b"), content_xml("a_b", &[("data/vehicles.meta".into(), "VEHICLE_METADATA_FILE")]), content_xml("a_b", &[])] {
        upfit_meta::xml::Document::parse(&s).unwrap_or_else(|e| panic!("{e:?}\n{s}"));
    }
}
