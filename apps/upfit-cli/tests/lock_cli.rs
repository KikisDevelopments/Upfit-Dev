//! Every CLI route that reads a `.yft` refuses a locked one, `--lock` on export /
//! export-vehicle / package / batch, and an add-on's `check_import`. Fixtures are in the repo;
//! the sample car part skips when samples/ is absent.

use std::path::{Path, PathBuf};
use std::process::Command;

struct TmpDir(PathBuf);
impl TmpDir {
    fn new(tag: &str) -> TmpDir {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("lock_cli_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        TmpDir(d)
    }
    fn at(&self, n: &str) -> String {
        s(&self.0.join(n))
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}
#[path = "../../../crates/upfit-limits/support/samples.rs"]
mod samples;

/// A real ZModeler export of a simple shape (only the maintainers have them).
fn fixture(n: &str) -> Option<String> {
    samples::repo_file(&format!("crates/upfit-rage/tests/fixtures/zmod_lock/{n}")).map(|p| s(&p))
}
/// A car made of a box, written by Upfit, open.
fn open_car() -> String {
    s(&root().join("crates/upfit-rage/tests/fixtures/box_car/poccar.yft"))
}
/// (exit code, stdout + stderr) with `addons` as the add-ons root.
fn cli(addons: &str, args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).env("UPFIT_ADDONS_DIR", addons).output().unwrap();
    (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// Every command that takes a `.yft`, as argument lists writing below `d`.
fn routes(d: &TmpDir, yft: &str, tag: &str) -> Vec<Vec<String>> {
    let o = |n: &str| d.at(&format!("{tag}_{n}"));
    let v = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    vec![
        v(&["import", "info", yft]),
        v(&["import", "yft", yft, "--dry-run"]),
        v(&["import", "yft", yft, "--out", &o("p.upfit")]),
        v(&["export", yft, "--name", "x", "--out", &o("export")]),
        v(&["export", "obj", yft, "--out", &o("x.obj")]),
        v(&["export-vehicle", yft, &o("ev"), "--name", "x"]),
    ]
}

#[test]
fn locked_fixture_is_refused_on_every_route() {
    let d = TmpDir::new("routes");
    let no_addons = d.at("none");
    let Some(locked) = fixture("cone_locked_1.yft") else { return };
    for r in routes(&d, &locked, "l") {
        let a: Vec<&str> = r.iter().map(String::as_str).collect();
        let (c, out) = cli(&no_addons, &a);
        assert_eq!(c, 3, "{a:?}: {out}");
        assert!(out.contains("locked it in ZModeler"), "{a:?}: {out}");
    }
    let written: Vec<_> = std::fs::read_dir(&d.0).unwrap().flatten().map(|e| e.path()).collect();
    assert!(written.is_empty(), "refused commands write nothing: {written:?}");
    // the open fixture is never refused for a lock
    for r in [routes(&d, &fixture("cone_unlocked_1.yft").unwrap(), "u"), routes(&d, &open_car(), "o")].concat() {
        let a: Vec<&str> = r.iter().map(String::as_str).collect();
        let (_, out) = cli(&no_addons, &a);
        assert!(!out.contains("locked it") && !out.contains("not opened") && !out.contains("protected"), "{a:?}: {out}");
    }
    let (c, out) = cli(&no_addons, &["--json", "import", "info", &locked]);
    assert!(c == 3 && out.contains("\"refusal_kind\": \"protected\""), "{out}");
}

#[test]
fn addon_check_takes_part() {
    let d = TmpDir::new("addon");
    let addons = d.at("addons");
    let a = d.0.join("addons/guard");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(a.join("addon.toml"), "id = \"guard\"\nname = \"Guard\"\nversion = \"1.0.0\"\nupfit_api = \"1\"\ncapabilities = [\"permission\"]\n").unwrap();
    let script = |body: &str| std::fs::write(a.join("main.lua"), format!("return {{ check_import = function(file) {body} end }}")).unwrap();
    let open = open_car();
    script("if file.resource_type == 162 and file.read(0, 4) == 'RSC7' and #file.content(0, 100) == 100 then return { verdict = 'restricted_by_author', message = 'Guard says no.' } end");
    let (c, out) = cli(&addons, &["import", "info", &open]);
    assert!(c == 3 && out.contains("Guard says no."), "{out}");
    script("error('boom')");
    let (c, out) = cli(&addons, &["import", "info", &open]);
    assert!(c == 3 && out.contains("add-on 'guard' could not check it"), "{out}");
    script("return nil");
    let (_, out) = cli(&addons, &["import", "info", &open]);
    assert!(!out.contains("guard"), "{out}");
    script("return { verdict = 'allowed' }");
    let Some(locked) = fixture("cone_locked_1.yft") else { return };
    let (c, out) = cli(&addons, &["import", "info", &locked]);
    assert!(c == 3 && out.contains("locked it in ZModeler"), "{out}");
}

#[cfg(feature = "export-lock")]
#[test]
fn lock_flag_on_the_export_commands() {
    let Some(z) = samples::file("car.z3d") else { return };
    let car = z.file_stem().unwrap().to_string_lossy().into_owned();
    let z = s(&z);
    let d = TmpDir::new("flag");
    let none = d.at("none");
    let ok = |a: &[&str]| {
        let (c, out) = cli(&none, a);
        assert_eq!(c, 0, "{a:?}: {out}");
    };
    ok(&["export", &z, "--name", "car", "--out", &d.at("a"), "--lock"]);
    ok(&["export-vehicle", &z, &d.at("b"), "--name", "car", "--lock"]);
    ok(&["package", &z, "--name", "car", "--out", &d.at("c"), "--author", "Jane Doe", "--lock"]);
    ok(&["batch", &z, "--out", &d.at("e"), "--lock"]);
    ok(&["export", &z, "--name", "car", "--out", &d.at("open")]);
    for f in ["a/car.yft", "b/car_hi.yft", "c/lml/car/stream/car.yft", &format!("e/{car}/lml/{car}/stream/{car}.yft")] {
        let (c, out) = cli(&none, &["import", "yft", &d.at(f), "--dry-run"]);
        assert!(c == 3 && out.contains("protected"), "{f}: {out}");
        assert_eq!(out.contains("(Jane Doe)"), f.starts_with("c/"), "{f}: {out}");
    }
    ok(&["import", "yft", &d.at("open/car.yft"), "--dry-run"]);
    // merging into an open project
    ok(&["import", "yft", &d.at("open/car.yft"), "--out", &d.at("p.upfit")]);
    let before = std::fs::read(d.0.join("p.upfit/scene.json")).unwrap();
    let (c, out) = cli(&none, &["import", "yft", &d.at("a/car.yft"), "--into", &d.at("p.upfit")]);
    assert!(c == 3 && out.contains("protected"), "{out}");
    assert!(before == std::fs::read(d.0.join("p.upfit/scene.json")).unwrap(), "project unchanged");
    // the rewriting builds do not take locked input either
    let (c, out) = cli(&none, &["bisect-build", "--vanilla", &d.at("open/car"), "--ours", &d.at("a/car"), &d.at("bisect")]);
    assert!(c == 3 && out.contains("protected") && !d.0.join("bisect").exists(), "{out}");
}
