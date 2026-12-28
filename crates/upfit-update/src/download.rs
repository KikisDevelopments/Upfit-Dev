//! Gets the installer of a release into a file. What arrives is compared with the signed manifest, and once more in
//! `installer.rs` when nobody can change it any longer.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use semver::Version;
use sha2::{Digest, Sha256};

use crate::fetch::Time;
use crate::signature::from_hex;
use crate::{fetch, system, url, Asset, Failure, Release, Source};

/// The installer in the manifest. The name is worked out, not taken from there.
pub(crate) fn asset(release: &Release) -> Result<&Asset, Failure> {
    let name = format!("upfit-{}-setup.exe", release.version);
    release.assets.iter().find(|a| a.name == name).ok_or(Failure::BadManifest)
}

/// Downloads the installer of `release` into `folder`. The file gets its name only after size and SHA-256 were found equal
/// to the signed manifest; until then it is `<name>.part`, and after a failure it is gone. `progress` hears how many bytes
/// are there, and ends the download with `false`. A download always starts from the beginning.
pub(crate) fn installer(
    source: &Source,
    current: &Version,
    release: &Release,
    folder: &Path,
    time: Time,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<PathBuf, Failure> {
    let asset = asset(release)?;
    let from = url::Url::parse(&format!("{}v{}/{}", source.install.downloads, release.version, asset.name), source.loopback).ok_or(Failure::BadManifest)?;
    let (target, part) = (folder.join(&asset.name), folder.join(format!("{}.part", asset.name)));
    // a file somebody else put there is not used and not overwritten
    let mut file = OpenOptions::new().write(true).create_new(true).open(&part).map_err(|e| disk(&e))?;
    let mut write = |piece: &[u8]| file.write_all(piece).map_err(|e| disk(&e));
    let result = fill(source, &from, &fetch::agent(current), asset, &mut write, time, progress).and_then(|()| file.sync_all().map_err(|e| disk(&e)));
    drop(file);
    let result = result.and_then(|()| {
        if target.exists() {
            return Err(Failure::Disk);
        }
        system::patiently(|| std::fs::rename(&part, &target)).map_err(|_| Failure::Disk)
    });
    if let Err(failure) = result {
        let _ = system::patiently(|| std::fs::remove_file(&part));
        return Err(failure);
    }
    Ok(target)
}

fn disk(error: &std::io::Error) -> Failure {
    if matches!(error.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded) {
        Failure::NoSpace
    } else {
        Failure::Disk
    }
}

fn fill(
    source: &Source,
    url: &url::Url,
    agent: &str,
    asset: &Asset,
    write: fetch::Sink<'_>,
    time: Time,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), Failure> {
    let wanted = from_hex::<32>(&asset.sha256).ok_or(Failure::BadManifest)?;
    let (mut hash, mut size) = (Sha256::new(), 0_u64);
    let result = fetch::stream(source, url, agent, asset.size, time, &mut |piece| {
        hash.update(piece);
        size += piece.len() as u64;
        write(piece)?;
        if progress(size) {
            Ok(())
        } else {
            Err(Failure::Cancelled)
        }
    });
    result.map_err(|failure| match failure {
        Failure::NoConnection | Failure::TimedOut if size > 0 => Failure::Interrupted,
        Failure::Status(404) => Failure::Missing,
        other => other,
    })?;
    if size < asset.size {
        // WinHTTP does not say that a connection ended too early
        Err(Failure::Interrupted)
    } else if hash.finalize()[..] == wanted {
        Ok(())
    } else {
        Err(Failure::WrongFile)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::test_server::{asset, folder, source, Answer, Server};
    use crate::Channel;

    const TIME: Duration = Duration::from_secs(10);

    fn release(body: &[u8]) -> Release {
        Release {
            version: Version::new(0, 2, 0),
            channel: Channel::Stable,
            page: String::new(),
            notes: String::new(),
            from: Version::new(0, 1, 0),
            assets: vec![asset("upfit-0.2.0-setup.exe", body)],
        }
    }

    fn get(server: &Server, current: &Version, release: &Release, folder: &Path, time: Duration) -> Result<PathBuf, Failure> {
        installer(&source(server), current, release, folder, (Instant::now() + time).into(), &mut |_| true)
    }

    /// Serves `answer` for a release that promises `promised`. Returns the result and what is in the folder afterwards.
    fn run(answer: Answer, promised: &[u8], time: Duration) -> (Result<PathBuf, Failure>, Vec<PathBuf>, Server) {
        let server = Server::start([Answer::status(404), answer]);
        let folder = folder();
        let result = get(&server, &Version::new(0, 1, 0), &release(promised), &folder, time);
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
            ("shorter", Answer::ok("install"), Failure::Interrupted),
            ("longer", Answer::ok("installer2"), Failure::TooBig),
            ("endless", Answer::endless(), Failure::TooBig),
            ("missing", Answer::status(404), Failure::Missing),
            ("server trouble", Answer::status(500), Failure::Status(500)),
            ("broken off", Answer::ok("inst").header("Content-Length: 9").cut(), Failure::Interrupted),
        ] {
            let (result, left, _) = run(answer, b"installer", TIME);
            assert_eq!((result, left.len()), (Err(failure), 0), "{name}");
        }
        let (result, left, _) = run(Answer::ok("installer").drip(), b"installer", Duration::from_millis(400));
        assert_eq!((result, left.len()), (Err(Failure::Interrupted), 0));
        let (result, left, _) = run(Answer::silent(), b"installer", Duration::from_millis(400));
        assert_eq!((result, left.len()), (Err(Failure::TimedOut), 0));
    }

    /// The answer begins and then nothing more comes: that ends it, long before the limit for the whole.
    #[test]
    fn a_stalled_download_is_given_up() {
        let server = Server::start([Answer::status(404), Answer::ok("inst").header("Content-Length: 9")]);
        let (folder, begin) = (folder(), Instant::now());
        let time = Time { deadline: begin + Duration::from_secs(60), idle: Duration::from_millis(500) };
        let result = installer(&source(&server), &Version::new(0, 1, 0), &release(b"installer"), &folder, time, &mut |_| true);
        assert_eq!((result, std::fs::read_dir(folder).unwrap().count()), (Err(Failure::Interrupted), 0));
        assert!(begin.elapsed() < Duration::from_secs(20), "{:?}", begin.elapsed());
    }

    /// Slow is not stalled.
    #[test]
    fn a_slow_download_goes_on() {
        let server = Server::start([Answer::status(404), Answer::ok("installer").drip()]);
        let time = Time { deadline: Instant::now() + Duration::from_secs(60), idle: Duration::from_secs(8) };
        let mut seen = Vec::new();
        let result = installer(&source(&server), &Version::new(0, 1, 0), &release(b"installer"), &folder(), time, &mut |n| {
            seen.push(n);
            true
        });
        assert_eq!((result.map(|_| ()), seen.last()), (Ok(()), Some(&9)));
        assert!(seen.is_sorted() && seen.len() > 2, "{seen:?}");
    }

    #[test]
    fn progress_can_end_it() {
        let server = Server::start([Answer::status(404), Answer::endless()]);
        let (folder, mut release) = (folder(), release(b""));
        release.assets[0].size = 1 << 30;
        let time = (Instant::now() + TIME).into();
        let result = installer(&source(&server), &Version::new(0, 1, 0), &release, &folder, time, &mut |n| n < 100_000);
        assert_eq!((result, std::fs::read_dir(folder).unwrap().count()), (Err(Failure::Cancelled), 0));
        server.finish_writing();
    }

    #[test]
    fn a_full_disk_has_its_own_sentence() {
        assert_eq!(disk(&ErrorKind::StorageFull.into()), Failure::NoSpace);
        assert_eq!(disk(&ErrorKind::PermissionDenied.into()), Failure::Disk);
    }

    /// Address rules of the check hold for the installer too.
    #[test]
    fn other_hosts_and_plain_http_are_refused() {
        for to in ["https://evil.example/x", "http://127.0.0.2/x", "http://evil.example/x", "file:///c:/x"] {
            let (result, left, server) = run(Answer::status(302).header(&format!("Location: {to}")), b"installer", TIME);
            assert_eq!((result, left.len(), server.requests().len()), (Err(Failure::Redirect), 0, 1), "{to}");
        }
        // outside tests http is refused even to this PC
        let server = Server::start([Answer::status(404), Answer::ok("installer")]);
        let strict = Source { loopback: false, ..source(&server) };
        let result = installer(&strict, &Version::new(0, 1, 0), &release(b"installer"), &folder(), (Instant::now() + TIME).into(), &mut |_| true);
        assert_eq!((result, server.requests().len()), (Err(Failure::BadManifest), 0));
    }

    #[test]
    fn nothing_is_asked_for_without_need() {
        let server = Server::start([Answer::status(404), Answer::ok("installer")]);
        let (good, folder) = (release(b"installer"), folder());
        let get = |current: Version, release: &Release| super::tests::get(&server, &current, release, &folder, TIME);
        assert_eq!(get(Version::new(0, 1, 0), &Release { assets: vec![], ..good.clone() }), Err(Failure::BadManifest));
        std::fs::write(folder.join("upfit-0.2.0-setup.exe.part"), "mine").unwrap();
        assert_eq!(get(Version::new(0, 1, 0), &good), Err(Failure::Disk));
        assert_eq!(std::fs::read_to_string(folder.join("upfit-0.2.0-setup.exe.part")).unwrap(), "mine");
        assert!(server.requests().is_empty());
        // nor one with the final name
        let folder = super::tests::folder();
        std::fs::write(folder.join("upfit-0.2.0-setup.exe"), "mine").unwrap();
        assert_eq!(super::tests::get(&server, &Version::new(0, 1, 0), &good, &folder, TIME), Err(Failure::Disk));
        assert_eq!(std::fs::read_to_string(folder.join("upfit-0.2.0-setup.exe")).unwrap(), "mine");
    }
}
