//! ELS and DLS built-in add-ons: embedded == repo folders, golden files, round trips
//! of real VCF files (private ones + the ELS-FiveM sample) and the DLS 1.x template (none of them in the repository),
//! the DLS 2 file against what DLS 2 reads,
//! validators, preview patterns, packages (LML `gamefiles/` + install.xml ResourceFolders),
//! host API v1.1 (XML helpers, siren blocks) and its sandbox edges, manager defaults.

mod common;

use std::sync::Arc;

use serde_json::{json, Value};
use upfit_addons::{AddonManager, LoadedAddon};
use upfit_export::package::{build_package, Contributors, PackageContributor, PackageOptions};
use upfit_meta::xml::{Document, Element, Node};
use upfit_scene::Scene;
use upfit_sdk::{Layout, Severity};

fn load(id: &str) -> LoadedAddon {
    AddonManager::open(common::tmp("eld_root")).unwrap().load(id).unwrap()
}

fn with_data(a: &LoadedAddon, mut s: Scene, d: &Value) -> Scene {
    if let Some(e) = a.set_data_edit(&s, d).unwrap() {
        e.apply(&mut s).unwrap();
    }
    s
}

fn with_vanilla_sirens(mut s: Scene, id: u32) -> Scene {
    let v = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|x| x.id == id).unwrap();
    s.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&v).unwrap()));
    s
}

fn raw(rel: &str) -> Option<String> {
    let p = common::repo().join("docs/dev/reports/raw/addons").join(rel);
    match std::fs::read_to_string(&p) {
        Ok(t) => Some(t),
        Err(_) => {
            eprintln!("SKIP: {} not present", p.display());
            None
        }
    }
}

fn golden(name: &str, got: &str) {
    let p = common::repo().join("crates/upfit-addons/tests/golden").join(name);
    if std::env::var_os("UPFIT_BLESS").is_some() {
        std::fs::write(&p, got).unwrap();
    }
    // git stores the file with LF; the add-ons write CRLF throughout
    let want = std::fs::read_to_string(&p).unwrap_or_default().replace("\r\n", "\n");
    let lf = got.replace("\r\n", "\n");
    assert_eq!(got.matches("\r\n").count(), lf.matches('\n').count(), "{name}: a line does not end in CRLF");
    assert!(want == lf, "golden {name} differs (UPFIT_BLESS=1 to regenerate)\n--- got ---\n{got}");
}

// ------------------------------------------------------------------ infoset compare --

/// XML "infoset" used by the round-trip tests: element names and order, attributes (name,
/// value) in order, trimmed character data; comments and whitespace-only text ignored.
#[derive(Debug, PartialEq)]
struct Info {
    name: String,
    attrs: Vec<(String, String)>,
    text: String,
    kids: Vec<Info>,
}

fn info(e: &Element) -> Info {
    let mut text = String::new();
    let mut kids = vec![];
    for c in &e.children {
        match c {
            Node::Element(x) => kids.push(info(x)),
            Node::Text(t) => text.push_str(&upfit_meta::xml::decode(t)),
            _ => {}
        }
    }
    Info { name: e.name.clone(), attrs: e.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect(), text: text.trim().to_string(), kids }
}

fn same_value(a: &str, b: &str, numeric: bool) -> bool {
    a == b || (numeric && matches!((a.parse::<f32>(), b.parse::<f32>()), (Ok(x), Ok(y)) if x == y))
}

/// Differences between two infosets (paths), empty = equal. `numeric`: values equal as f32
/// count as equal (DLS stage floats are re-written in shortest form).
fn diff(a: &Info, b: &Info, path: &str, numeric: bool, out: &mut Vec<String>) {
    let p = format!("{path}/{}", a.name);
    if a.name != b.name {
        out.push(format!("{p}: element {} vs {}", a.name, b.name));
        return;
    }
    if a.attrs.len() != b.attrs.len() || a.attrs.iter().zip(&b.attrs).any(|(x, y)| x.0 != y.0 || !same_value(&x.1, &y.1, numeric)) {
        out.push(format!("{p}: attrs {:?} vs {:?}", a.attrs, b.attrs));
    }
    if !same_value(&a.text, &b.text, numeric) {
        out.push(format!("{p}: text {:?} vs {:?}", a.text, b.text));
    }
    if a.kids.len() != b.kids.len() {
        out.push(format!("{p}: {} children vs {} ({:?} vs {:?})", a.kids.len(), b.kids.len(), a.kids.iter().map(|k| &k.name).collect::<Vec<_>>(), b.kids.iter().map(|k| &k.name).collect::<Vec<_>>()));
        return;
    }
    for (x, y) in a.kids.iter().zip(&b.kids) {
        diff(x, y, &p, numeric, out);
    }
}

fn infoset_diff(a: &str, b: &str, numeric: bool) -> Vec<String> {
    let (da, db) = (Document::parse(a).unwrap(), Document::parse(b).unwrap());
    let mut out = vec![];
    diff(&info(da.root()), &info(db.root()), "", numeric, &mut out);
    out
}

fn only_file(files: &[upfit_sdk::ExportFile], suffix: &str) -> String {
    files.iter().find(|f| f.path.ends_with(suffix)).unwrap_or_else(|| panic!("no {suffix} in {:?}", files.iter().map(|f| &f.path).collect::<Vec<_>>())).contents.clone()
}

// ------------------------------------------------------------------------ built-ins --

#[test]
fn builtins_embed_exactly_the_repo_folders() {
    for id in ["els", "dls"] {
        let disk = upfit_addons::runtime::read_dir_files(&common::repo().join("addons").join(id)).unwrap();
        let emb = upfit_addons::builtin::get(id).unwrap().file_map();
        assert_eq!(emb.keys().collect::<Vec<_>>(), disk.keys().collect::<Vec<_>>(), "add new addons/{id} files to builtin.rs");
        for (k, v) in &disk {
            assert_eq!(emb[k].replace("\r\n", "\n"), v.replace("\r\n", "\n"), "{id}/{k}");
        }
        let a = load(id);
        assert_eq!(a.manifest().upfit_api, "1.1");
    }
}

#[test]
fn optional_builtins_off_by_default_listed_last_and_on_for_projects_with_data() {
    let root = common::tmp("eld_mgr");
    let mut m = AddonManager::open(&root).unwrap();
    let ids: Vec<&str> = m.list().iter().map(|e| e.manifest.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "modkits", "tool_delta_facing", "tool_light_flash", "tool_lod_rename", "tool_scale_to_size", "tool_siren_materials", "tool_siren_scale", "ulc", "wizard_drawer", "wizard_lightbar",
            // optional: off by default, listed last
            "dls", "els", "fivem_register", "lspdfr_backup", "lvc", "tool_siren_colour"
        ]
    );
    for id in ["fivem_register", "lspdfr_backup", "lvc", "tool_siren_colour"] {
        assert!(!m.get(id).unwrap().enabled, "{id}");
    }
    assert!(!m.get("els").unwrap().enabled && !m.get("dls").unwrap().enabled);
    let s = common::police_scene("p");
    assert!(!m.is_enabled_for("els", &s));
    assert_eq!(m.forms_for(&s).len(), 1, "only ULC shows without ELS / DLS data");
    let els = m.load("els").unwrap();
    let s2 = with_data(&els, s.clone(), &els.defaults());
    assert!(m.is_enabled_for("els", &s2), "a project carrying ELS data enables the optional built-in");
    m.set_enabled("els", false).unwrap();
    assert!(!m.is_enabled_for("els", &s2), "an explicit user switch wins");
    m.set_enabled("dls", true).unwrap();
    assert!(m.is_enabled_for("dls", &s));
}

// --------------------------------------------------------------------------- ELS --

