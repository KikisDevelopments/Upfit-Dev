//! Add-ons `fivem_register` and `lvc`, loaded from their repo folders: golden files,
//! the emitted Lua parsed and put into the frameworks' real files where those are on disk
//! (docs/dev/reports/raw is not in git; those parts are skipped without it), escaping, checks, the reader
//! of existing LVC entries, and packages (no add-on data = the same bytes).

mod common;

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use upfit_addons::{AddonManager, InstallOptions, Limits, LoadedAddon};
use upfit_export::package::{build_package, Contributors, PackageOptions};
use upfit_meta::vehicles::{police_template, VehiclesMeta};
use upfit_scene::Scene;
use upfit_sdk::{Finding, Layout, Severity};

const NASTY: &str = r#"O'Brien "X" \ end\' Näme 警察 `t` -- ]] ; %d"#;

fn load(id: &str) -> LoadedAddon {
    LoadedAddon::from_dir(&common::repo().join("addons").join(id), Limits::default()).unwrap()
}

/// Police scene with a vehicles.meta of its own.
fn car(model: &str, set: &[(&str, &str)]) -> Scene {
    let mut s = common::police_scene(model);
    let mut v = VehiclesMeta::parse(&police_template(model)).unwrap();
    for (k, x) in set {
        v.set(0, k, x);
        assert_eq!(v.get(0, k).unwrap_or_default(), *x, "{k}");
    }
    s.props.push(("upfit.meta.vehicles".into(), v.to_string()));
    s
}

fn data(a: &LoadedAddon, mut s: Scene, form: &str, set: Value) -> Scene {
    let mut d = a.defaults();
    for (k, v) in set.as_object().unwrap() {
        assert!(d[form].get(k).is_some(), "no field {k}");
        d[form][k] = v.clone();
    }
    a.set_data_edit(&s, &d).unwrap().unwrap().apply(&mut s).unwrap();
    s
}

fn civilian(a: &LoadedAddon) -> Scene {
    let s = car("mycar", &[("vehicleClass", "VC_SUV")]);
    data(a, s, "register", json!({ "name": "Cruiser", "brand": "Acme", "price": 45000 }))
}

fn police(a: &LoadedAddon) -> Scene {
    data(a, car("mycar", &[]), "register", json!({ "name": "Cruiser", "brand": "Acme", "price": 45000 }))
}

fn files(a: &LoadedAddon, s: &Scene) -> Vec<(String, String)> {
    assert!(a.export_files(s, Layout::Lml).unwrap().is_empty(), "FiveM only");
    let f = a.export_files(s, Layout::Fivem).unwrap();
    assert!(f.iter().all(|x| x.fxmanifest.is_empty()), "never named in fxmanifest.lua");
    assert!(f.iter().all(|x| upfit_export::package::contributed_path_ok(&x.path)));
    let out: Vec<_> = f.into_iter().map(|x| (x.path, x.contents)).collect();
    for (p, t) in &out {
        if p.ends_with(".lua") {
            a.check_lua_syntax(&plain_lua(t)).unwrap_or_else(|e| panic!("{p}: {e}\n{t}"));
        }
    }
    out
}

fn names(f: &[(String, String)]) -> Vec<&str> {
    f.iter().map(|x| x.0.rsplit('/').next().unwrap()).collect()
}

fn text<'a>(f: &'a [(String, String)], end: &str) -> &'a str {
    &f.iter().find(|x| x.0.ends_with(end)).unwrap_or_else(|| panic!("no {end} in {:?}", names(f))).1
}

/// What a user copies: the lines between the markers.
fn copied(t: &str) -> String {
    let a = t.find("-- >>> copy from here\n").unwrap() + "-- >>> copy from here\n".len();
    t[a..t.find("-- <<< to here").unwrap()].to_string()
}

/// FiveM's Lua has one extra literal, `name` in backticks (a hash). Plain Lua gets a string.
fn plain_lua(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('`') {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let n = tail[1..].bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
        // only where a value starts, so a name with backticks in it stays as it is
        let value = ["= ", "[", "{", ", ", "("].iter().any(|p| head.ends_with(p));
        if value && n > 0 && tail[1 + n..].starts_with('`') {
            out.push_str(&format!("'{}'", &tail[1..1 + n]));
            rest = &tail[n + 2..];
        } else {
            out.push('`');
            rest = &tail[1..];
        }
    }
    out + rest
}

fn codes(f: &[Finding], sev: Severity) -> Vec<&str> {
    let mut v: Vec<&str> = f.iter().filter(|x| x.severity == sev).map(|x| x.code.as_str()).collect();
    v.sort();
    v
}

fn golden(dir: &str, f: &[(String, String)]) {
    let base = common::repo().join("crates/upfit-addons/tests/golden/fivem_lvc").join(dir);
    let bless = std::env::var_os("UPFIT_BLESS").is_some();
    for (p, t) in f {
        let g = base.join(p);
        if bless {
            std::fs::create_dir_all(g.parent().unwrap()).unwrap();
            std::fs::write(&g, t).unwrap();
        }
        let want = std::fs::read_to_string(&g).unwrap_or_else(|e| panic!("{}: {e} (UPFIT_BLESS=1 to write)", g.display()));
        assert_eq!(t, &want.replace("\r\n", "\n"), "{dir}/{p}");
    }
    assert_eq!(common::tree(&base).len(), f.len(), "{dir}: stale golden file");
}

