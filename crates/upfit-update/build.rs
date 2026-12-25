//! The feature `test-feed` lets the environment choose the feed, so it must never be in a program that is given away.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let test_feed = std::env::var_os("CARGO_FEATURE_TEST_FEED").is_some();
    // <target folder>/<profile>/build/..., what follows depends on the version of cargo. Without a `build` folder: refuse
    let out = std::env::var("OUT_DIR").unwrap_or_default();
    let build = Path::new(&out).ancestors().find(|p| p.file_name().is_some_and(|n| n == "build"));
    let profile = build.and_then(Path::parent).and_then(Path::file_name);
    assert!(!(test_feed && profile.is_none_or(|p| p == "dist")), "upfit-update: the feature test-feed must not be in a dist build");
}
