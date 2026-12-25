//! Embeds the command icons (`assets/icons`): one static table from the manifest,
//! id -> file, and the SVG text of every file the manifest names. Also the release version and the
//! Windows resources, see `resources/release.rs`.

use std::fmt::Write;
use std::path::Path;

#[path = "resources/release.rs"]
mod release;

fn main() {
    release::setup("upfit", "Upfit vehicle editor");
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../assets/icons");
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-changed=build.rs");
    let text = std::fs::read_to_string(dir.join("manifest.json")).expect("assets/icons/manifest.json");
    let m: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).expect("icon manifest");
    let mut files: Vec<&str> = m.values().filter_map(|v| v["file"].as_str()).collect();
    files.sort_unstable();
    files.dedup();
    let mut out = String::from("/// (file, SVG)\npub static FILES: &[(&str, &str)] = &[\n");
    for f in &files {
        assert!(!f.contains(['/', '\\']), "icon outside assets/icons: {f}");
        writeln!(out, "    ({f:?}, include_str!({:?})),", dir.join(f).display().to_string()).unwrap();
    }
    out.push_str("];\n/// (id, index into FILES), sorted by id\npub static IDS: &[(&str, usize)] = &[\n");
    let mut ids: Vec<(&str, usize)> = m.iter().filter_map(|(id, v)| Some((id.as_str(), files.binary_search(&v["file"].as_str()?).unwrap()))).collect();
    ids.sort_unstable();
    for (id, i) in ids {
        writeln!(out, "    ({id:?}, {i}),").unwrap();
    }
    out.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("icons.rs"), out).unwrap();
}
