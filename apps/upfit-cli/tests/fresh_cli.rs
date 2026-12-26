//! What a new user meets: a PC without an add-ons folder, and own .meta files beside a finished car.
//! `LOCALAPPDATA` points at a scratch folder: the user's own is never read or written.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Dir(PathBuf);
impl Dir {
    fn new(tag: &str) -> Dir {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("fresh_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn at(&self, n: &str) -> String {
        self.0.join(n).to_string_lossy().into_owned()
    }
    /// (exit code, stdout, stderr) on a PC whose application data folder is `local`.
    /// macOS and Linux find the user's folders through HOME and the XDG variables, not LOCALAPPDATA: all of them point into the
    /// test folder, so that a test never reads or writes the real folders of the person who runs it.
    fn cli(&self, local: &str, args: &[&str]) -> (i32, String, String) {
        let home = self.0.join(local);
        let mut c = Command::new(env!("CARGO_BIN_EXE_upfit-cli"));
        c.args(args).env("LOCALAPPDATA", &home).env("HOME", &home);
        for name in ["UPFIT_ADDONS_DIR", "UPFIT_CONFIG_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"] {
            c.env_remove(name);
        }
        let o = c.output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }
    fn car(&self, rel: &str) -> String {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/upfit-rage/tests/fixtures/box_car/poccar.yft"), &p).unwrap();
        p.to_string_lossy().into_owned()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A project the built-in check `tool_siren_materials/below_glass` has something to say about.
fn police(at: &str) {
    use upfit_scene::{Material, Mesh, Node, NodeKind, Scene, SubMesh};
    let mut s = Scene { name: "car".into(), ..Default::default() };
    for (n, sh) in [("glass", "vehicle_vehglass"), ("light", "vehicle_lightsemissive")] {
        let mut m = Material::named(n);
        m.shader = Some(sh.into());
        s.materials.push(m);
    }
    let node = |name: &str, mesh, kind| {
        let mut n = Node::new(name, kind);
        n.mesh = mesh;
        n
    };
    let root = s.add_node(node("chassis", None, NodeKind::Dummy), None);
    for (i, name) in ["window_lf", "siren1"].into_iter().enumerate() {
        s.meshes.push(Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: Some(vec![[0.0, 0.0, 1.0]; 3]),
            uvs: vec![vec![[0.0, 0.0]; 3]],
            indices: vec![0, 1, 2],
            submeshes: vec![SubMesh { material: i, start: 0, count: 3 }],
            ..Default::default()
        });
        s.add_node(node(name, Some(i), NodeKind::Mesh), Some(root));
    }
    upfit_project::Project::create(Path::new(at), s).unwrap().save().unwrap();
}

#[test]
fn built_in_add_ons_check_without_an_add_ons_folder() {
    let d = Dir::new("check");
    let car = d.at("car.upfit");
    police(&car);
    std::fs::create_dir_all(d.0.join("empty/upfit/addons")).unwrap();
    std::fs::create_dir_all(d.0.join("none")).unwrap();
    let ids = |local: &str, extra: &[&str]| -> Vec<String> {
        let (c, out, err) = d.cli(local, &[&["--json", "check", &car], extra].concat());
        assert_eq!(c, 0, "{out}{err}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        v["findings"].as_array().unwrap().iter().map(|f| f["check"].as_str().unwrap().to_string()).collect()
    };
    let none = ids("none", &[]);
    assert!(none.iter().any(|c| c.starts_with("tool_")), "{none:?}");
    assert_eq!(none, ids("empty", &[]));
    assert!(ids("none", &["--no-addons"]).iter().all(|c| !c.contains('/')));
    assert_eq!(std::fs::read_dir(d.0.join("none")).unwrap().count(), 0, "a check creates no folder");
}

#[test]
fn own_metas_are_announced_and_can_be_left_out() {
    let d = Dir::new("metas");
    let car = d.car("pack/stream/a.yft");
    let mut set = upfit_meta::template::police_set("a", 200);
    let mut h = upfit_meta::handling::HandlingMeta::parse(&set["handling.meta"]).unwrap();
    h.set(0, "fMass", "1800.000000");
    set.insert("handling.meta".into(), h.to_string());
    std::fs::create_dir_all(d.0.join("pack/data")).unwrap();
    for (f, t) in &set {
        std::fs::write(d.0.join("pack/data").join(f), t).unwrap();
    }
    let mass = |out: &str| std::fs::read_to_string(d.0.join(out).join("lml/a/data/handling.meta")).unwrap().contains("<fMass value=\"1800");
    let run = |out: &str, extra: &[&str]| {
        let o = d.at(out);
        let (c, text, err) = d.cli("none", &[&["package", &car, "--any-stream", "--out", &o], extra].concat());
        assert_eq!(c, 0, "{text}{err}");
        text
    };
    let line = |t: &str| t.lines().find(|l| l.contains("meta files:")).unwrap_or_default().to_string();
    let l = line(&run("with", &[]));
    assert!(l.contains("the car's own values are kept, from ") && l.contains("data: vehicles.meta, handling.meta, carvariations.meta") && mass("with"), "{l}");
    let l = line(&run("without", &["--no-own-meta"]));
    assert!(l.contains("not looked for, as asked") && !mass("without"), "{l}");
    let (_, out, _) = d.cli("none", &["import", "yft", &car, "--no-own-meta", "--dry-run"]);
    assert!(line(&out).contains("not looked for"), "{out}");
    assert_eq!(d.cli("none", &["import", "yft", &car, "--no-own-meta", "--meta", &d.at("pack/data"), "--dry-run"]).0, 2);
}

/// Siren ids 255 and 65535: an error in `check`, `package` and `verify` at every limit, with the exit
/// codes of a siren id without a setting. The package is written all the same.
#[test]
fn reserved_siren_ids_are_errors() {
    let d = Dir::new("reserved");
    let car = d.car("a.yft");
    let base = d.at("base.upfit");
    let (c, out, err) = d.cli("none", &["import", "yft", &car, "--out", &base]);
    assert_eq!(c, 0, "{out}{err}");
    assert_eq!(d.cli("none", &["meta", "init", &base, "--name", "a"]).0, 0);
    let mut siren = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|s| s.id == 13).unwrap();
    for limit in ["20", "32"] {
        for (id, bad) in [(255, true), (65535, true), (200, false)] {
            siren.id = id;
            let mut p = upfit_project::Project::open(Path::new(&base)).unwrap();
            for (key, to) in [("upfit.siren_limit", limit.to_string()), ("upfit.carcols.sirens", serde_json::to_string(&siren).unwrap())] {
                let from = p.scene().prop(key).map(str::to_string);
                p.execute_scene_edit(&upfit_scene::edit::SceneEdit::SetSceneProp { key: key.into(), from, to: Some(to) }).unwrap();
            }
            p.save().unwrap();
            drop(p);
            let tag = format!("id {id}, limit {limit}");
            let said = format!("siren setting id {id} is reserved by the SirenSetting Limit Adjuster and must not be used");

            let (c, out, _) = d.cli("none", &["check", &base]);
            assert_eq!((c, out.contains(&format!("severe   siren.id.reserved: {said}"))), (0, bad), "{tag}: {out}");

            let o = d.at(&format!("out{id}_{limit}"));
            let (c, out, err) = d.cli("none", &["package", &base, "--any-stream", "--out", &o]);
            assert_eq!(c, if bad { 3 } else { 0 }, "{tag}: {out}{err}");
            assert_eq!(out.contains("verdict ERRORS"), bad, "{tag}: {out}");
            assert_eq!(out.matches(&said).count(), bad as usize, "{tag}: {out}");
            let lml = Path::new(&o).join("lml/a");
            assert!(std::fs::read_to_string(lml.join("data/carvariations.meta")).unwrap().contains(&format!("<sirenSettings value=\"{id}\"")), "{tag}");

            let lml = lml.to_string_lossy().into_owned();
            for args in [vec!["verify", &lml], vec!["verify", &lml, "--siren-limit", limit]] {
                let (c, out, _) = d.cli("none", &args);
                assert_eq!((c, out.contains(&format!("Siren id {id} is reserved."))), (if bad { 2 } else { 0 }, bad), "{tag}: {out}");
            }
        }
    }
}

/// No author is worth a note, never another verdict or exit code.
#[test]
fn a_missing_author_is_a_note() {
    let d = Dir::new("author");
    let car = d.car("a.yft");
    let run = |out: &str, extra: &[&str]| {
        let o = d.at(out);
        let args = [&["package", &car, "--any-stream", "--out", &o], extra].concat();
        let (c, text, _) = d.cli("none", &args);
        let (strict, _, _) = d.cli("none", &[&["--strict"], &args[..]].concat());
        (c, strict, text.lines().find(|l| l.starts_with("verdict")).unwrap().to_string(), text)
    };
    let (c, strict, verdict, text) = run("without", &[]);
    assert_eq!(text.matches("names no author").count(), 1, "{text}");
    assert!(text.contains("note: The package names no author. To set one: --author"), "{text}");
    let (c2, strict2, verdict2, named) = run("with", &["--author", "Me"]);
    assert!(!named.contains("names no author"), "{named}");
    assert_eq!((c, strict, verdict), (c2, strict2, verdict2));

    let p = d.at("car.upfit");
    police(&p);
    let check = |strict: bool| {
        let (c, out, _) = d.cli("none", &[if strict { &["--strict"][..] } else { &[] }, &["check", &p]].concat());
        (c, out.lines().find(|l| l.contains("pkg.no_author")).unwrap_or_default().to_string(), out)
    };
    let (c, line, _) = check(false);
    assert!(c == 0 && line.starts_with("info "), "{line}");
    // --strict counts warnings and errors, not notes
    let (c0, _, out) = check(true);
    let mut pr = upfit_project::Project::open(Path::new(&p)).unwrap();
    pr.execute_scene_edit(&upfit_scene::edit::SceneEdit::SetSceneProp { key: "upfit.meta.author".into(), from: None, to: Some("Me".into()) }).unwrap();
    pr.save().unwrap();
    let (c1, line, out1) = check(true);
    assert!(line.is_empty() && c1 == c0, "{line}");
    let sums = |o: &str| o.lines().last().unwrap().split(',').take(2).collect::<Vec<_>>().join(",");
    assert_eq!(sums(&out), sums(&out1));
}

/// One change is not a "preset", a refusal is printed once, and a new add-on is nobody's yet.
#[test]
fn small_texts() {
    let d = Dir::new("texts");
    let car = d.at("car.upfit");
    police(&car);
    assert_eq!(d.cli("none", &["meta", "init", &car, "--name", "mycar"]).0, 0);
    let (_, out, _) = d.cli("none", &["meta", "set", &car, "handling.meta", "fMass", "1500.0"]);
    assert!(out.contains("Set handling.meta fMass") && !out.contains("preset"), "{out}");
    let (_, out, _) = d.cli("none", &["project", "history", &car]);
    assert!(out.contains("Set handling.meta fMass") && !out.contains("Apply preset"), "{out}");

    let x = d.at("x");
    let (c, out, err) = d.cli("none", &["addon", "new", "my_tool", &x]);
    assert_eq!(c, 0, "{out}{err}");
    let dir = [d.0.join("x"), d.0.join("x/my_tool")].into_iter().find(|p| p.join("addon.toml").is_file()).unwrap();
    let toml = std::fs::read_to_string(dir.join("addon.toml")).unwrap();
    assert!(toml.contains("authors = []") && toml.contains("description = \"\"") && !toml.contains("Upfit\"]"), "{toml}");
    let dir = dir.to_string_lossy().into_owned();
    let (c, out, err) = d.cli("none", &["addon", "install", &dir]);
    assert_eq!(c, 0, "{out}{err}");
    let (c, _, err) = d.cli("none", &["addon", "install", &dir]);
    assert!(c == 3 && err.contains("--replace"), "{err}");
    std::fs::write(Path::new(&dir).join("addon.toml"), "id = \"BAD ID\"\nname = 5\n").unwrap();
    let (c, _, err) = d.cli("none", &["addon", "install", &dir]);
    let last = err.trim().rsplit(": ").next().unwrap();
    assert!(c == 3 && err.matches(last).count() == 1, "{err}");
}