fn repos() -> Option<PathBuf> {
    let p = common::repo().join("docs/dev/reports/raw/addons/_repos");
    if p.is_dir() {
        return Some(p);
    }
    eprintln!("SKIP: {} not present", p.display());
    None
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n")
}

/// Everything else a config file asks FiveM for (vector3, ESX, TranslateCap ...) is a dummy that
/// can be called and indexed.
const STUBS: &str = "local dummy = {} setmetatable(dummy, { __index = function() return dummy end, __call = function() return dummy end })\nsetmetatable(_G, { __index = function() return dummy end })\nConfig = {}\n";

fn paste(file: &str, below: &str, line: &str) -> String {
    let i = file.find(below).unwrap_or_else(|| panic!("`{below}` not in the file")) + below.len();
    format!("{}\n{line}{}", &file[..i], &file[i..])
}

fn keys(v: &Value) -> Vec<(String, &'static str)> {
    let mut k: Vec<_> = v
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), if v.is_string() { "text" } else if v.is_number() { "number" } else { "other" }))
        .collect();
    k.sort();
    k
}

// ---------------------------------------------------------------- fivem_register

#[test]
fn register_golden_and_verified_forms() {
    let a = load("fivem_register");
    let f = files(&a, &civilian(&a));
    assert_eq!(names(&f), ["README.md", "esx.sql", "qbcore_vehicles_snippet.lua", "qbx_vehicles_snippet.lua", "vmenu.md"]);
    golden("civilian", &f);
    // the worked examples (3.2, 4.3, 5.2), byte for byte
    assert_eq!(copied(text(&f, "qbcore_vehicles_snippet.lua")), "    { model = 'mycar', name = 'Cruiser', brand = 'Acme', price = 45000, category = 'suvs', type = 'automobile', shop = 'pdm' },\n");
    assert_eq!(
        copied(text(&f, "qbx_vehicles_snippet.lua")),
        "    mycar = {\n        name = 'Cruiser',\n        brand = 'Acme',\n        model = 'mycar',\n        price = 45000,\n        category = 'suvs',\n        type = 'automobile',\n        hash = `mycar`,\n    },\n"
    );
    let sql: String = text(&f, "esx.sql").lines().filter(|l| !l.starts_with("--")).map(|l| format!("{l}\n")).collect();
    assert_eq!(
        sql,
        "INSERT IGNORE INTO `vehicle_categories` (`name`, `label`) VALUES ('suvs', 'SUVs');\nINSERT INTO `vehicles` (`name`, `model`, `price`, `category`)\nVALUES ('Acme Cruiser', 'mycar', 45000, 'suvs')\nON DUPLICATE KEY UPDATE `name` = VALUES(`name`), `price` = VALUES(`price`), `category` = VALUES(`category`);\n"
    );

    let f = files(&a, &police(&a));
    assert_eq!(names(&f), ["README.md", "esx_policejob_snippet.lua", "qbcore_vehicles_snippet.lua", "qbcore_policejob_snippet.lua", "qbx_vehicles_snippet.lua", "qbx_police_snippet.lua", "vmenu.md"]);
    golden("police", &f);
    // 3.3, 4.4, 5.3
    assert_eq!(copied(text(&f, "qbcore_vehicles_snippet.lua")), "    { model = 'mycar', name = 'Cruiser', brand = 'Acme', price = 45000, category = 'emergency', type = 'automobile', shop = 'none' },\n");
    assert_eq!(copied(text(&f, "qbcore_policejob_snippet.lua")), "        mycar = 'Acme Cruiser',\n");
    assert_eq!(copied(text(&f, "qbx_police_snippet.lua")), "            mycar = 'Acme Cruiser',\n");
    assert_eq!(copied(text(&f, "esx_policejob_snippet.lua")), "            { model = 'mycar', price = 45000 },\n");
    for (p, t) in &f {
        assert!(t.to_uppercase().contains("NOT YET TESTED ON A LIVE SERVER"), "{p}");
    }
}

