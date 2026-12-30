//! One check, from the request to the answer.

use std::time::{Duration, Instant};

use semver::Version;

#[cfg(any(test, feature = "self-install"))]
use crate::install_key::INSTALL_SIGNATURE;
use crate::settings::Seen;
#[cfg(any(test, feature = "self-install"))]
use crate::Release;
use crate::{fetch, manifest, signature, Failure, Manifest, Source, MANIFEST, SIGNATURE};

/// For both files together.
pub(crate) const TIME: Duration = Duration::from_secs(20);
const MAX_SIGNATURE: usize = 1024;

/// Fetches the manifest. Whatever is returned was signed, read whole and is not older than `seen`.
#[cfg(any(test, not(feature = "self-install")))]
pub(crate) fn fetch_manifest(source: &Source, current: &Version, seen: &Seen, time: Duration) -> Result<Manifest, Failure> {
    fetch_signed(source, &fetch::agent(current), seen, Instant::now() + time).map(|(_, manifest)| manifest)
}

/// Also the exact bytes that were signed.
fn fetch_signed(source: &Source, agent: &str, seen: &Seen, deadline: Instant) -> Result<(Vec<u8>, Manifest), Failure> {
    let bytes = fetch::small(source, MANIFEST, agent, manifest::MAX_BYTES, deadline)?;
    let signed = fetch::small(source, SIGNATURE, agent, MAX_SIGNATURE, deadline)?;
    let manifest = accept(source, &bytes, &signed, seen)?;
    Ok((bytes, manifest))
}

/// The order matters: nothing is read from a file before its signature was found good.
fn accept(source: &Source, bytes: &[u8], signed: &[u8], seen: &Seen) -> Result<Manifest, Failure> {
    signature::verify(bytes, signed, &source.keys)?;
    let manifest = Manifest::parse(bytes, &source.page_prefix)?;
    if manifest.is_older_than(seen) {
        return Err(Failure::Outdated);
    }
    Ok(manifest)
}

/// The manifest, and whether its newest release may be installed from inside Upfit: `None` if so, otherwise what speaks
/// against it. `barred` is what is known before: if that is a failure, no approval is asked for, and the requests are
/// those of [`fetch_manifest`]. Whatever goes wrong with the approval does not spoil the check itself.
#[cfg(any(test, feature = "self-install"))]
pub(crate) fn fetch_offer(
    source: &Source,
    current: &Version,
    seen: &Seen,
    betas: bool,
    barred: Option<Failure>,
    time: Duration,
) -> Result<(Manifest, Option<Failure>), Failure> {
    let deadline = Instant::now() + time;
    let agent = fetch::agent(current);
    let (bytes, manifest) = fetch_signed(source, &agent, seen, deadline)?;
    let against = match (barred, manifest.newer_than(current, betas)) {
        (Some(failure), _) => Some(failure),
        (None, None) => Some(Failure::NotNewer),
        (None, Some(release)) => approved(source, current, &bytes, release, &agent, deadline).err(),
    };
    Ok((manifest, against))
}

/// Can `release` replace `current`, and has the install key signed the manifest it is in?
#[cfg(any(test, feature = "self-install"))]
fn approved(source: &Source, current: &Version, bytes: &[u8], release: &Release, agent: &str, deadline: Instant) -> Result<(), Failure> {
    if current.cmp_precedence(&release.from).is_lt() {
        return Err(Failure::TooOld);
    }
    let approval = fetch::small(source, INSTALL_SIGNATURE, agent, MAX_SIGNATURE, deadline).map_err(|f| match f {
        Failure::Status(404) => Failure::NotApproved,
        other => other,
    })?;
    signature::verify(bytes, &approval, &source.install.keys).map_err(|_| Failure::NotApproved)
}

