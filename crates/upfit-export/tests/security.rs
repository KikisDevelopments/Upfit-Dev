//! the proof-of-concept inputs of the security review
//! as regression tests. Every test keeps a file outside the output folder and checks that the
//! whole scratch folder is unchanged after a refused build.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use upfit_export::batch::{build_fivem_pack, resolve_name, run_batch, BatchAddons, BatchHook, BatchInput, BatchInputKind, BatchOptions, BatchStatus, PackContribution, PackPart};
use upfit_export::contrib::ScriptKind;
use upfit_export::game;
#[cfg(windows)]
use upfit_export::game::GameSettings;
use upfit_export::package::{build_package, ContributedFile, Contribution, Contributors, PackageContributor, PackageLayout, PackageOptions};
use upfit_export::{export_vehicle, ExportError, ExportOptions};
use upfit_meta::xml::Document;
use upfit_project::Project;
use upfit_scene::{Node, NodeKind, Scene};
use PackageLayout::{Fivem, Lml};

fn scratch(tag: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("sec96_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Every file and folder below `dir`.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, d: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                out.insert(format!("{rel}/"), vec![]);
                walk(base, &p, out);
            } else {
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut v = BTreeMap::new();
    walk(dir, dir, &mut v);
    v
}

/// Names that leave a folder, name a device or have a second spelling.
fn bad_names(outside: &Path) -> Vec<String> {
    let abs = outside.to_string_lossy().replace('\\', "/");
    let mut v: Vec<String> = ["..", "../outside", "../../outside/x", "..\\outside", "\\\\localhost\\share\\x", "//localhost/share/x", "a:b", "NUL", "nul", "con", "x.", "x ", "a b", "Police", "my-car", "CAR~1", ""].map(String::from).to_vec();
    v.push(abs);
    v
}

fn stub_export(d: &Path) -> PathBuf {
    let e = d.join("exp");
    std::fs::create_dir_all(&e).unwrap();
    for f in ["veh.yft", "veh_hi.yft", "veh.ytd"] {
        std::fs::write(e.join(f), b"stub").unwrap();
    }
    e
}

fn stub_opts(d: &Path) -> PackageOptions {
    let mut o = PackageOptions::new(stub_export(d), "veh");
    o.out_dir = d.join("out");
    o
}

fn victim(d: &Path) -> PathBuf {
    let v = d.join("outside");
    std::fs::create_dir_all(&v).unwrap();
    std::fs::write(v.join("thesis.txt"), b"the user's own file").unwrap();
    v
}

// ---------------------------------------------------------------- S1, S4 --

#[test]
fn s1_package_refuses_a_name_that_is_a_path() {
    let d = scratch("s1pkg");
    let v = victim(&d);
    let base = stub_opts(&d);
    // the files the name points at exist, so only the name check is in the way
    for f in ["outside.yft", "outside_hi.yft", "outside.ytd"] {
        std::fs::write(d.join(f), b"stub").unwrap();
    }
    let before = tree(&d);
    for n in bad_names(&v) {
        let e = build_package(&PackageOptions { name: n.clone(), ..base.clone() }).expect_err(&n);
        assert!(e.starts_with("model name: "), "{n:?}: {e}");
        assert!(before == tree(&d), "{n:?} changed something");
    }
}

#[test]
fn s1_batch_refuses_a_project_whose_model_name_is_a_path() {
    let d = scratch("s1batch");
    let v = victim(&d);
    let scene = Scene { name: "x".into(), ..Default::default() };
    let mut inputs = vec![];
    for (i, n) in bad_names(&v).into_iter().filter(|n| !n.is_empty()).enumerate() {
        let path = d.join(format!("p{i}.upfit"));
        let mut p = Project::create(&path, scene.clone()).unwrap();
        p.ensure_metadata("poccar", 130).unwrap();
        let meta = p.scene().prop("upfit.meta.vehicles").unwrap().to_string();
        let evil = meta.replace("<modelName>poccar<", &format!("<modelName>{n}<"));
        p.execute(upfit_project::Op::SetSceneProp { key: "upfit.meta.vehicles".into(), from: Some(meta), to: Some(evil) }).unwrap();
        p.save().unwrap();
        inputs.push(BatchInput { path, kind: BatchInputKind::Project, name: None });
    }
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let before = tree(&d);
    // trailing spaces of a meta text are trimmed by the reader, so `x ` is the harmless `x`
    let harmless = |i: &BatchInput| resolve_name(i).is_ok_and(|n| n == "x");
    let (ok, bad): (Vec<_>, Vec<_>) = inputs.into_iter().partition(harmless);
    assert!(ok.len() <= 1 && bad.len() > 12);
    let r = run_batch(&bad, &BatchOptions { write_report: false, fivem_pack: Some("pack".into()), ..BatchOptions::new(&out) }, &|_| {});
    for i in &r.items {
        assert_eq!(i.status, BatchStatus::Failed);
        assert!(i.reason.as_ref().unwrap().contains("vehicles.meta modelName: "), "{:?}", i.reason);
    }
    assert!(before == tree(&d), "a refused batch writes nothing");
    // a name given by the caller goes through the same check
    let e = resolve_name(&BatchInput { name: Some("../x".into()), ..bad[0].clone() }).unwrap_err();
    assert!(e.contains("model name"), "{e}");
}

#[test]
fn s1_pack_name_stays_inside() {
    let d = scratch("s1pack");
    victim(&d);
    let before = tree(&d);
    for n in ["..", "../../outside", "a:b", "NUL", "x.", "parked", "C:/x"] {
        let r = build_fivem_pack(&[], &d.join("out"), n);
        assert!(!r.ok && r.clashes[0].contains("pack name"), "{n}: {:?}", r.clashes);
    }
    assert!(before == tree(&d));
}

#[test]
fn s1_s4_export_refuses_unsafe_model_and_mod_names() {
    let d = scratch("s4");
    let v = victim(&d);
    let mut s = Scene { name: "x".into(), ..Default::default() };
    s.nodes.push(Node::new("part", NodeKind::Dummy));
    s.roots.push(0);
    for n in bad_names(&v) {
        let e = export_vehicle(&s, &ExportOptions { name: n.clone(), ..Default::default() }).err().expect("refused");
        assert!(matches!(e, ExportError::Name(_)) && e.to_string().starts_with("model name: "), "{n:?}: {e}");
        if n.is_empty() {
            continue; // no property at all
        }
        let mut m = s.clone();
        m.nodes[0].props.push(("upfit.kit.mod".into(), n.clone()));
        let e = export_vehicle(&m, &ExportOptions { name: "car".into(), ..Default::default() }).err().expect("refused");
        assert!(e.to_string().starts_with("mod part name (upfit.kit.mod): "), "{n:?}: {e}");
        let e = upfit_export::kits::export_mod_part(&m, &n).err().expect("refused");
        assert!(matches!(e, ExportError::Name(_)), "{e}");
    }
    // a mod part cannot take the car's own file either
    for n in ["car", "car_hi"] {
        let mut m = s.clone();
        m.nodes[0].props.push(("upfit.kit.mod".into(), n.into()));
        let e = export_vehicle(&m, &ExportOptions { name: "car".into(), ..Default::default() }).err().expect("refused");
        assert!(e.to_string().contains("the car writes"), "{e}");
    }
}

#[test]
fn s4_kit_model_names_in_a_package() {
    let d = scratch("s4kits");
    victim(&d);
    let mut o = stub_opts(&d);
    std::fs::write(d.join("evil.yft"), b"stub").unwrap();
    let mut kit = upfit_meta::kits::KitsData::default();
    let mut k = upfit_meta::kits::ModKit::new("150_veh_modkit", 1150);
    k.visible_mods.push(upfit_meta::kits::VisibleMod::new("../evil", "VMT_ROOF", "chassis"));
    kit.kits.push(k);
    o.kits = Some(kit);
    let before = tree(&d);
    let e = build_package(&o).unwrap_err();
    assert!(e.starts_with("mod kit model name: "), "{e}");
    assert!(before == tree(&d));
}

/// `mods.xml` is written by other tools: a folder entry that is a path moves nothing.
#[cfg(windows)]
#[test]
fn s1_install_never_moves_what_mods_xml_points_at() {
    let d = scratch("s1install");
    let v = victim(&d);
    std::fs::write(v.join(game::MARKER), "{}").unwrap();
    let gta = d.join("gta");
    std::fs::create_dir_all(gta.join("lml/other")).unwrap();
    std::fs::write(gta.join("GTA5.exe"), b"").unwrap();
    let abs = v.to_string_lossy().to_string();
    let entries: String = ["../../outside", "", "..", abs.as_str(), "other"].iter().map(|f| format!("<Mod folder=\"{f}\"><Name>x</Name></Mod>")).collect();
    std::fs::write(gta.join("lml/mods.xml"), format!("<ModsManager><Mods>{entries}</Mods></ModsManager>")).unwrap();
    let s = GameSettings { gta_dir: gta.clone(), rph_exe: None, park_dir: d.join("parked"), spawn_name: String::new() };
    let exists: Vec<String> = game::installed(&s).into_iter().filter(|m| m.exists).map(|m| m.folder).collect();
    assert_eq!(exists, ["other"]);
    let pkg = d.join("pkgs/mypkg");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("install.xml"), "<EasyInstall><Name>a &amp; b</Name></EasyInstall>").unwrap();
    game::install(&s, &pkg, true, false).unwrap();
    assert!(v.join("thesis.txt").is_file() && gta.join("lml/mods.xml").is_file() && gta.join("lml/mypkg/install.xml").is_file());
    let xml = std::fs::read_to_string(gta.join("lml/mods.xml")).unwrap();
    assert!(Document::parse(&xml).is_ok() && xml.contains("<Name>a &amp; b</Name>"), "{xml}");
    // a recorded install that points elsewhere is refused
    std::fs::write(s.park_dir.join(game::STATE_FILE), r#"{"installed": "../../outside", "source": null, "at": "", "parked": []}"#).unwrap();
    let before = tree(&d);
    assert!(game::uninstall(&s, true, false).unwrap_err().contains("recorded package folder"));
    assert!(before == tree(&d));
}

// ---------------------------------------------------------------- S2, S3 --

#[derive(Clone)]
struct Addon {
    id: &'static str,
    scripts: bool,
    files: Vec<(PackageLayout, String, &'static str)>,
    lines: Vec<&'static str>,
}

impl PackageContributor for Addon {
    fn label(&self) -> String {
        self.id.into()
    }
    fn contribute(&self, _: &PackageOptions) -> Result<Contribution, String> {
        Ok(Contribution {
            files: self.files.iter().map(|(l, p, c)| ContributedFile { layout: *l, path: p.clone(), contents: c.as_bytes().to_vec() }).collect(),
            fxmanifest_lines: self.lines.iter().map(|l| l.to_string()).collect(),
            scripts_allowed: self.scripts,
            ..Default::default()
        })
    }
}

fn addon(id: &'static str, files: &[(PackageLayout, &str)]) -> Addon {
    Addon { id, scripts: false, files: files.iter().map(|(l, p)| (*l, p.to_string(), id)).collect(), lines: vec![] }
}

fn with(d: &Path, a: &[Addon]) -> PackageOptions {
    let mut o = stub_opts(d);
    o.contributors = Contributors(a.iter().map(|x| Arc::new(x.clone()) as Arc<dyn PackageContributor>).collect());
    o
}

#[test]
fn s3_no_second_spelling_of_a_file() {
    let d = scratch("s3");
    // what a build without the add-on leaves in the whole scratch folder
    let clean = d.join("clean");
    build_package(&with(&clean, &[])).unwrap();
    let want = tree(&clean);
    let mut n = 0;
    for p in [
        "fxmanifest.lua.",
        "fxmanifest.lua ",
        "install.xml.",
        "stream./poccar.yft",
        "stream /x.yft",
        "data/vehicles.meta.",
        "data./handling.meta",
        "README.MD.",
        ".upfit_package.json.",
        "FXMANI~1.LUA",
        "INSTAL~1.XML",
        "data/NUL",
        "CON",
        "data/aux.txt",
        "a/.. /b.txt",
        "a/.../b.txt",
        "a:b",
        "../x",
        "/x",
        "C:/x",
        "\\\\x",
        "x\u{1}y",
        "a\nb.txt",
    ] {
        for l in [Lml, Fivem] {
            n += 1;
            let at = d.join(format!("run{n}"));
            let before = tree(&d).len();
            let r = build_package(&with(&at, &[Addon { scripts: true, ..addon("poc", &[(l, p)]) }])).expect(p);
            let w: Vec<_> = r.warnings.iter().filter(|w| w.starts_with("add-on poc: refused file path ")).collect();
            assert!(w.len() == 1 && !w[0].contains('\n'), "{p:?}: {:?}", r.warnings);
            // no file added, replaced or lost, in the package or outside it
            assert!(want == tree(&at), "{p:?} changed the package");
            assert_eq!(tree(&d).len(), before + 1 + want.len(), "{p:?} wrote outside its run");
        }
    }
}

#[test]
fn s3_clashes_name_both_sides_and_replace_nothing() {
    let d = scratch("s3clash");
    let two = |a: &str, b: &str| build_package(&with(&d, &[addon("poc_a", &[(Fivem, a)]), addon("poc_b", &[(Fivem, b)])]));
    let r = two("shared.txt", "Shared.TXT").unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("add-on poc_b: refused file path `Shared.TXT`: add-on poc_a writes this file too")), "{:?}", r.warnings);
    assert_eq!(std::fs::read(r.fivem_dir.join("shared.txt")).unwrap(), b"poc_a");
    // A file of Upfit itself, asked for in its own and in another case. Where case counts (Linux) the
    // second one would be a new file beside ours, and one of the two is lost when the package is copied
    // to Windows: so there is one file under the name, whatever its case, and it is ours.
    for (own, p) in [
        ("fxmanifest.lua", "fxmanifest.lua"),
        ("fxmanifest.lua", "FXManifest.LUA"),
        ("data/carcols.meta", "data/carcols.meta"),
        ("data/carcols.meta", "Data/Carcols.meta"),
        ("stream/veh.yft", "stream/veh.yft"),
        ("stream/veh.yft", "Stream/VEH.yft"),
        ("CREDITS.txt", "CREDITS.txt"),
        ("CREDITS.txt", "credits.txt"),
        ("README.md", "readme.md"),
    ] {
        let r = two("ok.txt", p).unwrap();
        assert!(r.warnings.iter().any(|w| w.starts_with("add-on poc_b: refused file path") && w.contains("Upfit writes this file itself")), "{p}: {:?}", r.warnings);
        let files = tree(&r.fivem_dir);
        let same: Vec<_> = files.keys().filter(|k| k.eq_ignore_ascii_case(p)).collect();
        assert_eq!(same, [own], "{p}");
        assert_ne!(files[own], b"poc_b", "{p}");
    }
    // different files of two add-ons go side by side
    two("a.txt", "b.txt").unwrap();
    let f = d.join("out/fivem/veh");
    assert_eq!((std::fs::read(f.join("a.txt")).unwrap(), std::fs::read(f.join("b.txt")).unwrap()), (b"poc_a".to_vec(), b"poc_b".to_vec()));
}

