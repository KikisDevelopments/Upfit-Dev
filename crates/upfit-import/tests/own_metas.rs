//! A car's own .meta files travel with it: found beside the model, cut down to this car, renamed with
//! the model, and never replaced by the stock police car's without a word.

use std::path::{Path, PathBuf};

use upfit_export::own_metas::{read, PROP_CARCOLS};
use upfit_export::package::{build_package, data_texts, PackageOptions};
use upfit_import::{import_to_scene, ImportReport};
use upfit_meta::handling::HandlingMeta;
use upfit_meta::template;
use upfit_meta::vehicles::VehiclesMeta;
use upfit_scene::Scene;

struct Dir(PathBuf);
impl Dir {
    fn new(tag: &str) -> Dir {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("own_metas_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn put(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let p = self.0.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }
    /// The box car under the name `rel`.
    fn car(&self, rel: &str) -> PathBuf {
        self.put(rel, std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car/poccar.yft")).unwrap())
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Hand-made metas of the car `name`: mass 1800, siren 200 at 777 bpm, with a second car `other`.
fn metas(name: &str) -> [(&'static str, String); 4] {
    let set = template::police_set(name, 200);
    let v = set["vehicles.meta"].replacen("</InitDatas>", "  <Item><modelName>other</modelName><txdName>other</txdName><handlingId>OTHER</handlingId></Item>\n  </InitDatas>", 1);
    let mut h = HandlingMeta::parse(&set["handling.meta"]).unwrap();
    assert!(h.set(0, "fMass", "1800.000000"));
    let h = h.to_string().replacen("</HandlingData>", "  <Item type=\"CHandlingData\"><handlingName>OTHER</handlingName><fMass value=\"1.0\" /></Item>\n  </HandlingData>", 1);
    let c = template::carcols_fallback(name, 200);
    let a = c.find("<sequencerBpm value=\"").unwrap() + 21;
    let b = a + c[a..].find('"').unwrap();
    let c = format!("{}777{}", &c[..a], &c[b..]);
    [("vehicles.meta", v), ("handling.meta", h), ("carvariations.meta", set["carvariations.meta"].clone()), ("carcols.meta", c)]
}

fn open(paths: &[PathBuf]) -> (Scene, ImportReport) {
    import_to_scene(paths, &Default::default()).unwrap()
}

fn texts(s: &Scene, name: &str) -> Vec<(String, String, bool)> {
    let mut o = PackageOptions::new("unused", name);
    o.apply_scene_props(&s.props);
    data_texts(&o)
}

fn get<'a>(t: &'a [(String, String, bool)], f: &str) -> &'a str {
    &t.iter().find(|x| x.0 == f).unwrap().1
}

fn assert_own(s: &Scene, name: &str, up: &str) {
    let t = texts(s, name);
    assert!(t.iter().all(|x| !x.2), "no stock file: {:?}", t.iter().map(|x| (&x.0, x.2)).collect::<Vec<_>>());
    let h = HandlingMeta::parse(get(&t, "handling.meta")).unwrap();
    assert_eq!((h.names(), h.get(0, "fMass").unwrap().parse::<f32>().unwrap()), (vec![up.to_string()], 1800.0));
    let v = VehiclesMeta::parse(get(&t, "vehicles.meta")).unwrap();
    assert_eq!((v.model_names(), v.get(0, "handlingId").unwrap(), v.get(0, "txdName").unwrap()), (vec![name.to_string()], up.to_string(), name.to_string()));
    assert!(get(&t, "carvariations.meta").contains(&format!("<modelName>{name}</modelName>")));
    let c = get(&t, "carcols.meta");
    assert!(c.contains("<id value=\"200\" />") && c.contains("<sequencerBpm value=\"777\""), "{c}");
    let (e, w) = upfit_export::package::check_texts(name, &t);
    assert!(e.is_empty() && w.is_empty(), "{e:?} {w:?}");
}

#[test]
fn metas_in_the_usual_places_are_kept_and_renamed() {
    for (tag, yft, data) in [("beside", "a.yft", ""), ("data", "a.yft", "data/"), ("lml", "pack/stream/a.yft", "pack/data/"), ("fivem", "res/stream/a/a.yft", "res/data/a/"), ("root", "res/stream/a.yft", "res/")] {
        let d = Dir::new(tag);
        let y = d.car(yft);
        for (f, t) in metas("a") {
            d.put(&format!("{data}{f}"), t);
        }
        let (s, rep) = open(&[y]);
        assert!(rep.notes.iter().any(|n| n.contains("the car's own values are kept, from ") && n.contains(": vehicles.meta, handling.meta, carvariations.meta, carcols.meta")), "{tag}: {:?}", rep.notes);
        assert!(!rep.warnings.iter().any(|w| w.starts_with("meta files")), "{tag}: {:?}", rep.warnings);
        assert_own(&s, "a", "A");
        assert_own(&s, "newname", "NEWNAME");
    }
}

#[test]
fn unchanged_values_keep_their_text() {
    let d = Dir::new("bytes");
    let y = d.car("a.yft");
    let set = template::police_set("a", 200);
    for (f, t) in &set {
        d.put(f, t);
    }
    let own = template::carcols_fallback("a", 200);
    d.put("carcols.meta", &own);
    let (s, _) = open(&[y]);
    let t = texts(&s, "a");
    for (f, text) in set.iter().map(|(f, t)| (f.as_str(), t.as_str())).chain([("carcols.meta", own.as_str())]) {
        assert_eq!(get(&t, f), text, "{f}");
    }
}

#[test]
fn without_metas_the_output_says_so() {
    let d = Dir::new("none");
    let (s, rep) = open(&[d.car("a.yft")]);
    assert!(rep.notes.iter().any(|n| n.contains("the car has no own vehicles.meta, handling.meta, carvariations.meta, carcols.meta, so a package uses the values of the game's stock police car")), "{:?}", rep.notes);
    assert!(s.props.iter().all(|(k, _)| !k.starts_with("upfit.meta") && !k.starts_with("upfit.carcols")), "{:?}", s.props);
    // one own file: the others are named
    d.put("handling.meta", &metas("a")[1].1);
    let (s, rep) = open(&[d.0.join("a.yft")]);
    assert!(rep.notes.iter().any(|n| n.contains(&format!("kept, from {}: handling.meta; for vehicles.meta, carvariations.meta, carcols.meta a package uses the game's stock police car", upfit_export::shown_path(&d.0)))), "{:?}", rep.notes);
    for (name, up) in [("a", "A"), ("b", "B")] {
        let t = texts(&s, name);
        assert_eq!(t.iter().filter(|x| x.2).count(), 3);
        let h = HandlingMeta::parse(get(&t, "handling.meta")).unwrap();
        assert_eq!(h.names(), [up], "the stock vehicles.meta finds it");
        assert_eq!(h.get(0, "fMass").unwrap().parse::<f32>().unwrap(), 1800.0);
    }
}

#[test]
fn what_cannot_be_used_is_said() {
    let d = Dir::new("bad");
    let y = d.car("a.yft");
    // another car's file, and a damaged one
    d.put("vehicles.meta", &metas("b")[0].1);
    d.put("handling.meta", "<CHandlingDataMgr><HandlingData>");
    let (_, rep) = open(&[y.clone()]);
    let has = |s: &str| rep.warnings.iter().any(|w| w.contains(s));
    assert!(has("has no entry for a, so nothing was taken from it (it has: b, other)"), "{:?}", rep.warnings);
    assert!(has("handling.meta cannot be read") && has("NOT in the project"), "{:?}", rep.warnings);
    // named by the user: an error instead
    assert!(read(&y, "a", &[d.0.join("handling.meta")]).is_err());
    assert!(read(&y, "a", &[d.0.join("vehicles.meta")]).unwrap_err().contains("no entry for a"));
    assert!(read(&y, "a", &[d.0.join("nothing")]).unwrap_err().contains("not found"));
}

#[test]
fn named_files_win_over_the_folder() {
    let d = Dir::new("given");
    let y = d.car("a.yft");
    for (f, t) in template::police_set("a", 113) {
        d.put(&f, t);
    }
    for (f, t) in metas("a") {
        d.put(&format!("mine/{f}"), t);
    }
    let (s, _) = open(&[y, d.0.join("mine")]);
    assert_own(&s, "a", "A");
}

/// Own carvariations with a siren setting of the game: no stock copy lands on that id.
#[test]
fn a_game_siren_id_is_left_to_the_game() {
    let d = Dir::new("gameid");
    let y = d.car("a.yft");
    d.put("carvariations.meta", &template::police_set("a", 1)["carvariations.meta"]);
    let (s, rep) = open(&[y.clone()]);
    assert!(!rep.warnings.iter().any(|w| w.starts_with("meta files")), "{:?}", rep.warnings);
    let c = get(&texts(&s, "a"), "carcols.meta").to_string();
    assert!(!c.contains("<id value"), "{c}");
    // an id of its own without the file that has it: said
    d.put("carvariations.meta", &template::police_set("a", 200)["carvariations.meta"]);
    let (_, rep) = open(&[y]);
    assert!(rep.warnings.iter().any(|w| w.contains("uses siren setting 200, but no carcols.meta")), "{:?}", rep.warnings);
}

/// A setting changed in the lighting editor replaces the car's own; the rest of the file stays.
#[test]
fn the_lighting_editor_still_wins() {
    let d = Dir::new("edit");
    let y = d.car("a.yft");
    for (f, t) in metas("a") {
        d.put(f, t.replace("<CVehicleModelInfoVarGlobal>", "<CVehicleModelInfoVarGlobal>\n  <!-- mine -->"));
    }
    let (mut s, _) = open(&[y]);
    assert!(s.prop(PROP_CARCOLS).is_some());
    let p = s.props.iter_mut().find(|(k, _)| k == "upfit.carcols.sirens").unwrap();
    let mut st: upfit_meta::carcols::SirenSetting = serde_json::from_str(&p.1).unwrap();
    st.sequencer_bpm = 555;
    st.id = 201;
    p.1 = serde_json::to_string(&st).unwrap();
    let t = texts(&s, "a");
    let c = get(&t, "carcols.meta");
    assert!(c.contains("<!-- mine -->") && c.contains("<id value=\"201\" />") && !c.contains("<id value=\"200\" />") && c.contains("555"), "{c}");
    assert!(get(&t, "carvariations.meta").contains("<sirenSettings value=\"201\" />"));
}

/// Mod kits of the car are kept as entries; their part models are not imported, which is said.
#[test]
fn mod_kits_are_kept_and_their_missing_parts_named() {
    let kit = "<Kits>\n    <Item>\n      <kitName>901_a_modkit</kitName>\n      <id value=\"901\" />\n      <kitType>MKT_STANDARD</kitType>\n      <visibleMods>\n        <Item>\n          <modelName>a_lbar1</modelName>\n          <modShopLabel>A_LBAR1</modShopLabel>\n          <linkedModels />\n          <turnOffBones />\n          <type>VMT_ROOF</type>\n          <bone>chassis</bone>\n          <collisionBone>chassis</collisionBone>\n          <cameraPos>VMCP_DEFAULT</cameraPos>\n          <audioApply value=\"1.000000\" />\n          <weight value=\"20\" />\n          <turnOffExtra value=\"false\" />\n          <disableBonnetCamera value=\"false\" />\n          <allowBonnetSlide value=\"true\" />\n        </Item>\n      </visibleMods>\n      <linkMods />\n      <statMods />\n      <slotNames />\n      <liveryNames />\n    </Item>\n  </Kits>\n";
    let d = Dir::new("kits");
    let y = d.car("a.yft");
    for (f, t) in metas("a") {
        let t = t.replace("<CVehicleModelInfoVarGlobal>", &format!("<CVehicleModelInfoVarGlobal>\n  {kit}")).replace("0_default_modkit", "901_a_modkit");
        d.put(f, t);
    }
    let (s, rep) = open(&[y]);
    assert!(rep.warnings.iter().any(|w| w.contains("1 mod kit(s) with 1 part model(s) (a_lbar1)")), "{:?}", rep.warnings);
    let t = texts(&s, "b");
    let c = get(&t, "carcols.meta");
    assert_eq!((c.matches("<kitName>901_a_modkit</kitName>").count(), c.matches("<id value=\"200\" />").count()), (1, 1), "{c}");
    assert!(get(&t, "carvariations.meta").contains("<Item>901_a_modkit</Item>"));
    // the model still exports, and the package names the part that is not there
    let x = upfit_export::export_vehicle(&s, &upfit_export::ExportOptions { name: "b".into(), ..Default::default() }).unwrap();
    let out = d.0.join("out");
    std::fs::create_dir_all(&out).unwrap();
    x.files.iter().for_each(|(n, b)| std::fs::write(out.join(n), b).unwrap());
    let mut o = PackageOptions::new(&out, "b");
    o.any_stream = true;
    o.apply_scene_props(&s.props);
    let r = build_package(&o).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("a_lbar1.yft is not in the export folder")), "{:?}", r.warnings);
}

/// More lights than the game reads by itself: the car was made for the limit adjuster.
#[test]
fn more_than_twenty_sirens_set_the_limit() {
    // above every known limit: the largest one, all rows kept, and said
    for (rows, want) in [(20, None), (21, Some("32")), (32, Some("32")), (33, Some("32")), (64, Some("32"))] {
        let d = Dir::new(&format!("rows{rows}"));
        let y = d.car("a.yft");
        let mut st = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|s| s.id == 13).unwrap();
        st.id = 200;
        st.sirens = vec![st.sirens[0].clone(); rows];
        let ids = upfit_meta::carcols::PackageIds { siren: 200, light: 1 };
        d.put("carcols.meta", upfit_meta::carcols::package_carcols(Some(&st), None, ids, None));
        d.put("carvariations.meta", &template::police_set("a", 200)["carvariations.meta"]);
        let (s, rep) = open(&[y]);
        assert_eq!(s.prop("upfit.siren_limit"), want, "{rows} rows");
        assert_eq!(rep.warnings.iter().any(|w| w.contains(&format!("has {rows} lights; Upfit handles 32. All of them are kept"))), rows > 32, "{:?}", rep.warnings);
        let t = texts(&s, "a");
        assert_eq!(upfit_meta::carcols::CarcolsFile::parse(get(&t, "carcols.meta")).unwrap().sirens().unwrap()[0].sirens.len(), rows);
    }
}

/// A carcols.meta with a value the game's own format cannot hold, or without a block, opens like any other: the Lighting
/// tab gets the setting, the report says what was adjusted, the file stays, and a package gets the adjusted value.
#[test]
fn odd_siren_values_are_adjusted_and_said() {
    let base = &metas("a")[3].1;
    let at = |s: &str, tag: &str| s.find(tag).unwrap();
    let factor = |v: &str| {
        let a = at(base, "<scaleFactor value=\"") + 20;
        let b = a + base[a..].find('"').unwrap();
        format!("{}{v}{}", &base[..a], &base[b..])
    };
    let no_block = format!("{}{}", &base[..at(base, "<rotation>")], &base[at(base, "</rotation>") + 11..]);
    for (name, text, want, rest) in [("small", factor("0.01"), Some(0), "scaleFactor is \"0.01\""), ("large", factor("1000"), Some(255), "scaleFactor is \"1000\""), ("block", no_block, None, "the rotation block is missing"), ("sound", base.clone(), None, "")] {
        let d = Dir::new(&format!("odd_{name}"));
        let y = d.car("a.yft");
        for (f, t) in metas("a") {
            d.put(f, t);
        }
        let p = d.put("carcols.meta", &text);
        let (s, rep) = open(&[y]);
        let st: upfit_meta::carcols::SirenSetting = serde_json::from_str(s.prop("upfit.carcols.sirens").expect("the Lighting tab has the setting")).unwrap();
        assert_eq!((st.id, st.sequencer_bpm, st.sirens.len()), (200, 777, 20), "{name}");
        let said: Vec<&String> = rep.warnings.iter().filter(|w| w.contains("siren setting 200, siren 1: ")).collect();
        assert_eq!(said.len(), usize::from(!rest.is_empty()), "{:?}", rep.warnings);
        assert!(said.iter().all(|w| w.starts_with("meta files: ") && w.contains(rest) && w.ends_with("Your file is not changed; a package gets the value Upfit uses")), "{said:?}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), text, "the user's file");
        let t = texts(&s, "a");
        let c = upfit_meta::carcols::CarcolsFile::parse(get(&t, "carcols.meta")).unwrap();
        assert!(c.siren_notes().is_empty(), "{name}: the package is sound");
        assert_eq!(c.sirens().unwrap()[0].sirens, st.sirens);
        if let Some(v) = want {
            assert_eq!(st.sirens[0].scale_factor, v);
        }
    }
}

/// Files that belong to another car lie beside the model: none of them is used, the carcols.meta
/// (which names no car) included, and every one is named.
#[test]
fn files_of_another_car_are_not_used() {
    let d = Dir::new("another");
    let y = d.car("a.yft");
    for (f, t) in metas("b") {
        d.put(f, t);
    }
    let (s, rep) = open(&[y.clone()]);
    assert!(s.props.iter().all(|(k, _)| !k.starts_with("upfit.meta") && !k.starts_with("upfit.carcols")), "{:?}", s.props);
    for f in ["vehicles.meta", "handling.meta", "carvariations.meta", "carcols.meta"] {
        assert!(rep.warnings.iter().any(|w| w.contains(f) && w.contains("nothing was taken from it")), "{f}: {:?}", rep.warnings);
    }
    assert!(rep.warnings.iter().any(|w| w.contains("(it has: b). If it belongs to this car all the same, name it (command line: --meta)")), "{:?}", rep.warnings);
    assert!(rep.notes.iter().any(|n| n.contains("the car has no own vehicles.meta")), "{:?}", rep.notes);
    // alone, with one setting, there is no other car it could be for
    let alone = Dir::new("alone");
    let y2 = alone.car("a.yft");
    alone.put("carcols.meta", &metas("a")[3].1);
    let (s, rep) = open(&[y2]);
    assert!(s.prop(PROP_CARCOLS).is_some() && rep.notes.iter().any(|n| n.contains("carcols.meta; for")), "{:?}", rep.notes);
    // named by the user: used, and said
    for f in ["vehicles.meta", "handling.meta", "carvariations.meta"] {
        d.put(&format!("one/{f}"), &template::police_set("b", 200)[f]);
    }
    let (s, rep) = open(&[y, d.0.join("one")]);
    assert!(rep.warnings.iter().any(|w| w.contains("vehicles.meta is written for b, not for a. Its values are used for a because you named the file")), "{:?}", rep.warnings);
    assert_eq!(VehiclesMeta::parse(get(&texts(&s, "a"), "vehicles.meta")).unwrap().model_names(), ["a"]);
    let one = read(&d.0.join("a.yft"), "a", &[d.0.join("one/handling.meta")]).unwrap();
    assert!(one.warnings.iter().any(|w| w.contains("handling.meta is written for B, not for a")), "{:?}", one.warnings);
}

#[test]
fn the_search_can_be_switched_off() {
    let d = Dir::new("off");
    let y = d.car("a.yft");
    for (f, t) in metas("a") {
        d.put(f, t);
    }
    let off = upfit_import::ImportOptions { no_own_metas: true, ..Default::default() };
    let (s, rep) = import_to_scene(&[y.clone()], &off).unwrap();
    assert!(s.props.iter().all(|(k, _)| !k.starts_with("upfit.meta") && !k.starts_with("upfit.carcols")), "{:?}", s.props);
    assert!(rep.notes.iter().any(|n| n == upfit_export::own_metas::NOT_READ) && rep.files.iter().all(|f| f.extension().unwrap() != "meta"));
    // a named file is not a search
    let (s, _) = import_to_scene(&[y, d.0.join("handling.meta")], &off).unwrap();
    assert!(s.prop("upfit.meta.handling").is_some() && s.prop("upfit.meta.vehicles").is_none());
}

fn without(s: &Scene, keys: &[&str]) -> Scene {
    let mut s = s.clone();
    s.props.retain(|(k, _)| !keys.contains(&k.as_str()));
    s
}

/// (siren id, light id) the car points at, and the ids its carcols.meta has.
fn ids(s: &Scene) -> ((u32, u32), Vec<u32>, Vec<u32>) {
    let t = texts(s, "a");
    let c = upfit_meta::carvariations::CarVariationsMeta::parse(get(&t, "carvariations.meta")).unwrap();
    let v = c.variation(c.find("a").unwrap()).unwrap();
    let f = upfit_meta::carcols::CarcolsFile::parse(get(&t, "carcols.meta")).unwrap();
    let of = |list: &str| upfit_export::package::setting_ids(&f, list);
    ((v.siren_settings, v.light_settings), of("Sirens"), of("Lights"))
}

/// The four files of car `a` with siren 200 and light 230.
fn with_light() -> [(&'static str, String); 4] {
    use upfit_meta::carcols::{vanilla_presets, CarcolsFile, LightSetting};
    let mut m = metas("a");
    let mut c = CarcolsFile::parse(&m[3].1).unwrap();
    c.upsert_light(&LightSetting { id: 230, ..vanilla_presets().1[0].clone() });
    m[3].1 = c.to_string();
    let at = m[2].1.find("<lightSettings value=\"").unwrap() + 22;
    let end = at + m[2].1[at..].find('"').unwrap();
    m[2].1.replace_range(at..end, "230");
    m
}

/// A setting taken out of the project stays out. Told apart by what the import wrote down, not by
/// the setting being absent: a project without that record keeps the car's own setting.
#[test]
fn a_deleted_setting_does_not_come_back() {
    use upfit_export::own_metas::PROP_CARCOLS_SHOWN;
    const SIREN: &str = "upfit.carcols.sirens";
    const LIGHT: &str = "upfit.carcols.lights";
    let d = Dir::new("deleted");
    let y = d.car("a.yft");
    for (f, t) in with_light() {
        d.put(f, t);
    }
    let (s, _) = open(&[y.clone()]);
    assert_eq!(s.prop(PROP_CARCOLS_SHOWN), Some("siren light"));
    // untouched
    assert_eq!(ids(&s), ((200, 230), vec![200], vec![230]));
    // deleted: gone from carcols.meta, and the car points at no setting that is not there
    assert_eq!(ids(&without(&s, &[SIREN])), ((0, 230), vec![], vec![230]));
    assert_eq!(ids(&without(&s, &[LIGHT])), ((200, 0), vec![200], vec![]));
    assert_eq!(ids(&without(&s, &[SIREN, LIGHT])), ((0, 0), vec![], vec![]));
    // a project from before the record
    assert_eq!(ids(&without(&s, &[SIREN, LIGHT, PROP_CARCOLS_SHOWN])), ((200, 230), vec![200], vec![230]));
    // a damaged setting is not a deleted one
    let mut bad = s.clone();
    bad.props.iter_mut().find(|(k, _)| k == SIREN).unwrap().1 = "{".into();
    assert_eq!(ids(&bad), ((200, 230), vec![200], vec![230]));
    // deleted, then pointed at a siren of the game
    let mut game = without(&s, &[SIREN]);
    let cv = &mut game.props.iter_mut().find(|(k, _)| k == "upfit.meta.carvariations").unwrap().1;
    *cv = cv.replace("<sirenSettings value=\"200\"", "<sirenSettings value=\"5\"");
    assert_eq!(ids(&game), ((5, 230), vec![], vec![230]));
    // the import could not read it: never shown, so never deleted
    let odd = Dir::new("unread");
    let y = odd.car("a.yft");
    for (f, t) in with_light() {
        odd.put(f, if f == "carcols.meta" { t.replacen("<sequencerBpm value=\"777\"", "<sequencerBpm value=\"fast\"", 1) } else { t });
    }
    let (s, rep) = open(&[y]);
    assert!(rep.warnings.iter().any(|w| w.contains("siren setting 200") && w.contains("cannot show it")), "{:?}", rep.warnings);
    assert_eq!(s.prop(PROP_CARCOLS_SHOWN), Some("light"));
    assert_eq!(ids(&s), ((200, 230), vec![200], vec![230]));
}

/// Only a carcols.meta of its own: the stock carvariations.meta points at what that file has.
#[test]
fn a_carcols_alone_leaves_no_dangling_siren() {
    use upfit_meta::carcols::{vanilla_presets, CarcolsFile, LightSetting};
    let d = Dir::new("lightonly");
    let y = d.car("a.yft");
    let mut c = CarcolsFile::new_empty();
    c.upsert_light(&LightSetting { id: 230, ..vanilla_presets().1[0].clone() });
    d.put("carcols.meta", c.to_string());
    let (s, _) = open(&[y]);
    let ((siren, light), sirens, lights) = ids(&s);
    assert_eq!((light, lights), (230, vec![230]));
    assert_eq!(sirens, [siren]);
}

/// The car points at a siren setting nobody has: an error before the export, in the package result.
#[test]
fn a_siren_id_without_a_setting_is_an_error() {
    use upfit_export::checks::{run_checks, CheckSettings, Severity};
    let d = Dir::new("dangling");
    let y = d.car("a.yft");
    for (f, t) in metas("a") {
        // the light has the same number: it is not a siren setting
        d.put(f, if f == "carvariations.meta" { t.replace("<sirenSettings value=\"200\"", "<sirenSettings value=\"113\"") } else { t.replacen("<Lights />", "<Lights><Item><id value=\"113\" /></Item></Lights>", 1) });
    }
    let (good, _) = open(&[y.clone()]);
    let bad = {
        let mut s = without(&good, &["upfit.carcols.sirens", "upfit.carcols.lights", "upfit.meta.carcols_shown", "upfit.meta.carcols_source", "upfit.meta.carvariations"]);
        s.props.push((PROP_CARCOLS.into(), metas("a")[3].1.clone()));
        s.props.push(("upfit.meta.carvariations".into(), template::police_set("a", 113)["carvariations.meta"].clone()));
        s
    };
    let mut fine = bad.clone();
    fine.props.iter_mut().find(|(k, _)| k == "upfit.meta.carvariations").unwrap().1 = template::police_set("a", 200)["carvariations.meta"].clone();
    let export = d.0.join("export");
    std::fs::create_dir_all(&export).unwrap();
    std::fs::copy(&y, export.join("a.yft")).unwrap();
    for (s, n) in [(&bad, 1), (&fine, 0)] {
        let f: Vec<_> = run_checks(s, &CheckSettings::default()).into_iter().filter(|f| f.finding.id == "siren.id.undefined").collect();
        assert_eq!(f.len(), n);
        assert!(f.iter().all(|f| f.finding.severity == Severity::Severe && f.finding.message.contains("siren setting 113")), "{f:?}");
        let mut o = PackageOptions::new(&export, "a");
        o.out_dir = d.0.join(format!("out{n}"));
        o.any_stream = true;
        o.apply_scene_props(&s.props);
        let r = build_package(&o).unwrap();
        let lines: Vec<_> = r.preflight_lines.iter().filter(|l| l.contains("siren setting 113")).collect();
        assert_eq!(lines.len(), n, "{:?}", r.preflight_lines);
        assert!(n == 0 || (r.preflight.0 >= 1 && r.verdict() == "ERRORS"));
    }
}

/// The box car has no .ytd: packaged when the game's shared textures are enough, else the error names
/// what is missing and what to do.
#[test]
fn a_car_without_a_ytd() {
    let d = Dir::new("noytd");
    let (mut s, _) = open(&[d.car("a.yft")]);
    let pack = |s: &Scene, name: &str, any: bool| {
        let out = d.0.join(name);
        let x = upfit_export::export_vehicle(s, &upfit_export::ExportOptions { name: name.into(), ..Default::default() }).unwrap();
        assert!(!x.files.iter().any(|f| f.0.ends_with(".ytd")));
        std::fs::create_dir_all(&out).unwrap();
        x.files.iter().for_each(|(n, b)| std::fs::write(out.join(n), b).unwrap());
        let mut o = PackageOptions::new(&out, name);
        o.any_stream = any;
        build_package(&o)
    };
    let set = |s: &mut Scene, tex: &str| {
        for m in &mut s.materials {
            m.shader = Some("vehicle_paint1".into());
            m.shader_params = None;
            m.textures = vec![upfit_scene::TextureRef { slot: upfit_scene::TextureSlot::Diffuse, texture: None, name: tex.into() }];
        }
    };
    set(&mut s, "vehicle_generic_smallspecmap");
    let r = pack(&s, "shared", false).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("relies on the game's shared textures")), "{:?}", r.warnings);
    assert!(!r.lml_dir.join("stream/shared.ytd").exists() && r.lml_dir.join("stream/shared.yft").is_file());
    set(&mut s, "my_own_picture");
    let e = pack(&s, "gone", false).unwrap_err();
    assert!(e.contains("my_own_picture") && e.contains("Put the car's .ytd beside its .yft") && e.contains("--any-stream"), "{e}");
    let r = pack(&s, "any", true).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("my_own_picture")), "{:?}", r.warnings);
}
