//! The Mod kits add-on switch seen from the CLI. Uses samples/basevertex.z3d
//! (gitignored; skipped when absent) plus a hand-made box marked as a mod part.
//!
//! * `kit` commands refuse with a plain sentence naming the add-on while it is off, and run
//!   with `--even-if-addon-off`;
//! * switching off -> on -> off (user setting) leaves the project folder byte-identical, and the
//!   project-level switch leaves the kit data byte-identical;
//! * `package` with kits and the add-on off refuses; `--plain-car` builds a package without mod
//!   files and without a Kits section and says so in the build report;
//! * a project without kits builds a byte-identical package with the add-on on and off.
//!
//! Every add-ons root is a scratch folder; scratch folders are deleted at the end.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use upfit_mesh::create::{add_primitive, PrimitiveOptions, PrimitiveShape};
use upfit_project::Project;
use upfit_scene::glam::{Mat4, Vec3};

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tmp(tag: &str) -> Tmp {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("upfit-mka-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Tmp(d)
}

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

/// Run the CLI with its add-ons root pinned to `ad` (never the user's own).
fn cli(ad: &Path, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).env("UPFIT_ADDONS_DIR", ad).args(args).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

/// Every file under `d` (relative path -> bytes).
fn tree(d: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![d.to_path_buf()];
    while let Some(x) = stack.pop() {
        for e in std::fs::read_dir(&x).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(d).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// basevertex as a project named `bvk` (+ a box under the first root when `with_box`).
fn make_project(dir: &Path, with_box: bool) -> Option<()> {
    let z = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/basevertex.z3d");
    if !z.is_file() {
        eprintln!("SKIP: {} not present", z.display());
        return None;
    }
    let zf = upfit_z3d::Z3dFile::read(&z).unwrap();
    let zp = upfit_z3d::Project::load(&zf);
    let mut scene = upfit_z3d::project_to_scene(&zf, &zp);
    if with_box {
        // basevertex is a bare light bar: give it a `chassis` bone to attach the mod part to
        let root = scene.roots[0];
        let mut ch = upfit_scene::Node::new("chassis", upfit_scene::NodeKind::Dummy);
        ch.parent = Some(root);
        scene.nodes.push(ch);
        let i = scene.nodes.len() - 1;
        scene.nodes[root].children.push(i);
    }
    let mut p = Project::create(dir, scene).unwrap();
    let e = upfit_project::meta::init_edit(p.scene(), "bvk", 200).unwrap();
    p.execute_scene_edit(&e).unwrap();
    if with_box {
        let sc = p.scene();
        let parent = sc.nodes.iter().position(|n| n.name.eq_ignore_ascii_case("chassis")).or_else(|| sc.nodes.iter().position(|n| matches!(n.kind, upfit_scene::NodeKind::Dummy))).unwrap_or(sc.roots[0]);
        eprintln!("box parent: {}", sc.nodes[parent].name);
        let mut o = PrimitiveOptions::new(PrimitiveShape::Box { size: Vec3::new(0.4, 0.1, 0.2), segments: [1; 3] }, Some(parent));
        o.transform = Mat4::from_translation(Vec3::new(0.0, 0.3, 0.0));
        o.name = Some("upfit_lbar".into());
        let c = add_primitive(p.scene(), &o).unwrap();
        p.execute_scene_edit(&c.edit).unwrap();
    }
    p.save().unwrap();
    Some(())
}

#[test]
fn kit_commands_and_package_follow_the_switch() {
    let t = tmp("kits");
    let ad = t.0.join("addons");
    let dir = t.0.join("bvk.upfit");
    if make_project(&dir, true).is_none() {
        return;
    }
    let pd = s(&dir);
    // on by default (fresh add-ons root): kit + one mod part through the CLI
    let (c, o, e) = cli(&ad, &["--json", "kit", "add", &pd]);
    assert_eq!(c, 0, "{o}{e}");
    let (c, o, e) = cli(&ad, &["--json", "kit", "add-entry", &pd, "--node", "upfit_lbar", "--template", "lightbar"]);
    assert!(c == 0 || c == 1, "{o}{e}");
    assert!(!ad.exists(), "kit commands never create the add-ons root");
    let kit_text = Project::open(&dir).unwrap().scene().prop(upfit_meta::kits::PROP_KITS).unwrap().to_string();
    assert!(kit_text.contains("bvk_"), "{kit_text}");
    let before = tree(&dir);
    // control: with the add-on on the package holds the mod file and the kit
    let ctl = t.0.join("ctl");
    let (c, o, e) = cli(&ad, &["package", &pd, "--out", &s(&ctl)]);
    assert!(c == 0 || c == 1, "{o}{e}");
    let model = upfit_meta::kits::KitsData::from_prop(Some(&kit_text)).unwrap().kits[0].visible_mods[0].model_name.clone();
    assert!(ctl.join("fivem/bvk/stream").join(format!("{model}.yft")).is_file(), "on: {model}.yft missing");
    assert!(std::fs::read_to_string(ctl.join("fivem/bvk/data/carcols.meta")).unwrap().contains("<Kits>"));
    assert!(tree(&dir) == before, "a package build changed the project");

    // user switch off -> kit refuses with the add-on's name, override runs it
    let (c, o, e) = cli(&ad, &["--json", "addon", "--addons-dir", &s(&ad), "disable", "modkits"]);
    assert_eq!(c, 0, "{o}{e}");
    let (c, _, e) = cli(&ad, &["kit", "list", &pd]);
    assert_ne!(c, 0);
    assert!(e.contains("the Mod kits add-on is switched off") && e.contains("--even-if-addon-off"), "{e}");
    let (c, o, e) = cli(&ad, &["--json", "kit", "--even-if-addon-off", "list", &pd]);
    assert!(c == 0 || c == 1, "{o}{e}");
    assert!(o.contains("bvk_"), "{o}");
    // templates (no project) refuse too: the whole tool is off
    let (c, _, e) = cli(&ad, &["kit", "templates"]);
    assert_ne!(c, 0, "{e}");

    // package: refused without the explicit choice, nothing built
    let out = t.0.join("out");
    let (c, o, e) = cli(&ad, &["package", &pd, "--out", &s(&out)]);
    assert_ne!(c, 0, "{o}");
    assert!(e.contains("Export stopped") && e.contains("--plain-car") && e.contains("Mod kits add-on is off"), "{e}");
    assert!(!out.join("lml").exists(), "a refused build writes no package");
    // --plain-car: no mod files, no Kits, the report says so
    let (c, o, e) = cli(&ad, &["--json", "package", &pd, "--out", &s(&out), "--plain-car"]);
    assert!(c == 0 || c == 1, "{o}{e}");
    let j: serde_json::Value = serde_json::from_str(&o).unwrap();
    let warns = j["warnings"].to_string();
    assert!(warns.contains("built as a plain car") && warns.contains("no kits written"), "{warns}");
    for layout in ["lml", "fivem"] {
        let root = out.join(layout).join("bvk");
        let stream: Vec<String> = std::fs::read_dir(root.join("stream")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert!(stream.iter().all(|f| f.starts_with("bvk.") || f.starts_with("bvk_hi.") || f.starts_with("bvk+hi.")), "{layout}: {stream:?}");
        let cc = std::fs::read_to_string(root.join("data/carcols.meta")).unwrap_or_default();
        assert!(!cc.contains("<Kits>") && !cc.contains("kitName"), "{layout} carcols has kits");
        let cv = std::fs::read_to_string(root.join("data/carvariations.meta")).unwrap();
        assert!(!cv.contains(&kit_name(&kit_text)), "{layout} carvariations links the kit");
    }

    // on again (user): the folder never changed
    let (c, _, _) = cli(&ad, &["addon", "--addons-dir", &s(&ad), "enable", "modkits"]);
    assert_eq!(c, 0);
    let (c, _, e) = cli(&ad, &["kit", "list", &pd]);
    assert!(c == 0 || c == 1, "{e}");
    let (c, _, _) = cli(&ad, &["addon", "--addons-dir", &s(&ad), "disable", "modkits"]);
    assert_eq!(c, 0);
    assert!(tree(&dir) == before, "off -> on -> off (user switch) changed the project folder");

    // project switch: only the enable prop changes, the kit data stays byte-identical
    cli(&ad, &["addon", "--addons-dir", &s(&ad), "enable", "modkits"]);
    for v in ["disable", "enable", "disable"] {
        let (c, o, e) = cli(&ad, &["addon", "--addons-dir", &s(&ad), v, "modkits", "--project", &pd]);
        assert_eq!(c, 0, "{v}: {o}{e}");
    }
    let p = Project::open(&dir).unwrap();
    assert_eq!(p.scene().prop(upfit_meta::kits::PROP_KITS).unwrap(), kit_text);
    assert!(p.scene().nodes.iter().any(|n| n.props.iter().any(|(k, _)| k == upfit_meta::kits::NODE_PROP_MOD)));
    drop(p);
    let (c, _, e) = cli(&ad, &["kit", "list", &pd]);
    assert_ne!(c, 0);
    assert!(e.contains("switched off for this project"), "{e}");
}

fn kit_name(prop: &str) -> String {
    upfit_meta::kits::KitsData::from_prop(Some(prop)).unwrap().kits[0].kit_name.clone()
}

#[test]
fn no_kits_package_is_identical_on_and_off() {
    let t = tmp("plain");
    let ad = t.0.join("addons");
    let dir = t.0.join("bvk.upfit");
    if make_project(&dir, false).is_none() {
        return;
    }
    let pd = s(&dir);
    let on = t.0.join("on");
    let (c, o, e) = cli(&ad, &["package", &pd, "--out", &s(&on)]);
    assert!(c == 0 || c == 1, "{o}{e}");
    let (c, _, _) = cli(&ad, &["addon", "--addons-dir", &s(&ad), "disable", "modkits"]);
    assert_eq!(c, 0);
    let off = t.0.join("off");
    let (c, o, e) = cli(&ad, &["package", &pd, "--out", &s(&off)]);
    assert!(c == 0 || c == 1, "{o}{e}");
    let (a, b) = (tree(&on.join("lml")), tree(&off.join("lml")));
    let (fa, fb) = (tree(&on.join("fivem")), tree(&off.join("fivem")));
    assert!(!a.is_empty() && !fa.is_empty());
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (k, v) in &a {
        assert!(b[k] == *v, "lml/{k} differs on vs off");
    }
    for (k, v) in &fa {
        assert!(fb[k] == *v, "fivem/{k} differs on vs off");
    }
    eprintln!("{} LML + {} FiveM files identical with Mod kits on and off", a.len(), fa.len());
}
