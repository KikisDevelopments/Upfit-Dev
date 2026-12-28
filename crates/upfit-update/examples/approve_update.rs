//! The owner's step after a release was published: allows installed copies of Upfit to install it by themselves. Runs on the
//! owner's PC only, because the install key must never be on GitHub.
//!
//! ```text
//! approve_update <folder> --key-file <secret half of the install key> --version <v>
//!     <folder> holds the published files, downloaded again: upfit-update.json, upfit-update.json.sig and the installers named
//!     in it. Checked are the release key's signature, that <v> is announced, size and SHA-256 of every installer, and
//!     that Windows confirms Upfit's signing profile. Then upfit-update.json.install.sig is written beside them.
//! ```
//!
//! There is no way around a check. The key is made with `update_manifest new-key <file>`.

use std::error::Error;
use std::path::Path;

use ed25519_dalek::{Signer, SigningKey};
use upfit_update::{
    examine, source, verify, Failure, Manifest, Version, INSTALL_KEYS, INSTALL_SIGNATURE, MANIFEST, PLACEHOLDER_INSTALL_KEY, RELEASE_KEYS, SIGNATURE,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = approve(&args) {
        eprintln!("approve_update: NOT APPROVED: {e}");
        std::process::exit(1);
    }
}

fn need<'a>(args: &'a [String], name: &str) -> Result<&'a str, String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str).ok_or_else(|| format!("{name} is missing"))
}

fn approve(args: &[String]) -> Result<(), Box<dyn Error>> {
    let folder = Path::new(args.first().filter(|a| !a.starts_with("--")).ok_or("which folder?")?);
    let version = Version::parse(need(args, "--version")?)?;
    let bytes = std::fs::read(folder.join(MANIFEST))?;
    let release_keys: Vec<_> = RELEASE_KEYS.iter().flatten().copied().collect();
    verify(&bytes, &std::fs::read(folder.join(SIGNATURE))?, &release_keys)?;
    let manifest = Manifest::parse(&bytes, source().ok_or("this Upfit has no feed")?.page_prefix())?;
    if !manifest.releases.iter().any(|r| r.version == version) {
        return Err(format!("{version} is not in the update file").into());
    }
    // one approval is for everything in the file
    for release in &manifest.releases {
        let name = format!("upfit-{}-setup.exe", release.version);
        let asset = release.assets.iter().find(|a| a.name == name).ok_or_else(|| format!("{name} is not in the update file"))?;
        examine(&folder.join(&name), asset).map_err(|e| match e {
            // the sentences for users say that the file was deleted, which is not so here
            Failure::WrongFile => format!("{name}: size or SHA-256 is not the one in the update file"),
            Failure::Publisher => format!("{name}: no valid code signature of Upfit's profile"),
            other => format!("{name} cannot be read: {other}"),
        })?;
        println!("{name}: {} bytes, SHA-256 {}, signed by Upfit's profile", asset.size, asset.sha256);
    }
    let key = secret(Path::new(need(args, "--key-file")?))?;
    let public = key.verifying_key().to_bytes();
    if public == PLACEHOLDER_INSTALL_KEY || !INSTALL_KEYS.contains(&Some(public)) || release_keys.contains(&public) {
        return Err("this key is not a real one in INSTALL_KEYS: no Upfit would accept the approval".into());
    }
    let signature: String = key.sign(&bytes).to_bytes().iter().map(|b| format!("{b:02x}")).collect();
    verify(&bytes, signature.as_bytes(), &[public])?;
    std::fs::write(folder.join(INSTALL_SIGNATURE), signature)?;
    println!("Approved. Add {INSTALL_SIGNATURE} to the release update-feed. Delete it there to stop new installations.");
    Ok(())
}

/// 64 hex digits, as `update_manifest new-key` writes them. The error never holds a part of the file.
fn secret(file: &Path) -> Result<SigningKey, Box<dyn Error>> {
    let text = std::fs::read_to_string(file).map_err(|_| "the key file cannot be read")?;
    let text = text.trim();
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("the key file does not hold 64 hex digits".into());
    }
    let mut key = [0; 32];
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|_| "the key file does not hold 64 hex digits")?;
    }
    Ok(SigningKey::from_bytes(&key))
}
