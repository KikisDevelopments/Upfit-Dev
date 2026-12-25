//! Generates the base-game tables in `data/game/` from the vanilla corpus
//! (`docs/dev/reports/raw/verify106/vanilla`, read from the installed game; gitignored, never shipped).
//!
//! ```text
//! UPFIT_BLESS=1 cargo test -p upfit-verify --release --test tables     # rewrite the tables
//! cargo test -p upfit-verify --release --test tables                   # compare (skips without the corpus)
//! ```
//!
//! Only names, ids and number ranges are written, never file content.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use common::{corpus, repo, weapons_dir};
use upfit_verify::reader::{Doc, NodeId};
use upfit_verify::FileKind as K;

fn set(out: &mut BTreeMap<&'static str, String>, name: &'static str, what: &str, v: impl IntoIterator<Item = String>) {
    let mut s = header(what);
    for l in v.into_iter().collect::<BTreeSet<_>>() {
        let _ = writeln!(s, "{l}");
    }
    out.insert(name, s);
}

fn header(what: &str) -> String {
    format!("# {what}\n# Measured on the installed game (build with the mp2026_01 pack), corpus of report 106 taken 2026-12-22.\n# Written by crates/upfit-verify/tests/tables.rs; do not edit by hand.\n")
}

#[derive(Default)]
struct Path {
    num: usize,
    boolean: usize,
    hex: usize,
    valued: usize,
    content: usize,
    text: usize,
    vec: usize,
    children: usize,
    lo: f64,
    hi: f64,
}

fn walk(d: &Doc, n: NodeId, path: &str, m: &mut BTreeMap<String, Path>) {
    let p = m.entry(path.to_string()).or_default();
    if let Some(v) = d.attr(n, "value") {
        p.valued += 1;
        if v == "true" || v == "false" {
            p.boolean += 1;
        } else if v.starts_with("0x") || v.starts_with("0X") {
            p.hex += 1;
        } else if let Ok(f) = v.trim().parse::<f64>() {
            if p.num == 0 {
                (p.lo, p.hi) = (f, f);
            }
            p.num += 1;
            p.lo = p.lo.min(f);
            p.hi = p.hi.max(f);
        }
    }
    p.content += d.attr_span(n, "content").is_some() as usize;
    p.vec += d.attr_span(n, "x").is_some() as usize;
    p.text += !d.text(n).is_empty() as usize;
    let mut any = false;
    for c in d.children(n) {
        any = true;
        let name = d.name(c);
        let name = if name == "item" { "Item" } else { name };
        walk(d, c, &format!("{path}/{name}"), m);
    }
    m.get_mut(path).unwrap().children += any as usize;
}

fn kind(p: &Path) -> &'static str {
    let most = |n: usize| n * 100 >= p.valued * 90;
    if p.children > 0 {
        "struct"
    } else if p.valued > 0 {
        match () {
            _ if most(p.boolean) => "bool",
            _ if most(p.hex) => "hex",
            _ if most(p.num) => "num",
            _ => "any",
        }
    } else if p.content > 0 {
        "array"
    } else if p.vec > 0 {
        "vec"
    } else if p.text > 0 {
        "text"
    } else {
        "empty"
    }
}