fn els_sample_data(a: &LoadedAddon, s: &Scene) -> Value {
    let mut d = a.data(s);
    let e = &mut d["els"];
    e["description"] = json!("Upfit test car");
    e["author"] = json!("Upfit");
    let ex = e["extras"].as_array_mut().unwrap();
    ex[0]["controlled"] = json!(true);
    ex[0]["env"] = json!(true);
    ex[0]["color"] = json!("blue");
    ex[0]["ox"] = json!(-0.7);
    ex[0]["oy"] = json!(-0.2);
    ex[0]["oz"] = json!(0.5);
    ex[1]["controlled"] = json!(true);
    ex[1]["env"] = json!(true);
    ex[1]["color"] = json!("red");
    ex[1]["ox"] = json!(0.125);
    ex[1]["oz"] = json!(0.5);
    ex[4]["controlled"] = json!(true);
    ex[4]["color"] = json!("amber");
    e["prml_presets"][0]["enabled"] = json!(true);
    e["prml_presets"][0]["pattern"] = json!("132");
    e["secl_presets"][0]["enabled"] = json!(true);
    e["secl_presets"][0]["pattern"] = json!("33");
    e["wrnl_presets"][0]["enabled"] = json!(true);
    e["wrnl_presets"][0]["pattern"] = json!("03");
    d
}

#[test]
fn els_golden_vcf() {
    let a = load("els");
    let s0 = common::police_scene("upfcar");
    let s = with_data(&a, s0.clone(), &els_sample_data(&a, &s0));
    let lml = a.export_files(&s, Layout::Lml).unwrap();
    assert_eq!(lml.len(), 1);
    assert_eq!(lml[0].path, "gamefiles/ELS/pack_default/upfcar.xml");
    golden("els_basic.xml", &lml[0].contents);
    assert!(lml[0].contents.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<!-- ELS VEHICLE CONFIGURATION FILE -->\r\n<vcfroot Description=\"Upfit test car\" Author=\"Upfit\">\r\n"));
    assert!(lml[0].contents.contains("\t\t<Extra02 IsElsControlled=\"true\" AllowEnvLight=\"true\" Color=\"red\" OffsetX=\"0.125\" OffsetY=\"0.00\" OffsetZ=\"0.50\" />\r\n"));
    let fivem = a.export_files(&s, Layout::Fivem).unwrap();
    assert_eq!(fivem.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["els/upfcar.xml", "els/README_ELS.txt"]);
    assert_eq!(fivem[0].contents, lml[0].contents);
    assert!(fivem[1].contents.contains("\"upfcar.xml\","));
}

#[test]
fn els_user_vcfs_round_trip_every_element_attribute_and_value() {
    let a = load("els");
    let mut n = 0;
    for f in ["els/samples/user/hpd1.xml", "els/samples/user/hpd2.xml", "els/samples/user/hpd3.xml", "els/samples/POLICE.xml", "els/samples/FBI2.xml"] {
        let Some(src) = raw(f) else { continue };
        let s0 = common::police_scene("hpd");
        let d = a.import("vcf", &src, &s0).unwrap();
        assert!(a.check_data(&d).is_empty(), "{f}: imported data passes the host form checks: {:?}", a.check_data(&d));
        let s = with_data(&a, s0, &d);
        let out = only_file(&a.export_files(&s, Layout::Lml).unwrap(), "hpd.xml");
        let dd = infoset_diff(&src, &out, false);
        assert!(dd.is_empty(), "{f}: {dd:#?}");
        // stable: import of our own output gives the same data and the same bytes
        let d2 = a.import("vcf", &out, &s).unwrap();
        assert_eq!(d2, a.data(&s), "{f}");
        let s2 = with_data(&a, s.clone(), &d2);
        assert_eq!(only_file(&a.export_files(&s2, Layout::Lml).unwrap(), "hpd.xml"), out, "{f}");
        n += 1;
    }
    if raw("els/samples/user/hpd1.xml").is_some() {
        assert!(n >= 4);
        // values from a user's file
        let src = raw("els/samples/user/hpd1.xml").unwrap();
        let d = a.import("vcf", &src, &common::police_scene("x")).unwrap();
        let e = &d["els"];
        assert_eq!(e["prml_extras_lstg2"], "1and4");
        assert_eq!(e["secl_format"], "traf");
        assert_eq!(e["secl_disable_lstg3"], true);
        assert_eq!(e["wrnl_presets"][0]["pattern"], "03", "leading zero kept");
        assert_eq!(e["prml_presets"][1]["pattern"], "132");
        assert_eq!(e["extras"][10]["controlled"], true);
        assert_eq!(e["extras"][10]["color"], "");
        assert_eq!(e["extras"][6]["color"], "amber");
        assert_eq!(e["author"], Document::parse(&src).unwrap().root().attr("Author").unwrap());
    }
}

#[test]
fn els_import_rejects_garbage_and_other_roots() {
    let a = load("els");
    let s = common::police_scene("x");
    assert!(a.import("vcf", "not xml at all <", &s).is_err());
    let e = a.import("vcf", "<Model><Sirens/></Model>", &s).unwrap_err().to_string();
    assert!(e.contains("vcfroot"), "{e}");
}

#[test]
fn els_validators() {
    let a = load("els");
    let s0 = common::police_scene("upfcar");
    let mut d = els_sample_data(&a, &s0);
    let e = &mut d["els"];
    e["extras"][3]["controlled"] = json!(true); // extra_4 not in the model
    e["extras"][1]["env"] = json!(true);
    e["extras"][1]["ox"] = json!(0);
    e["extras"][1]["oy"] = json!(0);
    e["extras"][1]["oz"] = json!(0);
    e["prml_format"] = json!("DRO2");
    e["secl_presets"][0]["pattern"] = json!("999");
    e["wrnl_forced"][0]["pattern"] = json!("x1");
    let s = with_data(&a, s0, &d);
    let f = a.validate(&s).unwrap();
    let codes: Vec<(&str, Severity, Option<usize>)> = f.iter().map(|x| (x.code.as_str(), x.severity, x.item)).collect();
    assert!(codes.contains(&("ELS/E1", Severity::Error, Some(3))), "{codes:?}");
    assert!(codes.contains(&("ELS/W2", Severity::Warning, Some(1))), "{codes:?}");
    assert!(codes.iter().any(|c| c.0 == "ELS/W5"), "{codes:?}");
    assert!(codes.iter().any(|c| c.0 == "ELS/W6"), "{codes:?}");
    assert!(codes.iter().any(|c| c.0 == "ELS/E3"), "{codes:?}");
    assert!(!codes.iter().any(|c| c.0 == "HOST/FORM"), "{codes:?}");
    // the clean sample: only the model's unused light extra (extra 5 is used) and no errors
    let s0 = common::police_scene("upfcar");
    let s = with_data(&a, s0.clone(), &els_sample_data(&a, &s0));
    let f = a.validate(&s).unwrap();
    assert!(f.iter().all(|x| x.severity != Severity::Error), "{f:?}");
}

#[test]
fn els_preview_states_play_patterns() {
    let a = load("els");
    let s0 = common::police_scene("upfcar");
    let s = with_data(&a, s0.clone(), &els_sample_data(&a, &s0));
    let st = a.preview_states(&s).unwrap();
    let ids: Vec<&str> = st.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(&ids[..4], ["off", "stage1", "stage2", "stage3"]);
    assert_eq!(st[0].extras_off, vec![1, 2, 5]);
    // stage 1 = secondary (7-9: none controlled here) -> primaries off
    assert!(st[1].extras_on.is_empty());
    assert_eq!(st[1].extras_off, vec![1, 2, 5]);
    // stage 2 = + primary: extras 1, 2 flash wig-wag, the sirens under them follow in the extras' colours
    let p = st[2].pattern.as_ref().unwrap();
    assert_eq!(st[2].extras_on, vec![1, 2]);
    assert_eq!(p.extras.iter().map(|t| (t.id, t.sequencer)).collect::<Vec<_>>(), [(1, 0xCCCCCCCC), (2, 0x33333333)]);
    assert_eq!(p.sirens.iter().map(|t| (t.id, t.color.clone().unwrap())).collect::<Vec<_>>(), [(1, "#0000FF".into()), (2, "#0000FF".into()), (3, "#FF0000".into())]);
    assert_eq!(p.bpm, 480);
    assert!(p.note.contains("approximation"));
    // stage 3 = + warning (extra 5)
    assert!(st[3].extras_on.contains(&5));
    // frames differ over time: the pattern really is time-varying
    let lit_at = |step: usize| p.extras.iter().filter(|t| upfit_sdk::seq_bit(t.sequencer, step)).map(|t| t.id).collect::<Vec<_>>();
    assert_ne!(lit_at(0), lit_at(2));
}

