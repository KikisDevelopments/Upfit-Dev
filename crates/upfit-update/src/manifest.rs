//! The manifest: at most one release per channel. Read only after its signature was checked.
//!
//! ```json
//! {
//!   "format": 1,
//!   "issued": "2027-01-05T18:00:00Z",
//!   "releases": [{
//!     "version": "0.1.0-beta.2",
//!     "channel": "beta",
//!     "page": "https://github.com/OWNER/REPO/releases/tag/v0.1.0-beta.2",
//!     "notes": "What is new, in a few sentences.",
//!     "from": "0.1.0-beta.1",
//!     "assets": [{ "name": "upfit-0.1.0-beta.2-setup.exe", "size": 22166738, "sha256": "<64 hex digits>" }]
//!   }]
//! }
//! ```
//!
//! Unknown fields are skipped, so that later versions can add some. A change old versions must not misread gets a new
//! `format` number.

use std::cmp::Ordering;

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::settings::Seen;
use crate::signature::from_hex;
use crate::{url, Failure};

pub(crate) const FORMAT: u64 = 1;
pub(crate) const MAX_BYTES: usize = 64 * 1024;
/// Most characters in `notes`.
pub const MAX_NOTES: usize = 600;
const MAX_ASSETS: usize = 16;
/// Nothing Upfit releases comes near this.
const MAX_ASSET_SIZE: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Beta,
}

impl Channel {
    /// A version with a label, such as `0.1.0-beta.1`, is a beta.
    pub fn of(version: &Version) -> Self {
        if version.pre.is_empty() {
            Self::Stable
        } else {
            Self::Beta
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }
}

/// A file of a release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// 64 lower case hex digits.
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    pub channel: Channel,
    /// Always under the fixed prefix.
    pub page: String,
    #[serde(default)]
    pub notes: String,
    /// The oldest version whose installation can be replaced directly. For the self-install to come.
    pub from: Version,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u64,
    /// UTC, for people. Nothing is decided by it, because the clock of a PC can be wrong.
    pub issued: String,
    pub releases: Vec<Release>,
}

/// Read first, so that a later format is not taken for a broken file.
#[derive(Deserialize)]
struct Head {
    format: u64,
}

impl Manifest {
    pub fn parse(bytes: &[u8], page_prefix: &str) -> Result<Self, Failure> {
        if bytes.len() > MAX_BYTES {
            return Err(Failure::TooBig);
        }
        let head: Head = serde_json::from_slice(bytes).map_err(|_| Failure::BadManifest)?;
        match head.format.cmp(&FORMAT) {
            Ordering::Greater => return Err(Failure::NewerFormat),
            Ordering::Less => return Err(Failure::BadManifest),
            Ordering::Equal => {}
        }
        let manifest: Self = serde_json::from_slice(bytes).map_err(|_| Failure::BadManifest)?;
        if manifest.is_valid(page_prefix) {
            Ok(manifest)
        } else {
            Err(Failure::BadManifest)
        }
    }

    fn is_valid(&self, page_prefix: &str) -> bool {
        let count = |channel| self.releases.iter().filter(|r| r.channel == channel).count();
        is_time(&self.issued)
            && !self.releases.is_empty()
            && count(Channel::Stable) <= 1
            && count(Channel::Beta) <= 1
            && self.releases.iter().all(|r| r.is_valid(page_prefix))
    }

    pub fn release(&self, channel: Channel) -> Option<&Release> {
        self.releases.iter().find(|r| r.channel == channel)
    }

    /// The newest release for this user, if it is newer than what is running. Never an older or equal one.
    pub fn newer_than(&self, current: &Version, betas: bool) -> Option<&Release> {
        self.releases
            .iter()
            .filter(|r| r.channel == Channel::Stable || betas)
            .filter(|r| r.version.cmp_precedence(current) == Ordering::Greater)
            .max_by(|a, b| a.version.cmp_precedence(&b.version))
    }

    /// Does it take back something that was announced before? Then somebody serves an old file.
    pub(crate) fn is_older_than(&self, seen: &Seen) -> bool {
        [(Channel::Stable, &seen.stable), (Channel::Beta, &seen.beta)].into_iter().any(|(channel, seen)| {
            let Some(seen) = seen else { return false };
            match self.release(channel) {
                Some(r) => r.version.cmp_precedence(seen) == Ordering::Less,
                // a channel may end, but only when the other one has gone past it
                None => !self.releases.iter().any(|r| r.version.cmp_precedence(seen) == Ordering::Greater),
            }
        })
    }
}

impl Release {
    fn is_valid(&self, page_prefix: &str) -> bool {
        let plain = |v: &Version| v.build.is_empty() && v.to_string().len() <= 40;
        plain(&self.version)
            && plain(&self.from)
            && Channel::of(&self.version) == self.channel
            && url::is_under(page_prefix, &self.page)
            && self.notes.chars().count() <= MAX_NOTES
            && !self.notes.chars().any(is_hidden)
            && self.assets.len() <= MAX_ASSETS
            && self.assets.iter().all(Asset::is_valid)
    }
}

