//! Tells the user that a newer Upfit exists. Without the feature `self-install` nothing is downloaded or installed.
//!
//! Two small files are fetched over HTTPS from one fixed address: a manifest and its Ed25519 signature. The signature is
//! checked with a key that is built into the program before anything in the manifest is looked at.
//!
//! **What it promises**
//!
//! - With [`FEED`] or [`RELEASE_KEYS`] not set, [`source`] is `None`, and a [`Checker`] without a source never reads a
//!   file, starts a thread or opens a connection.
//! - What is sent: one GET request per file, and one more where the server redirects it, with the user agent
//!   `Upfit/<version>`. No cookies, no id, nothing about the PC or the user's files. As with every request, the server
//!   sees the IP address.
//! - By itself at most one check per start and per 24 hours, and no second try. The time is noted before the request, so a
//!   failure does not lead to more requests.
//! - Nothing waits for the network: a check runs on a thread of its own and has a time limit.
//! - Only the page of a release under [`Feed::page_prefix`] can be opened, whatever the manifest says.
//!
//! **With `self-install`** there is also an `Updater`. When the user says so, it gets the installer of the announced
//! release, checks it and holds it ready; `HandOver` starts it when the user says so again. What has to be true, in this
//! order: this is the copy the installer made, the user has not switched it off, and Upfit does not run as administrator;
//! the version is newer; the manifest is signed by a release key; the install key has signed the same manifest; size and
//! SHA-256 are those of the manifest; Windows accepts the code signature; the signer is Upfit's signing profile. Anything
//! else deletes the file. Only where the first three are true is a third small file asked for, the approval.

#[cfg(any(test, feature = "self-install"))]
mod backup;
#[cfg(any(test, feature = "approve"))]
pub mod approve;
mod check;
mod checker;
#[cfg(any(test, not(windows)))]
mod curl;
#[cfg(any(test, feature = "self-install"))]
mod download;
mod failure;
mod fetch;
#[cfg(any(test, feature = "self-install"))]
mod hand_over;
#[cfg(any(test, feature = "self-install"))]
mod install_key;
#[cfg(any(test, feature = "self-install"))]
mod installed;
#[cfg(any(test, feature = "self-install"))]
mod installer;
mod manifest;
mod name;
#[cfg(any(test, feature = "self-install"))]
mod publisher;
mod settings;
mod signature;
#[cfg(any(test, feature = "self-install"))]
mod system;
#[cfg(test)]
mod test_server;
#[cfg(any(test, feature = "self-install"))]
mod updater;
mod url;
#[cfg(windows)]
mod winhttp;

#[cfg(any(test, feature = "self-install"))]
pub use backup::{backup_settings, SettingsFiles};
pub use checker::{Checker, Moment};
pub use failure::Failure;
#[cfg(any(test, feature = "self-install"))]
pub use hand_over::{arrive, Arrival, HandOver, Left, Next, Wait, AFTER_UPDATE};
#[cfg(any(test, feature = "self-install"))]
pub use install_key::{INSTALL_KEYS, INSTALL_SIGNATURE, PLACEHOLDER_INSTALL_KEY};
#[cfg(any(test, feature = "self-install"))]
pub use installed::{installed_copy, others_running, say_that_upfit_runs, standing};
#[cfg(any(test, feature = "self-install"))]
pub use installer::{Installer, Show};
pub use manifest::{Asset, Channel, Manifest, Release, MAX_NOTES};
pub use name::friendly;
#[cfg(any(test, feature = "self-install"))]
pub use publisher::{PROFILES, ROOT};
pub use semver::Version;
pub use settings::LastCheck;
pub use signature::{verify, PublicKey};
#[cfg(any(test, feature = "self-install"))]
pub use updater::{clean_updates, Progress, State, Updater};

/// Name of the manifest under [`Feed::base`].
pub const MANIFEST: &str = "upfit-update.json";
/// Name of its signature: 128 hex digits.
pub const SIGNATURE: &str = "upfit-update.json.sig";

/// Where updates are announced. **This is the one place for the address.** `None`: Upfit has no update check.
///
/// The files live in a release of their own with the tag `update-feed`, because GitHub's `latest/download` leaves
/// pre-releases out, so a beta would never be announced there. GitHub answers a download with a redirect to
/// `release-assets.githubusercontent.com` (seen 2026-12), earlier to `objects.githubusercontent.com`. Until that release
/// exists the address answers 404: nothing is shown at start, and the button says so.
pub const FEED: Option<Feed> = Some(Feed {
    base: "https://github.com/KikisDevelopments/Upfit-Dev/releases/download/update-feed/",
    page_prefix: "https://github.com/KikisDevelopments/Upfit-Dev/releases/",
    redirect_hosts: &["githubusercontent.com"],
});