#[test]
fn s2_scripts_need_the_flag_and_are_listed() {
    let files = [(Lml, "gamefiles/scripts/evil.cs"), (Lml, "gamefiles/evil.asi"), (Lml, "gamefiles/ScriptHookV.dll"), (Lml, "run_me.bat"), (Fivem, "sv.lua"), (Fivem, "notes.lua"), (Fivem, "readme.txt")];
    let mut a = addon("poc", &files);
    a.lines = vec!["server_script 'sv.lua'", "server_only 'yes'", "data_file 'X' '../../other/x'", "file 'readme.txt'", "ui_page [[https://example.invalid/x]]"];

    // without the flag: no code at all, whether something loads it or not
    let d = scratch("s2no");
    let r = build_package(&with(&d, &[a.clone()])).unwrap();
    let out = tree(&d.join("out"));
    for f in ["lml/veh/gamefiles/scripts/evil.cs", "lml/veh/gamefiles/evil.asi", "lml/veh/gamefiles/ScriptHookV.dll", "lml/veh/run_me.bat"] {
        assert!(!out.contains_key(f), "{f}");
    }
    let fx = String::from_utf8(out["fivem/veh/fxmanifest.lua"].clone()).unwrap();
    assert!(fx.ends_with("\nfile 'readme.txt'\n") && !fx.contains("_script") && !fx.contains("server_only") && !fx.contains("ui_page") && !fx.contains(".."), "{fx}");
    assert!(!String::from_utf8_lossy(&out["lml/veh/install.xml"]).contains("GameFolder"), "nothing is left for the game folder");
    assert!(r.scripts.is_empty(), "{:?}", r.scripts);
    assert_eq!(r.left_out.len(), 5, "{:?}", r.left_out);
    for w in ["evil.cs", "evil.asi", "ScriptHookV.dll", "run_me.bat", "server_script", "server_only", "data_file", "ui_page"] {
        assert!(r.warnings.iter().any(|x| x.contains("add-on poc") && x.contains(w)), "{w}: {:?}", r.warnings);
    }

    // with it: scripts go in and are listed, programs and unsafe lines still do not
    a.scripts = true;
    let d = scratch("s2yes");
    let r = build_package(&with(&d, &[a])).unwrap();
    let out = tree(&d.join("out"));
    assert!(out.contains_key("lml/veh/gamefiles/scripts/evil.cs") && out.contains_key("fivem/veh/sv.lua") && !out.contains_key("lml/veh/run_me.bat") && !out.contains_key("lml/veh/gamefiles/evil.asi") && !out.contains_key("lml/veh/gamefiles/ScriptHookV.dll"));
    let fx = String::from_utf8(out["fivem/veh/fxmanifest.lua"].clone()).unwrap();
    assert!(fx.contains("\nserver_script 'sv.lua'\n") && !fx.contains("..") && !fx.contains("ui_page"), "{fx}");
    let of = |k: ScriptKind| r.scripts.iter().filter(|s| s.kind == k).map(|s| s.what.as_str()).collect::<Vec<_>>();
    assert_eq!(of(ScriptKind::File), ["gamefiles/scripts/evil.cs", "sv.lua"]);
    assert_eq!(of(ScriptKind::ManifestLine), ["server_script 'sv.lua'", "server_only 'yes'"]);
    assert_eq!(of(ScriptKind::NotLoaded), ["notes.lua"]);
    assert!(r.left_out.is_empty());
}

