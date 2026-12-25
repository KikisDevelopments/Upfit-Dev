//! Re-review of code the security review did not see: DLS 2 import, the
//! backup add-on 0.2, library add-on data and the wizards. A file or project from somebody else
//! may give wrong settings or an error, never a hang, a panic, a path out of the package or a
//! broken XML file in the game's folder.

mod common;
#[path = "../../upfit-limits/support/hostile.rs"]
#[allow(dead_code)]
mod hostile;

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use upfit_addons::{AddonManager, LoadedAddon};
use upfit_library::safe_path::safe_relative_path;
use upfit_sdk::Layout;

const NASTY: &[&str] = &[
    "../../../evil",
    "..\\..\\evil",
    "C:\\Windows\\evil",
    "\\\\localhost\\share\\x",
    "con",
    "a:b",
    "x.",
    "x ",
    "--><evil/><!--",
    "]]></x><evil>",
    "\"/><evil a=\"",
    "<!ENTITY x \"y\">&x;",
    "a\nserver_script 'evil.lua'",
    "a\u{0}b\u{1b}[31m\u{202e}",
    "%s%s%n%1",
    "\u{ffff}\u{fffe}",
    "]]=]..os.execute()..[=[",
    "\"..os.execute()..\"",
    "'..os.execute()..'",
    "x\\",
    "a\nPWNED()",
    "a\rPWNED()",
    "]] PWNED() --[[",
];