#[test]
fn register_snippets_work_in_the_real_files() {
    let Some(r) = repos() else { return };
    let a = load("fivem_register");
    let civ = files(&a, &civilian(&a));
    let pol = files(&a, &police(&a));

    // QBCore: the real list with the line pasted in, then the loop that builds the shared table
    let qb = read(r.join("fw-qbcore-framework-qb-core/shared/vehicles.lua"));
    let run = |line: &str| {
        let code = format!("QBCore = {{ Shared = {{}} }} joaat = function(s) return s end\n{}\nreturn QBCore.Shared.Vehicles", paste(&qb, "local Vehicles = {", line));
        a.eval(&code).unwrap()
    };
    let list = run(&copied(text(&civ, "qbcore_vehicles_snippet.lua")));
    let stock = list.as_object().unwrap().len() - 1;
    assert!(stock > 700, "{stock}");
    let mine = &list["mycar"];
    assert_eq!((&mine["name"], &mine["price"], &mine["shop"], &mine["spawncode"]), (&json!("Cruiser"), &json!(45000), &json!("pdm"), &json!("mycar")));
    for (k, v) in list.as_object().unwrap() {
        assert_eq!(keys(v), keys(mine), "{k}");
    }
    // the old keyed form is skipped without an error, as the README says
    assert!(run("    ['mycar'] = { ['name'] = 'Cruiser', ['model'] = 'mycar' },\n").get("mycar").is_none());

    // Qbox: same with its `return { name = {...} }` list
    let qbx = read(r.join("fw-Qbox-project-qbx_core/shared/vehicles.lua"));
    let b = load("fivem_register");
    let list = b.eval(&plain_lua(&paste(&qbx, "return {", &copied(text(&civ, "qbx_vehicles_snippet.lua"))))).unwrap();
    assert!(list.as_object().unwrap().len() > 800);
    for (k, v) in list.as_object().unwrap() {
        assert_eq!(keys(v), keys(&list["mycar"]), "{k}");
    }
    // pasting at the end fails (no comma after the last entry): why the README says "at the top"
    let end = qbx.trim_end().trim_end_matches('}');
    assert!(b.check_lua_syntax(&plain_lua(&format!("{end}{}}}", copied(text(&civ, "qbx_vehicles_snippet.lua"))))).is_err());

    // police lists
    let c = load("fivem_register");
    let t = read(r.join("fw-qbcore-framework-qb-policejob/config.lua"));
    let at = t.find("Config.AuthorizedVehicles = {").unwrap();
    let t = format!("{}{}", &t[..at], paste(&t[at..], "[0] = {", &copied(text(&pol, "qbcore_policejob_snippet.lua"))));
    let v = c.eval(&format!("{STUBS}{}\nreturn {{ mine = Config.AuthorizedVehicles[0].mycar, stock = Config.AuthorizedVehicles[0].police }}", plain_lua(&t))).unwrap();
    assert_eq!(v, json!({ "mine": "Acme Cruiser", "stock": "Police Car 1" }));

    let c = load("fivem_register");
    let t = read(r.join("fw-Qbox-project-qbx_police/config/client.lua"));
    let at = t.find("authorizedVehicles = {").unwrap();
    let t = format!("{}{}", &t[..at], paste(&t[at..], "[0] = { -- Grade 0", &copied(text(&pol, "qbx_police_snippet.lua"))));
    let v = c.eval(&format!("{STUBS}local c = (function()\n{}\nend)()\nreturn {{ mine = c.authorizedVehicles[0].mycar, next_grade = c.authorizedVehicles[1].mycar or 'none' }}", plain_lua(&t))).unwrap();
    assert_eq!(v, json!({ "mine": "Acme Cruiser", "next_grade": "none" }));

    // ESX police and ambulance, car and helicopter
    let esx = r.join("fw-esx-framework-ESX-Legacy-Addons/[esx_addons]");
    let heli = data(&a, car("mycar", &[("type", "VEHICLE_TYPE_HELI")]), "register", json!({ "name": "N", "job": "ambulance", "grade_name": "doctor", "price": 5 }));
    let heli = files(&a, &heli);
    assert_eq!(names(&heli), ["README.md", "esx_ambulancejob_snippet.lua", "qbcore_vehicles_snippet.lua", "qbx_vehicles_snippet.lua", "vmenu.md"]);
    for (f, script, kind, grade, price) in [(&pol, "esx_policejob", "car", "officer", 45000), (&heli, "esx_ambulancejob", "helicopter", "doctor", 5)] {
        let c = load("fivem_register");
        let t = read(esx.join(script).join("config.lua"));
        let snip = text(f, &format!("{script}_snippet.lua"));
        assert!(snip.contains(&format!("Config.AuthorizedVehicles.{kind}.{grade}")), "{snip}");
        let at = t.find("Config.AuthorizedVehicles = {").unwrap();
        let at = at + t[at..].find(&format!("{kind} = {{")).unwrap();
        let t = format!("{}{}", &t[..at], paste(&t[at..], &format!("{grade} = {{"), &copied(snip)));
        let v = c.eval(&format!("{STUBS}{t}\nreturn Config.AuthorizedVehicles.{kind}.{grade}")).unwrap();
        assert_eq!(v[0], json!({ "model": "mycar", "price": price }), "{script}");
        assert!(v.as_array().unwrap().len() > 1, "stock rows still there");
    }
}

/// Undo MySQL's string escapes (default sql_mode).
fn sql_strings(line: &str) -> Vec<String> {
    let (mut out, mut it) = (vec![], line.chars().peekable());
    while let Some(c) = it.next() {
        if c != '\'' {
            continue;
        }
        let mut s = String::new();
        loop {
            match it.next().expect("open string") {
                '\\' => s.push(it.next().unwrap()),
                '\'' if it.peek() == Some(&'\'') => s.push(it.next().unwrap()),
                '\'' => break,
                c => s.push(c),
            }
        }
        out.push(s);
    }
    out
}