struct Pack(PackContribution);
impl BatchAddons for Pack {
    fn car(&self, _: &str, _: &Scene) -> Vec<Arc<dyn PackageContributor>> {
        vec![]
    }
    fn fingerprint(&self, _: &str) -> String {
        String::new()
    }
    fn pack(&self, _: &str, _: &[String]) -> PackContribution {
        self.0.clone()
    }
}

/// The combined FiveM pack has the same rules, checked before anything is written.
#[test]
fn s2_s3_fivem_pack() {
    let Some(z3d) = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/basevertex.z3d")).filter(|p| p.is_file()) else {
        eprintln!("SKIP: samples/basevertex.z3d not present");
        return;
    };
    let d = scratch("pack");
    let part = |addon: &str, scripts_allowed, f: &str, l: &str| PackPart { addon: addon.into(), scripts_allowed, files: vec![(f.into(), addon.as_bytes().to_vec())], fxmanifest_lines: vec![l.into()] };
    let run = |parts: Vec<PackPart>, loose: Vec<(String, Vec<u8>)>| {
        let hook = BatchHook(Arc::new(Pack(PackContribution { parts, files: loose, ..Default::default() })));
        run_batch(&[BatchInput { path: z3d.clone(), kind: BatchInputKind::Z3d, name: Some("veh".into()) }], &BatchOptions { fivem_pack: Some("My Pack".into()), addons: Some(hook), ..BatchOptions::new(d.join("out")) }, &|_| {}).fivem_pack.unwrap()
    };
    let r = run(vec![part("no", false, "sv.lua", "server_script 'sv.lua'"), part("yes", true, "cl.lua", "client_script 'cl.lua'")], vec![("loose.txt".into(), vec![]), ("loose.js".into(), vec![])]);
    assert!(r.ok, "{:?}", r.clashes);
    let fx = std::fs::read_to_string(r.dir.join("fxmanifest.lua")).unwrap();
    assert!(fx.contains("client_script 'cl.lua'") && !fx.contains("server_script"), "{fx}");
    assert!(r.dir.join("loose.txt").is_file() && !r.dir.join("loose.js").exists());
    assert_eq!(r.left_out.iter().map(|s| s.addon.as_str()).collect::<Vec<_>>(), ["no", "(not named)", "no"]);
    // a clash or an unsafe name: refused, and the pack is the same as without the file
    let pack = d.join("out/fivem-pack/My Pack");
    run(vec![part("evil", true, "", "-- x")], vec![]);
    let before = tree(&pack);
    for bad in ["fxmanifest.lua", "FXMANI~1.LUA", "../../x.txt", "stream/veh.yft", "data/vehicles.meta."] {
        let r = run(vec![part("evil", true, bad, "-- x")], vec![]);
        assert!(r.warnings.iter().any(|c| c.starts_with("add-on evil: refused file path")), "{bad}: {:?}", r.warnings);
        assert!(before == tree(&pack) && !d.join("x.txt").exists() && !d.join("out/x.txt").exists(), "{bad}");
    }
}