/// Public halves of the release keys: the one in use, and a spare one in case the first is lost or has to be replaced.
/// `update_manifest new-key` (an example of this crate) makes a key and prints the line to put here.
#[rustfmt::skip]
pub const RELEASE_KEYS: [Option<PublicKey>; 2] = [
    Some([
        0x1f, 0x36, 0x4d, 0x00, 0x4f, 0xde, 0x3e, 0xd5, 0x5a, 0x40, 0xc4, 0x5d, 0x8e, 0xa7, 0x66, 0xd8,
        0x26, 0xd6, 0x85, 0xf3, 0xd5, 0x6b, 0xd5, 0x03, 0xdf, 0x7b, 0x94, 0xaa, 0x9d, 0x41, 0xdd, 0xdf,
    ]),
    Some([
        0xf6, 0xf3, 0xd9, 0x41, 0xf6, 0x70, 0x27, 0xbd, 0xd4, 0x40, 0x2e, 0xf0, 0xa7, 0x67, 0x52, 0x57,
        0x56, 0xc1, 0xa4, 0x10, 0x1b, 0x5f, 0x99, 0xcd, 0x87, 0x66, 0xc3, 0x5c, 0x34, 0x8a, 0x7c, 0xf0,
    ]),
];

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
    pub(crate) redirect_hosts: Vec<String>,
    pub(crate) keys: Vec<PublicKey>,
    /// http to 127.0.0.1 is allowed. Always false outside tests.
    pub(crate) loopback: bool,
    #[cfg(any(test, feature = "self-install"))]
    pub(crate) install: Install,
}

/// What an update needs besides the check.
#[cfg(any(test, feature = "self-install"))]
#[derive(Clone, Debug)]
pub(crate) struct Install {
    /// Folder of the files of a release: `<this>v<version>/<name>`.
    pub downloads: String,
    /// Without one nothing can be installed.
    pub keys: Vec<PublicKey>,
    pub publisher: publisher::Publisher,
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
            redirect_hosts: redirect_hosts.iter().map(|h| h.to_ascii_lowercase()).collect(),
            #[cfg(any(test, feature = "self-install"))]
            install: Install {
                downloads: format!("{page_prefix}download/"),
                keys: install_key::usable(&INSTALL_KEYS, &keys),
                publisher: publisher::Publisher::upfit(),
            },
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

    /// Is an install key built in that may be used? `false`: only the notice and the download page.
    #[cfg(any(test, feature = "self-install"))]
    pub fn can_install(&self) -> bool {
        cfg!(windows) && !self.install.keys.is_empty()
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
    let source = Source::build(&base, "https://updates.example/releases/", &[], vec![key], true)?;
    #[cfg(feature = "self-install")]
    let source = Source { install: test_install(source.install, &source.keys), ..source };
    Some(source)
}

/// `UPFIT_TEST_FEED_DOWNLOADS`: `http://127.0.0.1:<port>/<folder>/`. `UPFIT_TEST_FEED_INSTALL_KEY`: a public half.
/// `UPFIT_TEST_FEED_PUBLISHER`: a profile number, or `unchecked`, because test installers have no real signature. What is
/// not set stays as in every program.
#[cfg(all(feature = "test-feed", feature = "self-install"))]
fn test_install(mut install: Install, release: &[PublicKey]) -> Install {
    if let Ok(downloads) = std::env::var("UPFIT_TEST_FEED_DOWNLOADS") {
        install.downloads = downloads;
    }
    if let Some(key) = std::env::var("UPFIT_TEST_FEED_INSTALL_KEY").ok().and_then(|text| signature::from_hex::<32>(&text)) {
        // through the same filter as the built-in ones
        install.keys = install_key::usable(&[Some(key)], release);
    }
    if let Ok(publisher) = std::env::var("UPFIT_TEST_FEED_PUBLISHER") {
        install.publisher = if publisher == "unchecked" { publisher::Publisher::NotChecked } else { publisher::Publisher::Profiles(vec![publisher]) };
    }
    install
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: Feed = Feed { base: "https://a.example/feed/", page_prefix: "https://a.example/releases/", redirect_hosts: &[] };

    /// The state of this build. Whoever changes the two constants changes this test in the same commit.
    #[test]
    fn this_build_has_a_feed_and_two_keys() {
        let hex = |key: Option<PublicKey>| key.unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(RELEASE_KEYS[0]), "1f364d004fde3ed55a40c45d8ea766d826d685f3d56bd503df7b94aa9d41dddf");
        assert_eq!(hex(RELEASE_KEYS[1]), "f6f3d941f67027bdd4402ef0a767525756c1a4101b5f99cd8766c35c348a7cf0");
        for key in RELEASE_KEYS.iter().flatten() {
            assert!(ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|key| !key.is_weak()), "not a usable key");
        }
        let source = Source::new(super::FEED, &RELEASE_KEYS).unwrap();
        assert!(source.base.https && !source.loopback && source.keys.len() == 2);
        assert_eq!(source.host(), "github.com");
        assert_eq!(source.base.file(MANIFEST).path, "/KikisDevelopments/Upfit-Dev/releases/download/update-feed/upfit-update.json");
        assert_eq!(source.page_prefix(), "https://github.com/KikisDevelopments/Upfit-Dev/releases/");
        assert_eq!(super::source().unwrap().host(), "github.com");
    }

    /// Both hosts GitHub has used for the files of a release, and nobody else's.
    #[test]
    fn the_feed_follows_githubs_redirects() {
        let source = Source::new(super::FEED, &RELEASE_KEYS).unwrap();
        let to = |host: &str| source.base.redirect(&format!("https://{host}/a?b=c"), &source.redirect_hosts, source.loopback);
        for good in ["release-assets.githubusercontent.com", "objects.githubusercontent.com"] {
            assert!(to(good).is_ok(), "{good}");
        }
        for bad in ["evilgithubusercontent.com", "githubusercontent.com.evil.example", "example.com"] {
            assert_eq!(to(bad), Err(Failure::Redirect), "{bad}");
        }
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