#[test]
fn register_names_survive() {
    let a = load("fivem_register");
    let set = |m: &str, class: &str, d: Value| files(&a, &data(&a, car(m, &[("vehicleClass", class)]), "register", d));
    let full = format!("B'r\\ {NASTY}");
    // reference: a name that is no Lua identifier needs a quoted key
    let f = set("20crsr", "VC_SUV", json!({ "name": NASTY, "brand": "B'r\\", "price": 1, "category": "custom", "category_custom": "it's", "esx_label": "L'été" }));
    let v = a.eval(&format!("return {{ {} }}", copied(text(&f, "qbcore_vehicles_snippet.lua")))).unwrap();
    assert_eq!((&v[0]["name"], &v[0]["brand"], &v[0]["category"]), (&json!(NASTY), &json!("B'r\\"), &json!("it's")));
    let v = a.eval(&format!("return {{ {} }}", plain_lua(&copied(text(&f, "qbx_vehicles_snippet.lua"))))).unwrap();
    assert_eq!((&v["20crsr"]["name"], &v["20crsr"]["hash"]), (&json!(NASTY), &json!("20crsr")));
    let sql = text(&f, "esx.sql");
    assert!(sql.contains("SET NAMES utf8mb4;"));
    let l: Vec<&str> = sql.lines().filter(|l| l.contains("VALUES ('")).collect();
    assert_eq!(sql_strings(l[0]), ["it's", "L'été"]);
    let l = sql.lines().find(|l| l.starts_with("VALUES (")).unwrap();
    assert_eq!(sql_strings(l), [full.as_str(), "20crsr", "it's"]);
    // police labels, a Lua keyword as spawn name, line breaks in a name
    let f = set("end", "VC_EMERGENCY", json!({ "name": format!("{NASTY}\nx"), "brand": "", "grade": 2 }));
    for s in ["qbcore_policejob_snippet.lua", "qbx_police_snippet.lua"] {
        let v = a.eval(&format!("return {{ {} }}", copied(text(&f, s)))).unwrap();
        assert_eq!(v["end"], json!(format!("{NASTY} x")), "{s}");
    }
    assert!(text(&f, "README.md").contains("If there is no `[2]` yet"));
    // several shops
    let f = set("mycar", "VC_SUV", json!({ "name": "N", "brand": "B", "price": 1, "qb_shop": " pdm, luxury ,", "esx": false, "qbox": false, "trunk_slots": 40, "trunk_weight": 320000 }));
    assert_eq!(names(&f), ["README.md", "qbcore_vehicles_snippet.lua", "ox_inventory_snippet.lua", "vmenu.md"]);
    assert!(text(&f, "qbcore_vehicles_snippet.lua").contains("shop = { 'pdm', 'luxury' } },"));
    assert_eq!(copied(text(&f, "ox_inventory_snippet.lua")), "\t\t\t[`mycar`] = {40, 320000},\n");
}

#[test]
fn register_defaults_follow_the_model() {
    let a = load("fivem_register");
    for (class, ty, category, kind) in [("VC_SUV", "VEHICLE_TYPE_CAR", "suvs", "automobile"), ("VC_MOTORCYCLE", "VEHICLE_TYPE_BIKE", "motorcycles", "bike"), ("VC_HELICOPTER", "VEHICLE_TYPE_HELI", "helicopters", "heli"), ("VC_OPEN_WHEEL", "VEHICLE_TYPE_CAR", "openwheel", "automobile"), ("VC_EMERGENCY", "VEHICLE_TYPE_BOAT", "emergency", "boat")] {
        let s = data(&a, car("mycar", &[("vehicleClass", class), ("type", ty)]), "register", json!({ "price": 1, "brand": "B" }));
        let f = files(&a, &s);
        assert!(text(&f, "qbcore_vehicles_snippet.lua").contains(&format!("category = '{category}', type = '{kind}'")), "{class} {ty}");
    }
    // no vehicles.meta: the package gets the police template, so does this
    let f = files(&a, &data(&a, common::police_scene("mycar"), "register", json!({ "brand": "B" })));
    assert!(text(&f, "qbcore_vehicles_snippet.lua").contains("category = 'emergency', type = 'automobile', shop = 'none'"));
}

/// The project's in-game names and a missing vehicles.meta, with a hand-made ctx.
#[test]
fn register_uses_the_projects_own_names() {
    let a = load("fivem_register");
    let run = |identity: &str, form: &str| {
        let code = format!(
            "local reg, write = require('reg'), require('write')\n\
             local c = reg.resolve({{ model_name = 'mycar', identity = {{ vehicle_class = 'VC_EMERGENCY', {identity} }} }}, {{ job = 'police', grade_name = 'officer', price = 1, {form} }})\n\
             local codes = {{}} for i, f in ipairs(reg.validate(c)) do codes[i] = f.code end\n\
             return {{ name = c.full_name, codes = codes, readme = write.files(c)[1].contents }}"
        );
        a.eval(&code).unwrap()
    };
    let v = run("display_name = 'Cruiser', display_make = 'Acme'", "");
    assert_eq!((&v["name"], &v["codes"]), (&json!("Acme Cruiser"), &json!(["FREG/I1"])));
    assert!(v["readme"].as_str().unwrap().contains("`vehicle_names.lua` in this resource tells the game the name `Cruiser`"));
    // the form wins
    assert_eq!(run("display_name = 'Cruiser', display_make = 'Acme'", "name = 'A', brand = 'B'")["name"], "B A");
    let v = run("display_name = '', display_make = '', from_template = true", "name = 'A', brand = 'B'");
    assert_eq!(v["codes"], json!(["FREG/W12", "FREG/I2", "FREG/I1"]));
    assert!(!v["readme"].as_str().unwrap().contains("vehicle_names.lua"));
    let v = load("lvc")
        .eval("local t = require('tones') local function w(d) local n = 0 for _, f in ipairs(t.validate(t.resolve({ model_name = 'x', identity = { game_name = 'X', vehicle_class = 'VC_EMERGENCY', from_template = true } }, d))) do if f.code == 'LVC/W9' then n = n + 1 end end return n end return { w({}), w({ game_name = 'X' }) }")
        .unwrap();
    assert_eq!(v, json!([1, 0]));
}

/// `I2` (no in-game name) depends on the host having that setting.
fn infos(f: &[Finding]) -> Vec<&'static str> {
    if f.iter().any(|x| x.code == "FREG/I2") { vec!["FREG/I1", "FREG/I2"] } else { vec!["FREG/I1"] }
}