#[test]
fn els_actions() {
    let a = load("els");
    let s0 = common::police_scene("upfcar");
    let mut d = a.data(&s0);
    d["els"]["extras"][0]["at"] = json!("siren2");
    let s = with_data(&a, s0, &d);
    let r = a.run_action("offsets_from_nodes", &s).unwrap();
    let e = &r.data.unwrap()["els"]["extras"][0];
    // siren2 sits at local (0.5, -0.2, 1.55) under extra_1: world difference = that offset
    assert_eq!((e["ox"].as_f64().unwrap(), e["oy"].as_f64().unwrap(), e["oz"].as_f64().unwrap()), (0.5, -0.2, 1.55));
    let r = a.run_action("light_extras", &s).unwrap();
    let d = r.data.unwrap();
    let on: Vec<usize> = d["els"]["extras"].as_array().unwrap().iter().enumerate().filter(|(_, r)| r["controlled"] == true).map(|(i, _)| i + 1).collect();
    assert_eq!(on, [1, 2, 5, 10], "every model extra with lights");
}

// --------------------------------------------------------------------------- DLS --

/// A form that uses every stage source and the traffic advisor.
fn dls_sample(a: &LoadedAddon, s0: &Scene, format: &str) -> Value {
    let mut d = a.data(s0);
    assert_eq!(d["dls"]["format"], "2", "DLS 2 is the default, also for projects saved before the field existed");
    d["dls"]["format"] = json!(format);
    let st = d["dls"]["stages"].as_array_mut().unwrap();
    st[0]["lit"] = json!("1-2"); // stage 1: project setting, only sirens 1-2
    st[1]["source"] = json!("pattern");
    st[1]["vanilla"] = json!("1"); // project lights + vanilla 1's pattern
    st[2]["source"] = json!("vanilla");
    st[2]["vanilla"] = json!("4");
    st[2]["bpm"] = json!(300);
    d["dls"]["ta_type"] = json!("three");
    d["dls"]["ta_l"] = json!(1);
    d["dls"]["ta_c"] = json!(3);
    d["dls"]["ta_r"] = json!(2);
    d
}

/// Element paths and `path@attribute` of a document.
fn shape(e: &Element, at: &str, out: &mut std::collections::BTreeSet<String>) {
    let p = format!("{at}/{}", e.name);
    for a in &e.attrs {
        out.insert(format!("{p}@{}", a.name));
    }
    for k in e.elements() {
        shape(k, &p, out);
    }
    out.insert(p);
}

fn shape_of(xml: &str) -> std::collections::BTreeSet<String> {
    let mut o = Default::default();
    shape(Document::parse(xml).unwrap().root(), "", &mut o);
    o
}

/// What DLS 2 reads outside the siren blocks, written down by hand from its loader classes (DLSModel.cs,
/// ModeConditions.cs, commit 3b11e0e), so the check also runs where the downloaded sources are absent.
const DLS2_READS: &str = "/Model /Model@vehicles /Model/Audio /Model/Audio/AudioModes /Model/Audio/AudioModes/AudioMode /Model/Audio/AudioModes/AudioMode@name \
/Model/Audio/AudioModes/AudioMode/Yield /Model/Audio/AudioModes/AudioMode/Yield@enabled /Model/Audio/AudioModes/AudioMode/Sound \
/Model/Audio/AudioControlGroups /Model/Audio/AudioControlGroups/AudioControlGroup /Model/Audio/AudioControlGroups/AudioControlGroup@name \
/Model/Audio/AudioControlGroups/AudioControlGroup@cycle /Model/Audio/AudioControlGroups/AudioControlGroup@rev_cycle /Model/Audio/AudioControlGroups/AudioControlGroup@toggle \
/Model/Audio/AudioControlGroups/AudioControlGroup@exclusive /Model/Audio/AudioControlGroups/AudioControlGroup/AudioModes \
/Model/Audio/AudioControlGroups/AudioControlGroup/AudioModes/AudioMode /Model/Audio/AudioControlGroups/AudioControlGroup/AudioModes/AudioMode@toggle \
/Model/Audio/AudioControlGroups/AudioControlGroup/AudioModes/AudioMode@hold /Model/Modes /Model/Modes/Mode /Model/Modes/Mode@name /Model/Modes/Mode/Yield \
/Model/Modes/Mode/Yield@enabled /Model/Modes/Mode/Requirements /Model/Modes/Mode/Requirements/LightMode /Model/Modes/Mode/Requirements/LightMode@name \
/Model/Modes/Mode/Requirements/LightMode@active /Model/Modes/Mode/Sequences /Model/Modes/Mode/Sequences/Item /Model/Modes/Mode/Sequences/Item@id \
/Model/Modes/Mode/Sequences/Item@sequence /Model/ControlGroups /Model/ControlGroups/ControlGroup /Model/ControlGroups/ControlGroup@name \
/Model/ControlGroups/ControlGroup@cycle /Model/ControlGroups/ControlGroup@rev_cycle /Model/ControlGroups/ControlGroup@toggle /Model/ControlGroups/ControlGroup@exclusive \
/Model/ControlGroups/ControlGroup/Modes /Model/ControlGroups/ControlGroup/Modes/Mode /Model/ControlGroups/ControlGroup/Modes/Mode@toggle";

/// Key names in the DLS.ini DLS 2 ships with.
const DLS2_KEYS: [&str; 14] = [
    "CYCLE_STAGES", "REVERSE_CYCLE_STAGES", "TOGGLE_STAGES", "TOGGLE_STAGE3", "CYCLE_TA", "REVERSE_CYCLE_TA", "AUDIO_HORN", "TOGGLE_SIREN", "CYCLE_SIREN", "REVERSE_CYCLE_SIREN",
    "AUDIO_SIREN1_MANUAL", "AUDIO_SIREN1", "AUDIO_SIREN2", "AUDIO_SIREN3",
];

