//! The owner's step after a release was published: the signature with which installed copies may install it when their user
//! clicks *Update now*. Only for the example `approve_update`; the app does not contain it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use semver::Version;

use crate::installer::examine_as;
use crate::{verify, Failure, Manifest, Source, INSTALL_SIGNATURE, MANIFEST, SIGNATURE};

/// Names the file with the secret half. Not an argument, because command lines are kept in histories and logs.
pub const KEY_FILE: &str = "UPFIT_INSTALL_KEY_FILE";

/// What was found good, line by line.
pub type Report = String;

struct Published {
    folder: PathBuf,
    bytes: Vec<u8>,
    manifest: Manifest,
}

/// `at` is the folder with the published files, or the `upfit-update.json` in it.
fn read(source: &Source, at: &Path, report: &mut Report) -> Result<Published, String> {
    let folder = if at.is_dir() { at.to_owned() } else { at.parent().map(Path::to_owned).unwrap_or_default() };
    let file = |name: &str| std::fs::read(folder.join(name)).map_err(|_| format!("{name} is not in {}", folder.display()));
    let bytes = file(MANIFEST)?;
    // before anything in it is looked at
    verify(&bytes, &file(SIGNATURE)?, &source.keys).map_err(|_| format!("{MANIFEST} is not signed by a release key"))?;
    let manifest = Manifest::parse(&bytes, source.page_prefix()).map_err(|e| e.to_string())?;
    let _ = writeln!(report, "{MANIFEST}: signed by a release key, issued {}", manifest.issued);
    for r in &manifest.releases {
        let _ = writeln!(report, "\nVersion {} ({}), replaces {} and later", r.version, crate::friendly(&r.version.to_string()), r.from);
        for a in &r.assets {
            let _ = writeln!(report, "  {}\n    {} bytes, SHA-256 {}", a.name, a.size, a.sha256);
        }
    }
    let _ = writeln!(report);
    Ok(Published { folder, bytes, manifest })
}

/// Checks the published files in the way Upfit will, then writes the approval beside them. `version` is what the owner
/// means to approve. There is no way around a check.
pub fn approve(source: &Source, at: &Path, version: &Version, key_file: Option<&Path>, report: &mut Report) -> Result<PathBuf, String> {
    let key_file = key_file
        .ok_or_else(|| format!("{KEY_FILE} is not set. Set it to the path of the file with the secret half of the install key. The key itself never goes on a command line"))?;
    let published = read(source, at, report)?;
    if !published.manifest.releases.iter().any(|r| r.version == *version) {
        return Err(format!("{version} is not in {MANIFEST}"));
    }
    // one approval is for everything in the file
    for release in &published.manifest.releases {
        let setup = format!("upfit-{}-setup.exe", release.version);
        if !release.assets.iter().any(|a| a.name == setup) {
            return Err(format!("{setup} is not in {MANIFEST}"));
        }
        for asset in &release.assets {
            let (path, is_setup) = (published.folder.join(&asset.name), asset.name == setup);
            if !is_setup && !path.exists() {
                let _ = writeln!(report, "{}: not in the folder, not compared", asset.name);
                continue;
            }
            examine_as(&path, asset, is_setup.then_some(&source.install.publisher)).map_err(|e| match e {
                // the sentences for users say that the file was deleted, which is not so here
                Failure::WrongFile => format!("{}: size or SHA-256 is not the one in {MANIFEST}", asset.name),
                Failure::Publisher => format!("{}: no valid code signature of Upfit's profile", asset.name),
                _ => format!("{} cannot be read", path.display()),
            })?;
            let _ = writeln!(report, "{}: size and SHA-256 are right{}", asset.name, if is_setup { ", and so is the code signature" } else { "" });
        }
    }
    let key = secret(key_file)?;
    let public = key.verifying_key().to_bytes();
    if !source.install.keys.contains(&public) {
        return Err("this is not one of the install keys in INSTALL_KEYS: no Upfit would accept the approval".into());
    }
    let signature: String = key.sign(&published.bytes).to_bytes().iter().map(|b| format!("{b:02x}")).collect();
    verify(&published.bytes, signature.as_bytes(), &[public]).map_err(|e| e.to_string())?;
    let target = published.folder.join(INSTALL_SIGNATURE);
    std::fs::write(&target, signature).map_err(|_| format!("{} cannot be written", target.display()))?;
    Ok(target)
}