#[test]
fn register_checks() {
    let a = load("fivem_register");
    let v = |m: &str, class: &str, d: Value| {
        let s = data(&a, car(m, &[("vehicleClass", class)]), "register", d);
        let f = a.validate(&s).unwrap();
        // an error means: write nothing
        let wrote = !a.export_files(&s, Layout::Fivem).unwrap().is_empty();
        assert_eq!(wrote, codes(&f, Severity::Error).is_empty(), "{f:#?}");
        f
    };
    let ok = json!({ "name": "N", "brand": "B", "price": 1 });
    let with = |k: Value| {
        let mut o = ok.clone();
        o.as_object_mut().unwrap().extend(k.as_object().unwrap().clone());
        o
    };
    for d in [v("mycar", "VC_SUV", ok.clone()), v("mycar", "VC_EMERGENCY", ok.clone())] {
        assert_eq!((codes(&d, Severity::Error), codes(&d, Severity::Warning), codes(&d, Severity::Info)), (vec![], vec![], infos(&d)));
    }
    let long = "x".repeat(60);
    for (m, class, d, code) in [
        ("my-car", "VC_SUV", ok.clone(), "FREG/E1"),
        ("mycar", "VC_SUV", with(json!({ "price": 0 })), "FREG/E2"),
        ("mycar", "VC_SUV", with(json!({ "category": "custom" })), "FREG/E3"),
        ("mycar", "VC_EMERGENCY", with(json!({ "kind": "civilian" })), "FREG/E3"),
        ("mycar", "VC_EMERGENCY", with(json!({ "job": " " })), "FREG/E4"),
        ("mycar", "VC_SUV", with(json!({ "esx": false, "qbox": false, "qbcore": false })), "FREG/E5"),
        ("mycar", "VC_SUV", with(json!({ "name": long })), "FREG/E6"),
        ("mycar", "VC_EMERGENCY", with(json!({ "grade_name": "" })), "FREG/E7"),
        ("mycar", "VC_SUV", with(json!({ "qb_shop": " , " })), "FREG/E8"),
        ("mycar", "VC_SUV", with(json!({ "trunk_slots": 5 })), "FREG/E9"),
    ] {
        assert_eq!(codes(&v(m, class, d.clone()), Severity::Error), [code], "{d}");
    }
    for (m, class, d, code) in [
        ("averylongname", "VC_SUV", ok.clone(), "FREG/W1"),
        ("mycar", "VC_SUV", with(json!({ "name": "" })), "FREG/W2"),
        ("mycar", "VC_SUV", with(json!({ "category": "custom", "category_custom": "imports", "qbox": false })), "FREG/W3"),
        ("mycar", "VC_SUV", with(json!({ "brand": "" })), "FREG/W4"),
        ("mycar", "VC_EMERGENCY", with(json!({ "price": 0 })), "FREG/W5"),
        ("mycar", "VC_EMERGENCY", with(json!({ "sold": "yes", "qbox": false })), "FREG/W6"),
        ("mycar", "VC_EMERGENCY", with(json!({ "job": "fire" })), "FREG/W7"),
        ("mycar", "VC_SUV", with(json!({ "qb_shop": "pdm, imports" })), "FREG/W8"),
        ("mycar", "VC_SUPER", ok.clone(), "FREG/W9"),
        ("mycar", "VC_SUV", with(json!({ "vtype": "boat" })), "FREG/W10"),
        ("mycar", "VC_EMERGENCY", with(json!({ "vtype": "boat" })), "FREG/W11"),
    ] {
        assert_eq!(codes(&v(m, class, d.clone()), Severity::Warning), [code], "{d}");
    }
    // one cause, one message
    let e3 = v("mycar", "VC_EMERGENCY", with(json!({ "kind": "civilian" })));
    assert!(codes(&e3, Severity::Warning).is_empty(), "{e3:#?}");
    let f = v("mycar", "VC_SUV", with(json!({ "category": "custom", "category_custom": "imports" })));
    assert!(f.iter().any(|x| x.code == "FREG/W3" && x.message.contains("compacts, sedans, suvs") && x.message.contains("openwheel")));
}

// ---------------------------------------------------------------- lvc

#[test]
fn lvc_golden_and_verified_form() {
    let a = load("lvc");
    let f = files(&a, &data(&a, car("mycar", &[]), "lvc", json!({})));
    assert_eq!(f.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["lvc_addon/README.md", "lvc_addon/PLUGINS/upfit_mycar/cl_upfit_mycar.lua"]);
    golden("lvc", &f);
    // plus the "not tested" line
    assert_eq!(
        f[1].1.replace("-- NOT YET TESTED ON A LIVE SERVER.\n", ""),
        "-- Upfit: LVC siren tones for mycar (gameName MYCAR). Remove this folder to undo.\nif SIREN_ASSIGNMENTS and SIREN_ASSIGNMENTS['MYCAR'] == nil then  -- the owner's own entry wins\n  SIREN_ASSIGNMENTS['MYCAR'] = { 1, 2, 3, 4 }\nend\n"
    );
    assert!(f[0].1.contains("['MYCAR'] = { 1, 2, 3, 4 },"));
    for s in ["Copy the folder `PLUGINS/upfit_mycar`", "no-globbing", "'PLUGINS/upfit_mycar/cl_upfit_mycar.lua',", "NOT YET TESTED ON A LIVE SERVER"] {
        assert!(f[0].1.contains(s), "{s}");
    }
}

