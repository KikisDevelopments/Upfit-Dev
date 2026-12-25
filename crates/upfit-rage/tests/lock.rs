//! The game's own files and the test car carry no lock of either kind. Locking itself is tested in `upfit-export`, `tests/lock.rs`.

use std::path::{Path, PathBuf};

use upfit_lockmark::LockState;
use upfit_rage::lock::{find_upfit, Found};

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

#[test]
fn test_car_is_open() {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/box_car");
    for f in ["poccar.yft", "poccar_hi.yft"] {
        assert_eq!(upfit_lockmark::detect(&std::fs::read(d.join(f)).unwrap()), LockState::NotLocked, "{f}");
    }
}

#[test]
fn vanilla_has_no_records() {
    let Some(dir) = samples::repo_file("docs/dev/reports/raw/vanilla/all/rsc") else { return };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e == "yft")).collect();
    files.sort();
    let (mut zm, mut up) = (vec![], vec![]);
    for p in &files {
        let r = upfit_rage::Resource::from_bytes(&std::fs::read(p).unwrap()).unwrap();
        if upfit_lockmark::detect_segments(&r.system, &r.graphics) != LockState::NotLocked {
            zm.push(p);
        }
        if find_upfit(&r.decompressed()) != Found::None {
            up.push(p);
        }
    }
    eprintln!("vanilla: {} files, {} not open for ZModeler's lock, {} Upfit records", files.len(), zm.len(), up.len());
    assert!(zm.is_empty() && up.is_empty(), "{zm:?} {up:?}");
}
