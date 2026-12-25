//! "LSPDFR backup registration" add-on, loaded from its repo folder: stock files
//! against the installed LSPDFR data, plugin blocks pasted into scratch copies of the
//! shipped plugin files, escaping, checks, packages. The installed / shipped files are gitignored
//! third-party content: tests that need them skip when they are absent, and nothing of them is
//! written outside cargo's tmp dir.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_json::{json, Value};
use upfit_addons::{AddonManager, LoadedAddon};
use upfit_export::package::{build_package, Contributors, PackageOptions};
use upfit_meta::xml::{Document, Element, Node};
use upfit_scene::Scene;
use upfit_sdk::{Layout, Severity};

const ID: &str = "lspdfr_backup";
const STOCK: &str = "gamefiles/lspdfr/data/custom";

fn dir() -> PathBuf {
    common::repo().join("addons").join(ID)
}

fn load() -> LoadedAddon {
    LoadedAddon::from_dir(&dir(), Default::default()).unwrap()
}

/// A project named `model` whose form differs from the defaults by `set`.
fn scene(a: &LoadedAddon, model: &str, set: Value) -> Scene {
    let mut s = common::police_scene(model);
    let mut d = a.defaults();
    for (k, v) in set.as_object().unwrap() {
        assert!(d["backup"].get(k).is_some(), "no form field {k}");
        d["backup"][k] = v.clone();
    }
    if let Some(e) = a.set_data_edit(&s, &d).unwrap() {
        e.apply(&mut s).unwrap();
    }
    s
}

fn export(a: &LoadedAddon, s: &Scene) -> BTreeMap<String, String> {
    a.export_files(s, Layout::Lml).unwrap().into_iter().map(|f| (f.path, f.contents)).collect()
}

fn everything() -> Value {
    json!({ "ub": true, "pr": true, "normal_calls": true, "display_name": "County Cruiser", "los_santos_county": true, "blaine_county": true,
            "north_yankton": true, "cayo_perico": true, "livery": 2, "extras_on": [1], "extras_off": [2, 10], "use_color": true, "color": "#102030" })
}

fn golden(name: &str, got: &str) {
    let p = common::repo().join("crates/upfit-addons/tests/golden/backup").join(name);
    if std::env::var_os("UPFIT_BLESS").is_some() {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, got).unwrap();
    }
    let lf = |s: &str| s.replace("\r\n", "\n");
    let want = std::fs::read_to_string(&p).unwrap_or_default();
    assert!(lf(&want) == lf(got), "golden backup/{name} differs (UPFIT_BLESS=1 to regenerate)\n--- got ---\n{got}");
}

fn third_party(rel: &str) -> Option<String> {
    let p = common::repo().join("docs/dev/reports/raw/addons/backup").join(rel);
    match std::fs::read(&p) {
        Ok(b) => Some(String::from_utf8(b).unwrap()),
        Err(_) => {
            eprintln!("SKIP: {} not present", p.display());
            None
        }
    }
}

// ------------------------------------------------------------------------- structure --

/// Element paths, and (element, attribute) pairs, of a tree.
fn shape(e: &Element, at: &str, paths: &mut BTreeSet<String>, attrs: &mut BTreeSet<(String, String)>) {
    let p = format!("{at}/{}", e.name);
    for a in &e.attrs {
        attrs.insert((e.name.clone(), a.name.clone()));
    }
    for k in e.elements() {
        shape(k, &p, paths, attrs);
    }
    paths.insert(p);
}

fn shape_of(e: &Element) -> (BTreeSet<String>, BTreeSet<(String, String)>) {
    let (mut p, mut a) = Default::default();
    shape(e, "", &mut p, &mut a);
    (p, a)
}

fn count(e: &Element) -> usize {
    1 + e.elements().map(count).sum::<usize>()
}

fn parse(text: &str) -> Document {
    Document::parse(text).unwrap_or_else(|e| panic!("not well-formed: {e}\n{text}"))
}