fn custom_tones() -> Value {
    json!({
        "horn": "c1", "main": [{ "tone": "2" }, { "tone": "c2" }, { "tone": "c3" }, { "tone": "c2" }],
        "custom": [
            { "name": "It's \"A\"", "string": "SIREN_ALPHA", "ref": "DLC_WMSIRENS_SOUNDSET", "bank": "DLC_WMSIRENS\\\\SIRENPACK_ONE" },
            { "name": "Bravo", "string": "SIREN_BRAVO", "ref": "DLC_WMSIRENS_SOUNDSET", "bank": "DLC_WMSIRENS\\SIRENPACK_ONE" },
            { "name": "Slow", "string": "RESIDENT_VEHICLES_SIREN_WAIL_03", "ref": "", "bank": "" },
            { "name": "unused", "string": "X", "ref": "Y", "bank": "Z" },
        ],
    })
}

/// LVC's own SIRENS.lua and lookup function around the emitted file.
fn lvc_lookup(repos: &Path, before: &str, plugin: &str, shown_name: &str) -> Value {
    let l = repos.join("luxart-vehicle-control");
    let sirens = read(l.join("SIRENS.lua"));
    let utils = read(l.join("UTIL/cl_utils.lua"));
    let cut = |from: &str| {
        let i = utils.find(from).unwrap();
        &utils[i..i + utils[i..].find("\nend\n").unwrap() + 5]
    };
    let code = format!(
        "banks = {{}} RequestScriptAudioBank = function(b) banks[#banks + 1] = b end\n\
         UTIL = {{ Print = function() end }} HUD = {{ ShowNotification = function() end }} STORAGE = {{ GetCurrentVersion = function() return '3' end }} Lang = {{ t = function() return '' end }}\n\
         GetEntityModel = function() return 0 end GetDisplayNameFromVehicleModel = function() return '{shown_name}' end\n\
         {sirens}\n{before}\n{}\n{}\n{plugin}\n\
         UTIL:FixOversizeKeys(SIREN_ASSIGNMENTS)\n\
         local list, profile = UTIL:GetProfileFromTable('SIRENS', SIREN_ASSIGNMENTS, 1)\n\
         local sounds = {{}} for i, id in ipairs(list) do sounds[i] = SIRENS[id].String end\n\
         return {{ profile = profile, list = list, sounds = sounds, count = #SIRENS, banks = banks }}",
        cut("function UTIL:GetProfileFromTable"),
        cut("function UTIL:FixOversizeKeys"),
    );
    load("lvc").eval(&code).unwrap()
}

#[test]
fn lvc_file_works_with_the_real_lookup() {
    let Some(r) = repos() else { return };
    let a = load("lvc");
    let plug = |game: &str, d: Value| files(&a, &data(&a, car("mycar", &[("gameName", game)]), "lvc", d))[1].1.clone();
    let p = plug("MYCAR", json!({ "main": [{ "tone": "3" }, { "tone": "2" }, { "tone": "11" }] }));
    let v = lvc_lookup(&r, "", &p, "MYCAR");
    assert_eq!((&v["profile"], &v["list"], &v["count"]), (&json!("MYCAR"), &json!([1, 3, 2, 11]), &json!(14)));
    assert_eq!(v["sounds"][3], "VEHICLES_HORNS_AMBULANCE_WARNING");
    // case matters
    assert_eq!(lvc_lookup(&r, "", &p, "mycar")["profile"], "DEFAULT");
    // the owner's entry wins, exact or with #
    assert_eq!(lvc_lookup(&r, "SIREN_ASSIGNMENTS['MYCAR'] = { 1, 9 }", &p, "MYCAR")["list"], json!([1, 9]));
    let q = plug("08CRSR2", json!({}));
    assert_eq!(lvc_lookup(&r, "", &q, "08CRSR2")["profile"], "08CRSR2");
    for w in ["08CRSR#", "#CRSR#"] {
        let v = lvc_lookup(&r, &format!("SIREN_ASSIGNMENTS['{w}'] = {{ 1, 9 }}"), &q, "08CRSR2");
        assert_eq!((&v["profile"], &v["list"]), (&json!(w), &json!([1, 9])));
    }
    // over 11 characters, underscore, spaces: what the game is reported to hand to scripts
    assert_eq!(lvc_lookup(&r, "", &plug("PATROLWAGON20", json!({})), "PATROLWAGON")["profile"], "PATROLWAGON");
    assert_eq!(lvc_lookup(&r, "", &plug("rfs_cat6", json!({})), "rfs cat6")["profile"], "rfs cat6");
    assert_eq!(lvc_lookup(&r, "", &plug("2008 Test CRSR", json!({})), "2008 Test C")["profile"], "2008 Test C");
    // custom tones: added behind the owner's table, known sounds not added again, one bank
    let c = plug("MYCAR", custom_tones());
    let v = lvc_lookup(&r, "", &c, "MYCAR");
    assert_eq!((&v["list"], &v["count"], &v["banks"]), (&json!([15, 2, 16, 7, 16]), &json!(16), &json!(["DLC_WMSIRENS\\SIRENPACK_ONE"])));
    let v = lvc_lookup(&r, "SIRENS[15] = { Name = 'mine', String = 'OWN', Ref = 0 }", &c, "MYCAR");
    assert_eq!(v["sounds"], json!(["SIREN_ALPHA", "VEHICLES_HORNS_SIREN_1", "SIREN_BRAVO", "RESIDENT_VEHICLES_SIREN_WAIL_03", "SIREN_BRAVO"]));
    // two cars that share a tone share the row
    let two = format!("{c}\n{}", c.replace("['MYCAR']", "['OTHER']"));
    assert_eq!(lvc_lookup(&r, "", &two, "OTHER")["count"], 16);
    // the stock table in the add-on is LVC's
    let v = a.eval(&format!("{}\nlocal t = require('tones').STOCK assert(#t == #SIRENS) for i, s in ipairs(SIRENS) do assert(t[i].name == s.Name and t[i].string == s.String and s.Ref == 0) end return true", read(r.join("luxart-vehicle-control/SIRENS.lua"))));
    assert_eq!(v.unwrap(), json!(true));
}

