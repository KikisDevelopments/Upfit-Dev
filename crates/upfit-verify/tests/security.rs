//! The repair next to files that are not what they seem. Everything happens in a scratch
//! folder; each test keeps files outside the checked folder and compares them afterwards.

use std::path::{Path, PathBuf};

use upfit_verify::{apply_fixes, fix, plan_fixes, undo_fixes, FixOptions, FixResult, Options, Scan};

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> Tmp {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("verify112_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Tmp(d)
}

fn put(root: &Path, p: &str, b: &str) -> PathBuf {
    let f = root.join(p);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, b).unwrap();
    f
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// One fixable finding (an entry without its closing slash).
const BAD: &str = "<SMandatoryPacksData>\n\t<Paths>\n\t\t<Item>dlcpacks:/b</Item>\n\t</Paths>\n</SMandatoryPacksData>\n";

#[cfg(windows)]
fn link(kind: &str, at: &Path, to: &Path) -> bool {
    let mut c = std::process::Command::new("cmd");
    c.args(["/c", "mklink"]);
    if !kind.is_empty() {
        c.arg(kind);
    }
    // `mklink` takes `/` for a switch
    let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
    c.arg(native(at)).arg(native(to)).output().unwrap().status.success()
}

/// The pack brings files with the names a careless repair would use for its own temporary file.
#[test]
fn a_file_of_the_pack_is_not_overwritten() {
    let t = scratch("tmpname");
    let f = put(&t.0, "g/dlclist.xml", BAD);
    let own = put(&t.0, "g/dlclist.xml.upfit-new", "the user's file");
    let (_, done) = fix(&[t.0.join("g")], &Options::default(), &FixOptions::default()).unwrap();
    assert_eq!(done.written.len(), 1);
    assert_eq!(read(&own), "the user's file");
    assert!(read(&f).contains("dlcpacks:/b/<"));
    let u = undo_fixes(&done.saved);
    assert_eq!((u.restored.len(), read(&f).as_str(), read(&own).as_str()), (1, BAD, "the user's file"));
    let left: Vec<_> = std::fs::read_dir(t.0.join("g")).unwrap().flatten().filter(|e| e.file_type().unwrap().is_file()).map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 2, "no temporary file stays behind: {left:?}");
}

/// The temporary name is a hard link to a file elsewhere: writing into it would change that file.
#[cfg(windows)]
#[test]
fn a_hard_link_at_the_temporary_name_is_not_written_through() {
    let t = scratch("hard");
    let f = put(&t.0, "g/dlclist.xml", BAD);
    let out = put(&t.0, "outside.txt", "mine");
    assert!(link("/H", &t.0.join("g/dlclist.xml.upfit-new"), &out));
    fix(&[t.0.join("g")], &Options::default(), &FixOptions::default()).unwrap();
    assert_eq!(read(&out), "mine");
    assert!(read(&f).contains("dlcpacks:/b/<"));
}

/// Junctions in a scanned folder are not entered, so nothing behind them is repaired.
#[cfg(windows)]
#[test]
fn junctions_are_not_followed() {
    let t = scratch("junction");
    let out = put(&t.0, "outside/dlclist.xml", BAD);
    put(&t.0, "g/readme.txt", "x");
    assert!(link("/J", &t.0.join("g/sub"), &t.0.join("outside")));
    let (_, done) = fix(&[t.0.join("g")], &Options::default(), &FixOptions::default()).unwrap();
    assert!(done.written.is_empty() && done.backups.is_empty());
    assert_eq!(read(&out), BAD);
}

/// The file is swapped for a link between the check and the repair. (A junction: symbolic links to
/// files need a special right on Windows. Both are links to the code.)
#[cfg(windows)]
#[test]
fn a_link_put_there_after_the_check_is_refused() {
    let t = scratch("swap");
    let f = put(&t.0, "g/dlclist.xml", BAD);
    let out = put(&t.0, "outside/x.xml", BAD);
    let (_, plan) = plan_fixes(&Scan::from_paths(&[t.0.join("g")]).unwrap(), &Options::default());
    assert_eq!(plan.files.len(), 1);
    std::fs::rename(&f, t.0.join("away.xml")).unwrap();
    assert!(link("/J", &f, &t.0.join("outside")));
    let mut done = FixResult::default();
    let e = apply_fixes(&plan, &FixOptions::default(), &mut done).unwrap_err().to_string();
    assert!(e.contains("is a link"), "{e}");
    assert!(done.written.is_empty() && read(&out) == BAD);
    assert!(std::fs::symlink_metadata(&f).unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read_dir(t.0.join("g")).unwrap().count(), 1, "no backup folder for a refused repair");
}

/// Two repairs into one backup folder in the same second keep every original.
#[test]
fn backups_do_not_replace_each_other() {
    let t = scratch("backup");
    let keep = t.0.join("keep");
    let o = FixOptions { backup_dir: Some(keep.clone()) };
    let mut copies = vec![];
    for n in 0..3 {
        let text = BAD.replace("/b<", &format!("/b{n}<"));
        put(&t.0, "g/dlclist.xml", &text);
        let (_, done) = fix(&[t.0.join("g")], &Options::default(), &o).unwrap();
        copies.push((done.backups[0].1.clone(), text));
    }
    for (p, text) in &copies {
        assert!(p.starts_with(&keep));
        assert_eq!(&read(p), text);
    }
}