#[test]
fn tables_match_the_corpus() {
    let Some(c) = corpus() else { return };
    let mut out: BTreeMap<&'static str, String> = BTreeMap::new();
    let (mut models, mut handling, mut layouts, mut txds) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut ids: BTreeMap<&str, BTreeSet<(u32, String)>> = BTreeMap::new();
    let mut words: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let mut schema: BTreeMap<String, Path> = BTreeMap::new();
    // the base carcols / carvariations are binary: their CodeWalker export gives element NAMES
    // the text files lack (plates, colours ...), not value shapes
    let mut extra: BTreeMap<String, Path> = BTreeMap::new();
    let mut packs = BTreeSet::new();
    for f in &c.files {
        let d = &f.doc;
        let Some(root) = d.root() else { continue };
        let t = |n: NodeId, k: &str| d.child_text(n, k).unwrap_or_default().to_string();
        let mut word = |k: &'static str, v: &str| {
            if !v.is_empty() && !v.starts_with("hash_") {
                words.entry(k).or_default().insert(v.to_string());
            }
        };
        match f.kind {
            K::Vehicles => {
                for n in d.list("InitDatas") {
                    models.insert(t(n, "modelName").to_lowercase());
                    txds.insert(t(n, "txdName").to_lowercase());
                    for k in ["type", "plateType", "dashboardType", "vehicleClass", "wheelType", "swankness"] {
                        word(k, &t(n, k));
                    }
                    t(n, "flags").split_whitespace().for_each(|w| word("flags", w));
                }
                for n in d.list("txdRelationships") {
                    txds.insert(t(n, "parent").to_lowercase());
                }
            }
            K::Handling => handling.extend(d.list("HandlingData").into_iter().map(|n| t(n, "handlingName").to_lowercase())),
            K::Layouts => {
                for n in d.list("VehicleLayoutInfos") {
                    layouts.insert(t(n, "Name").to_uppercase());
                }
            }
            K::Carcols => {
                for n in d.list("Kits") {
                    word("kitType", &t(n, "kitType"));
                    for (list, k) in [("visibleMods", "visibleMod"), ("statMods", "statMod")] {
                        for m in d.child(n, list).map(|l| d.items(l).collect::<Vec<_>>()).unwrap_or_default() {
                            word(k, &t(m, "type"));
                            if list == "visibleMods" {
                                word("cameraPos", &t(m, "cameraPos"));
                                word("bone", &t(m, "bone").to_lowercase());
                                word("bone", &t(m, "collisionBone").to_lowercase());
                            }
                        }
                    }
                }
                for (list, k, name) in [("Kits", "kits", "kitName"), ("Sirens", "sirens", "name"), ("Lights", "lights", "name")] {
                    for n in d.list(list) {
                        let id = d.child_value(n, "id").and_then(|v| v.parse().ok()).unwrap();
                        ids.entry(k).or_default().insert((id, t(n, name).to_lowercase()));
                    }
                }
            }
            K::Content => {
                d.list("dataFiles").into_iter().for_each(|n| word("fileType", &t(n, "fileType")));
                if let Some((dir, _)) = f.path.rsplit_once('/') {
                    let name = dir.trim_end_matches("/dlc.rpf").rsplit('/').next().unwrap();
                    packs.insert(name.to_lowercase());
                }
            }
            K::DlcList => {
                for n in d.list("Paths") {
                    let p = d.text(n).replace('\\', "/");
                    packs.insert(p.trim_end_matches('/').rsplit('/').next().unwrap().to_lowercase());
                }
            }
            K::Setup2 => word("setupType", &t(root, "type")),
            _ => {}
        }
        if !f.exported && matches!(f.kind, K::Vehicles | K::Carcols | K::Carvariations | K::Handling | K::Layouts | K::Content | K::Setup2 | K::DlcList) {
            walk(d, root, d.name(root), &mut schema);
        } else if matches!(f.kind, K::Carcols | K::Carvariations) {
            walk(d, root, d.name(root), &mut extra);
        }
    }
    // file names: textures the game holds for vehicles, and peds (a .yft with a .ymt beside it)
    let (mut yft, mut ymt) = (BTreeSet::new(), BTreeSet::new());
    for p in &c.names {
        let Some((stem, ext)) = p.rsplit_once('.') else { continue };
        match ext {
            "ytd" if p.contains("vehicle") || p.contains("vehshare") => {
                let n = stem.rsplit('/').next().unwrap();
                if !n.ends_with("+hi") {
                    txds.insert(n.to_string());
                }
            }
            "yft" => drop(yft.insert(stem)),
            "ymt" => drop(ymt.insert(stem)),
            _ => {}
        }
    }
    txds.remove("null");
    let peds = yft.intersection(&ymt).map(|s| s.rsplit('/').next().unwrap().to_string()).filter(|n| !models.contains(n));

    set(&mut out, "models.txt", "Vehicle model names in the base game and its DLC (vehicles.meta modelName)", models.iter().cloned());
    set(&mut out, "peds.txt", "Ped model names (a .yft with a .ymt of the same name)", peds);
    set(&mut out, "handling.txt", "Handling names (handling.meta handlingName)", handling);
    set(&mut out, "layouts.txt", "Seat layout names (vehiclelayouts.meta VehicleLayoutInfos)", layouts);
    set(&mut out, "txds.txt", "Vehicle texture file names (.ytd)", txds);
    set(&mut out, "dlcpacks.txt", "Rockstar's own dlc pack folders", packs);
    for (k, file, what) in [("kits", "kits.txt", "Mod kits: id, name"), ("sirens", "sirens.txt", "Siren settings: id, name"), ("lights", "lights.txt", "Light settings: id, name")] {
        let mut s = header(what);
        for (id, name) in &ids[k] {
            let _ = writeln!(s, "{id}\t{name}");
        }
        out.insert(file, s);
    }
    let mut s = header("Words the game uses per field");
    for (k, w) in &words {
        let _ = writeln!(s, "{k}\t{}", w.iter().cloned().collect::<Vec<_>>().join(" "));
    }
    out.insert("words.txt", s);
    let mut s = header("Element paths: path, kind of value, smallest and largest number");
    for (p, v) in &schema {
        let k = kind(v);
        if k == "num" {
            let _ = writeln!(s, "{p}\t{k}\t{}\t{}", v.lo, v.hi);
        } else {
            let _ = writeln!(s, "{p}\t{k}");
        }
    }
    for (p, v) in extra.iter().filter(|(p, _)| !schema.contains_key(*p)) {
        let _ = writeln!(s, "{p}\t{}", if v.children > 0 { "struct" } else { "any" });
    }
    out.insert("schema.txt", s);
    if let Some(dir) = weapons_dir() {
        let mut w = BTreeSet::new();
        for e in std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "meta")) {
            let d = upfit_verify::reader::parse(upfit_verify::text::decode(std::fs::read(e.path()).unwrap()).text);
            for n in d.all().filter(|n| d.name(*n) == "Item" && d.attr(*n, "type").as_deref() == Some("CWeaponInfo")) {
                w.insert(d.child_text(n, "Name").unwrap_or_default().to_uppercase());
            }
        }
        w.retain(|n| n.starts_with("WEAPON_") || n.starts_with("GADGET_"));
        set(&mut out, "weapons.txt", "Weapon names (weapons*.meta CWeaponInfo Name)", w);
    } else {
        eprintln!("weapon metas not present: weapons.txt is not compared");
    }

    let dir = repo().join("crates/upfit-verify/data/game");
    let bless = std::env::var_os("UPFIT_BLESS").is_some();
    let mut stale = Vec::new();
    for (name, text) in &out {
        let p = dir.join(name);
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&p, text).unwrap();
        } else if std::fs::read_to_string(&p).unwrap_or_default().replace("\r\n", "\n") != *text {
            stale.push(*name);
        }
    }
    assert!(stale.is_empty(), "tables differ from the corpus: {stale:?} (UPFIT_BLESS=1 rewrites them)");
}