/// Would Upfit accept the approval beside the manifest? Needs no secret and no installer.
pub fn check(source: &Source, at: &Path, report: &mut Report) -> Result<(), String> {
    let published = read(source, at, report)?;
    let approval = std::fs::read(published.folder.join(INSTALL_SIGNATURE)).map_err(|_| format!("there is no {INSTALL_SIGNATURE}: not approved"))?;
    let place = source.install.keys.iter().position(|key| verify(&published.bytes, &approval, &[*key]).is_ok());
    let place = place.ok_or_else(|| format!("{INSTALL_SIGNATURE} is not a signature of an install key over this {MANIFEST}"))?;
    let _ = writeln!(report, "{INSTALL_SIGNATURE}: signed by install key {} of {}", place + 1, source.install.keys.len());
    Ok(())
}

/// 64 hex digits, as `update_manifest new-key` writes them. The error never holds a part of the file.
fn secret(file: &Path) -> Result<SigningKey, String> {
    let text = std::fs::read_to_string(file).map_err(|_| format!("the file named by {KEY_FILE} cannot be read"))?;
    let key = crate::signature::from_hex::<32>(text.trim()).ok_or_else(|| format!("the file named by {KEY_FILE} does not hold 64 hex digits"))?;
    Ok(SigningKey::from_bytes(&key))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::publisher::Publisher;
    use crate::test_server::{asset, folder, public, released_setup, sign, signed_with, source, Server, INSTALL_KEY, KEY, OTHER_KEY};

    const NEW: &str = "0.1.0-beta.2";
    const SETUP: &str = "upfit-0.1.0-beta.2-setup.exe";
    const ZIP: &str = "upfit-0.1.0-beta.2-windows-x64.zip";

    fn new() -> Version {
        Version::parse(NEW).unwrap()
    }

    /// The published files of a release, a key file, and the keys that go with them.
    fn published(body: &[u8]) -> (Source, PathBuf, PathBuf) {
        let folder = folder();
        let [manifest, signature] = signed_with(&[NEW], &[asset(SETUP, body), asset(ZIP, b"zip")]);
        // nothing is asked, only the keys are taken from it
        let source = source(&Server::start([manifest.clone(), signature.clone()]));
        std::fs::write(folder.join(MANIFEST), manifest.body).unwrap();
        std::fs::write(folder.join(SIGNATURE), signature.body).unwrap();
        std::fs::write(folder.join(SETUP), body).unwrap();
        let key = folder.join("throwaway.txt");
        write_key(&key, INSTALL_KEY);
        (source, folder, key)
    }

    fn write_key(at: &Path, key: u8) {
        std::fs::write(at, format!("{}\r\n", format!("{key:02x}").repeat(32))).unwrap();
    }

    fn run(source: &Source, folder: &Path, key: Option<&Path>) -> (Result<PathBuf, String>, String) {
        let mut report = String::new();
        let result = approve(source, folder, &new(), key, &mut report);
        (result, report)
    }

    #[test]
    fn a_good_release_is_approved_and_can_be_checked() {
        let (source, folder, key) = published(b"setup");
        assert!(check(&source, &folder, &mut String::new()).unwrap_err().contains("not approved"));
        // the folder, or the file in it
        for at in [folder.clone(), folder.join(MANIFEST)] {
            let (result, report) = run(&source, &at, Some(&key));
            let approval = std::fs::read(result.unwrap()).unwrap();
            let bytes = std::fs::read(folder.join(MANIFEST)).unwrap();
            assert_eq!(verify(&bytes, &approval, &[public(INSTALL_KEY)]), Ok(()));
            let sha = asset(SETUP, b"setup").sha256;
            for shown in ["Version 0.1.0-beta.2 (Beta 2)", SETUP, ZIP, "5 bytes", &sha, "signed by a release key", "not in the folder"] {
                assert!(report.contains(shown), "{shown}: {report}");
            }
            assert!(!report.contains(&"09".repeat(8)), "nothing of the key is shown");
        }
        let mut report = String::new();
        check(&source, &folder, &mut report).unwrap();
        assert!(report.contains("install key 1 of 1"));
    }

    #[test]
    fn nothing_is_approved_without_every_check() {
        let approval = |folder: &Path| folder.join(INSTALL_SIGNATURE).exists();
        let refused = |what: &str, change: &dyn Fn(&Path, &mut Source), text: &str| {
            let (mut source, folder, key) = published(b"setup");
            change(&folder, &mut source);
            let error = run(&source, &folder, Some(&key)).0.unwrap_err();
            assert!(error.contains(text), "{what}: {error}");
            assert!(!approval(&folder), "{what}");
        };
        let bytes = |f: &Path| std::fs::read(f.join(MANIFEST)).unwrap();
        refused("no manifest", &|f, _| std::fs::remove_file(f.join(MANIFEST)).unwrap(), "is not in");
        refused("no signature", &|f, _| std::fs::remove_file(f.join(SIGNATURE)).unwrap(), "is not in");
        refused("signed by another key", &|f, _| std::fs::write(f.join(SIGNATURE), sign(&bytes(f), OTHER_KEY)).unwrap(), "not signed by a release key");
        refused("signed by the install key", &|f, _| std::fs::write(f.join(SIGNATURE), sign(&bytes(f), INSTALL_KEY)).unwrap(), "not signed by a release key");
        refused("changed installer", &|f, _| std::fs::write(f.join(SETUP), "setuq").unwrap(), "size or SHA-256");
        refused("no installer", &|f, _| std::fs::remove_file(f.join(SETUP)).unwrap(), "cannot be read");
        refused("changed zip", &|f, _| std::fs::write(f.join(ZIP), "zap").unwrap(), "size or SHA-256");
        refused("no code signature", &|_, s| s.install.publisher = Publisher::upfit(), "code signature");
        refused("key of somebody", &|f, _| write_key(&f.join("throwaway.txt"), OTHER_KEY), "not one of the install keys");
        refused("the release key", &|f, _| write_key(&f.join("throwaway.txt"), KEY), "not one of the install keys");
        refused("no key in the file", &|f, _| std::fs::write(f.join("throwaway.txt"), "a secret text").unwrap(), "64 hex digits");
        refused("no key file", &|f, _| std::fs::remove_file(f.join("throwaway.txt")).unwrap(), KEY_FILE);
        // as in the program: the placeholder, which is the key of these tests, is not usable
        refused("the placeholder", &|_, s| s.install.keys = crate::install_key::usable(&[Some(public(INSTALL_KEY))], &s.keys), "not one of the install keys");

        let (source, folder, key) = published(b"setup");
        let error = run(&source, &folder, None).0.unwrap_err();
        assert!(error.contains(KEY_FILE) && error.contains("never goes on a command line"), "{error}");
        let error = approve(&source, &folder, &Version::new(9, 0, 0), Some(&key), &mut String::new()).unwrap_err();
        assert!(error.contains("9.0.0 is not in") && !approval(&folder), "{error}");
    }

    #[test]
    fn an_error_never_shows_what_is_in_the_key_file() {
        let (source, folder, key) = published(b"setup");
        std::fs::write(&key, "f00dface").unwrap();
        let (result, report) = run(&source, &folder, Some(&key));
        assert!(!format!("{result:?}{report}").contains("f00d"));
    }

    #[test]
    fn a_bad_approval_is_noticed() {
        let (source, folder, key) = published(b"setup");
        run(&source, &folder, Some(&key)).0.unwrap();
        let bytes = std::fs::read(folder.join(MANIFEST)).unwrap();
        for bad in [sign(&bytes, KEY), sign(&bytes, OTHER_KEY), sign(b"another file", INSTALL_KEY), String::new()] {
            std::fs::write(folder.join(INSTALL_SIGNATURE), bad).unwrap();
            assert!(check(&source, &folder, &mut String::new()).unwrap_err().contains("is not a signature of an install key"));
        }
    }

    /// The code signature of a real release is looked at.
    #[test]
    fn the_released_installer_can_be_approved() {
        let Some(setup) = released_setup() else { return };
        let (mut source, folder, key) = published(&std::fs::read(setup).unwrap());
        source.install.publisher = Publisher::upfit();
        assert!(run(&source, &folder, Some(&key)).0.is_ok());
    }
}
