//! `upfit-cli rpf` and `import yft <pack>`. Every pack is built here from the box car of the repository.

use std::path::{Path, PathBuf};
use std::process::Command;

struct TmpDir(PathBuf);
impl TmpDir {
    fn new(tag: &str) -> TmpDir {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rpf_cli_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        TmpDir(d)
    }
    fn at(&self, n: &str) -> String {
        self.0.join(n).to_string_lossy().into_owned()
    }
    fn put(&self, n: &str, b: impl AsRef<[u8]>) -> String {
        let p = self.0.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b).unwrap();
        self.at(n)
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[path = "../../../crates/upfit-limits/support/samples.rs"]
mod samples;

fn cli(args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).env("UPFIT_ADDONS_DIR", env!("CARGO_TARGET_TMPDIR").to_string() + "/no_addons").output().unwrap();
    (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}
fn car(n: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/upfit-rage/tests/fixtures/box_car").join(n)).unwrap()
}
/// Files below a folder: relative path and contents.
fn tree(d: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, at: &str, v: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let n = format!("{at}{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                v.push((format!("{n}/"), vec![]));
                walk(&e.path(), &format!("{n}/"), v);
            } else {
                v.push((n, std::fs::read(e.path()).unwrap()));
            }
        }
    }
    let mut v = vec![];
    walk(d, "", &mut v);
    v.sort();
    v
}
/// A folder like an unpacked pack with these cars, and the archive of it.
fn pack(t: &TmpDir, cars: &[&str]) -> String {
    for c in cars {
        t.put(&format!("in/x64/vehicles.rpf/{c}.yft"), car("poccar.yft"));
    }
    t.put(&format!("in/x64/vehicles.rpf/{}_hi.yft", cars[0]), car("poccar_hi.yft"));
    t.put("in/content.xml", "<content/>".repeat(50));
    std::fs::create_dir_all(t.0.join("in/x64/empty_mods.rpf")).unwrap();
    let (code, text) = cli(&["rpf", "build", &t.at("in"), "--out", &t.at("dlc.rpf")]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("One PC loaded packs built this way in story mode; nothing else was tried."), "{text}");
    t.at("dlc.rpf")
}

