//! Tells the user that a newer Upfit exists. Nothing is downloaded or installed.
//!
//! Two small files are fetched over HTTPS from one fixed address: a manifest and its Ed25519 signature. The signature is
//! checked with a key that is built into the program before anything in the manifest is looked at.
//!
//! **What it promises**
//!
//! - With [`FEED`] or [`RELEASE_KEYS`] not set, [`source`] is `None`, and a [`Checker`] without a source never reads a
//!   file, starts a thread or opens a connection.
//! - What is sent: two GET requests with the user agent `Upfit/<version>`. No cookies, no id, nothing about the PC or the
//!   user's files. As with every request, the server sees the IP address.
//! - By itself at most one check per start and per 24 hours, and no second try. The time is noted before the request, so a
//!   failure does not lead to more requests.
//! - Nothing waits for the network: a check runs on a thread of its own and has a time limit.
//! - Only the page of a release under [`Feed::page_prefix`] can be opened, whatever the manifest says.

mod check;
mod checker;
#[cfg(any(test, not(windows)))]
mod curl;
#[cfg(feature = "self-install")]
pub mod download;
mod failure;
mod fetch;
mod manifest;
mod settings;
mod signature;
#[cfg(test)]
mod test_server;
mod url;
#[cfg(windows)]
mod winhttp;

pub use checker::{Checker, Moment};
pub use failure::Failure;
pub use manifest::{Asset, Channel, Manifest, Release, MAX_NOTES};
pub use semver::Version;
pub use settings::LastCheck;
pub use signature::{verify, PublicKey};

/// Name of the manifest under [`Feed::base`].
pub const MANIFEST: &str = "upfit-update.json";
/// Name of its signature: 128 hex digits.
pub const SIGNATURE: &str = "upfit-update.json.sig";

/// Where updates are announced. **This is the one place for the address.** `None`: Upfit has no update check.
///
/// Example, for GitHub releases. The files live in a release of their own with the tag `update-feed`, because GitHub's
/// `latest/download` leaves pre-releases out, so a beta would never be announced there:
///
/// ```text
/// Some(Feed {
///     base: "https://github.com/OWNER/REPO/releases/download/update-feed/",
///     page_prefix: "https://github.com/OWNER/REPO/releases/",
///     redirect_hosts: &["githubusercontent.com"],
/// })
/// ```
pub const FEED: Option<Feed> = None;

/// Public halves of the release key: the one in use, and room for the next one while keys are changed.
/// `None` until the key has been made. `update_manifest new-key` (an example of this crate) prints the line to put here.
pub const RELEASE_KEYS: [Option<PublicKey>; 2] = [None, None];

/// The fixed addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feed {
    /// Folder of the two files, `https://.../`.
    pub base: &'static str,
    /// What the address of every release page starts with, `https://.../`. Also the page that opens when there is no other.
    pub page_prefix: &'static str,
    /// Hosts a redirect may lead to, besides the one of `base`. `example.com` includes `files.example.com`.
    pub redirect_hosts: &'static [&'static str],
}

/// A feed with at least one key.
#[derive(Clone, Debug)]
pub struct Source {
    pub(crate) base: url::Url,
    pub(crate) page_prefix: String,
    /// Folder of the files of a release: `<this>v<version>/<name>`.
    #[cfg(feature = "self-install")]
    pub(crate) download_base: String,
    pub(crate) redirect_hosts: Vec<String>,
    pub(crate) keys: Vec<PublicKey>,
    /// http to 127.0.0.1 is allowed. Always false outside tests.
    pub(crate) loopback: bool,
}

impl Source {
    /// `None` when something is missing or an address is not a plain `https://.../`.
    pub fn new(feed: Option<Feed>, keys: &[Option<PublicKey>]) -> Option<Self> {
        let feed = feed?;
        Self::build(feed.base, feed.page_prefix, feed.redirect_hosts, keys.iter().flatten().copied().collect(), false)
    }

    fn build(base: &str, page_prefix: &str, redirect_hosts: &[&str], keys: Vec<PublicKey>, loopback: bool) -> Option<Self> {
        let folder = |text: &str, loopback| url::Url::parse(text, loopback).filter(|u| u.path.ends_with('/'));
        let base = folder(base, loopback)?;
        folder(page_prefix, false)?;
        if keys.is_empty() {
            return None;
        }
        Some(Self {
            base,
            page_prefix: page_prefix.to_owned(),
            #[cfg(feature = "self-install")]
            download_base: format!("{page_prefix}download/"),
            redirect_hosts: redirect_hosts.iter().map(|h| h.to_ascii_lowercase()).collect(),
            keys,
            loopback,
        })
    }

    /// The host Upfit contacts, for the texts.
    pub fn host(&self) -> &str {
        &self.base.host
    }

    pub fn page_prefix(&self) -> &str {
        &self.page_prefix
    }
}

/// The feed of this build. `None`: there is no update check, and nothing of it may be shown.
pub fn source() -> Option<Source> {
    #[cfg(feature = "test-feed")]
    if let Some(source) = test_source() {
        return Some(source);
    }
    Source::new(FEED, &RELEASE_KEYS)
}

/// Only in builds for the scripted tests, see the feature `test-feed`.
#[cfg(feature = "test-feed")]
fn test_source() -> Option<Source> {
    let base = std::env::var("UPFIT_TEST_FEED").ok()?;
    let key = signature::from_hex::<32>(&std::env::var("UPFIT_TEST_FEED_KEY").ok()?)?;
    Source::build(&base, "https://updates.example/releases/", &[], vec![key], true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: Feed = Feed { base: "https://a.example/feed/", page_prefix: "https://a.example/releases/", redirect_hosts: &[] };

    /// The state of this build. Whoever sets the two constants changes this test in the same commit.
    #[test]
    fn this_build_has_no_feed() {
        assert_eq!(super::FEED, None);
        assert_eq!(RELEASE_KEYS, [None, None]);
        assert!(source().is_none());
    }

    #[test]
    fn a_source_needs_an_address_and_a_key() {
        assert!(Source::new(None, &[Some([1; 32])]).is_none());
        assert!(Source::new(Some(FEED), &[None, None]).is_none());
        assert_eq!(Source::new(Some(FEED), &[None, Some([1; 32])]).unwrap().host(), "a.example");
    }

    #[test]
    fn the_fixed_addresses_must_be_https_folders() {
        for bad in ["http://a.example/feed/", "http://127.0.0.1:80/feed/", "https://a.example/feed", "a.example/feed/", ""] {
            assert!(Source::new(Some(Feed { base: bad, ..FEED }), &[Some([1; 32])]).is_none(), "{bad}");
            assert!(Source::new(Some(Feed { page_prefix: bad, ..FEED }), &[Some([1; 32])]).is_none(), "{bad}");
        }
    }
}