/// The rules by which DLS 2 accepts a file and finds its parts (Loaders.cs, ManagedVehicle.cs).
fn assert_dls2_accepts(xml: &str, car: &str) {
    let doc = Document::parse(xml).unwrap();
    let r = doc.root();
    assert_eq!((r.name.as_str(), r.attr("vehicles")), ("Model", Some(car)), "no `vehicles`: DLS 2 skips the file");
    let known: Vec<&str> = DLS2_READS.split_whitespace().collect();
    // the siren block is a carcols item without id / name
    let mut siren = Default::default();
    let item = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|x| x.id == 13).unwrap().to_element();
    for k in item.elements().filter(|k| k.name != "id" && k.name != "name") {
        shape(k, "/Model/Modes/Mode/SirenSettings", &mut siren);
    }
    for p in shape_of(xml) {
        assert!(known.contains(&p.as_str()) || siren.contains(&p) || p == "/Model/Modes/Mode/SirenSettings", "DLS 2 does not read {p}");
    }
    let names = |e: Option<&Element>| -> Vec<String> { e.map(|e| e.elements().map(|m| m.attr("name").unwrap().to_string()).collect()).unwrap_or_default() };
    let audio = r.child("Audio");
    for (modes, groups, list) in [(r.child("Modes"), r.child("ControlGroups"), "Modes"), (audio.and_then(|a| a.child("AudioModes")), audio.and_then(|a| a.child("AudioControlGroups")), "AudioModes")] {
        let have = names(modes);
        assert_eq!(have.iter().collect::<std::collections::BTreeSet<_>>().len(), have.len(), "names must differ: {have:?}");
        for g in groups.iter().flat_map(|g| g.elements()) {
            let rows: Vec<&Element> = g.child(list).unwrap().elements().collect();
            assert!(!rows.is_empty());
            for m in rows.iter().flat_map(|m| m.text_trim().split(',').map(|x| x.trim().to_string()).collect::<Vec<_>>()) {
                assert!(have.contains(&m), "a control group names `{m}`, which is not a mode: {have:?}");
            }
            for e in rows.into_iter().chain([g]) {
                for k in ["cycle", "rev_cycle", "toggle", "hold"].iter().filter_map(|k| e.attr(k)) {
                    assert!(DLS2_KEYS.contains(&k), "{k}");
                }
            }
        }
    }
    let lights = names(r.child("Modes"));
    for m in r.child("Modes").unwrap().elements() {
        for c in m.child("Requirements").iter().flat_map(|q| q.elements()) {
            assert!(lights.contains(&c.attr("name").unwrap().to_string()), "a condition on a missing mode is never met");
        }
        let mut seen = std::collections::BTreeSet::new();
        for q in m.child("Sequences").iter().flat_map(|q| q.elements()) {
            assert!(seen.insert(q.attr("id").unwrap().parse::<u32>().unwrap()));
            let bits = q.attr("sequence").unwrap();
            assert!(bits.len() == 32 && bits.chars().all(|c| c == '0' || c == '1') && bits.contains('1'));
        }
        // a value of the wrong type makes DLS drop the whole file
        for s in m.child("SirenSettings").iter().flat_map(|s| s.child("sirens")).flat_map(|s| s.elements()) {
            for b in ["scaleFactor", "lightGroup", "flashiness/multiples", "rotation/multiples"] {
                s.path(b).unwrap().value().unwrap().parse::<u8>().unwrap();
            }
            for b in ["flash", "light", "rotate", "flashiness/syncToBpm"] {
                assert!(["true", "false"].contains(&s.path(b).unwrap().value().unwrap()));
            }
        }
    }
}

/// DLS 2 is what the add-on writes, and DLS 2 would load it.
#[test]
fn dls2_file_is_one_dls2_reads() {
    let a = load("dls");
    let s0 = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let mut d = dls_sample(&a, &s0, "2");
    d["dls"]["stages"][4]["use"] = json!(true);
    d["dls"]["ta_auto_enable"] = json!("2, 5");
    d["dls"]["ta_auto_disable"] = json!("1, 4"); // custom stage 1 (4) is not used
    d["dls"]["horn_interrupts"] = json!(true);
    let s = with_data(&a, s0.clone(), &d);
    assert!(a.export_files(&s, Layout::Fivem).unwrap().is_empty(), "DLS is single player only");
    let f = a.export_files(&s, Layout::Lml).unwrap();
    assert_eq!((f.len(), f[0].path.as_str()), (1, "gamefiles/plugins/DLS/upfcar.xml"));
    let x = &f[0].contents;
    golden("dls2_basic.xml", x);
    assert_dls2_accepts(x, "upfcar");
    let doc = Document::parse(x).unwrap();
    let r = doc.root();
    let modes: Vec<&Element> = r.child("Modes").unwrap().elements().collect();
    let name = |e: &&Element| e.attr("name").unwrap().to_string();
    assert_eq!(modes.iter().map(name).collect::<Vec<_>>(), ["Stage 1", "Stage 2", "Stage 3", "Custom 2", "TA Left", "TA Diverge", "TA Right"]);
    assert_eq!(modes[2].child("SirenSettings").unwrap().child("sequencerBpm").unwrap().value(), Some("300"));
    // the arrow is off in stage 1 only: naming the unused custom stage would keep it off for good
    let off: Vec<_> = modes[4].child("Requirements").unwrap().elements().map(|e| e.attr("name").unwrap().to_string()).collect();
    assert_eq!(off, ["Stage 1"]);
    // left: the lit head moves from the right (siren 2) to the left (siren 1); right is the reverse
    let first_on = |m: &Element| {
        let mut v: Vec<(usize, String)> = m.child("Sequences").unwrap().elements().map(|e| (e.attr("sequence").unwrap().find('1').unwrap(), e.attr("id").unwrap().to_string())).collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect::<Vec<_>>()
    };
    assert_eq!((first_on(modes[4]), first_on(modes[6])), (vec!["2".to_string(), "3".into(), "1".into()], vec!["1".to_string(), "3".into(), "2".into()]));
    let stages: Vec<String> = r.path("ControlGroups/ControlGroup/Modes").unwrap().elements().map(|e| e.text_trim()).collect();
    assert_eq!(stages, ["Stage 1", "Stage 2,TA Diverge", "Stage 3", "Custom 2,TA Diverge"]);
    // against the template DLS 2 ships, when it was downloaded
    let t = common::repo().join("docs/dev/reports/raw/fix107/sources/DLSv2/Templates/default.xml");
    match std::fs::read_to_string(&t) {
        Err(_) => eprintln!("SKIP: {} not present", t.display()),
        Ok(t) => {
            let real = shape_of(&t);
            let extra: Vec<_> = shape_of(x).into_iter().filter(|p| !real.contains(p)).collect();
            assert!(extra.is_empty(), "not in the DLS 2 template: {extra:?}");
        }
    }

    // no stage, no sound, a siren used twice as a head: still a file DLS 2 takes
    let mut d = a.data(&s0);
    for i in 0..3 {
        d["dls"]["stages"][i]["use"] = json!(false);
        d["dls"][format!("tone{}", i + 1)] = json!("");
    }
    d["dls"]["tone4"] = json!("");
    d["dls"]["horn"] = json!("");
    d["dls"]["ta_type"] = json!("three");
    d["dls"]["ta_diverge_only"] = json!(true);
    for k in ["ta_l", "ta_r"] {
        d["dls"][k] = json!(1);
    }
    let x = only_file(&a.export_files(&with_data(&a, s0, &d), Layout::Lml).unwrap(), "upfcar.xml");
    assert_dls2_accepts(&x, "upfcar");
    assert!(!x.contains("<Audio>") && !x.contains("TA Left") && x.contains("TA Diverge"));
}

/// Settings only DLS 1.x has are named instead of dropped without a word.
#[test]
fn dls2_says_what_it_leaves_out() {
    let a = load("dls");
    let s0 = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let mut d = dls_sample(&a, &s0, "2");
    d["dls"]["wail_enabled"] = json!(true);
    d["dls"]["siren_ui"] = json!("myskin");
    let f = a.validate(&with_data(&a, s0.clone(), &d)).unwrap();
    let w = f.iter().find(|x| x.code == "DLS/W7").expect("W7");
    assert!(w.message.contains("siren UI folder, wail setup."), "{}", w.message);
    assert!(!f.iter().any(|x| x.code == "DLS/E6"), "{f:?}");
    d["dls"]["format"] = json!("1");
    let f = a.validate(&with_data(&a, s0.clone(), &d)).unwrap();
    assert!(f.iter().any(|x| x.code == "DLS/E6") && !f.iter().any(|x| x.code == "DLS/W7"), "{f:?}");
    // the button of the other version reads the file too
    assert_eq!(a.import("dls_xml", "<Model vehicles=\"upfcar\"><Modes/></Model>", &s0).unwrap()["dls"]["format"], "2");
}

fn notes(d: &Value) -> Vec<String> {
    d["dls"]["left_out"].as_str().unwrap().lines().map(str::to_string).collect()
}

