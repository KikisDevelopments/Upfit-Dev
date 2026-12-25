//! Shared helpers for the corpus tests. The corpus is extracted read-only from a local GTA V
//! install by the dev-time oracle tool (see crate README) into `docs/dev/reports/raw/vanilla/all`
//! (git-ignored). Tests skip with a message when it is absent.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// Corpus dir: `$UPFIT_RAGE_CORPUS` or `<repo>/docs/dev/reports/raw/vanilla/all`.
pub fn corpus_dir() -> Option<PathBuf> {
    let p = std::env::var_os("UPFIT_RAGE_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("docs").join("dev").join("reports").join("raw").join("vanilla").join("all"));
    if p.join("index.tsv").exists() {
        Some(p)
    } else {
        eprintln!("SKIP: corpus not found at {} (run the oracle extractor, see README)", p.display());
        None
    }
}

/// File names listed in `index.tsv`.
pub fn corpus_files(dir: &Path) -> Vec<String> {
    let s = std::fs::read_to_string(dir.join("index.tsv")).expect("index.tsv");
    s.lines().skip(1).filter_map(|l| l.split('\t').next()).map(|s| s.to_string()).collect()
}

/// Optional limit for quick runs: `UPFIT_RAGE_LIMIT=n`.
pub fn limit() -> usize {
    std::env::var("UPFIT_RAGE_LIMIT").ok().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX)
}

/// Run `f` over items on all cores, preserving order of results.
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
    let chunk = items.len().div_ceil(n).max(1);
    std::thread::scope(|s| {
        let hs: Vec<_> = items.chunks(chunk).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>())).collect();
        hs.into_iter().flat_map(|h| h.join().expect("worker panicked")).collect()
    })
}