impl Asset {
    fn is_valid(&self) -> bool {
        let name = &self.name;
        (1..=100).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && !name.starts_with('.')
            && !name.ends_with('.')
            && (1..=MAX_ASSET_SIZE).contains(&self.size)
            && from_hex::<32>(&self.sha256).is_some()
    }
}

/// Characters that show nothing or change the order of others: they could make a text look like another one.
fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n') || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// `2027-01-05T18:00:00Z`
fn is_time(text: &str) -> bool {
    text.len() == 20 && text.bytes().zip(b"0000-00-00T00:00:00Z").all(|(b, shape)| if *shape == b'0' { b.is_ascii_digit() } else { b == *shape })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    const PREFIX: &str = "https://a.example/releases/";

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn release(version: &str) -> Value {
        json!({
            "version": version, "channel": Channel::of(&v(version)).name(), "page": format!("{PREFIX}tag/v{version}"), "notes": "New.\nBetter.", "from": "0.1.0-beta.1",
            "assets": [{ "name": format!("upfit-{version}-setup.exe"), "size": 5, "sha256": "ab".repeat(32) }]
        })
    }

    fn manifest(versions: &[&str]) -> Value {
        json!({ "format": 1, "issued": "2027-01-05T18:00:00Z", "releases": versions.iter().map(|x| release(x)).collect::<Vec<_>>() })
    }

    fn parse(value: &Value) -> Result<Manifest, Failure> {
        Manifest::parse(value.to_string().as_bytes(), PREFIX)
    }

    fn offered(versions: &[&str], current: &str, betas: bool) -> Option<String> {
        parse(&manifest(versions)).unwrap().newer_than(&v(current), betas).map(|r| r.version.to_string())
    }

    #[test]
    fn versions_are_ordered_with_their_labels() {
        let order = [
            "0.0.9",
            "0.1.0-alpha.9",
            "0.1.0-beta.1",
            "0.1.0-beta.1.1",
            "0.1.0-beta.1.2",
            "0.1.0-beta.2",
            "0.1.0-beta.10",
            "0.1.0-rc.1",
            "0.1.0",
            "0.1.1-beta.1",
            "0.1.1",
            "0.2.0",
            "0.10.0",
            "1.0.0",
        ];
        for (i, a) in order.iter().enumerate() {
            for (k, b) in order.iter().enumerate() {
                assert_eq!(offered(&[b], a, true).is_some(), k > i, "{a} -> {b}");
            }
        }
    }

    #[test]
    fn a_stable_version_hears_of_betas_only_when_asked() {
        let both = ["0.1.1", "0.2.0-beta.1"];
        assert_eq!(offered(&both, "0.1.0", false).as_deref(), Some("0.1.1"));
        assert_eq!(offered(&both, "0.1.0", true).as_deref(), Some("0.2.0-beta.1"));
        assert_eq!(offered(&both, "0.1.1", false), None);
        assert_eq!(offered(&["0.1.0", "0.1.0-beta.3"], "0.1.0-beta.2", true).as_deref(), Some("0.1.0"));
    }

    #[test]
    fn unknown_fields_are_skipped() {
        let mut m = manifest(&["0.2.0"]);
        m["later"] = json!({ "deep": [1, 2, { "x": null }] });
        m["releases"][0]["later"] = json!("text");
        m["releases"][0]["assets"][0]["later"] = json!(1.5);
        assert_eq!(parse(&m), parse(&manifest(&["0.2.0"])));
    }

    #[test]
    fn another_format_is_not_read() {
        // nothing but the number is looked at, so the rest may be anything
        assert_eq!(parse(&json!({ "format": 2, "releases": "elsewhere" })), Err(Failure::NewerFormat));
        for bad in [json!(0), json!(-1), json!("1"), json!(1.0), json!(null)] {
            let mut m = manifest(&["0.2.0"]);
            m["format"] = bad.clone();
            assert_eq!(parse(&m), Err(Failure::BadManifest), "{bad}");
        }
    }

    #[test]
    fn a_page_outside_the_prefix_spoils_the_whole_manifest() {
        for bad in [
            "https://b.example/releases/tag/v0.2.0",
            "http://a.example/releases/tag/v0.2.0",
            "https://a.example/releases/../x",
            "javascript:alert(1)",
            "C:\\x.exe",
            "",
        ] {
            let mut m = manifest(&["0.1.1", "0.2.0-beta.1"]);
            m["releases"][1]["page"] = json!(bad);
            assert_eq!(parse(&m), Err(Failure::BadManifest), "{bad}");
        }
    }

    #[test]
    fn values_out_of_range_are_refused() {
        let cases: &[(&str, Value)] = &[
            ("/issued", json!("yesterday")),
            ("/issued", json!("2027-01-05 18:00:00Z")),
            ("/releases", json!([])),
            ("/releases", json!([release("0.2.0"), release("0.3.0")])),
            ("/releases/0/version", json!("0.2")),
            ("/releases/0/version", json!("0.2.0+build")),
            ("/releases/0/version", json!("0.2.0-beta.1")), // channel says stable
            ("/releases/0/channel", json!("beta")),
            ("/releases/0/channel", json!("nightly")),
            ("/releases/0/from", json!(null)),
            ("/releases/0/notes", json!("x".repeat(MAX_NOTES + 1))),
            ("/releases/0/notes", json!("a\u{202e}b")),
            ("/releases/0/notes", json!("a\u{0}b")),
            ("/releases/0/assets/0/name", json!("../x.exe")),
            ("/releases/0/assets/0/name", json!("a:b")),
            ("/releases/0/assets/0/name", json!(".x")),
            ("/releases/0/assets/0/name", json!("")),
            ("/releases/0/assets/0/size", json!(0)),
            ("/releases/0/assets/0/size", json!(-1)),
            ("/releases/0/assets/0/size", json!(MAX_ASSET_SIZE + 1)),
            ("/releases/0/assets/0/sha256", json!("AB".repeat(32))),
            ("/releases/0/assets/0/sha256", json!("ab".repeat(31))),
        ];
        for (at, value) in cases {
            let mut m = manifest(&["0.2.0"]);
            *m.pointer_mut(at).unwrap() = value.clone();
            assert_eq!(parse(&m), Err(Failure::BadManifest), "{at} = {value}");
        }
        let mut m = manifest(&["0.2.0"]);
        m["releases"][0]["assets"] = vec![m["releases"][0]["assets"][0].clone(); MAX_ASSETS + 1].into();
        assert_eq!(parse(&m), Err(Failure::BadManifest));
        assert_eq!(Manifest::parse(&vec![b' '; MAX_BYTES + 1], PREFIX), Err(Failure::TooBig));
    }

    #[test]
    fn an_old_file_is_noticed() {
        let seen = |stable: Option<&str>, beta: Option<&str>| Seen { stable: stable.map(v), beta: beta.map(v) };
        let old = |versions: &[&str], seen: &Seen| parse(&manifest(versions)).unwrap().is_older_than(seen);
        assert!(!old(&["0.1.0"], &Seen::default()));
        assert!(!old(&["0.1.1"], &seen(Some("0.1.1"), None)), "the same again");
        assert!(old(&["0.1.1"], &seen(Some("0.1.2"), None)));
        // each channel counts for itself: the newer beta does not hide the older stable release
        assert!(old(&["0.1.1", "0.3.0-beta.1"], &seen(Some("0.1.2"), Some("0.3.0-beta.1"))));
        assert!(old(&["0.1.2", "0.3.0-beta.1"], &seen(Some("0.1.2"), Some("0.3.0-beta.2"))));
        // a channel that is gone
        assert!(!old(&["0.3.0"], &seen(Some("0.1.2"), Some("0.3.0-beta.2"))));
        assert!(old(&["0.1.2"], &seen(Some("0.1.2"), Some("0.3.0-beta.2"))));
    }

    /// Cheap stand-in for a fuzzer: changed, cut and random files must be answered, never crash, and whatever is accepted
    /// must keep the promises.
    #[test]
    fn damaged_files_never_crash_the_reader() {
        let good = manifest(&["0.1.1", "0.2.0-beta.1"]).to_string().into_bytes();
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        const TOKENS: [&[u8]; 14] =
            [b"{", b"}", b"[", b"]", b"\"", b",", b":", b"null", b"-1", b"1e999", b"99999999999999999999", b"\\u202e", b"\\ud800", b"https://b.example/"];
        let (mut accepted, mut refused) = (0, 0);
        for round in 0..60_000 {
            let mut bytes = good.clone();
            for _ in 0..=random(4) {
                let at = random(bytes.len());
                match random(6) {
                    0 => bytes[at] = random(256) as u8,
                    1 => bytes[at] ^= 1 << random(8),
                    2 => bytes.truncate(at.max(1)),
                    3 => drop(bytes.splice(at..at, TOKENS[random(TOKENS.len())].iter().copied())),
                    4 => {
                        let end = (at + random(40)).min(bytes.len());
                        let piece = bytes[at..end].to_vec();
                        drop(bytes.splice(at..at, piece));
                    }
                    _ => drop(bytes.drain(at..(at + random(20)).min(bytes.len() - 1).max(at))),
                }
            }
            if round % 10 == 0 {
                bytes = (0..random(300)).map(|_| random(256) as u8).collect();
            }
            match Manifest::parse(&bytes, PREFIX) {
                Ok(m) => {
                    accepted += 1;
                    for r in &m.releases {
                        assert!(url::is_under(PREFIX, &r.page) && r.notes.chars().count() <= MAX_NOTES && Channel::of(&r.version) == r.channel);
                        assert!(r.assets.iter().all(|a| !a.name.contains(['/', '\\', ':'])));
                    }
                }
                Err(_) => refused += 1,
            }
        }
        assert!(accepted > 1000 && refused > 1000, "both kinds were tried: {accepted} accepted, {refused} refused");
        for deep in ["[".repeat(60_000), "{\"a\":".repeat(10_000), format!("{{\"format\":1,\"x\":{}", "[".repeat(60_000))] {
            assert_eq!(Manifest::parse(deep.as_bytes(), PREFIX), Err(Failure::BadManifest));
        }
    }
}
