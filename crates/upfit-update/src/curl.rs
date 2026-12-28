//! One GET through the system's own `curl`, for macOS and Linux: certificates and security updates are those of the
//! system, and no TLS library has to be shipped. macOS always has it; a Linux without it has no update check.
//!
//! The program is named with its whole path and started directly, without a shell. It reads no settings file (`-q`),
//! follows no redirect and knows no logins or cookies; `fetch.rs` decides about redirects.

use std::io::{ErrorKind, Read};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::fetch::{Get, Reply, Sink};
use crate::Failure;

#[cfg(not(windows))]
const CURL: &str = "/usr/bin/curl";
/// Only for the tests: they run through curl on Windows too, see `fetch::by_curl`.
#[cfg(windows)]
const CURL: &str = r"C:\Windows\System32\curl.exe";

/// Bytes per read.
const PIECE: usize = 16 * 1024;
/// Most bytes of all headers.
const MAX_HEAD: usize = 64 * 1024;
const MAX_LOCATION: usize = 8 * 1024;

/// Ends the program when dropped, however this file is left.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The headers of the answer.
struct Head {
    status: u32,
    lines: Vec<(String, String)>,
}

impl Head {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.lines();
        let status = lines.next()?.strip_prefix("HTTP/")?.split(' ').nth(1)?.parse().ok()?;
        let lines = lines.filter_map(|l| l.split_once(':')).map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned())).collect();
        Some(Self { status, lines })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.lines.iter().find(|(n, _)| n == name).map(|(_, value)| value.as_str())
    }
}

/// What curl's exit code says, see `man curl`.
fn failure(code: Option<i32>) -> Failure {
    match code {
        Some(28) => Failure::TimedOut,
        Some(63) => Failure::TooBig,
        Some(35 | 51 | 53 | 54 | 58 | 59 | 60 | 66 | 77 | 80 | 82 | 83 | 90 | 91 | 98) => Failure::NotSecure,
        _ => Failure::NoConnection,
    }
}

fn command(get: &Get<'_>) -> Result<Command, Failure> {
    let url = get.url;
    let scheme = if url.https { "https" } else { "http" };
    let mut c = Command::new(CURL);
    // `-q` counts only as the first argument
    c.args(["-q", "--silent", "--no-buffer", "--include", "--suppress-connect-headers", "--globoff", "--http1.1", "--tlsv1.2"]);
    c.args(["--proto", &format!("={scheme}"), "--user-agent", get.agent, "--header", "Accept:", "--header", "Connection: Close"]);
    c.args(["--max-filesize", &get.cap.to_string(), "--max-time", &format!("{:.3}", get.left_in_all()?.as_secs_f64())]);
    if get.time.idle < Duration::MAX {
        // less than one byte a second for this long, in whole seconds
        c.args(["--speed-limit", "1", "--speed-time", &get.time.idle.as_secs().max(1).to_string()]);
    }
    if !url.https {
        // the tests talk to this computer and must not depend on its proxy settings
        c.args(["--noproxy", "*"]);
    }
    c.args(["--url", &format!("{scheme}://{}:{}{}", url.host, url.port, url.path)]);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    Ok(c)
}

pub(crate) fn send(get: &Get<'_>, sink: Sink<'_>) -> Result<Reply, Failure> {
    let child = command(get)?.spawn().map_err(|e| if e.kind() == ErrorKind::NotFound { Failure::Unsupported } else { Failure::NoConnection })?;
    let mut curl = Running(child);
    let mut out = curl.0.stdout.take().ok_or(Failure::NoConnection)?;
    let mut piece = [0_u8; PIECE];
    // the next bytes, or why there are no more; `None` when the answer is whole
    let mut next = move || -> Result<Option<Vec<u8>>, Failure> {
        let read = out.read(&mut piece).map_err(|_| Failure::NoConnection)?;
        if read > 0 {
            return Ok(piece.get(..read).map(<[u8]>::to_vec));
        }
        let end = curl.0.wait().map_err(|_| Failure::NoConnection)?;
        if end.success() { Ok(None) } else { Err(failure(end.code())) }
    };

    let mut bytes = Vec::new();
    let head = loop {
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = bytes.split_off(end + 4);
            let head = Head::parse(&bytes).ok_or(Failure::NoConnection)?;
            bytes = rest;
            // "wait, there is more to come"
            if (100..200).contains(&head.status) {
                continue;
            }
            break head;
        }
        if bytes.len() > MAX_HEAD {
            return Err(Failure::NoConnection);
        }
        bytes.extend(next()?.ok_or(Failure::NoConnection)?);
    };
    match head.status {
        200 => {}
        301 | 302 | 303 | 307 | 308 => {
            return head.get("location").filter(|to| to.len() <= MAX_LOCATION).map(|to| Reply::Redirect(to.to_owned())).ok_or(Failure::Redirect)
        }
        other => return Err(Failure::Status(other)),
    }
    // said to be too long: do not read any of it
    if head.get("content-length").and_then(|n| n.parse::<u64>().ok()).is_some_and(|n| n > get.cap) {
        return Err(Failure::TooBig);
    }
    let mut total = 0_u64;
    let mut got = Some(bytes);
    while let Some(bytes) = got {
        total += bytes.len() as u64;
        if total > get.cap {
            return Err(Failure::TooBig);
        }
        sink(&bytes)?;
        got = next()?;
    }
    Ok(Reply::Done)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::url::Url;

    #[test]
    fn headers_are_read() {
        let head = Head::parse(b"HTTP/1.1 302 Found\r\nLOCATION:  https://a.example/x \r\nX: 1\r\nx: 2\r\n\r\n").unwrap();
        assert_eq!((head.status, head.get("location"), head.get("x"), head.get("y")), (302, Some("https://a.example/x"), Some("1"), None));
        assert_eq!(Head::parse(b"HTTP/2 200\r\n\r\n").unwrap().status, 200);
        for bad in ["", "200 OK\r\n\r\n", "HTTP/1.1\r\n\r\n", "HTTP/1.1 x\r\n\r\n"] {
            assert!(Head::parse(bad.as_bytes()).is_none(), "{bad:?}");
        }
    }

    /// The address is one argument after `--url`, https stays https, and curl's own settings file is not read.
    #[test]
    fn the_command_line() {
        let url = Url::parse("https://a.example/x?y=[1]", false).unwrap();
        let get = Get { url: &url, agent: "Upfit/0.1.0", cap: 9, time: (Instant::now() + Duration::from_secs(5)).into() };
        let command = command(&get).unwrap();
        let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!((args.first(), args.last()), (Some(&"-q"), Some(&"https://a.example:443/x?y=[1]")));
        let after = |name: &str| args.iter().position(|a| *a == name).and_then(|i| args.get(i + 1)).copied();
        assert_eq!((after("--proto"), after("--max-filesize")), (Some("=https"), Some("9")));
        assert!(!args.iter().any(|a| ["-L", "--location", "-k", "--insecure", "--noproxy", "--speed-time"].contains(a)), "{args:?}");
    }
}
