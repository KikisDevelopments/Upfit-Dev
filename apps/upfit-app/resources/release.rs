// Shared by the build scripts of `upfit` and `upfit-cli`: the release version, and the Windows
// resources (icon, version information, manifest) of the program.
//
// The version comes from ONE place: `release` under `[workspace.metadata.upfit]` in the root Cargo.toml.
// It replaces CARGO_PKG_VERSION in these two programs, so `--version` and `env!("CARGO_PKG_VERSION")`
// give the release version. The library crates keep the plain number.

use std::path::Path;

pub fn setup(bin: &str, description: &str) {
    let app = Path::new(&var("CARGO_MANIFEST_DIR")).join("../upfit-app/resources");
    let root = Path::new(&var("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-changed={}", app.display());
    println!("cargo:rerun-if-env-changed=RC_PATH");

    let release = release_version(&std::fs::read_to_string(&root).expect("root Cargo.toml"));
    let plain = var("CARGO_PKG_VERSION");
    assert!(
        release == plain || release.strip_prefix(&plain).is_some_and(|r| r.starts_with('-')),
        "Cargo.toml: metadata.upfit.release is {release}, but the package version is {plain}"
    );
    println!("cargo:rustc-env=CARGO_PKG_VERSION={release}");

    if var("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    let n = numeric(&release);
    res.set_version_info(winresource::VersionInfo::FILEVERSION, n);
    res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, n);
    res.set("ProductName", "Upfit");
    res.set("FileDescription", description);
    res.set("CompanyName", "Upfit contributors");
    res.set("LegalCopyright", "Copyright (c) 2026 Upfit contributors");
    res.set("FileVersion", &release);
    res.set("ProductVersion", &release);
    res.set("InternalName", bin);
    res.set("OriginalFilename", &format!("{bin}.exe"));
    res.set_language(0x0409);
    res.set_icon(&app.join("upfit.ico").display().to_string());
    res.set_manifest_file(&app.join("upfit.manifest").display().to_string());
    // A PC without the Windows SDK can still build; tools/build_dist.sh refuses such a program.
    if let Err(e) = res.compile_for(bin) {
        println!("cargo:warning={bin}: built without icon and version information ({e})");
    }
}

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn release_version(toml: &str) -> String {
    toml.lines()
        .skip_while(|l| l.trim() != "[workspace.metadata.upfit]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix("release = \"")?.split('"').next().map(str::to_owned))
        .expect("Cargo.toml: release = \"...\" under [workspace.metadata.upfit]")
}

/// `0.1.0-beta.2` -> 0.1.0.2 and `0.1.0` -> 0.1.0.1000, so that the full release is the higher one.
fn numeric(release: &str) -> u64 {
    let (core, pre) = release.split_once('-').map_or((release, None), |(c, p)| (c, Some(p)));
    let part = |s: &str| s.parse::<u64>().unwrap_or(0) & 0xffff;
    let mut v = core.split('.').take(3).fold(0u64, |v, s| (v << 16) | part(s));
    v = (v << 16) | pre.map_or(1000, |p| part(p.rsplit('.').next().unwrap_or("0")));
    v
}