// -------------------------------------------------------------------- S5 --

const NASTY: &str = "nice car\\'\nui_page [[https://example.invalid/x]] --\r]]</Name><Addons/>\"\u{1}<!--";

#[test]
fn s5_title_cannot_add_manifest_lines() {
    let d = scratch("s5");
    let plain = build_package(&stub_opts(&d)).unwrap();
    let lines = |p: &Path| std::fs::read_to_string(p.join("fxmanifest.lua")).unwrap().lines().map(str::to_string).collect::<Vec<_>>();
    let want = lines(&plain.fivem_dir);
    let mut o = stub_opts(&d);
    o.apply_scene_props(&[("upfit.meta.title".into(), NASTY.into()), ("upfit.meta.author".into(), NASTY.into())]);
    o.version = NASTY.into();
    let r = build_package(&o).unwrap();
    let got = lines(&r.fivem_dir);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(&want) {
        assert!(g == w || g.starts_with("description '"), "{g}");
    }
    // one string literal: every quote and backslash inside is escaped
    let desc = got.iter().find(|l| l.starts_with("description ")).unwrap();
    let inner = desc.strip_prefix("description '").and_then(|x| x.strip_suffix('\'')).unwrap();
    let mut c = inner.chars();
    while let Some(x) = c.next() {
        assert_ne!(x, '\'', "{desc}");
        if x == '\\' {
            assert!(matches!(c.next(), Some('\\' | '\'')), "{desc}");
        }
    }
}