#[test]
fn lvc_custom_tones_text() {
    let a = load("lvc");
    let f = files(&a, &data(&a, car("mycar", &[]), "lvc", custom_tones()));
    golden("lvc_custom", &f);
    // the paste-in lines give the same list on a stock table
    let r = &f[0].1;
    assert!(r.contains(r#"{ Name = 'It\'s "A"', String = 'SIREN_ALPHA', Ref = 'DLC_WMSIRENS_SOUNDSET' }, --15"#), "{r}");
    assert!(r.contains("['MYCAR'] = { 15, 2, 16, 17, 16 },"), "{r}");
    assert!(r.contains(r"RequestScriptAudioBank('DLC_WMSIRENS\\SIRENPACK_ONE', false)"), "{r}");
    assert!(!r.contains("unused") && !f[1].1.contains("unused"));
}

#[test]
fn lvc_checks() {
    let a = load("lvc");
    let v = |set: &[(&str, &str)], d: Value| {
        let s = data(&a, car("mycar", set), "lvc", d);
        let f = a.validate(&s).unwrap();
        assert_eq!(!a.export_files(&s, Layout::Fivem).unwrap().is_empty(), codes(&f, Severity::Error).is_empty(), "{f:#?}");
        f
    };
    let f = v(&[], json!({}));
    assert_eq!(f.iter().map(|x| x.code.as_str()).collect::<Vec<_>>(), ["LVC/I1"]);
    let row = |s: &str, r: &str, b: &str| json!([{ "name": "n", "string": s, "ref": r, "bank": b }]);
    let g = |n: &'static str| vec![("gameName", n)];
    for (set, d, sev, want) in [
        (g(""), json!({}), Severity::Error, vec!["LVC/E1"]),
        (g("MY#CAR"), json!({}), Severity::Error, vec!["LVC/E2"]),
        (g("MY'CAR"), json!({}), Severity::Error, vec!["LVC/E2"]),
        (g("2008"), json!({}), Severity::Error, vec!["LVC/E3"]),
        (g("DEFAULT"), json!({}), Severity::Error, vec!["LVC/E4"]),
        (vec![("vehicleClass", "VC_SUV")], json!({}), Severity::Error, vec!["LVC/E5"]),
        (vec![], json!({ "main": [] }), Severity::Error, vec!["LVC/E6"]),
        (vec![], json!({ "horn": "c1" }), Severity::Error, vec!["LVC/E7"]),
        (vec![], json!({ "horn": "c1", "custom": row("", "R", "B") }), Severity::Error, vec!["LVC/E7"]),
        (g("PATROLWAGON20"), json!({}), Severity::Warning, vec!["LVC/W1"]),
        (g("MY_CAR"), json!({}), Severity::Warning, vec!["LVC/W2"]),
        (vec![], json!({ "game_name": "OTHER" }), Severity::Warning, vec!["LVC/W3"]),
        (vec![], json!({ "main": [{ "tone": "2" }] }), Severity::Warning, vec!["LVC/W5"]),
        (vec![], json!({ "main": [{ "tone": "2" }, { "tone": "2" }] }), Severity::Warning, vec!["LVC/W6"]),
        (vec![], json!({ "horn": "c1", "custom": row("S", "R", "") }), Severity::Warning, vec!["LVC/W7"]),
    ] {
        assert_eq!(codes(&v(&set, d.clone()), sev), want, "{set:?} {d}");
    }
    let many: Vec<Value> = (1..=8).map(|i| json!({ "name": "n", "string": format!("S{i}"), "ref": "R", "bank": format!("B{i}") })).collect();
    let main: Vec<Value> = (1..=8).map(|i| json!({ "tone": format!("c{i}") })).collect();
    assert_eq!(codes(&v(&[], json!({ "main": main, "custom": many })), Severity::Warning), ["LVC/W8"]);
}

#[test]
fn lvc_reads_existing_entries() {
    let a = load("lvc");
    let s = car("mycar", &[]);
    let read_it = |t: &str| a.import("sirens_lua", t, &s);
    let d = read_it("['MYCAR'] = { 12, 13, 14, 11 },").unwrap();
    assert_eq!((&d["lvc"]["horn"], &d["lvc"]["main"]), (&json!("12"), &json!([{ "tone": "13" }, { "tone": "14" }, { "tone": "11" }])));
    // our own file -> SIRENS.lua -> back: the same tones
    let with = data(&a, s.clone(), "lvc", custom_tones());
    let mut lines = files(&a, &with)[1].1.clone();
    lines = format!("SIRENS = {{ {{ Name = 'Airhorn', String = 'SIRENS_AIRHORN', Ref = 0 }}, {{ Name = 'Wail', String = 'VEHICLES_HORNS_SIREN_1', Ref = 0 }} }}\nSIREN_ASSIGNMENTS = {{ ['DEFAULT'] = {{ 1, 2 }}, ['OTHER'] = {{ 1, 2 }} }}\nlocal ipairs = function(t) return function(t, i) i = i + 1 if t[i] then return i, t[i] end end, t, 0 end\n{lines}");
    let d = read_it(&lines).unwrap();
    let want = custom_tones();
    assert_eq!(d["lvc"]["horn"], "c1");
    // the third one is a stock sound, so it comes back as tone 7
    assert_eq!(d["lvc"]["main"], json!([{ "tone": "2" }, { "tone": "c2" }, { "tone": "7" }, { "tone": "c2" }]));
    for i in 0..2 {
        assert_eq!((&d["lvc"]["custom"][i]["name"], &d["lvc"]["custom"][i]["string"], &d["lvc"]["custom"][i]["ref"]), (&want["custom"][i]["name"], &want["custom"][i]["string"], &want["custom"][i]["ref"]));
        assert_eq!(d["lvc"]["custom"][i]["bank"], "DLC_WMSIRENS\\SIRENPACK_ONE");
    }
    // unusable text says why
    for (t, why) in [("", "Paste an entry"), ("['MYCAR'] = { 1, 2", "could not be read"), ("os.execute('x')", "could not be read"), ("['MYCAR'] = { 1, 22 },", "Tone 22 is not in the stock table"), ("['A'] = { 1 }, ['B'] = { 1 },", "no entry for 'MYCAR'. Found: A, B")] {
        let e = read_it(t).unwrap_err().to_string();
        assert!(e.contains(why), "{t}: {e}");
    }
    // the button: fills the form, keeps the typed name, reports instead of failing
    let s2 = data(&a, s.clone(), "lvc", json!({ "paste": "['X'] = { 1, 3, 4 },", "game_name": "TYPED" }));
    let r = a.run_action("read_paste", &s2).unwrap();
    let d = r.data.unwrap();
    assert_eq!((&d["lvc"]["main"], &d["lvc"]["game_name"], &d["lvc"]["paste"]), (&json!([{ "tone": "3" }, { "tone": "4" }]), &json!("TYPED"), &json!("")));
    let r = a.run_action("read_paste", &data(&a, s, "lvc", json!({ "paste": "nonsense {" }))).unwrap();
    assert!(r.data.is_none() && r.messages[0].code == "LVC/P1");
    if let Some(r) = repos() {
        let t = read(r.join("luxart-vehicle-control/SIRENS.lua"));
        let fire = car("firetruk", &[]);
        let d = a.import("sirens_lua", &t, &fire).unwrap();
        assert_eq!((&d["lvc"]["horn"], &d["lvc"]["main"][0]["tone"], &d["lvc"]["custom"]), (&json!("12"), &json!("13"), &json!([])));
    }
}

// ---------------------------------------------------------------- packages

fn package(scene: &Scene, mgr: &AddonManager, tag: &str) -> Vec<(String, Vec<u8>)> {
    let mut o = PackageOptions::new(common::fake_export("mycar"), "mycar");
    o.out_dir = common::tmp(tag);
    o.contributors = Contributors(mgr.contributor(scene));
    build_package(&o).unwrap();
    common::tree(&o.out_dir)
}

/// Every .lua file below `UPFIT_LUA_DIR` (a package built by upfit-cli) parses. Off without it.
#[test]
fn lua_files_of_a_built_package_parse() {
    let Some(d) = std::env::var_os("UPFIT_LUA_DIR") else { return };
    let a = load("lvc");
    let mut n = 0;
    for (p, b) in common::tree(Path::new(&d)).into_iter().filter(|f| f.0.ends_with(".lua")) {
        a.check_lua_syntax(&plain_lua(&String::from_utf8(b).unwrap())).unwrap_or_else(|e| panic!("{p}: {e}"));
        eprintln!("parsed {p}");
        n += 1;
    }
    assert!(n > 0, "no .lua files");
    eprintln!("{n} files");
}

#[test]
fn packages_change_only_with_data() {
    let with = |ids: &[&str]| {
        let mut m = AddonManager::open(common::tmp("root")).unwrap();
        for id in ids {
            m.install(&common::repo().join("addons").join(id), InstallOptions { replace: true, ..Default::default() }).unwrap();
            m.set_enabled(id, true).unwrap();
            m.set_script_consent(id, true).unwrap(); // installed copies ask for it
        }
        m
    };
    let none = AddonManager::open(common::tmp("root")).unwrap();
    let both = with(&["fivem_register", "lvc"]);
    let plain = car("mycar", &[]);
    let base = package(&plain, &none, "none");
    assert!(base == package(&plain, &both, "both"), "installed and switched on, but no data: same bytes");

    let (r, l) = (load("fivem_register"), load("lvc"));
    let s = data(&l, police(&r), "lvc", json!({}));
    let full = package(&s, &both, "data");
    let extra: Vec<&str> = full.iter().filter(|f| !base.contains(f)).map(|f| f.0.as_str()).collect();
    assert_eq!(extra.len(), 9, "{extra:?}");
    assert!(extra.iter().all(|p| p.starts_with("fivem/mycar/server_setup/") || p.starts_with("fivem/mycar/lvc_addon/")), "{extra:?}");
    assert_eq!(full.len(), base.len() + 9, "nothing else changed");
    let fx = full.iter().find(|f| f.0 == "fivem/mycar/fxmanifest.lua").unwrap();
    let fx = String::from_utf8_lossy(&fx.1);
    assert!(!fx.contains("server_setup") && !fx.contains("lvc_addon"));
}