/// The release the user said yes to, from a manifest that was fetched again, so that one that was taken back is not
/// installed. Returned only if the install key has signed the same manifest too, and nothing speaks against replacing
/// `current` by it.
#[cfg(any(test, feature = "self-install"))]
pub(crate) fn fetch_approved(source: &Source, current: &Version, seen: &Seen, wanted: &Version, time: Duration) -> Result<Release, Failure> {
    if wanted.cmp_precedence(current).is_le() {
        return Err(Failure::NotNewer);
    }
    let deadline = Instant::now() + time;
    let agent = fetch::agent(current);
    let (bytes, manifest) = fetch_signed(source, &agent, seen, deadline)?;
    let release = manifest.releases.into_iter().find(|r| r.version == *wanted).ok_or(Failure::Withdrawn)?;
    approved(source, current, &bytes, &release, &agent, deadline)?;
    Ok(release)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{sign, signed, source, Answer, Server, OTHER_KEY};

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn run(server: &Server) -> Result<Manifest, Failure> {
        run_for(server, Duration::from_secs(10))
    }

    fn run_for(server: &Server, time: Duration) -> Result<Manifest, Failure> {
        fetch_manifest(&source(server), &v("0.1.0-beta.1"), &Seen::default(), time)
    }

    #[test]
    fn a_signed_manifest_is_accepted() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        assert_eq!(run(&server).unwrap().newer_than(&v("0.1.0-beta.1"), true).unwrap().version, v("0.1.0-beta.2"));
    }

    /// The whole of what leaves the PC, byte for byte.
    #[test]
    fn nothing_else_is_sent() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        run(&server).unwrap();
        let request =
            |name: &str| format!("GET /feed/{name} HTTP/1.1\r\nConnection: Close\r\nUser-Agent: Upfit/0.1.0-beta.1\r\nHost: 127.0.0.1:{}\r\n\r\n", server.port);
        let (mut sent, mut expected) = (server.requests(), [request(MANIFEST), request(SIGNATURE)].to_vec());
        if fetch::by_curl() {
            // the same lines in another order
            for request in sent.iter_mut().chain(&mut expected) {
                let mut lines: Vec<_> = request.split("\r\n").collect();
                lines.sort_unstable();
                *request = lines.join("\r\n");
            }
        }
        assert_eq!(sent, expected);
    }

    #[test]
    fn cookies_are_not_kept() {
        let [m, s] = signed(&["0.1.0-beta.2"]);
        let server = Server::start([m.header("Set-Cookie: id=123; Path=/"), s]);
        run(&server).unwrap();
        run(&server).unwrap();
        assert_eq!(server.requests().len(), 4);
        assert!(server.requests().iter().all(|r| !r.contains("ookie")));
    }

    #[test]
    fn a_login_question_is_not_answered() {
        let [_, s] = signed(&["0.1.0-beta.2"]);
        let server = Server::start([Answer::status(401).header("WWW-Authenticate: Negotiate").header("WWW-Authenticate: NTLM"), s]);
        assert_eq!(run(&server), Err(Failure::Status(401)));
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn a_changed_manifest_is_refused() {
        let [m, s] = signed(&["0.1.0-beta.2"]);
        let text = String::from_utf8(m.body.clone()).unwrap();
        for changed in [text.replace("beta.2", "beta.3"), text.replace("New", "new"), format!("{text} ")] {
            assert_ne!(changed, text);
            let server = Server::start([Answer::ok(changed), s.clone()]);
            assert_eq!(run(&server), Err(Failure::BadSignature));
        }
    }

    #[test]
    fn a_signature_by_another_key_or_for_another_file_is_refused() {
        let [m, _] = signed(&["0.1.0-beta.2"]);
        let [_, other] = signed(&["0.1.0-beta.3"]);
        let by_other_key = Answer::ok(sign(&m.body, OTHER_KEY));
        for s in [other, by_other_key, Answer::ok(""), Answer::ok("0".repeat(128))] {
            assert_eq!(run(&Server::start([m.clone(), s])), Err(Failure::BadSignature));
        }
    }

    /// With a good signature, so that only the reader stands in the way.
    #[test]
    fn signed_garbage_is_refused() {
        for garbage in ["", "{", "null", "[]", "<html></html>", "{\"format\":1}"] {
            let server = Server::start([Answer::ok(garbage), Answer::ok(sign(garbage.as_bytes(), crate::test_server::KEY))]);
            assert_eq!(run(&server), Err(Failure::BadManifest), "{garbage}");
        }
    }

    #[test]
    fn a_signed_page_elsewhere_is_refused() {
        let [m, _] = signed(&["0.1.0-beta.2"]);
        let text = String::from_utf8(m.body).unwrap().replace("https://updates.example/releases/", "https://evil.example/releases/");
        let server = Server::start([Answer::ok(text.clone()), Answer::ok(sign(text.as_bytes(), crate::test_server::KEY))]);
        assert_eq!(run(&server), Err(Failure::BadManifest));
    }

    #[test]
    fn an_older_manifest_with_a_good_signature_is_refused() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let seen = Seen { stable: None, beta: Some(v("0.1.0-beta.3")) };
        assert_eq!(fetch_manifest(&source(&server), &v("0.1.0-beta.1"), &seen, TIME), Err(Failure::Outdated));
    }

    #[test]
    fn long_answers_are_cut_off() {
        let [m, s] = signed(&["0.1.0-beta.2"]);
        // announced: not a byte is read. Not announced: reading stops soon after the limit
        for (first, second) in [
            (Answer::endless().header("Content-Length: 4000000000"), s.clone()),
            (Answer::endless(), s),
            (m.clone(), Answer::endless().header("Content-Length: 1025")),
            (m, Answer::endless()),
            // announced and never sent: refused at once, not after the time limit
            (Answer::ok("").header("Content-Length: 65537"), Answer::silent()),
        ] {
            let server = Server::start([first, second]);
            assert_eq!(run(&server), Err(Failure::TooBig));
            server.finish_writing();
            assert!(server.sent() < 8 << 20, "{} bytes were taken", server.sent());
        }
    }

    #[test]
    fn a_slow_server_does_not_hold_the_thread_for_long() {
        let [m, s] = signed(&["0.1.0-beta.2"]);
        let time = Duration::from_millis(900);
        // silent from the start, silent after the headers, a byte now and then, slow headers, and only the second file slow
        for (name, answers) in [
            ("silent", [Answer::silent(), s.clone()]),
            ("body missing", [Answer::ok("").header("Content-Length: 100"), s.clone()]),
            ("drip", [m.clone().drip(), s.clone()]),
            ("slow headers", [m.clone().drip_headers(), s.clone()]),
            ("second file", [m, s.drip()]),
        ] {
            let server = Server::start(answers);
            let start = Instant::now();
            assert_eq!(run_for(&server, time), Err(Failure::TimedOut), "{name}");
            // WinHTTP looks at its clock every 4 s only. `Checker::poll` gives up in time by itself
            assert!(start.elapsed() < time + Duration::from_millis(5500), "{name}: {:?}", start.elapsed());
        }
    }

    #[test]
    fn no_server_and_other_answers() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let gone = source(&server);
        drop(server);
        assert!(matches!(fetch_manifest(&gone, &v("0.1.0"), &Seen::default(), Duration::from_secs(8)), Err(Failure::NoConnection | Failure::TimedOut)));
        let [m, s] = signed(&["0.1.0-beta.2"]);
        for code in [204, 206, 404, 500] {
            assert_eq!(run(&Server::start([m.clone().with_status(code), s.clone()])), Err(Failure::Status(code)));
        }
    }

    #[test]
    fn a_few_redirects_on_this_server_are_followed() {
        let [m, s] = signed(&["0.1.0-beta.2"]);
        let server = Server::start([m, s]);
        server.hops(5);
        assert!(run(&server).is_ok());
        assert_eq!(server.requests().len(), 7);
        server.hops(6);
        assert_eq!(run(&server), Err(Failure::Redirect));
        assert_eq!(server.requests().len(), 7 + 6, "the seventh request is not made");
    }

    #[test]
    fn redirects_elsewhere_are_not_followed() {
        // macOS has no 127.0.0.2; that the address is refused is seen there all the same
        let elsewhere = Server::start_on(if cfg!(target_os = "macos") { "127.0.0.1" } else { "127.0.0.2" }, signed(&["0.1.0-beta.2"]));
        for to in [
            format!("http://127.0.0.2:{}/feed/{MANIFEST}", elsewhere.port),
            format!("https://127.0.0.2:{}/feed/{MANIFEST}", elsewhere.port),
            "https://evil.example/x".into(),
            "file:///c:/windows/win.ini".into(),
            String::new(),
        ] {
            let [_, s] = signed(&["0.1.0-beta.2"]);
            let server = Server::start([Answer::status(302).header(&format!("Location: {to}")), s]);
            assert_eq!(run(&server), Err(Failure::Redirect), "{to}");
            assert_eq!(server.requests().len(), 1);
        }
        assert_eq!(elsewhere.requests(), [""; 0]);
    }
}