/// What Upfit wrote comes back as it was, and the second file is the first one.
#[test]
fn dls2_own_export_round_trips() {
    let a = load("dls");
    let s0 = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let base = dls_sample(&a, &s0, "2");
    let sets: Vec<Vec<(&str, Value)>> = vec![
        vec![],
        vec![("horn_interrupts", json!(true)), ("ta_auto_enable", json!("2, 5")), ("ta_auto_disable", json!("1")), ("ta_direction", json!("left"))],
        vec![("tone2", json!("")), ("tone4", json!("")), ("horn", json!("")), ("ta_diverge_only", json!(true)), ("ta_auto_enable", json!("3"))],
        vec![("tone1", json!("policevehsirens:slow")), ("horn", json!("a&b:<horn>")), ("ta_type", json!("off"))],
        vec![("tone1", json!("")), ("tone2", json!("")), ("tone3", json!("")), ("tone4", json!(""))],
        // a siren used for two heads, a head without a siren
        vec![("ta_l", json!(5)), ("ta_c", json!(5)), ("ta_r", json!(6))],
        vec![("ta_l", json!(5)), ("ta_c", json!(6)), ("ta_r", json!(5)), ("ta_diverge_only", json!(true))],
        vec![("ta_c", Value::Null)],
        vec![("ta_type", json!("six")), ("ta_el", json!(9)), ("ta_cl", json!(8)), ("ta_cr", json!(7)), ("ta_er", json!(6)), ("ta_r", json!(5))],
        vec![("ta_type", json!("four")), ("ta_cl", json!(8)), ("ta_cr", json!(7)), ("ta_diverge_only", json!(true)), ("ta_auto_disable", json!("1, 2, 3"))],
        vec![("ta_type", json!("five")), ("ta_cl", json!(8)), ("ta_cr", json!(8))],
    ];
    for (n, set) in sets.iter().enumerate() {
        for used in [vec![0, 1, 2], vec![0, 1, 2, 3, 4], vec![1, 4], vec![2], vec![]] {
            let mut d = base.clone();
            for (k, v) in set {
                d["dls"][*k] = v.clone();
            }
            for i in 0..5 {
                d["dls"]["stages"][i]["use"] = json!(used.contains(&i));
            }
            let s = with_data(&a, s0.clone(), &d);
            let x = only_file(&a.export_files(&s, Layout::Lml).unwrap(), "upfcar.xml");
            let back = a.import("dls2_xml", &x, &s).unwrap();
            assert!(notes(&back).is_empty(), "set {n}, stages {used:?}: {:#?}", notes(&back));
            assert!(a.check_data(&back).is_empty(), "{:?}", a.check_data(&back));
            let s2 = with_data(&a, s0.clone(), &back);
            let y = only_file(&a.export_files(&s2, Layout::Lml).unwrap(), "upfcar.xml");
            assert!(x == y, "set {n}, stages {used:?}: {:#?}", infoset_diff(&x, &y, false));
        }
    }
    // the stage that plays the car's own setting still does, so the Lighting tab goes on changing it
    let mut d = base.clone();
    d["dls"]["stages"][0]["lit"] = json!("");
    let x = only_file(&a.export_files(&with_data(&a, s0.clone(), &d), Layout::Lml).unwrap(), "upfcar.xml");
    let back = a.import("dls2_xml", &x, &s0).unwrap();
    assert_eq!((&back["dls"]["stages"][0]["source"], &back["dls"]["stages"][2]["source"]), (&json!("project"), &json!("imported")));
}

/// A hand-made file: other names, item ids, sequences, and things Upfit has no place for.
const DLS2_HAND: &str = r#"<?xml version="1.0"?>
<!-- my truck -->
<Model vehicles="truck1, truck2">
  <PatternSync>fleet</PatternSync>
  <Audio><AudioModes>
    <AudioMode name="Airhorn"><Sound soundset="SET_A">blast</Sound></AudioMode>
    <AudioMode name="Slow"><Yield enabled="true"/><Sound soundset="SET_A">slow</Sound></AudioMode>
    <AudioMode name="Fast"><Yield enabled="false"/><Sound soundset="SET_A" soundbank="BANK">fast</Sound></AudioMode>
  </AudioModes><AudioControlGroups>
    <AudioControlGroup name="Tones" cycle="MY_KEY"><AudioModes><AudioMode toggle="AUDIO_SIREN1">Slow</AudioMode><AudioMode>Fast</AudioMode></AudioModes></AudioControlGroup>
    <AudioControlGroup name="Horn"><AudioModes><AudioMode hold="AUDIO_HORN">Airhorn</AudioMode><AudioMode>Slow, Fast</AudioMode></AudioModes></AudioControlGroup>
  </AudioControlGroups></Audio>
  <Modes>
    <Mode name="Code 2"><Extras><Extra id="3" enabled="true"/></Extras>
      <SirenSettings><sequencerBpm value="333"/><sparkle value="1"/>
        <sirens><Item id="2, 4"><flashiness><sequencer value="7"/></flashiness><glow value="2"/></Item></sirens></SirenSettings></Mode>
    <Mode name="Code 3"><Sequences><Item id="1,leftHeadLight" sequence="10"/><Item id="2" sequence="110"/></Sequences></Mode>
    <Mode name="Arrow Left"><Requirements><LightMode name="Code 3" active="false"/><Driver has_driver="true"/></Requirements>
      <Sequences><Item id="7" sequence="11000000110000001100000011000000"/><Item id="8" sequence="00110000001100000011000000110000"/><Item id="9" sequence="00001100000011000000110000001100"/></Sequences></Mode>
    <Mode name="Brakes"><Triggers><Braking status="true"/></Triggers><Sequences><Item id="5" sequence="1"/></Sequences></Mode>
  </Modes>
  <ControlGroups><ControlGroup name="Lights" cycle="CYCLE_STAGES"><Modes><Mode>Code 2, Arrow Left</Mode><Mode>Code 3, Brakes</Mode></Modes></ControlGroup></ControlGroups>
  <Mystery level="9"/>
</Model>"#;

#[test]
fn dls2_import_lists_what_it_cannot_keep() {
    let a = load("dls");
    let s0 = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let got = a.import("dls2_xml", DLS2_HAND, &s0).unwrap();
    assert!(a.check_data(&got).is_empty(), "{:?}", a.check_data(&got));
    let d = &got["dls"];
    assert_eq!((&d["horn"], &d["tone1"], &d["tone2"], &d["tone3"]), (&json!("SET_A:blast"), &json!("SET_A:slow"), &json!("SET_A:fast"), &json!("")));
    assert_eq!(d["horn_interrupts"], true);
    assert_eq!([0, 1, 2, 3, 4].map(|i| d["stages"][i]["use"] == true), [true, true, false, false, false]);
    // stage 1: the car's own values where the file has none
    let own = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|x| x.id == 13).unwrap();
    let st = &d["stages"][0]["imported"];
    assert_eq!((&st["sequencer_bpm"], st["sirens"].as_array().unwrap().len()), (&json!(333), 4));
    assert_eq!((&st["sirens"][1]["flashiness"]["sequencer"], &st["sirens"][3]["flashiness"]["sequencer"]), (&json!(7), &json!(7)));
    assert_eq!(st["sirens"][0]["flashiness"]["sequencer"], json!(own.sirens[0].flashiness.sequencer));
    // stage 2: sequences only, short ones repeat
    let st = &d["stages"][1]["imported"];
    assert_eq!((&st["sirens"][0]["flashiness"]["sequencer"], &st["left_head_light"]), (&json!(0xAAAA_AAAAu32), &json!(0xAAAA_AAAAu32)), "{st}");
    // the arrow starts at siren 7, so that is the right end
    assert_eq!((&d["ta_type"], &d["ta_l"], &d["ta_c"], &d["ta_r"]), (&json!("three"), &json!(9), &json!(8), &json!(7)));
    assert_eq!((&d["ta_auto_enable"], &d["ta_direction"], &d["ta_auto_disable"]), (&json!("1"), &json!("left"), &json!("2")));
    let n = notes(&got);
    for want in [
        "truck1, truck2", "PatternSync", "fleet", "Mystery", "level=\"9\"", "Brakes", "Extras", "<sparkle>", "<glow>", "soundbank=\"BANK\"", "cycle=\"MY_KEY\"", "enabled=\"false\"", "Driver",
        "\"Code 2\" is called \"Stage 1\"", "3 steps", "own patterns are replaced", "TA Right", "Comments", "lightFalloffMax", "sirens 1, 3", "name=\"Lights\"", "also switched on Brakes",
    ] {
        assert!(n.iter().any(|x| x.contains(want)), "`{want}` is not listed: {n:#?}");
    }
    let s = with_data(&a, s0.clone(), &got);
    assert!(a.validate(&s).unwrap().iter().any(|f| f.code == "DLS/W9"));
    let x = only_file(&a.export_files(&s, Layout::Lml).unwrap(), "upfcar.xml");
    assert_dls2_accepts(&x.replace(" soundset=\"SET_A\"", ""), "upfcar");
    // read again, nothing is left to say and the file stays the same
    let again = a.import("dls2_xml", &x, &s0).unwrap();
    assert!(notes(&again).is_empty(), "{:#?}", notes(&again));
    assert_eq!(only_file(&a.export_files(&with_data(&a, s0, &again), Layout::Lml).unwrap(), "upfcar.xml"), x);
}

