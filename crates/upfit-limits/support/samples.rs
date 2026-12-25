//! Test support, included with `#[path]`: real vehicles for tests. They belong to other people, so they are not in
//! the repository. A test asks for a sample by a neutral name and skips when it is not there.
//!
//! `samples/<name>` is used, or the path `private/samples.toml` gives for the name (`UPFIT_SAMPLES_CONFIG` names another
//! file). Every skip prints one line starting with `SKIPPED sample`; count them with `cargo test -- --nocapture`.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.ancestors().find(|d| d.join("Cargo.lock").is_file()).unwrap_or(here).to_path_buf()
}

/// Value of a `"key" = "value"` line of the config, None without one.
fn setting(key: &str) -> Option<String> {
    let f = std::env::var_os("UPFIT_SAMPLES_CONFIG").map(PathBuf::from).unwrap_or_else(|| root().join("private/samples.toml"));
    std::fs::read_to_string(f).ok()?.lines().filter(|l| !l.trim_start().starts_with('#')).find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim().trim_matches('"') == key).then(|| v.trim().trim_matches('"').to_string())
    })
}

/// The file or folder behind a sample name; None (and a line in the output) when it is not on this PC.
pub fn file(name: &str) -> Option<PathBuf> {
    let p = root().join(setting(name).unwrap_or_else(|| format!("samples/{name}")));
    if p.exists() {
        return Some(p);
    }
    eprintln!("SKIPPED sample {name}: not on this PC");
    None
}

/// A file or folder of the repository that only the maintainers have; None (and a line in the output) elsewhere.
pub fn repo_file(path: &str) -> Option<PathBuf> {
    let p = root().join(path);
    if p.exists() {
        return Some(p);
    }
    eprintln!("SKIPPED sample {path}: not on this PC");
    None
}

/// A name inside a sample (a part, a texture prefix) that a test compares with.
pub fn name(key: &str) -> String {
    setting(key).unwrap_or_else(|| panic!("{key} is missing in the samples config"))
}