/// Against real servers, so they need the internet: `cargo test -p upfit-update -- --ignored`.
#[cfg(test)]
mod online {
    use super::*;

    fn get(url: &str, hosts: &[&str], cap: usize) -> Result<usize, Failure> {
        let (folder, name) = url.split_at(url.rfind('/').unwrap() + 1);
        let source = Source::build(folder, "https://a.example/", hosts, vec![[1; 32]], false).unwrap();
        fetch::small(&source, name, &fetch::agent(&Version::new(0, 1, 0)), cap, Instant::now() + TIME).map(|b| b.len())
    }

    #[test]
    #[ignore = "needs the internet"]
    fn github_redirects_are_followed() {
        const FILE: &str = "https://github.com/cli/cli/releases/download/v2.40.0/gh_2.40.0_checksums.txt";
        let n = get(FILE, &["githubusercontent.com"], 64 * 1024);
        assert!(n.is_ok_and(|n| n > 500), "{n:?}");
        assert_eq!(get(FILE, &[], 64 * 1024), Err(Failure::Redirect), "the host has to be allowed");
        assert_eq!(get(FILE, &["githubusercontent.com"], 100), Err(Failure::TooBig));
    }

    #[test]
    #[ignore = "needs the internet"]
    fn bad_certificates_are_refused() {
        for host in ["expired", "wrong.host", "self-signed", "untrusted-root", "tls-v1-0"] {
            let port = if host == "tls-v1-0" { ":1010" } else { "" };
            assert_eq!(get(&format!("https://{host}.badssl.com{port}/x"), &[], 1024), Err(Failure::NotSecure), "{host}");
        }
    }
}
