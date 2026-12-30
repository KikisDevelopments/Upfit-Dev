//! The install key: the second signature without which Upfit installs nothing by itself.
//!
//! The release key signs the manifest when a release is built. The install key approves the release after it was published,
//! by signing **the same bytes of the manifest** once more, in a job of its own (`.github/workflows/update-feed.yml`) or on
//! the owner's PC. Both keys are secrets on GitHub, so whoever takes over the GitHub account can use both. The
//! bytes hold version, file name, size and SHA-256 of the installer, so an approval is for these files only and ends with
//! the next manifest. It is a file of its own, [`INSTALL_SIGNATURE`], beside the manifest; versions of Upfit that do not
//! know it never ask for it.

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

/// Public halves of the install keys: the one in use, and a spare one in case the first is lost or has to be replaced. Made
/// with `update_manifest new-key`; the secret half of the spare one is only with the owner. They must not be release keys.
#[rustfmt::skip]
pub const INSTALL_KEYS: [Option<PublicKey>; 2] = [
    Some([
        0xde, 0xe8, 0xf1, 0x0e, 0xd6, 0x97, 0x40, 0x6b, 0x21, 0xe2, 0xa7, 0xfc, 0x6e, 0xbd, 0x33, 0x56,
        0xfa, 0x29, 0x90, 0x45, 0x5e, 0xc5, 0x7c, 0xa4, 0xd7, 0x54, 0x00, 0x71, 0x98, 0x70, 0x02, 0xc8,
    ]),
    Some([
        0x07, 0x0b, 0xb0, 0xad, 0x55, 0x76, 0xcf, 0x8a, 0x8e, 0x22, 0x2b, 0xac, 0x31, 0xc8, 0x8a, 0x64,
        0xce, 0x21, 0x84, 0x56, 0x84, 0x0c, 0x8b, 0x15, 0xe4, 0x4e, 0xf1, 0xce, 0xbd, 0xef, 0x80, 0x2c,
    ]),
];

/// The keys that may approve: not the placeholder, and none that also signs manifests, because one stolen key would then
/// open both locks.
pub(crate) fn usable(install: &[Option<PublicKey>], release: &[PublicKey]) -> Vec<PublicKey> {
    install.iter().flatten().filter(|key| **key != PLACEHOLDER_INSTALL_KEY && !release.contains(key)).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{public, INSTALL_KEY};

    /// The state of this build. Whoever changes a key changes this test in the same commit.
    #[test]
    fn this_build_has_two_install_keys_that_sign_nothing_else() {
        let hex = |key: Option<PublicKey>| key.unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(INSTALL_KEYS[0]), "dee8f10ed697406b21e2a7fc6ebd3356fa2990455ec57ca4d7540071987002c8");
        assert_eq!(hex(INSTALL_KEYS[1]), "070bb0ad5576cf8a8e222bac31c88a64ce218456840c8b15e44ef1cebdef802c");
        for key in INSTALL_KEYS.iter().flatten() {
            assert!(ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|key| !key.is_weak()), "not a usable key");
            assert!(*key != PLACEHOLDER_INSTALL_KEY && !crate::RELEASE_KEYS.contains(&Some(*key)));
        }
        let source = crate::source().unwrap();
        assert_eq!(source.install.keys, [INSTALL_KEYS[0].unwrap(), INSTALL_KEYS[1].unwrap()], "both are used");
        assert_eq!(source.can_install(), cfg!(windows));
    }

    /// The tests sign with it, so everybody can.
    #[test]
    fn the_placeholder_is_the_key_of_the_tests() {
        assert_eq!(PLACEHOLDER_INSTALL_KEY, public(INSTALL_KEY));
    }

    #[test]
    fn a_key_that_signs_manifests_or_is_the_placeholder_approves_nothing() {
        let keys = [Some(PLACEHOLDER_INSTALL_KEY), Some([1; 32]), None, Some([2; 32])];
        assert_eq!(usable(&keys, &[[1; 32]]), [[2; 32]]);
    }
}
