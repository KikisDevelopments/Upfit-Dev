//! Prepared for later, only with the feature `self-install`: gets the installer of a release and checks it. Nothing here
//! starts a program, and nothing in Upfit calls it yet.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use semver::Version;
use sha2::{Digest, Sha256};

use crate::signature::from_hex;
use crate::{fetch, url, Asset, Failure, Release, Source};

/// Downloads the installer of `release` into `folder`. The file gets its name only after size and SHA-256 were found equal
/// to the signed manifest; until then it is `<name>.part`, and after a failure it is gone.
pub fn installer(source: &Source, current: &Version, release: &Release, folder: &Path, time: Duration) -> Result<PathBuf, Failure> {
    if current.cmp_precedence(&release.from).is_lt() {
        return Err(Failure::TooOld);
    }
    let name = format!("upfit-{}-setup.exe", release.version);
    let asset = release.assets.iter().find(|a| a.name == name).ok_or(Failure::BadManifest)?;
    let url = url::Url::parse(&format!("{}v{}/{name}", source.download_base, release.version), source.loopback).ok_or(Failure::BadManifest)?;
    let (target, part) = (folder.join(&name), folder.join(format!("{name}.part")));
    // a file somebody else put there is not used and not overwritten
    let mut file = OpenOptions::new().write(true).create_new(true).open(&part).map_err(|_| Failure::Disk)?;
    let result = fill(source, &url, &fetch::agent(current), asset, &mut file, Instant::now() + time);
    drop(file);
    let result = result.and_then(|()| if target.exists() { Err(Failure::Disk) } else { std::fs::rename(&part, &target).map_err(|_| Failure::Disk) });
    if let Err(failure) = result {
        let _ = std::fs::remove_file(&part);
        return Err(failure);
    }
    Ok(target)
}

fn fill(source: &Source, url: &url::Url, agent: &str, asset: &Asset, file: &mut File, deadline: Instant) -> Result<(), Failure> {
    let (mut hash, mut size) = (Sha256::new(), 0_u64);
    fetch::stream(source, url, agent, asset.size, deadline, &mut |piece| {
        hash.update(piece);
        size += piece.len() as u64;
        file.write_all(piece).map_err(|_| Failure::Disk)
    })?;
    file.sync_all().map_err(|_| Failure::Disk)?;
    let wanted = from_hex::<32>(&asset.sha256).ok_or(Failure::BadManifest)?;
    if size == asset.size && hash.finalize()[..] == wanted {
        Ok(())
    } else {
        Err(Failure::WrongFile)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::test_server::{folder, source, Answer, Server};
    use crate::Channel;

    const TIME: Duration = Duration::from_secs(10);

    fn release(body: &[u8]) -> Release {
        let sha256 = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        Release {
            version: Version::new(0, 2, 0),
            channel: Channel::Stable,
            page: String::new(),
            notes: String::new(),
            from: Version::new(0, 1, 0),
            assets: vec![Asset { name: "upfit-0.2.0-setup.exe".into(), size: body.len() as u64, sha256 }],
        }
    }

    /// Serves `answer` for a release that promises `promised`. Returns the result and what is in the folder afterwards.
    fn run(answer: Answer, promised: &[u8], time: Duration) -> (Result<PathBuf, Failure>, Vec<PathBuf>, Server) {
        let server = Server::start([Answer::status(404), answer]);
        let folder = folder();
        let result = installer(&source(&server), &Version::new(0, 1, 0), &release(promised), &folder, time);
        let left = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).collect();
        (result, left, server)
    }

    #[test]
    fn the_announced_file_arrives_whole() {
        let body: Vec<u8> = (0..300_000_u32).map(|i| (i * 7 % 251) as u8).collect();
        let (result, left, server) = run(Answer::ok(body.clone()), &body, TIME);
        let path = result.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(left, [path]);
        assert!(server.requests()[0].starts_with("GET /download/v0.2.0/upfit-0.2.0-setup.exe HTTP/1.1"));
    }

    #[test]
    fn any_other_file_is_deleted() {
        for (name, answer, failure) in [
            ("one byte changed", Answer::ok("installes"), Failure::WrongFile),
            ("shorter", Answer::ok("install"), Failure::WrongFile),
            ("longer", Answer::ok("installer2"), Failure::TooBig),
            ("endless", Answer::endless(), Failure::TooBig),
            ("missing", Answer::status(404), Failure::Status(404)),
        ] {
            let (result, left, _) = run(answer, b"installer", TIME);
            assert_eq!((result, left.len()), (Err(failure), 0), "{name}");
        }
        let (result, left, _) = run(Answer::ok("installer").drip(), b"installer", Duration::from_millis(400));
        assert_eq!((result, left.len()), (Err(Failure::TimedOut), 0));
    }

    #[test]
    fn nothing_is_asked_for_without_need() {
        let server = Server::start([Answer::status(404), Answer::ok("installer")]);
        let (good, folder) = (release(b"installer"), folder());
        let get = |current: Version, release: &Release| installer(&source(&server), &current, release, &folder, TIME);
        assert_eq!(get(Version::new(0, 0, 9), &good), Err(Failure::TooOld));
        assert_eq!(get(Version::new(0, 1, 0), &Release { assets: vec![], ..good.clone() }), Err(Failure::BadManifest));
        std::fs::write(folder.join("upfit-0.2.0-setup.exe.part"), "mine").unwrap();
        assert_eq!(get(Version::new(0, 1, 0), &good), Err(Failure::Disk));
        assert_eq!(std::fs::read_to_string(folder.join("upfit-0.2.0-setup.exe.part")).unwrap(), "mine");
        assert!(server.requests().is_empty());
    }
}
