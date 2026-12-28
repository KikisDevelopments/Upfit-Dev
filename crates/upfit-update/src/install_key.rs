//! The install key: the second signature without which Upfit installs nothing by itself.
//!
//! The release key signs the manifest on GitHub, so whoever takes over the GitHub account could sign any program. The
//! install key never goes there: its secret half stays with the owner, who approves a published release by signing **the
//! same bytes of the manifest** once more. They hold version, file name, size and SHA-256 of the installer, so an approval
//! is for these files only and ends with the next manifest. It is a file of its own, [`INSTALL_SIGNATURE`], beside the
//! manifest; versions of Upfit that do not know it never ask for it.

use crate::PublicKey;

/// Name of the approval under `Feed::base`: 128 hex digits.
pub const INSTALL_SIGNATURE: &str = "upfit-update.json.install.sig";

/// **PLACEHOLDER, NOT A REAL KEY.** Everybody can work out its secret half (32 times the byte 9, the tests sign with it).
/// [`usable`] leaves it out, so a program with only this key installs nothing by itself.
#[rustfmt::skip]
pub const PLACEHOLDER_INSTALL_KEY: PublicKey = [
    0xfd, 0x17, 0x24, 0x38, 0x5a, 0xa0, 0xc7, 0x5b, 0x64, 0xfb, 0x78, 0xcd, 0x60, 0x2f, 0xa1, 0xd9,
    0x91, 0xfd, 0xeb, 0xf7, 0x6b, 0x13, 0xc5, 0x8e, 0xd7, 0x02, 0xea, 0xc8, 0x35, 0xe9, 0xf6, 0x18,
];

/// Public halves of the install keys: the one in use and a spare one. **This is the one place to put the real ones**, made
/// with `update_manifest new-key`: replace the placeholder by `Some([0x.., ...])`. They must not be release keys.
pub const INSTALL_KEYS: [Option<PublicKey>; 2] = [Some(PLACEHOLDER_INSTALL_KEY), None];

/// The keys that may approve: not the placeholder, and none that also signs manifests, because one stolen key would then
/// open both locks.
pub(crate) fn usable(install: &[Option<PublicKey>], release: &[PublicKey]) -> Vec<PublicKey> {
    install.iter().flatten().filter(|key| **key != PLACEHOLDER_INSTALL_KEY && !release.contains(key)).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{public, INSTALL_KEY};

    /// Whoever puts the real key in changes this test in the same commit.
    #[test]
    fn this_build_has_only_the_placeholder_and_installs_nothing() {
        assert_eq!(PLACEHOLDER_INSTALL_KEY, public(INSTALL_KEY));
        assert_eq!(INSTALL_KEYS, [Some(PLACEHOLDER_INSTALL_KEY), None]);
        assert!(!crate::source().unwrap().can_install());
    }

    #[test]
    fn a_key_that_signs_manifests_or_is_the_placeholder_approves_nothing() {
        let keys = [Some(PLACEHOLDER_INSTALL_KEY), Some([1; 32]), None, Some([2; 32])];
        assert_eq!(usable(&keys, &[[1; 32]]), [[2; 32]]);
    }
}
