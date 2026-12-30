//! The step after a release was published: allows installed copies of Upfit to install it when their user clicks
//! *Update now*. Used by `tools/release/approve_update.sh`, which `.github/workflows/update-feed.yml` runs, or the owner by
//! hand. Approves on Windows only, because only Windows can check the installer's code signature.
//!
//! ```text
//! approve_update <folder or upfit-update.json> <version>
//!     The folder holds the published files, downloaded again: upfit-update.json, upfit-update.json.sig and the installers
//!     named in it. Shown and checked are the release key's signature, that <version> is announced, size and SHA-256 of
//!     the installers, and that Windows confirms Upfit's signing profile. Then upfit-update.json.install.sig is written
//!     beside them. The secret half of the install key is read from the file that UPFIT_INSTALL_KEY_FILE names.
//! approve_update check <folder or upfit-update.json>
//!     Would Upfit accept the approval that is there? Needs no key file.
//! ```

use std::path::{Path, PathBuf};

use upfit_update::{approve, source, Version, INSTALL_SIGNATURE};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut report = String::new();
    let result = run(&args, &mut report);
    print!("{report}");
    match result {
        Ok(text) => println!("{text}"),
        Err(e) => {
            eprintln!("approve_update: NOT APPROVED: {e}.");
            std::process::exit(1);
        }
    }
}

fn run(args: &[&str], report: &mut String) -> Result<String, String> {
    let source = source().ok_or("this Upfit has no feed")?;
    match args {
        ["check", at] => approve::check(&source, Path::new(at), report).map(|()| "This approval is good.".into()),
        [at, version] => {
            let version = Version::parse(version).map_err(|_| format!("{version} is not a version"))?;
            let key = std::env::var_os(approve::KEY_FILE).filter(|k| !k.is_empty()).map(PathBuf::from);
            let file = approve::approve(&source, Path::new(at), &version, key.as_deref(), report)?;
            Ok(format!("APPROVED: {}\nAdd this file to the release update-feed. Delete {INSTALL_SIGNATURE} there to stop new installations.", file.display()))
        }
        _ => Err("usage: approve_update <folder> <version>, or approve_update check <folder>".into()),
    }
}
