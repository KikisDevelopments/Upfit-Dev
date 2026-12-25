//! Makes the two files of the update feed. Used by `tools/release/update_manifest.sh`.
//!
//! ```text
//! update_manifest new-key <new file>
//!     Makes a release key. The secret half goes into the file, the public half is printed.
//! update_manifest make --version <v> --files <folder> --notes <text file> --out <folder>
//!                      [--from <oldest version>] [--previous <upfit-update.json>] [--page-prefix <https://.../releases/>]
//!     Reads the secret half from the environment variable UPFIT_UPDATE_KEY. Without --page-prefix the address is the one
//!     in `FEED`, and the key must be one of `RELEASE_KEYS`: otherwise no Upfit would accept the result.
//!     --previous keeps the release of the other channel; its signature must be beside it.
//! update_manifest check --page-prefix <...> --key <public half> <upfit-update.json>
//! ```

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use upfit_update::{verify, Asset, Channel, Manifest, PublicKey, Release, Version, FEED, MANIFEST, MAX_NOTES, RELEASE_KEYS, SIGNATURE};

type Res<T> = Result<T, Box<dyn Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("new-key") => args.get(1).ok_or_else(|| "new-key: which file?".into()).and_then(|f| new_key(Path::new(f))),
        Some("make") => make(&args),
        Some("check") => check(&args),
        _ => Err("new-key, make or check? See the top of update_manifest.rs".into()),
    };
    if let Err(e) = result {
        eprintln!("update_manifest: {e}");
        std::process::exit(1);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Res<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("a key is 64 hex digits".into());
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16)?;
    }
    Ok(out)
}

fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn need<'a>(args: &'a [String], name: &str) -> Res<&'a str> {
    option(args, name).ok_or_else(|| format!("{name} is missing").into())
}

fn new_key(file: &Path) -> Res<()> {
    let mut secret = [0; 32];
    getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
    let public = SigningKey::from_bytes(&secret).verifying_key().to_bytes();
    // never over an existing key
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(file)?;
    std::io::Write::write_all(&mut out, hex(&secret).as_bytes())?;
    println!("The secret half is in {}. Nobody else may see it.", file.display());
    println!("Public half, for UPFIT_UPDATE_PUBLIC: {}", hex(&public));
    println!("For RELEASE_KEYS in crates/upfit-update/src/lib.rs:");
    println!("Some([{}])", public.map(|b| format!("0x{b:02x}")).join(", "));
    Ok(())
}

/// The manifest at `path`, if its signature beside it is good.
fn read(path: &Path, key: PublicKey, prefix: &str) -> Res<Manifest> {
    let bytes = std::fs::read(path)?;
    verify(&bytes, &std::fs::read(path.with_file_name(SIGNATURE))?, &[key])?;
    Ok(Manifest::parse(&bytes, prefix)?)
}

fn check(args: &[String]) -> Res<()> {
    let path = args.last().ok_or("which file?")?;
    let manifest = read(Path::new(path), from_hex(need(args, "--key")?)?, need(args, "--page-prefix")?)?;
    for r in &manifest.releases {
        println!("{} {}: {} files, {}", r.channel.name(), r.version, r.assets.len(), r.page);
    }
    Ok(())
}

fn make(args: &[String]) -> Res<()> {
    let key = SigningKey::from_bytes(&from_hex(&std::env::var("UPFIT_UPDATE_KEY").map_err(|_| "UPFIT_UPDATE_KEY is not set")?)?);
    let public = key.verifying_key().to_bytes();
    let out = PathBuf::from(need(args, "--out")?);
    let prefix = match (option(args, "--page-prefix"), FEED) {
        (Some(prefix), _) => prefix,
        (None, Some(feed)) if RELEASE_KEYS.contains(&Some(public)) => feed.page_prefix,
        (None, Some(_)) => return Err("this key is not in RELEASE_KEYS: no Upfit would accept the manifest".into()),
        (None, None) => return Err("FEED is not set in crates/upfit-update/src/lib.rs: this Upfit has no update check".into()),
    };
    let version = Version::parse(need(args, "--version")?)?;
    let channel = Channel::of(&version);
    let from = Version::parse(option(args, "--from").unwrap_or("0.1.0-beta.1"))?;
    let release = Release {
        channel,
        page: format!("{prefix}tag/v{version}"),
        notes: notes(&std::fs::read_to_string(need(args, "--notes")?)?),
        from,
        assets: assets(Path::new(need(args, "--files")?), &version)?,
        version,
    };
    let mut releases = vec![release];
    if let Some(previous) = option(args, "--previous") {
        releases.extend(read(Path::new(previous), public, prefix)?.releases.into_iter().filter(|r| r.channel != channel));
    }
    let bytes = serde_json::to_vec_pretty(&Manifest { format: 1, issued: utc_now()?, releases })?;
    let signature = hex(&key.sign(&bytes).to_bytes());
    // what the app would do with it
    verify(&bytes, signature.as_bytes(), &[public])?;
    Manifest::parse(&bytes, prefix)?;
    std::fs::write(out.join(MANIFEST), &bytes)?;
    std::fs::write(out.join(SIGNATURE), &signature)?;
    println!("{} and {} for {}, public key {}", MANIFEST, SIGNATURE, need(args, "--version")?, hex(&public));
    Ok(())
}

/// The installer and the zip of this version.
fn assets(folder: &Path, version: &Version) -> Res<Vec<Asset>> {
    [format!("upfit-{version}-setup.exe"), format!("upfit-{version}-windows-x64.zip")]
        .into_iter()
        .map(|name| {
            let bytes = std::fs::read(folder.join(&name)).map_err(|e| format!("{name}: {e}"))?;
            Ok(Asset { size: bytes.len() as u64, sha256: hex(&Sha256::digest(&bytes)), name })
        })
        .collect()
}

/// The beginning of the release notes as plain text: no warning box, no Markdown signs, whole lines only.
fn notes(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('>')) {
        let line = line.trim_start_matches('#').trim_start().replace("**", "").replace('`', "");
        if out.chars().count() + line.chars().count() + 1 > MAX_NOTES {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
    }
    out
}

/// `2027-01-05T18:00:00Z`
fn utc_now() -> Res<String> {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let (mut days, time) = (seconds / 86_400, seconds % 86_400);
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= if leap(year) { 366 } else { 365 } {
        days -= if leap(year) { 366 } else { 365 };
        year += 1;
    }
    let mut month = 1;
    for length in [31, if leap(year) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    Ok(format!("{year}-{month:02}-{:02}T{:02}:{:02}:{:02}Z", days + 1, time / 3600, time / 60 % 60, time % 60))
}