/// The template both versions ship, when it was downloaded.
#[test]
fn dls2_template_imports() {
    let a = load("dls");
    let s0 = with_vanilla_sirens(common::police_scene("police"), 13);
    for v in ["DLSv2", "DLSv2_21"] {
        let p = common::repo().join(format!("docs/dev/reports/raw/fix107/sources/{v}/Templates/default.xml"));
        let Ok(src) = std::fs::read_to_string(&p) else {
            eprintln!("SKIP: {} not present", p.display());
            continue;
        };
        let got = a.import("dls2_xml", &src, &s0).unwrap();
        let n = notes(&got);
        println!("{v}: {n:#?}");
        let d = &got["dls"];
        for i in 0..3 {
            assert_eq!((&d["stages"][i]["use"], d["stages"][i]["imported"]["sirens"].as_array().unwrap().len()), (&json!(true), 20));
        }
        assert_eq!((&d["ta_type"], &d["ta_l"], &d["ta_r"]), (&json!("four"), &json!(11), &json!(14)));
        assert_eq!((&d["ta_auto_enable"], &d["ta_direction"]), (&json!("2"), &json!("diverge")));
        assert!(d["horn"].as_str().unwrap().contains(':') && d["horn_interrupts"] == true);
        // every mode of the file is a stage, an arrow, or in the list
        let doc = Document::parse(&src).unwrap();
        for m in doc.root().child("Modes").unwrap().elements().map(|m| m.attr("name").unwrap().to_string()) {
            let kept = ["Stage 1", "Stage 2", "Stage 3", "TA Left", "TA Diverge", "TA Right"].contains(&m.as_str());
            assert!(kept || n.iter().any(|x| x.contains(&format!("\"{m}\""))), "{m} is not listed: {n:#?}");
        }
        // the siren blocks come out as they went in
        let s = with_data(&a, s0.clone(), &got);
        let x = only_file(&a.export_files(&s, Layout::Lml).unwrap(), "police.xml");
        let out = Document::parse(&x).unwrap();
        let block = |d: &Document, i: usize| info(d.root().child("Modes").unwrap().elements().nth(i).unwrap().child("SirenSettings").unwrap());
        for i in 0..3 {
            let mut v = vec![];
            diff(&block(&doc, i), &block(&out, i), "", true, &mut v);
            assert!(v.is_empty(), "{v:#?}");
        }
    }
}

#[test]
fn dls2_import_survives_garbage() {
    let a = load("dls");
    let s0 = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let own = only_file(&a.export_files(&with_data(&a, s0.clone(), &dls_sample(&a, &s0, "2")), Layout::Lml).unwrap(), "upfcar.xml");
    // errors, not crashes
    for (src, want) in [
        ("<Model vehicles=\"a\">".repeat(200_000), "deeper"),
        ("<Model vehicles=\"a\"><Modes>".to_string(), "missing"),
        (own.replace("<sequencerBpm value=\"300\" />", "<sequencerBpm value=\"fast\" />"), "Stage 3"),
        ("x".repeat(5 << 20), "4 MiB"),
    ] {
        let e = a.import("dls2_xml", &src, &s0).unwrap_err().to_string();
        assert!(e.contains(want), "{want}: {}", &e[..e.len().min(300)]);
    }
    // odd values: read, and listed where they are not used
    for (body, want) in [
        ("<Modes><Mode name=\"Stage 1\"><Sequences><Item id=\"0,99,-1,1e3,x\" sequence=\"\"/><Item/></Sequences></Mode></Modes>", "\"99\""),
        ("<Modes><Mode/><Mode name=\"\"><SirenSettings/></Mode><Mode name=\"TA Left\"><Sequences><Item id=\"3\"/></Sequences></Mode></Modes>", "TA Left"),
        ("<Modes/><Modes><Mode name=\"Stage 1\"/></Modes><Audio/><Audio><AudioModes>text</AudioModes></Audio>", "<Audio>"),
        ("<ControlGroups><ControlGroup><Modes><Mode>,,</Mode><Mode>nothing</Mode></Modes></ControlGroup></ControlGroups>", "ControlGroup"),
    ] {
        let d = a.import("dls2_xml", &format!("<Model vehicles=\"upfcar\">{body}</Model>"), &s0).unwrap();
        assert!(notes(&d).iter().any(|n| n.contains(want)), "{want}: {:#?}", notes(&d));
        a.export_files(&with_data(&a, s0.clone(), &d), Layout::Lml).unwrap();
    }
    // the list has an end
    let d = a.import("dls2_xml", &format!("<Model vehicles=\"upfcar\"><Modes>{}</Modes></Model>", "<Mode name=\"é\"><Triggers a=\"1\"/></Mode>".repeat(900)), &s0).unwrap();
    assert!(notes(&d).len() == 200 && notes(&d)[199] == "and 701 more", "{:?}", notes(&d).last());
    // our own file cut or damaged anywhere
    let mut seed = 12345u32;
    for _ in 0..60 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let at = seed as usize % own.len();
        let _ = a.import("dls2_xml", &own[..at], &s0);
        let end = (at + 1 + (seed >> 16) as usize % 40).min(own.len());
        let _ = a.import("dls2_xml", &format!("{}{}", &own[..at], &own[end..]), &s0);
    }
}

#[test]
fn dls1_golden_with_stage_picker_sources() {
    let a = load("dls");
    let s0 = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let d = dls_sample(&a, &s0, "1");
    let s = with_data(&a, s0, &d);
    assert!(a.export_files(&s, Layout::Fivem).unwrap().is_empty(), "DLS is single player only");
    let f = a.export_files(&s, Layout::Lml).unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].path, "gamefiles/plugins/DLS/upfcar.xml");
    golden("dls_basic.xml", &f[0].contents);
    let doc = Document::parse(&f[0].contents).unwrap();
    let sir = doc.root().child("Sirens").unwrap();
    assert_eq!(sir.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Stage1", "Stage2", "Stage3", "CustomStage1", "CustomStage2"]);
    let s1 = sir.child("Stage1").unwrap();
    assert!(s1.child("id").is_none() && s1.child("name").is_none(), "DLS stages carry no id / name");
    // stage blocks are the carcols writer's own output: same element sequence as a carcols Item
    let carcols_item = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|x| x.id == 13).unwrap().to_element();
    let names = |e: &Element| e.elements().map(|x| x.name.clone()).filter(|n| n != "id" && n != "name").collect::<Vec<_>>();
    assert_eq!(names(s1), names(&carcols_item));
    // lit mask: sirens 3+ dark in stage 1
    let seqs: Vec<u32> = s1.child("sirens").unwrap().elements().map(|it| it.path("flashiness/sequencer").unwrap().value().unwrap().parse().unwrap()).collect();
    assert!(seqs[2..].iter().all(|&x| x == 0) && seqs[..2].iter().any(|&x| x != 0), "{seqs:?}");
    assert_eq!(sir.child("Stage3").unwrap().child("sequencerBpm").unwrap().value(), Some("300"));
    let ta = doc.root().child("TrafficAdvisory").unwrap();
    assert_eq!(ta.child("L").unwrap().text_trim(), "1");
    assert_eq!(ta.child("EL").unwrap().text_trim(), "");
}