#[test]
fn build_list_extract() {
    let t = TmpDir::new("round");
    let p = pack(&t, &["a", "b"]);
    let (code, text) = cli(&["rpf", "list", &p]);
    assert_eq!(code, 0);
    assert!(text.contains("resource  x64/vehicles.rpf/a.yft") && text.contains("models: a, b") && text.contains("dlc.rpf: 4 files"), "{text}");
    let (_, json) = cli(&["--json", "rpf", "list", &p]);
    let j: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!((j["entries"].as_array().unwrap().len(), j["models"].as_array().unwrap().len()), (6, 2), "{json}");
    let (code, text) = cli(&["rpf", "extract", &p, "--out", &t.at("out")]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(tree(&t.0.join("in")), tree(&t.0.join("out")));

    // nothing is replaced without being told
    let before = std::fs::read(&p).unwrap();
    t.put("in/more.txt", "x");
    let (code, text) = cli(&["rpf", "build", &t.at("in"), "--out", &p]);
    assert!(code == 3 && text.contains("already exists (use --replace)"), "{code} {text}");
    assert_eq!(std::fs::read(&p).unwrap(), before);
    assert_eq!(cli(&["rpf", "build", &t.at("in"), "--out", &p, "--replace"]).0, 0);
    assert_ne!(std::fs::read(&p).unwrap(), before);
    let (code, text) = cli(&["rpf", "extract", &p, "--out", &t.at("out")]);
    assert!(code == 3 && text.contains("already exists and is not an empty folder"), "{code} {text}");
    let (code, text) = cli(&["rpf", "build", &t.at("in"), "--out", &t.at("in/x64/self.rpf")]);
    assert!(code == 3 && text.contains("inside the folder to pack"), "{code} {text}");
    assert_eq!(cli(&["rpf", "build", &t.at("nothing"), "--out", &t.at("x.rpf")]).0, 3);

    // nothing from outside the folder, and no endless depth
    #[cfg(windows)]
    {
        t.put("secret/s.txt", "s");
        let link = t.at("in/link").replace('/', "\\");
        let made = Command::new("cmd").args(["/c", "mklink", "/J", &link, &t.at("secret").replace('/', "\\")]).output().unwrap();
        assert!(made.status.success());
        let (code, text) = cli(&["rpf", "build", &t.at("in"), "--out", &t.at("y.rpf")]);
        std::fs::remove_dir(&link).unwrap();
        assert!(code == 3 && text.contains("this is a link") && !t.0.join("y.rpf").exists(), "{code} {text}");
    }
    t.put(&format!("deep/{}f.txt", "d/".repeat(45)), "x");
    let (code, text) = cli(&["rpf", "build", &t.at("deep"), "--out", &t.at("y.rpf")]);
    assert!(code == 3 && text.contains("more than 40 folders deep"), "{code} {text}");
}

/// Names that lead somewhere else: the writer makes none, so a good name in the finished file is changed. All refuse the
/// whole archive before the first file is written.
#[test]
fn extract_stays_in_its_folder() {
    let t = TmpDir::new("escape");
    let good = t.put("in/keep.txt", "k");
    t.put("in/zzzzzzzz.txt", "evil");
    assert!(Path::new(&good).is_file());
    let p = t.at("p.rpf");
    assert_eq!(cli(&["rpf", "build", &t.at("in"), "--out", &p]).0, 0);
    let bytes = std::fs::read(&p).unwrap();
    let at = bytes.windows(12).position(|w| w == b"zzzzzzzz.txt").unwrap();
    for bad in ["../../zz.txt", "..\\..\\z.txt", "/zzzzzzz.txt", "z:/zzzz.txt", "z:zzzzzz.txt", "zzz/../../zz", "nul.zzzz.txt", "zzzzzzzz.tx.", "zzzzzzzz.tx "] {
        let mut b = bytes.clone();
        b[at..at + 12].copy_from_slice(format!("{bad:<12}").as_bytes());
        std::fs::write(&p, &b).unwrap();
        let (code, text) = cli(&["rpf", "extract", &p, "--out", &t.at("deep/er/out")]);
        assert_eq!(code, 3, "{bad}: {text}");
        assert!(!t.0.join("deep").exists(), "{bad}: something was written");
        assert_eq!(tree(&t.0).iter().filter(|(_, b)| b == b"evil").count(), 1, "{bad}");
    }
    // the same name twice, as Windows sees it
    let mut b = bytes.clone();
    b[at..at + 12].copy_from_slice(b"KEEP.TXT\0\0\0\0");
    std::fs::write(&p, &b).unwrap();
    let (code, text) = cli(&["rpf", "extract", &p, "--out", &t.at("deep/out")]);
    assert!(code == 3 && !t.0.join("deep").exists(), "{text}");
}

#[test]
fn import_a_car_of_a_pack() {
    let t = TmpDir::new("import");
    let p = pack(&t, &["a", "b"]);
    let (code, text) = cli(&["import", "yft", &p, "--out", &t.at("n.upfit")]);
    assert!(code == 3 && text.contains("dlc.rpf holds 2 cars. Choose one with --car: a, b"), "{code} {text}");
    let (code, text) = cli(&["import", "yft", &p, "--car", "c", "--out", &t.at("n.upfit")]);
    assert!(code == 3 && text.contains("--car c: dlc.rpf has no car of this name. It has: a, b"), "{code} {text}");
    assert!(!t.0.join("n.upfit").exists());
    let (code, text) = cli(&["import", "yft", &p, "--car", "A", "--out", &t.at("n.upfit")]);
    assert!(code == 0 && text.contains("a_hi.yft"), "{code} {text}");
    let (code, text) = cli(&["import", "yft", &p, "--car", "b", "--into", &t.at("n.upfit")]);
    assert!(code == 0 && text.contains("undo depth 0 -> 1"), "{code} {text}");
    // --car belongs to archives
    let loose = t.put("loose.yft", car("poccar.yft"));
    assert_eq!(cli(&["import", "yft", &loose, "--car", "a", "--dry-run"]).0, 3);
    // one car: no choice needed. The name of the file does not matter
    let one = TmpDir::new("import_one");
    let p = pack(&one, &["solo"]);
    let odd = one.put("car.bin", std::fs::read(p).unwrap());
    assert_eq!(cli(&["import", "yft", &odd, "--dry-run"]).0, 0);
}

#[test]
fn packs_that_do_not_open() {
    let t = TmpDir::new("closed");
    let p = pack(&t, &["a"]);
    let good = std::fs::read(&p).unwrap();
    let marked = |m: u32| {
        let mut b = good.clone();
        b[12..16].copy_from_slice(&m.to_le_bytes());
        b
    };
    std::fs::create_dir_all(t.0.join("nogame")).unwrap();
    t.put("game/GTA5.exe", "no key in here, and long enough for one key");
    let cases: [(Vec<u8>, &[&str], &str); 5] = [
        (marked(0x0FEF_FFFF), &[], "Upfit cannot open the game's own archives."),
        (marked(0x0FFF_FFF9), &[], "add --gta <folder of your game>"),
        (marked(0x0FFF_FFF9), &["--gta", "nogame"], "there is no GTA5.exe"),
        (marked(0x0FFF_FFF9), &["--gta", "game"], "Upfit did not find the key in this GTA5.exe."),
        (good[..40].to_vec(), &[], "damaged or was not downloaded completely"),
    ];
    for (bytes, more, want) in cases {
        std::fs::write(&p, bytes).unwrap();
        let more: Vec<String> = more.iter().map(|m| if m.starts_with("--") { m.to_string() } else { t.at(m) }).collect();
        for cmd in [vec!["rpf", "list", &p], vec!["rpf", "extract", &p, "--out", &t.at("x")], vec!["import", "yft", &p, "--dry-run"]] {
            let (code, text) = cli(&cmd.iter().copied().chain(more.iter().map(String::as_str)).collect::<Vec<_>>());
            assert!(code == 3 && text.contains(want), "{cmd:?}: {code} {text}");
        }
        assert!(!t.0.join("x").exists());
    }
}

/// A file locked in ZModeler is refused in a pack as it is beside one. Only the maintainers have the file.
#[test]
fn a_locked_model_in_a_pack() {
    let Some(f) = samples::repo_file("crates/upfit-rage/tests/fixtures/zmod_lock/cone_locked_1.yft") else {
        eprintln!("skip: no locked fixture");
        return;
    };
    let t = TmpDir::new("locked");
    t.put("in/cone.yft", std::fs::read(f).unwrap());
    let p = t.at("cone.rpf");
    let (code, text) = cli(&["rpf", "build", &t.at("in"), "--out", &p]);
    if code != 0 {
        // the writer does not take it either; the way in is then tested in crates/upfit-import/tests/pack.rs
        assert!(text.contains("cone.yft"), "{text}");
        return;
    }
    let (code, text) = cli(&["import", "yft", &p, "--out", &t.at("n.upfit")]);
    assert!(code == 3 && text.contains("locked it in ZModeler"), "{code} {text}");
    assert!(!t.0.join("n.upfit").exists());
}