/// Character data outside elements that have no child elements (a stray tag piece would show).
fn stray_text(e: &Element) -> String {
    let mut out = String::new();
    if e.elements().next().is_some() {
        for c in &e.children {
            match c {
                Node::Text(t) => out.push_str(t.trim()),
                Node::Element(x) => out.push_str(&stray_text(x)),
                _ => {}
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------ stock --

#[test]
fn add_on_folder_loads_and_a_default_form_writes_only_the_agency() {
    let a = load();
    assert_eq!(a.id(), ID);
    let s = scene(&a, "mycar", json!({}));
    assert!(a.check_data(&a.data(&s)).is_empty());
    assert!(a.validate(&s).unwrap().is_empty(), "{:?}", a.validate(&s).unwrap());
    let f = export(&a, &s);
    assert_eq!(f.keys().collect::<Vec<_>>(), ["backup_setup/README.txt", &format!("{STOCK}/agency_upfit_mycar.xml")]);
    assert!(a.export_files(&s, Layout::Fivem).unwrap().is_empty());
    golden("agency_default.xml", &f[&format!("{STOCK}/agency_upfit_mycar.xml")]);
}

#[test]
fn golden_files_with_everything_on() {
    let a = load();
    let f = export(&a, &scene(&a, "mycar", everything()));
    let want: BTreeMap<String, &str> = [
        (format!("{STOCK}/agency_upfit_mycar.xml"), "agency_full.xml"),
        (format!("{STOCK}/backup_upfit_mycar.xml"), "backup_full.xml"),
        ("backup_setup/UltimateBackup/1_vehicle_line.txt".into(), "ub_vehicle_line.txt"),
        ("backup_setup/UltimateBackup/2_special_unit.txt".into(), "ub_special_unit.txt"),
        ("backup_setup/PolicingRedefined/1_vehicle_line.txt".into(), "pr_vehicle_line.txt"),
        ("backup_setup/PolicingRedefined/2_special_unit.txt".into(), "pr_special_unit.txt"),
        ("backup_setup/README.txt".into(), "readme_full.txt"),
    ]
    .into();
    assert_eq!(f.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>());
    for (path, g) in &want {
        assert_eq!(f[path].matches('\n').count(), f[path].matches("\r\n").count(), "{path}: Windows line ends");
        golden(g, &f[path]);
        if !path.ends_with("README.txt") {
            parse(&f[path]);
            assert!(f[path].is_ascii(), "{path}");
        }
    }
    // the Upfit agency never takes the name of an existing one
    assert!(f[&format!("{STOCK}/agency_upfit_mycar.xml")].contains("<ScriptName>upfit_mycar</ScriptName>"));
}

/// The worked example A / B, element by element.
#[test]
fn stock_files_match_the_researched_example() {
    let a = load();
    let f = export(&a, &scene(&a, "mycar", json!({"normal_calls": true, "officers": "custom", "officer_models": "s_m_y_cop_01", "display_name": "Upfit - mycar"})));
    let agency = "<Agencies><Agency><Name>Upfit - mycar</Name><ShortName>UPFIT</ShortName><ScriptName>upfit_mycar</ScriptName><Inventory>default</Inventory><Loadout><Name>Patrol Unit</Name><Vehicles><Vehicle>mycar</Vehicle></Vehicles><Peds><Ped chance=\"100\" inventory=\"patrol\">s_m_y_cop_01</Ped></Peds><NumPeds min=\"1\" max=\"2\" /><Flags><Flag>RespondsAsBackup</Flag></Flags></Loadout></Agency></Agencies>";
    let backup = "<BackupUnits><LocalPatrol><LosSantosCity><Agency>upfit_mycar</Agency></LosSantosCity></LocalPatrol></BackupUnits>";
    let flat = |t: &str| t.trim_start_matches("<?xml version=\"1.0\" encoding=\"utf-8\"?>").replace(['\r', '\n', '\t'], "");
    assert_eq!(flat(&f[&format!("{STOCK}/agency_upfit_mycar.xml")]), agency);
    assert_eq!(flat(&f[&format!("{STOCK}/backup_upfit_mycar.xml")]), backup);
}

#[test]
fn stock_files_use_only_structure_of_the_installed_files() {
    let a = load();
    let (Some(agency), Some(backup)) = (third_party("installed/agency.xml"), third_party("installed/backup.xml")) else { return };
    let mut checked = 0;
    for t in ["local", "sheriff", "state"] {
        let mut d = everything();
        d["unit_type"] = json!(t);
        let f = export(&a, &scene(&a, "mycar", d));
        for (name, theirs) in [("agency", &agency), ("backup", &backup)] {
            let (tp, ta) = shape_of(parse(theirs).root());
            let (op, oa) = shape_of(parse(&f[&format!("{STOCK}/{name}_upfit_mycar.xml")]).root());
            assert_eq!(op.difference(&tp).collect::<Vec<_>>(), Vec::<&String>::new(), "{name} {t}: element paths unknown to the installed file");
            // extra_N beyond the ones stock cars happen to use is documented
            let extra: Vec<_> = oa.difference(&ta).filter(|(e, at)| !(e == "Vehicle" && at.starts_with("extra_"))).collect();
            assert!(extra.is_empty(), "{name} {t}: {extra:?}");
            checked += op.len();
        }
    }
    eprintln!("stock: {checked} element paths found in the installed files");
    // what the agency points at exists in the installed data
    let inv = third_party("installed/inventory.xml").unwrap();
    for n in ["default", "patrol"] {
        assert!(inv.contains(&format!("<ScriptName>{n}</ScriptName>")), "inventory {n}");
    }
    let regions = third_party("installed/regions.xml").unwrap();
    for n in ["LosSantosCity", "LosSantosCounty", "BlaineCounty", "NorthYankton", "CayoPerico"] {
        assert!(regions.contains(&format!("<Name>{n}</Name>")), "region {n}");
    }
}

#[test]
fn crew_size_and_officer_shares() {
    let a = load();
    let agency = |d: Value| export(&a, &scene(&a, "mycar", d)).remove(&format!("{STOCK}/agency_upfit_mycar.xml")).unwrap();
    for (pax, chance, want) in [(1, 50, "min=\"1\" max=\"2\""), (0, 50, "min=\"1\" max=\"1\""), (3, 100, "min=\"4\" max=\"4\""), (3, 0, "min=\"1\" max=\"1\"")] {
        assert!(agency(json!({"pax": pax, "pax_chance": chance})).contains(want), "{pax} {chance}");
    }
    let t = agency(json!({"officers": "custom", "officer_models": "S_M_Y_Cop_01, s_f_y_cop_01;s_m_y_swat_01, s_m_y_cop_01"}));
    let doc = parse(&t);
    let shares: Vec<u32> = doc.root().path("Agency/Loadout/Peds").unwrap().elements().map(|p| p.attr("chance").unwrap().parse().unwrap()).collect();
    assert_eq!(shares, [34, 33, 33]);
}

// ---------------------------------------------------------------------------- plugins --

struct Plugin {
    key: &'static str,
    dir: &'static str,
    root: &'static str,
    set: &'static str,
    custom: &'static [&'static str],
    flags: [&'static str; 5],
}

const PLUGINS: [Plugin; 2] = [
    Plugin {
        key: "UltimateBackup",
        dir: "ultimate-backup/shipped/UltimateBackup/Plugins/LSPDFR/UltimateBackup",
        root: "UltimateBackup",
        set: "VehicleSet",
        custom: &["VehicleSet"],
        flags: ["code2", "code3", "pursuit", "traffic_stop", "felony_stop"],
    },
    Plugin {
        key: "PolicingRedefined",
        dir: "policing-redefined/shipped/PolicingRedefined V1.0.0.5/! GTAV MAIN DIRECTORY/plugins/LSPDFR/PolicingRedefined/Backup",
        root: "PolicingRedefined",
        set: "VehicleDivision",
        custom: &["VehicleDivisions", "VehicleDivision"],
        flags: ["code_2", "code_3", "pursuit", "traffic_stop", "felony_stop"],
    },
];

/// `text` with every comment blanked out, same byte offsets.
fn without_comments(text: &str) -> String {
    let mut out = text.as_bytes().to_vec();
    let mut at = 0;
    while let Some(i) = text[at..].find("<!--") {
        let s = at + i;
        let e = text[s..].find("-->").map(|j| s + j + 3).unwrap();
        out[s..e].fill(b' ');
        at = e;
    }
    String::from_utf8(out).unwrap()
}

/// Paste `block` the way the README says: walk down `path`, then on a new line above the closing
/// tag of its last element.
fn paste(text: &str, path: &[&str], block: &str) -> String {
    let bare = without_comments(text);
    let mut at = 0;
    for p in path {
        at = (bare[at..].match_indices(&format!("<{p}")).find(|(i, m)| matches!(bare.as_bytes()[at + i + m.len()], b' ' | b'>')).unwrap_or_else(|| panic!("no <{p}> below {path:?}")).0) + at + 1;
    }
    let close = at + bare[at..].find(&format!("</{}>", path.last().unwrap())).unwrap();
    let line = text[..close].rfind('\n').map(|i| i + 1).unwrap_or(0);
    format!("{}{block}{}", &text[..line], &text[line..])
}

/// Elements holding `model` as text, with their path.
fn find_model<'a>(e: &'a Element, model: &str, at: &str, out: &mut Vec<(String, &'a Element)>) {
    let p = format!("{at}/{}", e.name);
    if e.name == "Vehicle" && e.text_trim() == model {
        out.push((p.clone(), e));
    }
    for k in e.elements() {
        find_model(k, model, &p, out);
    }
}

/// The new elements may only use names of the shipped file. Attributes missing on that element in
/// this very file must be used on it in another of the plugin's three files, or be the documented
/// `extra_1..12`. Returns how many needed the second and third source.
fn check_attrs(p: &Plugin, what: &str, new: &BTreeSet<(String, String)>, file: &BTreeSet<(String, String)>, plugin: &BTreeSet<(String, String)>) -> (usize, usize) {
    let (mut other, mut doc) = (0, 0);
    for x in new.difference(file) {
        if plugin.contains(x) {
            other += 1;
        } else if x.0 == "Vehicle" && x.1.strip_prefix("extra_").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (1..=12).contains(&n)) {
            doc += 1;
        } else {
            panic!("{} {what}: attribute {x:?} is not in the shipped files", p.key);
        }
    }
    (other, doc)
}

#[test]
fn plugin_blocks_fit_the_shipped_files() {
    let a = load();
    // every option, then the plain form (whose attributes must all be in the very file)
    for (full, form) in [(true, everything()), (false, json!({"ub": true, "pr": true, "los_santos_county": true}))] {
        let f = export(&a, &scene(&a, "upfitcar", form));
        let scratch = common::tmp("backup_paste");
        for p in &PLUGINS {
            let read = |n: &str| third_party(&format!("{}/{n}.xml", p.dir));
            let (Some(def), Some(cus), Some(spe)) = (read("DefaultRegions"), read("CustomRegions"), read("SpecialUnits")) else { continue };
            let shapes: Vec<_> = [&def, &cus, &spe].iter().map(|t| shape_of(parse(t).root())).collect();
            let all: BTreeSet<_> = shapes.iter().flat_map(|s| s.1.clone()).collect();
            let line = &f[&format!("backup_setup/{}/1_vehicle_line.txt", p.key)];
            let unit = &f[&format!("backup_setup/{}/2_special_unit.txt", p.key)];
            let mut custom = vec![p.root, "LocalPatrol", "CustomRegion"];
            custom.extend(p.custom);
            custom.push("Vehicles");
            let cases: [(&str, &str, usize, &str, Vec<&str>, usize); 4] = [
                ("line", &def, 0, line, vec![p.root, "LocalPatrol", "LosSantosCity", p.set, "Vehicles"], 1),
                ("line-state", &def, 0, line, vec![p.root, "StatePatrol", "BlaineCounty", p.set, "Vehicles"], 1),
                ("line-custom", &cus, 1, line, custom, 1),
                ("special", &spe, 2, unit, vec![p.root], 0),
            ];
            for (what, shipped, ix, block, path, vehicles) in cases {
                let text = paste(shipped, &path, block);
                assert_eq!(text.replacen(block, "", 1), *shipped, "only the block was added");
                std::fs::write(scratch.join(format!("{}_{what}_{full}.xml", p.key)), &text).unwrap();
                let (before, after) = (parse(shipped), parse(&text));
                assert_eq!(after.bom, before.bom);
                assert_eq!(stray_text(after.root()), stray_text(before.root()));
                let new = parse(block);
                assert_eq!(count(after.root()), count(before.root()) + count(new.root()), "{} {what}", p.key);
                let mut hits = vec![];
                find_model(after.root(), "upfitcar", "", &mut hits);
                if vehicles == 1 {
                    assert_eq!(hits.len(), 1);
                    assert_eq!(hits[0].0, format!("/{}", path.join("/")) + "/Vehicle", "landed in the right list");
                }
                // no element path that the shipped file does not have
                let (ap, _) = shape_of(after.root());
                assert_eq!(ap.difference(&shapes[ix].0).collect::<Vec<_>>(), Vec::<&String>::new(), "{} {what}: new element paths", p.key);
                let (_, na) = shape_of(new.root());
                let (other, doc) = check_attrs(p, what, &na, &shapes[ix].1, &all);
                eprintln!("{} {what} (all options: {full}): well-formed, {} new element(s), {} attribute names: {other} from another shipped file, {doc} documented only", p.key, count(new.root()), na.len());
                assert!(full || doc == 0);
            }
            // special unit: areas and flags of this plugin
            let doc = parse(unit);
            let u = doc.root();
            assert_eq!(u.attr("role"), Some("cop"));
            let on: Vec<bool> = p.flags.iter().map(|k| u.attr(k).is_some_and(|v| v.eq_ignore_ascii_case("true"))).collect();
            assert_eq!(on, [true, true, true, true, false]);
            assert_eq!(u.child("CayoPerico").is_some(), full && p.key == "PolicingRedefined");
            // same order of children as the shipped sets
            let order = |r: &Element| r.elements().find(|x| x.name == "SpecialUnit").unwrap_or(r).elements().next().unwrap().child(p.set).unwrap().elements().map(|x| x.name.clone()).collect::<Vec<_>>();
            let (ours, theirs) = (order(u), order(parse(&spe).root()));
            assert_eq!(ours, theirs.into_iter().filter(|n| ours.contains(n)).collect::<Vec<_>>(), "{}", p.key);
        }
    }
}

#[test]
fn plugin_dialects() {
    let a = load();
    let f = export(&a, &scene(&a, "mycar", everything()));
    let ub = &f["backup_setup/UltimateBackup/1_vehicle_line.txt"];
    let pr = &f["backup_setup/PolicingRedefined/1_vehicle_line.txt"];
    // #102030, opaque, as a signed 32-bit number
    let want = (0xFF102030u32 as i32).to_string();
    assert!(ub.contains(&format!("<Vehicle chance=\"25\" pax=\"1\" pax_chance=\"50\" color=\"{want}\" livery=\"2\" extra_1=\"True\" extra_2=\"False\" extra_10=\"False\">mycar</Vehicle>")), "{ub}");
    assert!(pr.contains(&format!("color=\"{want}\" livery=\"2\" extra_1=\"true\" extra_2=\"false\" extra_10=\"false\">mycar</Vehicle>")), "{pr}");
    assert!(ub.trim_start().starts_with("<!-- Upfit: mycar begin -->\r\n") && ub.ends_with("<!-- Upfit: mycar end -->\r\n"));
    // extras above 12 are stock only
    let f = export(&a, &scene(&a, "mycar", json!({"ub": true, "extras_on": [13]})));
    assert!(f[&format!("{STOCK}/agency_upfit_mycar.xml")].contains("extra_13=\"true\""));
    assert!(!f["backup_setup/UltimateBackup/1_vehicle_line.txt"].contains("extra_13"));
    // plugins alone: nothing goes to the game folder
    let f = export(&a, &scene(&a, "mycar", json!({"stock": false, "pr": true})));
    assert!(f.keys().all(|k| k.starts_with("backup_setup/")), "{:?}", f.keys());
    assert!(!f["backup_setup/README.txt"].contains("STOCK LSPDFR"));
}

#[test]
fn readme_names_the_right_places() {
    let a = load();
    let f = export(&a, &scene(&a, "mycar", json!({"stock": false, "pr": true, "chance": 40})));
    let t = &f["backup_setup/README.txt"];
    for want in [
        "plugins/LSPDFR/PolicingRedefined/Backup/",
        "<PolicingRedefined> <LocalPatrol> <LosSantosCity> <VehicleDivision> <Vehicles>",
        "<PolicingRedefined> <LocalPatrol> <CustomRegion> <VehicleDivisions> <VehicleDivision> <Vehicles>",
        "20, 20 and 20",
        "AIRP",
        "STRAW",
        "CMSW",
        "Make a copy",
        "An update of the plugin may overwrite",
        "Removing it",
    ] {
        assert!(t.contains(want), "{want}\n{t}");
    }
    assert!(!t.contains("DAVIS"), "only the chosen areas");
    // no special areas exist for state patrol
    let f = export(&a, &scene(&a, "mycar", json!({"stock": false, "pr": true, "unit_type": "state"})));
    let t = &f["backup_setup/README.txt"];
    assert!(t.contains("<StatePatrol>") && !t.contains("AIRP"));
}

/// The zones named in the README against the shipped custom areas and LSPDFR's own regions.
#[test]
fn special_area_table_matches_the_shipped_files() {
    let Some(regions) = third_party("installed/regions.xml") else { return };
    let regions = parse(&regions);
    let a = load();
    for p in &PLUGINS {
        let Some(c) = third_party(&format!("{}/CustomRegions.xml", p.dir)) else { continue };
        let c = parse(&c);
        for (field, region) in [("los_santos_city", "LosSantosCity"), ("los_santos_county", "LosSantosCounty"), ("blaine_county", "BlaineCounty")] {
            let r = regions.root().elements().find(|r| r.child("Name").unwrap().text_trim() == region).unwrap();
            let inside: BTreeSet<String> = r.child("Zones").unwrap().elements().map(|z| z.text_trim()).collect();
            let mut want = BTreeSet::new();
            for cr in c.root().child("LocalPatrol").unwrap().elements() {
                let label = cr.attr("label").or(cr.attr("name")).unwrap().to_string();
                for z in cr.child("Zones").unwrap().elements().map(|z| z.text_trim()).filter(|z| inside.contains(z)) {
                    want.insert((label.clone(), z));
                }
            }
            let mut form = json!({"stock": false, "ub": p.key == "UltimateBackup", "pr": p.key == "PolicingRedefined", "los_santos_city": false});
            form[field] = json!(true);
            let t = export(&a, &scene(&a, "mycar", form)).remove("backup_setup/README.txt").unwrap();
            let mut got = BTreeSet::new();
            for l in t.lines().filter(|l| l.contains(" (zone ")) {
                let (label, rest) = l.trim().split_once(" (zone ").unwrap();
                for z in rest.split_once(", in ").unwrap().0.split(", ") {
                    got.insert((label.to_string(), z.to_string()));
                }
            }
            assert_eq!(got, want, "{} {region}", p.key);
        }
    }
}

// ------------------------------------------------------------------- names and checks --

#[test]
fn odd_names_are_escaped() {
    let a = load();
    let name = "O'Neil \"K-9\" & <Söhne> 警察 -- x";
    let mut d = everything();
    d["display_name"] = json!(format!("{name}\n"));
    d["short_name"] = json!("A&B");
    let f = export(&a, &scene(&a, "mycar", d));
    for (p, t) in f.iter().filter(|(p, _)| !p.ends_with("README.txt")) {
        assert!(t.is_ascii(), "{p}");
        let doc = parse(t);
        if p.contains("agency_") {
            let ag = doc.root().child("Agency").unwrap();
            assert_eq!(ag.child("Name").unwrap().text_trim(), name);
            assert_eq!(ag.child("ShortName").unwrap().text_trim(), "A&B");
        }
        if p.contains("special_unit") {
            let raw = doc.root().attr("name").unwrap();
            assert_eq!(upfit_meta::xml::decode(raw), name);
        }
    }
    assert!(f["backup_setup/README.txt"].contains(name));
}

#[test]
fn findings() {
    let a = load();
    let codes = |model: &str, d: Value| -> Vec<(String, Severity)> { a.validate(&scene(&a, model, d)).unwrap().into_iter().map(|f| (f.code, f.severity)).collect() };
    let has = |v: &[(String, Severity)], c: &str, s: Severity| assert!(v.contains(&(c.to_string(), s)), "{c} in {v:?}");
    use Severity::*;
    has(&codes("", json!({})), "BAK/E1", Error);
    has(&codes("my car", json!({})), "BAK/E1", Error);
    has(&codes("a--b", json!({})), "BAK/E1", Error);
    has(&codes("mycar", json!({"ub": true, "los_santos_city": false})), "BAK/E2", Error);
    has(&codes("mycar", json!({"ub": true, "los_santos_city": false, "cayo_perico": true})), "BAK/E2", Error);
    assert!(codes("mycar", json!({"los_santos_city": false})).is_empty(), "the stock agency alone needs no area");
    has(&codes("mycar", json!({"officers": "custom"})), "BAK/E3", Error);
    has(&codes("mycar", json!({"officers": "custom", "officer_models": "s_m y<"})), "BAK/E3", Error);
    has(&codes("mycar", json!({"extras_on": [1], "extras_off": [1]})), "BAK/E4", Error);
    for (k, v) in [("chance", 0), ("chance", 101), ("pax_chance", 101), ("pax", 9)] {
        let d = json!({"ub": true, k: v});
        has(&codes("mycar", d.clone()), "HOST/FORM", Error);
        assert!(export(&a, &scene(&a, "mycar", d)).is_empty());
    }
    has(&codes("mycar", json!({"normal_calls": true})), "BAK/W1", Warning);
    has(&codes("mycar", json!({"normal_calls": true, "stock": false, "pr": true})), "BAK/W10", Warning);
    has(&codes("mycar", json!({"officers": "custom", "officer_models": "my_eup_cop"})), "BAK/W2", Warning);
    has(&codes("mycar", json!({"officers": "custom", "officer_models": "mp_m_freemode_01"})), "BAK/W3", Warning);
    assert_eq!(codes("mycar", json!({"stock": false})), [("BAK/W4".to_string(), Warning)]);
    has(&codes("mycar", json!({"extras_on": [7]})), "BAK/W5", Warning);
    has(&codes("mycar", json!({"extras_on": [13], "pr": true})), "BAK/W6", Warning);
    has(&codes("mycar", json!({"ub": true, "cayo_perico": true})), "BAK/W7", Warning);
    has(&codes("mycar", json!({"pr": true, "unit_type": "sheriff"})), "BAK/W8", Warning);
    has(&codes("mycar", json!({"pr": true, "code2": false, "code3": false, "pursuit": false, "traffic_stop": false})), "BAK/W9", Warning);
    assert_eq!(codes("mycar", json!({"ub": true, "pr": true})), [("BAK/I1".to_string(), Info), ("BAK/I2".to_string(), Info)]);
    // errors stop the files, and nothing ticked writes nothing
    assert!(export(&a, &scene(&a, "my car", json!({}))).is_empty());
    assert!(export(&a, &scene(&a, "mycar", json!({"stock": false}))).is_empty());
}

// --------------------------------------------------------------------------- packages --

#[test]
fn packages_place_the_files_and_stay_identical_without_data() {
    let root = common::tmp("backup_root");
    let mut m = AddonManager::open(&root).unwrap();
    // installed from the folder until the parent registers it as a built-in
    if m.get(ID).is_none() {
        m.install(&dir(), Default::default()).unwrap();
        m.set_enabled(ID, true).unwrap();
    }
    let build = |s: &Scene| {
        let mut o = PackageOptions::new(common::fake_export("mycar"), "mycar");
        o.out_dir = common::tmp("backup_pkg");
        o.contributors = Contributors(m.contributor(s));
        build_package(&o).unwrap()
    };
    let mut o = PackageOptions::new(common::fake_export("mycar"), "mycar");
    o.out_dir = common::tmp("backup_pkg0");
    let r0 = build_package(&o).unwrap();
    let r1 = build(&common::police_scene("mycar"));
    assert_eq!(common::tree(&r0.lml_dir), common::tree(&r1.lml_dir));
    assert_eq!(common::tree(&r0.fivem_dir), common::tree(&r1.fivem_dir));

    let a = load();
    let r = build(&scene(&a, "mycar", everything()));
    let ix = std::fs::read_to_string(r.lml_dir.join("install.xml")).unwrap();
    assert!(ix.contains("<GameFolder>gamefiles</GameFolder>"), "{ix}");
    for f in ["gamefiles/lspdfr/data/custom/agency_upfit_mycar.xml", "gamefiles/lspdfr/data/custom/backup_upfit_mycar.xml", "backup_setup/README.txt", "backup_setup/UltimateBackup/1_vehicle_line.txt", "backup_setup/PolicingRedefined/2_special_unit.txt"] {
        assert!(r.lml_dir.join(f).is_file(), "{f}");
    }
    assert!(!ix.contains("backup_setup"));
    assert_eq!(common::tree(&r0.fivem_dir), common::tree(&r.fivem_dir), "nothing for FiveM");
    let core = |t: Vec<(String, Vec<u8>)>| t.into_iter().filter(|(p, _)| !p.starts_with("gamefiles/") && !p.starts_with("backup_setup/") && p != "install.xml").collect::<Vec<_>>();
    assert_eq!(core(common::tree(&r0.lml_dir)), core(common::tree(&r.lml_dir)));
    // plugins only: no game folder at all
    let r = build(&scene(&a, "mycar", json!({"stock": false, "ub": true})));
    assert_eq!(std::fs::read(r.lml_dir.join("install.xml")).unwrap(), std::fs::read(r0.lml_dir.join("install.xml")).unwrap());
    assert!(!r.lml_dir.join("gamefiles").exists());
}

// ------------------------------------------------------- unit types and options of 0.2 --

/// Form value, element in backup.xml, in Ultimate Backup, in Policing Redefined.
const UNITS: [(&str, &str, &str, &str); 14] = [
    ("local", "LocalPatrol", "LocalPatrol", "LocalPatrol"),
    ("sheriff", "LocalPatrol", "LocalPatrol", "LocalPatrol"),
    ("state", "StatePatrol", "StatePatrol", "StatePatrol"),
    ("female", "LocalPatrol", "FemaleLocalPatrol", "LocalFemalePatrol"),
    ("female_state", "StatePatrol", "FemaleStatePatrol", "StateFemalePatrol"),
    ("k9", "LocalPatrol", "K9LocalPatrol", "LocalK9Patrol"),
    ("k9_state", "StatePatrol", "K9StatePatrol", "StateK9Patrol"),
    ("swat", "LocalSWAT", "LocalSWAT", "LocalSWAT"),
    ("noose", "NooseSWAT", "NooseSWAT", "NooseSWAT"),
    ("air", "LocalAir", "LocalAir", "LocalAir"),
    ("noose_air", "NooseAir", "NooseAir", "NooseAir"),
    ("ems", "Ambulance", "Ambulance", "Ambulance"),
    ("fire", "Firetruck", "FireTruck", "FireDepartment"),
    ("transport", "", "PoliceTransport", "PoliceTransport"),
];

fn uniform(name: &str, gender: &str, weather: &str, weight: u32, clothes: &str, outfit: &str) -> Value {
    json!({"name": name, "gender": gender, "weather": weather, "weight": weight, "clothes": clothes, "outfit": outfit})
}

/// One outfit as EUP Menu writes it (numbers made up), one as Ultimate Backup writes it.
const EUP: &str = "[Class A]\nGender=Male\nCategory=EUP\nHat=0:0\nGlasses=6:2\nEar=0:0\nWatch=2:1\nMask=1:1\nTop=49:3\nUpperSkin=5:1\nDecal=9:1\nUnderCoat=36:1\nPants=35:1\nShoes=26:1\nAccessories=7:2\nArmor=1:1\nParachute=1:1\n";
const UB_PED: &str = "<Ped chance=\"60\" comp_shirt=\"15\" comp_pants=\"35\" comp_shoes=\"26\" comp_accessories=\"36\" comp_shirtoverlay=\"49\" tex_shirtoverlay=\"2\" prop_hats=\"0\">MP_F_FREEMODE_01</Ped>";

fn uniform_rows() -> Value {
    json!([uniform("Class A", "male", "any", 2, EUP, ""), uniform("", "female", "any", 1, UB_PED, ""), uniform("Raincoat", "male", "rain", 90, "Top=218:6 Pants=36:1 Hat=47:1", ""),
           uniform("Winter", "female", "snow", 10, "Top=66:11, Pants=35", "")])
}

fn all_areas(mut d: Value) -> Value {
    for k in ["los_santos_county", "blaine_county", "north_yankton", "cayo_perico"] {
        d[k] = json!(true);
    }
    d
}

fn agency_of(f: &BTreeMap<String, String>) -> Document {
    parse(&f[&format!("{STOCK}/agency_upfit_mycar.xml")])
}

fn flags(l: &Element) -> Vec<String> {
    l.child("Flags").unwrap().elements().map(|x| x.text_trim()).collect()
}

fn loadouts(a: &Element) -> Vec<&Element> {
    a.elements().filter(|x| x.name == "Loadout").collect()
}

/// A pasted block holds one or more elements between two comments: wrap it to parse it.
fn wrapped(block: &str) -> Document {
    parse(&format!("<w>{block}</w>"))
}

/// Reduced files with the structure of the real ones (names only, written by hand): what the tests
/// check against on a machine without the third-party files.
mod shapes {
    pub const AGENCY: &str = r#"<Agencies><Agency><Name>a</Name><ShortName>a</ShortName><ScriptName>a</ScriptName><Inventory>default</Inventory><Parent>b</Parent>
        <Loadout chance="5"><Name>u</Name><Vehicles><Vehicle livery="1" livery_multi="1" use_modkit_liveries="true" weapon="W">v</Vehicle></Vehicles>
        <Peds><Ped chance="1" outfit="o.v" inventory="patrol" randomizeProps="false" helmet="true" prop_head="0" comp_uppr="0" comp_lowr="0" comp_accs="0" comp_decl="0" comp_tex_decl="1">p</Ped></Peds>
        <NumPeds min="1" max="2" /><Flags><Flag>RespondsAsTransport</Flag><Flag>RespondsAsBackup</Flag><Flag>SpawnsAmbiently</Flag><Flag>SWAT</Flag></Flags></Loadout></Agency></Agencies>"#;
    pub const OUTFITS: &str = r#"<Outfits><Outfit><Name>o</Name><ScriptName>o</ScriptName><Variations><Variation><Name>v</Name><ScriptName>v</ScriptName><Gender>male</Gender>
        <Components><Component id="1" drawable="0" texture="0" /></Components><Props><Prop id="1" drawable="0" texture="0" /></Props></Variation></Variations></Outfit></Outfits>"#;
    pub const BACKUP_TYPES: [&str; 8] = ["LocalPatrol", "StatePatrol", "LocalSWAT", "NooseSWAT", "LocalAir", "NooseAir", "Ambulance", "Firetruck"];

    pub fn backup() -> String {
        let areas: String = ["LosSantosCity", "LosSantosCounty", "BlaineCounty", "NorthYankton", "CayoPerico"].iter().map(|a| format!("<{a}><Agency>x</Agency></{a}>")).collect();
        format!("<BackupUnits>{}</BackupUnits>", BACKUP_TYPES.iter().map(|t| format!("<{t}>{areas}</{t}>")).collect::<String>())
    }

    /// `DefaultRegions.xml` and `SpecialUnits.xml` of a plugin.
    pub fn plugin(p: &super::Plugin, types: &[&str]) -> (String, String) {
        let pr = p.key == "PolicingRedefined";
        let peds = r#"<Peds><Ped chance="1">P</Ped></Peds>"#;
        let cars = r#"<Vehicles><Vehicle chance="1">V</Vehicle></Vehicles>"#;
        let (non, hand, long) = ("<NonLethals><NonLethal>W</NonLethal></NonLethals>", r#"<HandGuns><HandGun chance="1">W</HandGun></HandGuns>"#, r#"<LongGuns><LongGun chance="1">W</LongGun></LongGuns>"#);
        let set = if pr { format!("<{0} chance=\"100\">{peds}{cars}{long}{hand}{non}\n</{0}>", p.set) } else { format!("<{0}>{cars}{peds}{non}{hand}{long}\n</{0}>", p.set) };
        let set = set.replace("</Vehicles>", "\n</Vehicles>");
        let mut areas = vec!["LosSantosCity", "LosSantosCounty", "BlaineCounty", "NorthYankton"];
        if pr {
            areas.push("CayoPerico");
        }
        let areas: String = areas.iter().map(|a| format!("<{a}>{set}\n</{a}>")).collect();
        let def = types.iter().map(|t| format!("<{t}>{areas}</{t}>")).collect::<String>();
        let tail = if pr { "<CustomRegions />" } else { "" };
        (format!("<{0}>{def}\n</{0}>", p.root), format!("<{0}><SpecialUnit name=\"n\" role=\"cop\">{areas}{tail}</SpecialUnit>\n</{0}>", p.root))
    }
}

/// The documented attributes that the shipped plugin files happen not to use.
/// Ultimate Backup: header comments of DefaultRegions.xml; Policing Redefined: docs page "Backup".
fn documented(e: &str, a: &str) -> bool {
    let slots = ["face", "beard", "hair", "shirt", "pants", "hands", "shoes", "eyes", "accessories", "tasks", "decals", "shirtoverlay", "hats", "glasses", "ears", "watches"];
    match e {
        "Ped" => {
            ["chance", "random_props", "rain_outfit", "snow_outfit"].contains(&a) || ["comp_", "prop_", "tex_"].iter().any(|p| a.strip_prefix(p).is_some_and(|s| slots.contains(&s)))
        }
        "Vehicle" => ["chance", "pax", "pax_chance", "livery", "color"].contains(&a) || a.strip_prefix("extra_").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (1..=12).contains(&n)),
        "VehicleSet" | "VehicleDivision" => ["chance", "spawn_distance", "k9_model", "k9_tex_face", "k9_tex_shirt", "k9_tex_accessories"].contains(&a),
        "SpecialUnit" => ["name", "role", "code2", "code3", "code_2", "code_3", "pursuit", "traffic_stop", "felony_stop", "has_k9"].contains(&a),
        "HandGun" | "LongGun" => a == "chance",
        _ => false,
    }
}

/// Attributes of LSPDFR's `Ped` page that matter here and that agency.xml may not use itself.
fn stock_attrs_ok(e: &str, a: &str) -> bool {
    e == "Vehicle" && a.strip_prefix("extra_").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (1..=15).contains(&n))
}

/// Stock files of every unit type, plain and with every option, against the installed files (or
/// the reduced ones): no element path and no attribute they do not have.
#[test]
fn every_unit_type_fits_the_stock_files() {
    let a = load();
    let installed = |n: &str, small: String| third_party(&format!("installed/{n}.xml")).unwrap_or(small);
    let agency = installed("agency", shapes::AGENCY.into());
    let backup = installed("backup", shapes::backup());
    let outfits = installed("outfits", shapes::OUTFITS.into());
    let (ap, aa) = shape_of(parse(&agency).root());
    let (bp, _) = shape_of(parse(&backup).root());
    let (op, oa) = shape_of(parse(&outfits).root());
    let known_flags: BTreeSet<String> = agency.split("<Flag>").skip(1).map(|s| s.split('<').next().unwrap().to_string()).collect();
    for (id, calls, _, _) in UNITS {
        for full in [false, true] {
            let mut d = json!({"unit_type": id, "normal_calls": true});
            if full {
                d = all_areas(json!({"unit_type": id, "normal_calls": true, "transport": true, "ambient": true, "officers": "eup", "uniforms": uniform_rows(), "livery": 2, "extras_on": [1],
                    "units": [{"model": "other", "unit_type": "same", "livery": 3}, {"model": "polmav2", "unit_type": "air"}, {"model": "", "unit_type": "fire", "name": "Engine 7", "crew": 4}]}));
            }
            let f = export(&a, &scene(&a, "mycar", d));
            let doc = agency_of(&f);
            let (p, at) = shape_of(doc.root());
            assert_eq!(p.difference(&ap).collect::<Vec<_>>(), Vec::<&String>::new(), "{id} {full}: agency paths");
            let new: Vec<_> = at.difference(&aa).filter(|(e, x)| !stock_attrs_ok(e, x)).collect();
            assert!(new.is_empty(), "{id} {full}: agency attributes {new:?}");
            for ag in doc.root().elements() {
                let order: Vec<_> = ag.elements().map(|x| x.name.as_str()).filter(|n| *n != "Inventory" && *n != "Parent" && *n != "Loadout").collect();
                assert_eq!(order, ["Name", "ShortName", "ScriptName"]);
                assert!(ag.child("ScriptName").unwrap().text_trim().starts_with("upfit_mycar"));
                for l in loadouts(ag) {
                    let fl = flags(l);
                    assert!(!fl.is_empty() && fl.iter().all(|x| known_flags.contains(x)), "{id}: {fl:?}");
                    let sum: u32 = l.child("Peds").unwrap().elements().map(|p| p.attr("chance").unwrap().parse::<u32>().unwrap()).sum();
                    assert_eq!(sum, 100, "{id} {full}");
                }
            }
            let path = format!("{STOCK}/backup_upfit_mycar.xml");
            if calls.is_empty() && !full {
                assert!(!f.contains_key(&path), "nothing in backup.xml is about transport");
            } else {
                let b = parse(&f[&path]);
                let (p, _) = shape_of(b.root());
                assert_eq!(p.difference(&bp).collect::<Vec<_>>(), Vec::<&String>::new(), "{id} {full}: backup paths");
                if !calls.is_empty() {
                    assert_eq!(b.root().elements().next().unwrap().name, calls, "{id}");
                }
                // every agency named there is in the agency file
                let ids: BTreeSet<_> = doc.root().elements().map(|x| x.child("ScriptName").unwrap().text_trim()).collect();
                for t in b.root().elements() {
                    assert!(t.elements().all(|r| ids.contains(&r.child("Agency").unwrap().text_trim())));
                }
            }
            if full {
                let o = parse(&f[&format!("{STOCK}/outfits_upfit_mycar.xml")]);
                let (p, at) = shape_of(o.root());
                assert_eq!(p.difference(&op).collect::<Vec<_>>(), Vec::<&String>::new(), "outfit paths");
                assert_eq!(at.difference(&oa).collect::<Vec<_>>(), Vec::<&(String, String)>::new());
            }
        }
    }
    // names used by the ready-made crews exist in the installed data
    if let Some(inv) = third_party("installed/inventory.xml") {
        assert!(inv.contains("<ScriptName>swat</ScriptName>") && !inv.contains("<ScriptName>fire</ScriptName>"));
        for ped in ["s_m_y_pilot_01", "s_m_y_swat_01", "s_m_m_paramedic_01", "s_m_y_fireman_01", "s_f_y_sheriff_01", "s_f_y_ranger_01"] {
            assert!(agency.contains(&format!(">{ped}</Ped>")), "{ped}");
        }
    }
}

/// How each kind differs from a patrol car in LSPDFR's own file.
#[test]
fn stock_units_have_the_right_crew_flags_and_gear() {
    let a = load();
    // unit, loadout name, inventory of the agency, flags, NumPeds, first ped
    let want: [(&str, &str, Option<&str>, &[&str], (&str, &str), &str); 10] = [
        ("female", "Female Patrol Unit", Some("default"), &["RespondsAsBackup"], ("1", "2"), "s_f_y_cop_01"),
        ("female_state", "Female Patrol Unit", Some("default"), &["RespondsAsBackup"], ("1", "2"), "s_f_y_ranger_01"),
        ("k9", "K9 Unit (no dog)", Some("default"), &["RespondsAsBackup"], ("1", "1"), "s_m_y_cop_01"),
        ("swat", "SWAT Unit", Some("swat"), &["SWAT", "RespondsAsBackup"], ("4", "4"), "s_m_y_swat_01"),
        ("noose", "SWAT Unit", Some("swat"), &["SWAT", "RespondsAsBackup"], ("4", "4"), "s_m_y_swat_01"),
        ("air", "Air Unit", Some("default"), &["RespondsAsBackup"], ("2", "2"), "s_m_y_pilot_01"),
        ("noose_air", "Air Unit", Some("default"), &["RespondsAsBackup"], ("4", "4"), "s_m_y_swat_01"),
        ("ems", "Rescue Ambulance", None, &["RespondsAsBackup"], ("2", "2"), "s_m_m_paramedic_01"),
        ("fire", "Fire Truck", None, &["RespondsAsBackup"], ("2", "2"), "s_m_y_fireman_01"),
        ("transport", "Transport Unit", Some("default"), &["RespondsAsTransport"], ("1", "1"), "s_m_y_cop_01"),
    ];
    for (id, name, inv, fl, n, ped) in want {
        let f = export(&a, &scene(&a, "mycar", json!({"unit_type": id})));
        let doc = agency_of(&f);
        let ag = doc.root().child("Agency").unwrap();
        let l = ag.child("Loadout").unwrap();
        assert_eq!(l.child("Name").unwrap().text_trim(), name);
        assert_eq!(ag.child("Inventory").map(|x| x.text_trim()).as_deref(), inv, "{id}");
        assert_eq!(flags(l), fl, "{id}");
        let np = l.child("NumPeds").unwrap();
        assert_eq!((np.attr("min").unwrap(), np.attr("max").unwrap()), n, "{id}");
        assert_eq!(l.child("Peds").unwrap().elements().next().unwrap().text_trim(), ped, "{id}");
    }
    // the crew numbers of the form count when the usual crew is off
    let f = export(&a, &scene(&a, "mycar", json!({"unit_type": "swat", "usual_crew": false, "pax": 7, "pax_chance": 100})));
    assert!(f[&format!("{STOCK}/agency_upfit_mycar.xml")].contains("<NumPeds min=\"8\" max=\"8\" />"));
    // helmets of the helicopter crew
    let f = export(&a, &scene(&a, "mycar", json!({"unit_type": "air"})));
    assert!(f[&format!("{STOCK}/agency_upfit_mycar.xml")].contains("helmet=\"true\""));
}

#[test]
fn extra_duties_are_flags_of_patrol_units_only() {
    let a = load();
    let on = |t: &str| {
        let f = export(&a, &scene(&a, "mycar", json!({"unit_type": t, "transport": true, "ambient": true, "ub": true, "pr": true})));
        let l = flags(agency_of(&f).root().path("Agency/Loadout").unwrap());
        (l, f)
    };
    for t in ["local", "sheriff", "state", "female", "female_state", "k9", "k9_state"] {
        let (l, f) = on(t);
        if t.starts_with("k9") {
            assert_eq!(l, ["RespondsAsBackup", "SpawnsAmbiently"], "the dog has the prisoner's seat");
            assert!(!f.keys().any(|k| k.contains("transport")));
            continue;
        }
        assert_eq!(l, ["RespondsAsTransport", "RespondsAsBackup", "SpawnsAmbiently"], "{t}: order of LSPDFR's own file");
        for p in &PLUGINS {
            let line = &f[&format!("backup_setup/{}/4_transport_line.txt", p.key)];
            assert!(line.contains(">mycar</Vehicle>") && !line.contains("pax"), "the seats stay free: {line}");
        }
        assert!(f["backup_setup/README.txt"].contains("<UltimateBackup> <PoliceTransport> <LosSantosCity> <VehicleSet> <Vehicles>"));
        assert!(f["backup_setup/README.txt"].contains("Stop The Ped"));
    }
    for t in ["swat", "air", "ems", "fire"] {
        let (l, f) = on(t);
        assert!(!l.iter().any(|x| x == "RespondsAsTransport" || x == "SpawnsAmbiently"), "{t} {l:?}");
        assert!(!f.keys().any(|k| k.contains("transport")));
    }
}

#[test]
fn a_fleet_becomes_one_file_set() {
    let a = load();
    let d = json!({"display_name": "Vinewood PD", "normal_calls": true, "ub": true, "chance": 25, "units": [
        {"model": "cartwo", "unit_type": "same", "livery": 4},
        {"model": "k9car", "unit_type": "k9", "name": "K9 Adam"},
        {"model": "van", "unit_type": "transport"},
        {"model": "bear", "unit_type": "swat", "crew": 8},
        {"model": "heli", "unit_type": "air"},
        {"model": "", "unit_type": "state"}]});
    let f = export(&a, &scene(&a, "mycar", d));
    let doc = agency_of(&f);
    let got: Vec<(String, String, Option<String>, Vec<String>)> = doc
        .root()
        .elements()
        .map(|x| {
            let t = |n: &str| x.child(n).map(|e| e.text_trim());
            (t("ScriptName").unwrap(), t("Name").unwrap(), t("Parent"), loadouts(x).iter().map(|l| l.child("Name").unwrap().text_trim()).collect())
        })
        .collect();
    let row = |id: &str, name: &str, parent: bool, l: &[&str]| (id.to_string(), name.to_string(), parent.then(|| "upfit_mycar".to_string()), l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(
        got,
        [
            row("upfit_mycar", "Vinewood PD", false, &["Patrol Unit", "K9 Adam", "Transport Unit"]),
            row("upfit_mycar_swat", "Vinewood PD SWAT", true, &["SWAT Unit"]),
            row("upfit_mycar_air", "Vinewood PD Air Support", true, &["Air Unit"]),
            row("upfit_mycar_state", "Vinewood PD State Patrol", true, &["State Patrol Unit"]),
        ]
    );
    let first = doc.root().elements().next().unwrap();
    let l = loadouts(first);
    let cars: Vec<_> = l[0].child("Vehicles").unwrap().elements().map(|v| (v.text_trim(), v.attr("livery").map(str::to_string))).collect();
    assert_eq!(cars, [("mycar".to_string(), None), ("cartwo".to_string(), Some("4".to_string()))]);
    // units that compete for the same call share it, the transport unit does not
    assert_eq!(l.iter().map(|x| x.attr("chance")).collect::<Vec<_>>(), [Some("50"), Some("50"), None]);
    // two cars in one block share the 25 %, blocks of other units have their own marks and folder
    let line = &f["backup_setup/UltimateBackup/1_vehicle_line.txt"];
    let w = wrapped(line);
    assert_eq!(w.root().elements().map(|v| v.attr("chance").unwrap().parse::<u32>().unwrap()).sum::<u32>(), 25);
    assert!(f["backup_setup/UltimateBackup/unit_2_k9/1_vehicle_line.txt"].contains("<!-- Upfit: mycar unit 2 begin -->"));
    assert_eq!(f.keys().filter(|k| k.ends_with("1_vehicle_line.txt")).count(), 6);
    let readme = &f["backup_setup/README.txt"];
    for m in ["cartwo", "k9car", "van", "bear", "heli"] {
        assert!(readme.contains(&format!("  {m}\r\n")), "{m} must be installed too");
    }
}

#[test]
fn uniforms_reach_each_target_in_its_own_numbers() {
    let a = load();
    let f = export(&a, &scene(&a, "mycar", json!({"ub": true, "pr": true, "officers": "eup", "uniforms": uniform_rows()})));
    // LSPDFR: an outfit of our own, counted from 0, nothing about weather
    let o = parse(&f[&format!("{STOCK}/outfits_upfit_mycar.xml")]);
    let v: Vec<_> = o.root().path("Outfit/Variations").unwrap().elements().collect();
    assert_eq!(v.len(), 2, "rain and snow are left out");
    let list = |e: &Element, n: &str| -> Vec<(u32, u32, u32)> {
        e.child(n).map(|c| c.elements().map(|x| (x.attr("id").unwrap().parse().unwrap(), x.attr("drawable").unwrap().parse().unwrap(), x.attr("texture").unwrap().parse().unwrap())).collect()).unwrap_or_default()
    };
    assert_eq!(list(v[0], "Components"), [(1, 0, 0), (3, 4, 0), (4, 34, 0), (5, 0, 0), (6, 25, 0), (7, 6, 1), (8, 35, 0), (9, 0, 0), (10, 8, 0), (11, 48, 2)]);
    assert_eq!(list(v[0], "Props"), [(1, 5, 1), (6, 1, 0)], "Hat=0:0 is no hat");
    // these are the numbers of LSPDFR's own female LSPD officer, from Ultimate Backup's entry for her
    assert_eq!(list(v[1], "Components"), [(3, 14, 0), (4, 34, 0), (6, 25, 0), (8, 35, 0), (11, 48, 1)]);
    let doc = agency_of(&f);
    let peds: Vec<_> = doc.root().path("Agency/Loadout/Peds").unwrap().elements().map(|p| (p.text_trim(), p.attr("outfit").unwrap().to_string(), p.attr("chance").unwrap().to_string())).collect();
    let s = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    assert_eq!(peds, [s("mp_m_freemode_01", "upfit_mycar.m_1", "67"), s("mp_f_freemode_01", "upfit_mycar.f_2", "33")]);
    // the plugins: counted from 1, one pool of chances per weather
    for (key, yes) in [("UltimateBackup", "True"), ("PolicingRedefined", "true")] {
        let w = wrapped(&f[&format!("backup_setup/{key}/3_own_set.txt")]);
        let peds: Vec<_> = w.root().elements().next().unwrap().child("Peds").unwrap().elements().collect();
        assert_eq!(peds.len(), 4);
        assert_eq!((peds[0].attr("comp_shirtoverlay"), peds[0].attr("tex_shirtoverlay"), peds[0].attr("comp_eyes"), peds[0].attr("comp_accessories")), (Some("49"), Some("3"), Some("7"), Some("36")));
        assert_eq!((peds[0].attr("prop_hats"), peds[0].attr("prop_glasses"), peds[0].attr("tex_glasses")), (Some("0"), Some("6"), Some("2")));
        assert_eq!(peds.iter().map(|p| (p.attr("rain_outfit"), p.attr("snow_outfit"))).collect::<Vec<_>>(), [(None, None), (None, None), (Some(yes), None), (None, Some(yes))]);
        let sum = |k: &str| peds.iter().filter(|p| p.attr(k).is_some()).map(|p| p.attr("chance").unwrap().parse::<u32>().unwrap()).sum::<u32>();
        assert_eq!((sum("rain_outfit"), sum("snow_outfit"), sum("chance")), (100, 100, 300));
    }
    assert!(f["backup_setup/README.txt"].contains("EUP is not part of this package"));
    // an outfit that LSPDFR already has is used by name, without a file of ours
    let f = export(&a, &scene(&a, "mycar", json!({"officers": "eup", "uniforms": [uniform("", "male", "any", 50, "", "lspd_cop.m_base")]})));
    assert!(!f.keys().any(|k| k.contains("outfits_")));
    assert!(f[&format!("{STOCK}/agency_upfit_mycar.xml")].contains("<Ped chance=\"100\" outfit=\"lspd_cop.m_base\" inventory=\"patrol\">mp_m_freemode_01</Ped>"));
}

/// Ultimate Backup's own LSPD officer against LSPDFR's: the same clothes, one number apart.
#[test]
fn number_bases_of_the_two_formats() {
    let (Some(ub), Some(o)) = (third_party(&format!("{}/DefaultRegions.xml", PLUGINS[0].dir)), third_party("installed/outfits.xml")) else { return };
    let ub = parse(&ub);
    let ped = ub.root().path("FemaleLocalPatrol/LosSantosCity/VehicleSet/Peds").unwrap().elements().find(|p| p.text_trim() == "MP_F_FREEMODE_01").unwrap();
    let o = parse(&o);
    let base = o.root().path("Outfit/Variations").unwrap().elements().find(|v| v.child("ScriptName").is_some_and(|s| s.text_trim() == "f_base")).unwrap();
    for (attr, id) in [("comp_shirt", "3"), ("comp_pants", "4"), ("comp_shoes", "6"), ("comp_accessories", "8"), ("comp_shirtoverlay", "11")] {
        let c = base.child("Components").unwrap().elements().find(|c| c.attr("id") == Some(id)).unwrap();
        assert_eq!(ped.attr(attr).unwrap().parse::<u32>().unwrap(), c.attr("drawable").unwrap().parse::<u32>().unwrap() + 1, "{attr}");
    }
}

/// Every block of every unit type, pasted the way the README says into copies of the plugins'
/// files (reduced ones when the real ones are absent).
#[test]
fn every_unit_block_fits_the_plugin_files() {
    let a = load();
    let mut pastes = 0;
    for (id, _, ub, pr) in UNITS {
        for full in [false, true] {
            let mut d = json!({"unit_type": id, "ub": true, "pr": true, "stock": false, "transport": true, "units": [{"model": "second", "unit_type": "same"}]});
            if full {
                d = all_areas(d);
                for (k, v) in json!({"officers": "eup", "uniforms": uniform_rows(), "livery": 2, "extras_on": [1], "extras_off": [2], "use_color": true, "dog": "HUSKY"}).as_object().unwrap() {
                    d[k] = v.clone();
                }
            }
            let f = export(&a, &scene(&a, "upfitcar", d));
            let scratch = common::tmp("backup_units");
            for p in &PLUGINS {
                let element = if p.key == "UltimateBackup" { ub } else { pr };
                let small = shapes::plugin(p, &[element, "PoliceTransport"]);
                let read = |n: &str, s: String| third_party(&format!("{}/{n}.xml", p.dir)).unwrap_or(s);
                let (def, spe) = (read("DefaultRegions", small.0), read("SpecialUnits", small.1));
                let duties = f.contains_key(&format!("backup_setup/{}/4_transport_line.txt", p.key));
                assert_eq!(duties, ["local", "sheriff", "state", "female", "female_state"].contains(&id));
                let special = !(id == "transport" || id.starts_with("k9") && p.key == "UltimateBackup" || id.ends_with("air") && p.key == "PolicingRedefined");
                assert_eq!(f.contains_key(&format!("backup_setup/{}/2_special_unit.txt", p.key)), special, "{} {id}", p.key);
                let areas: &[&str] = if !full { &["LosSantosCity"] } else if p.key == "UltimateBackup" { &["LosSantosCity", "NorthYankton"] } else { &["LosSantosCity", "CayoPerico"] };
                let mut cases: Vec<(&str, &String, Vec<&str>)> = vec![];
                for r in areas {
                    cases.push(("1_vehicle_line", &def, vec![p.root, element, r, p.set, "Vehicles"]));
                    cases.push(("3_own_set", &def, vec![p.root, element, r]));
                    if duties {
                        cases.push(("4_transport_line", &def, vec![p.root, "PoliceTransport", r, p.set, "Vehicles"]));
                    }
                }
                if special {
                    cases.push(("2_special_unit", &spe, vec![p.root]));
                }
                let readme = &f["backup_setup/README.txt"];
                let known: BTreeSet<String> = shape_of(parse(&def).root()).0;
                for (what, shipped, path) in cases {
                    let block = &f[&format!("backup_setup/{}/{what}.txt", p.key)];
                    assert!(block.is_ascii());
                    if what != "2_special_unit" {
                        assert!(readme.contains(&path.iter().map(|x| format!("<{x}>")).collect::<Vec<_>>().join(" ")), "README names {path:?}");
                    }
                    let text = paste(shipped, &path, block);
                    std::fs::write(scratch.join(format!("{}_{id}_{what}_{}_{full}.xml", p.key, path.get(2).unwrap_or(&"x"))), &text).unwrap();
                    assert_eq!(text.replacen(block, "", 1), *shipped, "only the block was added");
                    let (before, after, new) = (parse(shipped), parse(&text), wrapped(block));
                    assert_eq!(count(after.root()), count(before.root()) + count(new.root()) - 1, "{} {id} {what}", p.key);
                    assert_eq!(stray_text(after.root()), stray_text(before.root()));
                    // element paths: those of the file itself; lists a set may have are taken from any unit
                    let (bp, _) = shape_of(before.root());
                    let tail = |s: &String| s.find(&format!("/{}/", p.set)).map(|i| s[i..].to_string());
                    let lists: BTreeSet<_> = known.iter().filter_map(tail).collect();
                    for x in shape_of(after.root()).0.difference(&bp) {
                        assert!(tail(x).is_some_and(|t| lists.contains(&t)), "{} {id} {what}: {x} is not in the shipped files", p.key);
                    }
                    for (e, at) in shape_of(new.root()).1 {
                        assert!(documented(&e, &at), "{} {id} {what}: {e} {at}", p.key);
                    }
                    pastes += 1;
                }
                // the set has its lists in the shipped order, and a dog only where there is one
                let w = wrapped(&f[&format!("backup_setup/{}/3_own_set.txt", p.key)]);
                let set = w.root().elements().next().unwrap();
                assert_eq!(set.attr("chance"), Some("25"));
                assert_eq!(set.attr("k9_model"), id.starts_with("k9").then_some(if full { "HUSKY" } else { "SHEPHERD" }));
                let order: Vec<_> = set.elements().map(|x| x.name.as_str()).collect();
                let all: &[&str] = if p.key == "UltimateBackup" { &["Vehicles", "Peds", "NonLethals", "HandGuns", "LongGuns"] } else { &["Peds", "Vehicles", "LongGuns", "HandGuns", "NonLethals"] };
                let armed = id == "swat" || id == "noose";
                assert_eq!(order, if armed || p.key == "PolicingRedefined" { all } else { &all[..2] });
                if armed {
                    assert!(set.child("LongGuns").unwrap().elements().count() > 0);
                    if let Some(r) = third_party("ultimate-backup/shipped/UltimateBackup/Plugins/LSPDFR/UltimateBackup/Weapons reference.txt") {
                        for g in ["NonLethals", "HandGuns", "LongGuns"] {
                            assert!(set.child(g).unwrap().elements().all(|x| r.contains(&x.text_trim())), "{g}");
                        }
                    }
                }
            }
        }
    }
    eprintln!("{pastes} pastes, all well-formed");
}

#[test]
fn special_units_get_the_plugins_roles() {
    let a = load();
    let unit = |id: &str, key: &str| {
        let f = export(&a, &scene(&a, "mycar", json!({"unit_type": id, "ub": true, "pr": true})));
        let d = parse(&f[&format!("backup_setup/{key}/2_special_unit.txt")]);
        d.root().attrs.iter().filter(|x| x.name != "name").map(|x| format!("{}={}", x.name, x.value)).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(unit("ems", "UltimateBackup"), "role=medic code2=False code3=True pursuit=False traffic_stop=False felony_stop=False");
    assert_eq!(unit("fire", "UltimateBackup"), "role=fireman code2=False code3=True pursuit=False traffic_stop=False felony_stop=False");
    assert_eq!(unit("ems", "PolicingRedefined"), "role=medic code_3=true");
    assert_eq!(unit("fire", "PolicingRedefined"), "role=firefighter code_3=true");
    assert_eq!(unit("swat", "PolicingRedefined"), "role=swat code_2=true code_3=true pursuit=true traffic_stop=true");
    assert_eq!(unit("k9", "PolicingRedefined"), "role=cop code_2=true code_3=true pursuit=true traffic_stop=true has_k9=true");
    // the plugins do have a dog: the stock label must not reach them
    let f = export(&a, &scene(&a, "mycar", json!({"pr": true, "units": [{"model": "two", "unit_type": "k9"}, {"model": "three", "unit_type": "k9"}]})));
    let u = &f["backup_setup/PolicingRedefined/unit_2_k9/2_special_unit.txt"];
    assert!(u.contains("name=\"Upfit - mycar K9 Unit\"") && !u.contains("no dog"), "{u}");
    let names: Vec<_> = loadouts(agency_of(&f).root().child("Agency").unwrap()).iter().map(|l| l.child("Name").unwrap().text_trim()).collect();
    assert_eq!(names, ["Patrol Unit", "K9 Unit (no dog)", "K9 Unit (no dog) 3"], "two units never share a name");
    // Ultimate Backup ignores passengers of ambulances and fire trucks, Policing Redefined wants them
    let f = export(&a, &scene(&a, "mycar", json!({"unit_type": "ems", "ub": true, "pr": true})));
    assert!(!f["backup_setup/UltimateBackup/1_vehicle_line.txt"].contains("pax"));
    assert!(f["backup_setup/PolicingRedefined/1_vehicle_line.txt"].contains("pax=\"1\" pax_chance=\"100\""));
}

#[test]
fn findings_of_units_and_uniforms() {
    let a = load();
    let codes = |d: Value| -> Vec<(String, Severity)> { a.validate(&scene(&a, "mycar", d)).unwrap().into_iter().map(|f| (f.code, f.severity)).collect() };
    let has = |d: Value, c: &str, s: Severity| {
        let v = codes(d);
        assert!(v.contains(&(c.to_string(), s)), "{c} in {v:?}");
    };
    use Severity::*;
    let eup = |rows: Value, more: Value| {
        let mut d = json!({"officers": "eup", "uniforms": rows});
        for (k, v) in more.as_object().unwrap() {
            d[k] = v.clone();
        }
        d
    };
    has(json!({"units": [{"model": "bad name"}]}), "BAK/E6", Error);
    has(json!({"units": [{"model": ""}]}), "BAK/E6", Error);
    has(json!({"units": [{"model": "two"}, {"model": "TWO"}]}), "BAK/E6", Error);
    for bad in ["Top=blue", "Shirt=3", "hello", "Top=1:1 Top=2:1", "", "Hat=1:1", "Gender=Female Top=1:1"] {
        has(eup(json!([uniform("", "male", "any", 50, bad, "")]), json!({})), "BAK/E7", Error);
    }
    has(eup(json!([uniform("", "male", "any", 50, "", "a.b.c")]), json!({})), "BAK/E7", Error);
    has(eup(json!([]), json!({})), "BAK/E8", Error);
    has(eup(json!([uniform("", "male", "rain", 50, "Top=1:1", "")]), json!({})), "BAK/E8", Error);
    let named = json!([uniform("", "male", "any", 50, "", "lspd_cop.m_base")]);
    has(eup(named.clone(), json!({"ub": true})), "BAK/E8", Error);
    assert_eq!(codes(eup(named, json!({}))), [("BAK/I3".to_string(), Info)]);
    has(json!({"unit_type": "k9"}), "BAK/W11", Warning);
    assert!(!codes(json!({"unit_type": "k9", "stock": false, "ub": true})).iter().any(|c| c.0 == "BAK/W11"));
    has(eup(uniform_rows(), json!({})), "BAK/W12", Warning);
    has(json!({"unit_type": "air"}), "BAK/W13", Warning);
    assert!(codes(json!({"units": [{"model": "heli", "unit_type": "air"}]})).iter().all(|c| c.1 == Info), "a helicopter named in the list is fine");
    has(json!({"unit_type": "air", "pr": true}), "BAK/W14", Warning);
    has(json!({"ambient": true}), "BAK/W15", Warning);
    assert!(!codes(json!({"ambient": true, "normal_calls": true})).iter().any(|c| c.0 == "BAK/W15"));
    has(json!({"transport": true}), "BAK/W16", Warning);
    has(json!({"unit_type": "ems", "transport": true}), "BAK/W17", Warning);
    has(json!({"unit_type": "k9", "transport": true}), "BAK/W17", Warning);
    has(json!({"unit_type": "swat", "ambient": true}), "BAK/W17", Warning);
    has(json!({"unit_type": "transport", "normal_calls": true}), "BAK/W18", Warning);
    assert!(!codes(json!({"normal_calls": true, "units": [{"model": "van", "unit_type": "transport"}]})).iter().any(|c| c.0 == "BAK/W18"));
    has(json!({"unit_type": "female", "officers": "police"}), "BAK/W19", Warning);
    has(eup(uniform_rows(), json!({"unit_type": "female"})), "BAK/W19", Warning);
    has(json!({"uniforms": uniform_rows()}), "BAK/W21", Warning);
    has(json!({"units": [{"model": "two"}]}), "BAK/I4", Info);
    has(json!({"transport": true, "ub": true}), "BAK/I5", Info);
    // unused rows change nothing in the files
    let plain = export(&a, &scene(&a, "mycar", everything()));
    let mut d = everything();
    d["uniforms"] = uniform_rows();
    d["dog"] = json!("CHOP");
    d["usual_crew"] = json!(false);
    assert_eq!(plain, export(&a, &scene(&a, "mycar", d)));
}

/// Shares stay whole, above zero and at 100 for any list the form allows.
#[test]
fn shares_of_uniforms_add_up() {
    let a = load();
    for weights in [vec![100; 24], vec![1; 7], (1..=24).map(|i| if i == 1 { 100 } else { 1 }).collect::<Vec<u32>>(), vec![33, 33, 34]] {
        let rows: Vec<_> = weights.iter().map(|w| uniform("", "male", "any", *w, "Top=1:1", "")).collect();
        let f = export(&a, &scene(&a, "mycar", json!({"officers": "eup", "uniforms": rows})));
        let doc = agency_of(&f);
        let s: Vec<u32> = doc.root().path("Agency/Loadout/Peds").unwrap().elements().map(|p| p.attr("chance").unwrap().parse().unwrap()).collect();
        assert_eq!((s.len(), s.iter().sum::<u32>()), (weights.len(), 100), "{s:?}");
        assert!(s.iter().all(|x| *x > 0), "{s:?}");
    }
}

/// Every form version 0.1 could express gives the same files as 0.1. Needs that version's folder
/// in `UPFIT_BACKUP_V1` (`git archive 9b6ea1f addons/lspdfr_backup | tar -x -C <dir>`).
#[test]
fn old_forms_give_the_same_files_as_version_0_1() {
    let Some(v1) = std::env::var_os("UPFIT_BACKUP_V1") else {
        eprintln!("SKIP: UPFIT_BACKUP_V1 is not set");
        return;
    };
    let (old, new) = (LoadedAddon::from_dir(&PathBuf::from(v1), Default::default()).unwrap(), load());
    let mut n = 0;
    for t in ["local", "sheriff", "state"] {
        for o in ["auto", "police", "sheriff", "highway", "ranger", "snow", "custom"] {
            for targets in 1..16u32 {
                for (pax, pc, chance) in [(1, 50, 25), (0, 50, 100), (3, 100, 1), (2, 0, 98)] {
                    let mut d = everything();
                    for (i, k) in ["stock", "ub", "pr", "normal_calls"].iter().enumerate() {
                        d[k] = json!(targets >> i & 1 == 1);
                    }
                    for (k, v) in [("unit_type", json!(t)), ("officers", json!(o)), ("officer_models", json!("a_b, s_m_y_swat_01;s_m_y_pilot_01")), ("pax", json!(pax)), ("pax_chance", json!(pc)), ("chance", json!(chance))] {
                        d[k] = v;
                    }
                    if pax == 1 {
                        d = json!({"stock": d["stock"], "ub": d["ub"], "pr": d["pr"], "normal_calls": d["normal_calls"], "unit_type": t, "officers": o, "officer_models": "s_m_y_swat_01"});
                    }
                    assert_eq!(export(&old, &scene(&old, "mycar", d.clone())), export(&new, &scene(&new, "mycar", d.clone())), "{d}");
                    n += 1;
                }
            }
        }
    }
    eprintln!("{n} forms, same files");
}