#[test]
fn dls_template_round_trips() {
    let Some(src) = raw("dls/samples/police.xml") else { return };
    let a = load("dls");
    let s0 = common::police_scene("police");
    let d = a.import("dls_xml", &src, &s0).unwrap();
    assert!(a.check_data(&d).is_empty(), "{:?}", a.check_data(&d));
    assert_eq!(d["dls"]["stages"][0]["source"], "imported");
    assert_eq!(d["dls"]["stages"][3]["use"], false);
    assert_eq!(d["dls"]["keep_stage_settings"], true);
    assert_eq!(d["dls"]["format"], "1", "an imported 1.x file is written back as 1.x");
    let s = with_data(&a, s0, &d);
    let out = only_file(&a.export_files(&s, Layout::Lml).unwrap(), "police.xml");
    let dd = infoset_diff(&src, &out, true);
    assert!(dd.is_empty(), "{dd:#?}");
    // 3 stages x 20 sirens survive
    assert_eq!(out.matches("<Item>").count(), 60);
    // stable on a second pass (bytes)
    let d2 = a.import("dls_xml", &out, &s).unwrap();
    let s2 = with_data(&a, s.clone(), &d2);
    assert_eq!(only_file(&a.export_files(&s2, Layout::Lml).unwrap(), "police.xml"), out);
}

#[test]
fn dls_validators_and_preview() {
    let a = load("dls");
    // no project siren setting: stages on "project" cannot play
    let s0 = common::police_scene("upfcar");
    let mut d = a.data(&s0);
    d["dls"]["format"] = json!("1"); // the 1.x rules; DLS 2 has its own tests above
    let s = with_data(&a, s0.clone(), &d);
    let f = a.validate(&s).unwrap();
    assert_eq!(f.iter().filter(|x| x.code == "DLS/E1").count(), 3, "{f:?}");
    assert!(a.export_files(&s, Layout::Lml).is_err(), "export refuses an unplayable stage");
    let s0 = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let mut d = a.data(&s0);
    d["dls"]["format"] = json!("1");
    d["dls"]["ta_type"] = json!("four");
    d["dls"]["ta_l"] = json!(9);
    d["dls"]["ta_auto_enable"] = json!("1, x");
    d["dls"]["wail_enabled"] = json!(true);
    d["dls"]["stages"][0]["lit"] = json!("1-");
    let s = with_data(&a, s0, &d);
    let f = a.validate(&s).unwrap();
    let codes: Vec<&str> = f.iter().map(|x| x.code.as_str()).collect();
    for c in ["DLS/E1", "DLS/E3", "DLS/E5", "DLS/E6", "DLS/W6", "DLS/W1"] {
        assert!(codes.contains(&c), "{c} in {codes:?}");
    }
    // preview: each used stage plays its own siren setting
    let mut d = a.data(&s);
    d["dls"]["stages"][0]["lit"] = json!("");
    d["dls"]["stages"][1]["source"] = json!("vanilla");
    d["dls"]["stages"][1]["vanilla"] = json!("1");
    let s = with_data(&a, s, &d);
    let st = a.preview_states(&s).unwrap();
    let ids: Vec<&str> = st.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(&ids[..4], ["off", "stage1", "stage2", "stage3"]);
    let p2 = st[2].pattern.as_ref().unwrap();
    let ss: upfit_meta::carcols::SirenSetting = serde_json::from_value(p2.siren_setting.clone().unwrap()).unwrap();
    let v1 = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|x| x.id == 1).unwrap();
    assert_eq!(ss.sirens[0].flashiness.sequencer, v1.sirens[0].flashiness.sequencer);
    assert_eq!(p2.bpm, v1.sequencer_bpm);
    assert!(ids.contains(&"ta_left") && ids.contains(&"ta_right"));
}

// --------------------------------------------------------------------- packages --

fn pkg(name: &str, s: &Scene, m: &AddonManager) -> PackageOptions {
    let mut o = PackageOptions::new(common::fake_export(name), name);
    o.out_dir = common::tmp("eld_pkg");
    o.contributors = Contributors(m.contributor(s));
    o
}

#[test]
fn packages_with_els_and_dls_and_byte_identical_without_data() {
    let root = common::tmp("eld_pkg_root");
    let m = AddonManager::open(&root).unwrap();
    let els = m.load("els").unwrap();
    let dls = m.load("dls").unwrap();
    // no add-on data: identical to a package built without contributors at all
    let plain = with_vanilla_sirens(common::police_scene("upfcar"), 13);
    let mut base = PackageOptions::new(common::fake_export("upfcar"), "upfcar");
    base.out_dir = common::tmp("eld_pkg_base");
    let r0 = build_package(&base).unwrap();
    let o = pkg("upfcar", &plain, &m);
    assert!(o.contributors.0.is_empty());
    let r1 = build_package(&o).unwrap();
    assert_eq!(common::tree(&r0.lml_dir), common::tree(&r1.lml_dir));
    assert_eq!(common::tree(&r0.fivem_dir), common::tree(&r1.fivem_dir));
    assert!(!std::fs::read_to_string(r1.lml_dir.join("install.xml")).unwrap().contains("ResourceFolders"));
    // with ELS + DLS data
    let s = with_data(&els, plain.clone(), &els_sample_data(&els, &plain));
    let s = with_data(&dls, s.clone(), &dls.data(&s));
    let o = pkg("upfcar", &s, &m);
    assert_eq!(o.contributors.0.len(), 2, "both optional built-ins contribute for a project carrying their data");
    let r = build_package(&o).unwrap();
    let ix = std::fs::read_to_string(r.lml_dir.join("install.xml")).unwrap();
    assert!(ix.contains("  </Addons>\n  <ResourceFolders>\n    <GameFolder>gamefiles</GameFolder>\n  </ResourceFolders>\n</EasyInstall>\n"), "{ix}");
    assert!(r.lml_dir.join("gamefiles/ELS/pack_default/upfcar.xml").is_file());
    assert!(r.lml_dir.join("gamefiles/plugins/DLS/upfcar.xml").is_file());
    assert!(r.fivem_dir.join("els/upfcar.xml").is_file());
    assert!(!r.fivem_dir.join("gamefiles").exists());
    assert!(r.files.iter().any(|f| f.0 == "gamefiles/plugins/DLS/upfcar.xml"));
    // core files unchanged apart from install.xml
    let core = |t: Vec<(String, Vec<u8>)>| t.into_iter().filter(|(p, _)| !p.starts_with("gamefiles/") && !p.starts_with("els/") && p != "install.xml").collect::<Vec<_>>();
    assert_eq!(core(common::tree(&r0.lml_dir)), core(common::tree(&r.lml_dir)));
    assert_eq!(upfit_export::package::LML_GAME_FOLDER, upfit_sdk::LML_GAME_FOLDER);
    let _: Option<Arc<dyn PackageContributor>> = None;
}

// ------------------------------------------------------------------- host API v1.1 --

fn sandbox() -> LoadedAddon {
    let mut f = std::collections::BTreeMap::new();
    f.insert("addon.toml".to_string(), "id = \"tt\"\nname = \"t\"\nversion = \"1.0.0\"\nupfit_api = \"1.1\"\n".to_string());
    f.insert("main.lua".to_string(), "return {}".to_string());
    let mut a = LoadedAddon::from_files(f, Default::default()).unwrap();
    a.set_limits(upfit_addons::Limits { instructions: 20_000_000, time: std::time::Duration::from_secs(2), memory: 64 << 20 });
    a
}