/// Lua text without the contents of strings and comments; a string that does not end is an error.
fn lua_code(t: &str) -> Result<String, String> {
    let b = t.as_bytes();
    let long = |i: usize| -> Option<(usize, String)> {
        let eq = b[i + 1..].iter().take_while(|c| **c == b'=').count();
        (b.get(i + 1 + eq) == Some(&b'[')).then(|| (i + 2 + eq, format!("]{}]", "=".repeat(eq))))
    };
    let (mut i, mut out) = (0, String::new());
    while i < b.len() {
        let comment = b[i..].starts_with(b"--");
        let at = if comment { i + 2 } else { i };
        if let Some((from, end)) = (b.get(at) == Some(&b'[')).then(|| long(at)).flatten() {
            i = from + t.get(from..).and_then(|r| r.find(&end)).ok_or("long bracket does not end")? + end.len();
        } else if comment {
            i += b[i..].iter().position(|c| matches!(c, b'\n' | b'\r')).unwrap_or(b.len() - i);
        } else if matches!(b[i], b'"' | b'\'') {
            let q = b[i];
            i += 1;
            while *b.get(i).ok_or("string does not end")? != q {
                if b[i] == b'\n' {
                    return Err("line break in a string".into());
                }
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
            out.push_str("STR");
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    Ok(out)
}

/// Export with this data; every XML file the package would get must parse.
fn check_output(a: &LoadedAddon, data: &Value, what: &str) -> usize {
    check_scene(a, common::police_scene("mycar"), data, what)
}

fn check_scene(a: &LoadedAddon, mut s: upfit_scene::Scene, data: &Value, what: &str) -> usize {
    if let Ok(Some(e)) = a.set_data_edit(&s, data) {
        e.apply(&mut s).unwrap();
    }
    let mut n = 0;
    for layout in [Layout::Lml, Layout::Fivem] {
        let Ok(files) = a.export_files(&s, layout) else { continue };
        for f in files {
            // a folder field (ELS, DLS) can spell an unsafe path: the package builder leaves such a
            // file out (upfit-export/tests/security.rs, s2_ and s3_)
            if safe_relative_path(&f.path).is_err() {
                continue;
            }
            if f.path.ends_with(".xml") {
                upfit_meta::xml::Document::parse(&f.contents).unwrap_or_else(|e| panic!("{what}: {} does not parse: {e}\n{}", f.path, f.contents));
                assert!(!f.contents.contains("<evil"), "{what}: {}", f.path);
            }
            if f.path.ends_with(".lua") {
                // a server runs these: text from the project may only be inside strings and comments
                let code = lua_code(&f.contents).unwrap_or_else(|e| panic!("{what}: {}: {e}\n{}", f.path, f.contents));
                assert!(!["evil", "execute", "PWNED"].iter().any(|w| code.contains(w)), "{what}: {}\n{code}", f.path);
            }
            for l in &f.fxmanifest {
                assert!(!l.contains("evil"), "{what}: {l:?}");
            }
            n += 1;
        }
    }
    n
}

fn golden(n: &str) -> String {
    std::fs::read_to_string(common::repo().join("crates/upfit-addons/tests/golden").join(n)).unwrap()
}

/// Every importer of every built-in add-on, with damaged and hostile files.
#[test]
fn importers_of_the_built_in_addons() {
    let m = AddonManager::open(common::tmp("rr_import")).unwrap();
    let good = [
        ("dls", "dls2_xml", golden("dls2_basic.xml")),
        ("dls", "dls_xml", golden("dls_basic.xml")),
        ("els", "vcf", golden("els_basic.xml")),
        ("ulc", "ulc_lua", golden("ulc_basic.lua")),
        ("lvc", "sirens_lua", "SIREN_ASSIGNMENTS = { ['mycar'] = {1, 2, 3, 4} }".into()),
    ];
    let listed: usize = m.list().iter().filter(|e| !e.native).filter_map(|e| m.load(e.id()).ok()).map(|a| a.spec().importers.len()).sum();
    assert!(listed <= good.len(), "a new importer needs a sample here: {listed}");
    let s = common::police_scene("mycar");
    let mut read = 0;
    for (id, importer, text) in &good {
        let a = m.load(id).unwrap();
        let mut texts: Vec<String> = vec!["".into(), "<".into(), "<a>".repeat(5000), "{".repeat(5000), "\u{feff}".into()];
        for i in 0..150 {
            texts.push(String::from_utf8_lossy(&hostile::mutate(text.as_bytes(), &mut hostile::Rng::new(i))).into_owned());
        }
        for n in NASTY {
            // put the text where a value is
            let e = n.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
            for v in ["value=\"", "name=\"", ">", "label = \"", "'"] {
                texts.push(text.replacen(v, &format!("{v}{e}"), 4));
            }
        }
        for t in &texts {
            let at = Instant::now();
            if let Ok(d) = a.import(importer, t, &s) {
                read += 1;
                check_output(&a, &d, &format!("{id} {importer} {t:.300}"));
            }
            assert!(at.elapsed() < Duration::from_secs(8), "{id} {importer}: {:?}", at.elapsed());
        }
    }
    assert!(read > 100, "most damaged files are still read in part: {read}");
}

/// Hostile text in every text field, also in the rows of lists, of every built-in that exports.
#[test]
fn text_fields_of_the_built_in_addons() {
    let m = AddonManager::open(common::tmp("rr_text")).unwrap();
    let mut files = 0;
    for e in m.list().iter().filter(|e| !e.native) {
        let a = m.load(e.id()).unwrap();
        for n in NASTY {
            let mut d = a.defaults();
            for form in a.forms() {
                for f in form.sections.iter().flat_map(|s| &s.fields) {
                    if let upfit_sdk::FieldKind::Text { .. } = f.kind {
                        d[&form.id][&f.id] = json!(n);
                    }
                }
            }
            if e.id() == "lspdfr_backup" {
                for (k, v) in [("stock", json!(true)), ("ub", json!(true)), ("pr", json!(true)), ("normal_calls", json!(true)), ("officer_models", json!("")), ("units", json!([{ "model": "", "unit_type": "swat", "name": n, "officers": "auto", "crew": 0, "livery": 0 }]))] {
                    d["backup"][k] = v;
                }
            }
            files += check_output(&a, &d, &format!("{} {n:?}", e.id()));
        }
    }
    assert!(files > 100, "{files}");
}

/// Model names: the backup add-on puts them into file names in the game's lspdfr folder.
#[test]
fn backup_refuses_unsafe_model_names() {
    let a = AddonManager::open(common::tmp("rr_model")).unwrap().load("lspdfr_backup").unwrap();
    for n in NASTY.iter().chain(&["", ".", "..", "a/b", "a--b"]) {
        let s = common::police_scene(n);
        let mut s2 = s.clone();
        if let Some(e) = a.set_data_edit(&s, &a.defaults()).unwrap() {
            e.apply(&mut s2).unwrap();
        }
        // `con` alone is no file name here: the files are called agency_upfit_<model>.xml
        for f in a.export_files(&s2, Layout::Lml).unwrap() {
            safe_relative_path(&f.path).unwrap();
            assert_eq!(*n, "con", "{} for {n:?}", f.path);
        }
    }
}

/// Data a library part brings along goes through `merge_part`: wrong types, deep and long values.
#[test]
fn library_part_data() {
    let m = AddonManager::open(common::tmp("rr_part")).unwrap();
    let mut deep = json!(1);
    for _ in 0..100 {
        deep = json!([deep]);
    }
    let long: Vec<Value> = (0..20_000).map(|i| json!({ "id": i, "label": "x" })).collect();
    for e in m.list().iter().filter(|e| !e.native) {
        let a = m.load(e.id()).unwrap();
        let keys: Vec<String> = a.forms().iter().map(|f| f.id.clone()).collect();
        for v in [json!(null), json!(7), json!("x"), json!([1, 2]), deep.clone(), json!(long)] {
            let mut d = json!({});
            for k in &keys {
                d[k] = v.clone();
            }
            // form data of a downloaded project takes the same way
            let at = Instant::now();
            let _ = a.check_data(&d);
            let mut s = common::police_scene("mycar");
            s.props.push((upfit_sdk::data_prop_key(e.id()), d.to_string()));
            let _ = a.data(&s);
            let _ = a.validate(&s);
            let _ = a.export_files(&s, Layout::Lml);
            assert!(at.elapsed() < Duration::from_secs(15), "{}: {:?}", e.id(), at.elapsed());
        }
    }
}

/// The car's own names come from the project too: model, display name and make, parts.
#[test]
fn names_of_the_car() {
    let m = AddonManager::open(common::tmp("rr_names")).unwrap();
    let mut files = 0;
    for e in m.list().iter().filter(|e| !e.native) {
        let a = m.load(e.id()).unwrap();
        for n in NASTY {
            for model in ["mycar", n] {
                let mut s = common::police_scene(model);
                for x in &mut s.nodes {
                    x.name = format!("{}{n}", x.name);
                }
                for k in [upfit_meta::template::PROP_DISPLAY_NAME, upfit_meta::template::PROP_MAKE_NAME] {
                    s.props.push((k.into(), n.to_string()));
                }
                files += check_scene(&a, s, &a.defaults(), &format!("{} {model:?} {n:?}", e.id()));
            }
        }
    }
    assert!(files > 100, "{files}");
}