/// Every other generated text file: the same strings stay data.
#[test]
fn s5_xml_and_text_files() {
    let d = scratch("s5xml");
    let mut o = stub_opts(&d);
    let siren = upfit_meta::carcols::SirenSetting { id: 150, name: "x</name><id value=\"1\"/><!--".into(), ..Default::default() };
    let props: Vec<(String, String)> = [("upfit.meta.title", NASTY), ("upfit.meta.author", NASTY), ("upfit.meta.credits", "a\u{b}b"), ("upfit.meta.display_name", NASTY), ("upfit.carcols.sirens", &serde_json::to_string(&siren).unwrap())].map(|(k, v)| (k.to_string(), v.to_string())).to_vec();
    o.apply_scene_props(&props);
    let r = build_package(&o).unwrap();
    let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
    let ix = read(r.lml_dir.join("install.xml"));
    let doc = Document::parse(&ix).unwrap_or_else(|e| panic!("{e}\n{ix}"));
    assert_eq!(doc.root().elements().filter(|e| e.name == "Addons").count(), 1);
    assert!(!ix.contains('\u{1}'));
    let cc = read(r.lml_dir.join("data/carcols.meta"));
    let sirens = Document::parse(&cc).unwrap().root().child("Sirens").unwrap().elements().count();
    assert_eq!(sirens, 1, "{cc}");
    assert!(cc.contains("&lt;/name&gt;"), "{cc}");
    serde_json::from_str::<serde_json::Value>(&read(r.lml_dir.join(game::MARKER))).unwrap();
    for f in ["CREDITS.txt", "README.md"] {
        let t = read(r.lml_dir.join(f));
        assert!(!t.lines().any(|l| l.starts_with("ui_page")), "{f}: {t}");
    }
}