#[test]
fn xml_helpers_keep_order_attributes_and_escape() {
    let a = sandbox();
    let v = a
        .eval(
            r##"
        local n = upfit.xml_parse('<?xml version="1.0"?><!-- top --><r b="2" a="&amp;1"><!-- c --><x>t &lt; u</x><y/><x k="v"/></r>', {comments = true})
        local names = {}
        for i, k in ipairs(n.kids) do names[i] = k.name or ("#" .. k.comment) end
        local out = upfit.xml_write(n, {newline = "\n", declaration = false})
        return { n.name, n.attr_order[1], n.attrs.a, names, n.kids[2].text, out,
                 upfit.xml_write({name = "q", attrs = {{"z", "1\"2"}, {"a", "<"}}, text = "a&b"}, {declaration = false, newline = "\n"}),
                 upfit.xml_write({name = "e", pair = true}, {declaration = false, newline = "\n", final_newline = false}),
                 upfit.bits(0xC0000000), upfit.from_bits("11"), upfit.api_minor }"##,
        )
        .unwrap();
    assert_eq!(v[0], "r");
    assert_eq!(v[1], "b", "attribute order kept");
    assert_eq!(v[2], "&1", "values decoded");
    assert_eq!(v[3], json!(["# c ", "x", "y", "x"]));
    assert_eq!(v[4], "t < u");
    assert_eq!(v[5], "<r b=\"2\" a=\"&amp;1\">\n\t<!-- c -->\n\t<x>t &lt; u</x>\n\t<y />\n\t<x k=\"v\" />\n</r>\n");
    assert_eq!(v[6], "<q z=\"1&quot;2\" a=\"&lt;\">a&amp;b</q>\n");
    assert_eq!(v[7], "<e></e>");
    assert_eq!(v[8], "11000000000000000000000000000000");
    assert_eq!(v[9], json!(0xC0000000u32));
    assert_eq!(v[10], 1);
}

#[test]
fn xml_and_siren_helpers_fail_cleanly() {
    let a = sandbox();
    for (code, want) in [
        ("return upfit.xml_parse('<a><b></a>')", "xml_parse"),
        ("return upfit.xml_parse(string.rep('x', 5 * 1024 * 1024))", "4 MiB"),
        ("return upfit.xml_parse(string.rep('<a>', 200) .. string.rep('</a>', 200))", "64"),
        ("return upfit.xml_write({name = 'a b'})", "valid element name"),
        ("return upfit.xml_write({name = 'a', attrs = {['x y'] = '1'}})", "valid attribute name"),
        ("return upfit.xml_write({name = 'a', text = 't', kids = {{name = 'b'}}})", "mixed content"),
        ("return upfit.xml_write({name = 'a', kids = {{comment = 'x -- y'}}})", "--"),
        ("return upfit.siren_block({sirens = 'nope'})", "siren setting"),
        ("return upfit.siren_from_block({name = 'Stage1', kids = {{name = 'sirens', kids = {{name = 'Item'}}}}})", "siren_from_block"),
    ] {
        let e = a.eval(code).unwrap_err().to_string();
        assert!(e.contains(want), "{code}: {e}");
    }
    // a pathological write is still bounded by the limits: no hang, no panic
    let e = a.eval("local n = {name = 'a', kids = {}} for i = 1, 1e9 do n.kids[i] = {name = 'b'} end return upfit.xml_write(n)").unwrap_err();
    assert!(matches!(e, upfit_addons::AddonError::Limit { .. }), "{e}");
    // and the sandbox is still closed
    for code in ["return io.open('x')", "return os.getenv('PATH')", "return require('lfs')"] {
        assert!(a.eval(code).is_err(), "{code}");
    }
}

#[test]
fn siren_block_round_trips_through_the_carcols_writer() {
    let a = sandbox();
    let v13 = serde_json::to_value(upfit_meta::carcols::vanilla_presets().0.into_iter().find(|x| x.id == 13).unwrap()).unwrap();
    let got = a
        .eval(
            r#"
        local s = upfit.vanilla_siren(13)
        local node = upfit.siren_block(s, {tag = "Stage2", drop_id_name = true, siren_comments = true})
        local back, missing = upfit.siren_from_block(node)
        local list = upfit.vanilla_sirens()
        return { node.name, node.kids[1].name, back, #missing, #list > 5, upfit.vanilla_siren(99999) == nil,
                 node.kids[#node.kids].kids[1].kids[1].comment }"#,
        )
        .unwrap();
    assert_eq!(got[0], "Stage2");
    assert_eq!(got[1], "timeMultiplier", "id / name dropped");
    let mut back = got[2].clone();
    back["id"] = v13["id"].clone();
    back["name"] = v13["name"].clone();
    let b: upfit_meta::carcols::SirenSetting = serde_json::from_value(back).unwrap();
    let w: upfit_meta::carcols::SirenSetting = serde_json::from_value(v13).unwrap();
    assert_eq!(b, w);
    assert_eq!(got[3], 0);
    assert_eq!(got[4], true);
    assert_eq!(got[5], true);
    assert_eq!(got[6], " Siren 1 ");
    // DLS skips a file with a number that is no byte: an add-on gets an error, not an adjusted value
    let e = a
        .eval(
            r#"
        local node = upfit.siren_block(upfit.vanilla_siren(13), {})
        for _, k in ipairs(node.kids) do if k.name == "sirens" then
          for _, f in ipairs(k.kids[1].kids) do if f.name == "scaleFactor" then f.attrs.value = "0.01" end end
        end end
        return upfit.siren_from_block(node)"#,
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("scaleFactor is \"0.01\", but it has to be a whole number from 0 to 255") && !e.contains("Upfit uses"), "{e}");
}

#[test]
fn context_v11_full_siren_setting_and_extra_metadata() {
    let s = with_vanilla_sirens(common::police_scene("p"), 13);
    let c = upfit_addons::context::build(&s);
    assert_eq!(c.api_minor, 1);
    let full = c.siren_setting_full.unwrap();
    assert_eq!(full["id"], 13);
    assert_eq!(full["sirens"].as_array().unwrap().len(), 20);
    let e1 = c.extras.iter().find(|e| e.number == 1).unwrap();
    assert_eq!(e1.sirens, vec![1, 2]);
    assert!(e1.light_center.is_none(), "extra_1 has siren bones but no light mesh");
    let e5 = c.extras.iter().find(|e| e.number == 5).unwrap();
    let lc = e5.light_center.unwrap();
    assert!((lc[0] - 0.05).abs() < 1e-3 && (lc[1] - 1.05).abs() < 1e-3 && (lc[2] - 1.0).abs() < 1e-3, "{lc:?}");
}

#[test]
fn preview_pattern_siren_setting_is_checked() {
    let mut f = std::collections::BTreeMap::new();
    f.insert("addon.toml".to_string(), "id = \"pp\"\nname = \"p\"\nversion = \"1.0.0\"\nupfit_api = \"1.1\"\ncapabilities = [\"preview\"]\n".to_string());
    f.insert(
        "main.lua".to_string(),
        "local M = {} function M.preview_states(ctx, data) return { {id = 'a', label = 'A', pattern = {bpm = 300, sirens = {}, extras = {{id = 1, sequencer = 4294967295}}}}, {id = 'b', label = 'B', pattern = {siren_setting = upfit.vanilla_siren(13)}} } end return M".to_string(),
    );
    let a = LoadedAddon::from_files(f, Default::default()).unwrap();
    let st = a.preview_states(&common::police_scene("p")).unwrap();
    assert_eq!(st[0].pattern.as_ref().unwrap().extras[0].sequencer, u32::MAX);
    assert!(st[0].pattern.as_ref().unwrap().sirens.is_empty());
    assert!(st[1].pattern.as_ref().unwrap().siren_setting.is_some());
    let mut f2 = std::collections::BTreeMap::new();
    f2.insert("addon.toml".to_string(), "id = \"pp\"\nname = \"p\"\nversion = \"1.0.0\"\nupfit_api = \"1.1\"\ncapabilities = [\"preview\"]\n".to_string());
    f2.insert("main.lua".to_string(), "local M = {} function M.preview_states() return { {id = 'b', label = 'B', pattern = {siren_setting = {sirens = 3}}} } end return M".to_string());
    let a2 = LoadedAddon::from_files(f2, Default::default()).unwrap();
    assert!(a2.preview_states(&common::police_scene("p")).unwrap_err().to_string().contains("siren_setting"));
}
