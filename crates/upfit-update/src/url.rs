//! Just enough of an address: strict, so that two programs cannot read the same text differently.

use crate::Failure;

/// GitHub's redirects carry a signed query of about 1 KiB.
const MAX_LENGTH: usize = 8 * 1024;
const LOOPBACK: &str = "127.0.0.1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Url {
    pub https: bool,
    pub host: String,
    pub port: u16,
    /// Path and query, starts with `/`.
    pub path: String,
}

impl Url {
    /// `https://host[:port]/path`. Plain http only to 127.0.0.1, and only with `loopback`.
    pub fn parse(text: &str, loopback: bool) -> Option<Self> {
        if text.len() > MAX_LENGTH || !text.bytes().all(|b| b.is_ascii_graphic() && !b"\"<>\\^`{|}#".contains(&b)) {
            return None;
        }
        let (https, rest) = match text.strip_prefix("https://") {
            Some(rest) => (true, rest),
            None if loopback => (false, text.strip_prefix("http://")?),
            None => return None,
        };
        let (authority, path) = rest.split_at(rest.find('/')?);
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, port.parse().ok().filter(|p| *p != 0)?),
            None => (authority, if https { 443 } else { 80 }),
        };
        let label = |l: &str| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !host.split('.').all(label) || (!https && host != LOOPBACK) {
            return None;
        }
        Some(Self { https, host: host.to_ascii_lowercase(), port, path: path.to_owned() })
    }

    /// The file `name` in this folder.
    pub fn file(&self, name: &str) -> Self {
        Self { path: format!("{}{name}", self.path), ..self.clone() }
    }

    /// Where a `Location` header leads: a whole address, or a path on the same host.
    pub fn redirect(&self, location: &str, hosts: &[String], loopback: bool) -> Result<Self, Failure> {
        let next = if location.starts_with('/') && !location.starts_with("//") {
            let port = self.port;
            Self::parse(&format!("{}://{}:{port}{location}", if self.https { "https" } else { "http" }, self.host), loopback)
        } else {
            Self::parse(location, loopback)
        }
        .ok_or(Failure::Redirect)?;
        let known = next.host == self.host || hosts.iter().any(|h| next.host == *h || next.host.strip_suffix(h.as_str()).is_some_and(|sub| sub.ends_with('.')));
        // never from https back to http, not even to this PC
        if known && (next.https || !self.https) {
            Ok(next)
        } else {
            Err(Failure::Redirect)
        }
    }
}

/// Is this page under the fixed prefix? Only plain characters, and no way back up.
pub(crate) fn is_under(prefix: &str, page: &str) -> bool {
    page.len() <= 300
        && prefix.ends_with('/')
        && page.strip_prefix(prefix).is_some_and(|rest| {
            rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
                && rest.split('/').all(|part| part != "." && part != "..")
                && !rest.starts_with('/')
                && !rest.contains("//")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plain_https_addresses() {
        let url = Url::parse("https://Files.Example.com/a/b?x=1&y=%2F", false).unwrap();
        assert_eq!(url, Url { https: true, host: "files.example.com".into(), port: 443, path: "/a/b?x=1&y=%2F".into() });
        assert_eq!(Url::parse("https://a.example:8443/", false).unwrap().port, 8443);
        assert_eq!(url.file("c").path, "/a/b?x=1&y=%2Fc");
    }

    #[test]
    fn refuses_everything_else() {
        for bad in [
            "",
            "a.example/x",
            "http://a.example/x",
            "HTTPS://a.example/x",
            "ftp://a.example/x",
            "file:///c:/x",
            "https://",
            "https:///x",
            "https://a.example",
            "https://user@a.example/x",
            "https://a.example@b.example/x",
            "https://a..example/x",
            "https://a.example:0/x",
            "https://a.example:99999/x",
            "https://a.example:/x",
            "https://[::1]/x",
            "https://a.example/x y",
            "https://a.example/x\ny",
            "https://a.example\\@b.example/x",
            "https://a.example/#x",
            "https://\u{e4}.example/x",
        ] {
            assert_eq!(Url::parse(bad, false), None, "{bad:?}");
            assert_eq!(Url::parse(bad, true), None, "{bad:?} with loopback");
        }
        assert_eq!(Url::parse(&format!("https://a.example/{}", "x".repeat(MAX_LENGTH)), false), None);
    }

    #[test]
    fn plain_http_only_to_this_pc_and_only_in_tests() {
        assert_eq!(Url::parse("http://127.0.0.1:81/x", false), None);
        assert!(Url::parse("http://127.0.0.1:81/x", true).is_some());
        for bad in ["http://127.0.0.2/x", "http://localhost/x", "http://127.0.0.1.a.example/x"] {
            assert_eq!(Url::parse(bad, true), None, "{bad}");
        }
    }

    #[test]
    fn redirects_stay_on_https_and_known_hosts() {
        let from = Url::parse("https://a.example/x", false).unwrap();
        let hosts = ["files.example".to_owned()];
        for good in ["/y?z", "https://a.example/y", "https://files.example/y", "https://eu.files.example/y"] {
            assert!(from.redirect(good, &hosts, true).is_ok(), "{good}");
        }
        for bad in [
            "http://a.example/y",
            "http://127.0.0.1/y",
            "//b.example/y",
            "https://b.example/y",
            "https://evilfiles.example/y",
            "https://files.example.b.example/y",
            "y",
            "",
        ] {
            assert_eq!(from.redirect(bad, &hosts, true), Err(Failure::Redirect), "{bad}");
        }
        // even a host that is on the list
        assert_eq!(from.redirect("http://127.0.0.1/y", &["127.0.0.1".to_owned()], true), Err(Failure::Redirect));
    }

    #[test]
    fn a_page_stays_under_the_prefix() {
        let prefix = "https://a.example/o/r/releases/";
        for good in ["https://a.example/o/r/releases/", "https://a.example/o/r/releases/tag/v0.1.0-beta.2"] {
            assert!(is_under(prefix, good), "{good}");
        }
        for bad in [
            "https://a.example/o/r/releases",
            "https://a.example/o/r/releases/../../../evil",
            "https://a.example/o/r/releases/./x",
            "https://a.example/o/r/releases/%2e%2e/x",
            "https://a.example/o/r/releases/x?y=z",
            "https://a.example/o/r/releases/x#y",
            "https://a.example/o/r/releases//b.example",
            "https://a.example/o/r/releases/x\\y",
            "https://a.example/o/r/releases/x y",
            "https://b.example/o/r/releases/",
            "http://a.example/o/r/releases/x",
            "",
        ] {
            assert!(!is_under(prefix, bad), "{bad}");
        }
        assert!(!is_under("https://a.example", "https://a.example.evil"));
    }
}
