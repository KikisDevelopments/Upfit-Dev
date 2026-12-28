//! Did Windows confirm the code signature of a file, and is the signer Upfit's own signing profile?
//!
//! Compared is the profile number in the signer's certificate, because it stays the same for the life of the profile. The
//! certificate itself, with thumbprint, serial number and public key, is a new one every few days, and the name in it can
//! change.

use std::fs::File;
use std::path::Path;

use crate::Failure;

/// Profile numbers that may sign an update: the one in use, and a place for the next one. **This is the one place for
/// them.** It is an "extended key usage" value of the signer's certificate, which stands in every released file. To change
/// the profile, first release a version signed with the old one that knows both. Never put `1.3.6.1.4.1.311.97.1.0` here:
/// every customer of the signing service has that one.
pub const PROFILES: [Option<&str>; 2] = [Some("1.3.6.1.4.1.311.97.301541392.544469030.746040554.194964031"), None];

/// SHA-256 of the certificate at the top of the chain, "Microsoft Identity Verification Root Certificate Authority 2020".
/// Another authority could write any profile number into its certificates.
#[rustfmt::skip]
pub const ROOT: [u8; 32] = [
    0x53, 0x67, 0xf2, 0x0c, 0x7a, 0xde, 0x0e, 0x2b, 0xca, 0x79, 0x09, 0x15, 0x05, 0x6d, 0x08, 0x6b,
    0x72, 0x0c, 0x33, 0xc1, 0xfa, 0x2a, 0x26, 0x61, 0xac, 0xf7, 0x87, 0xe3, 0x29, 0x2e, 0x12, 0x70,
];

/// Whose signature an installer needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Publisher {
    /// One of these profile numbers, under [`ROOT`].
    Profiles(Vec<String>),
    /// Test installers have no real signature. Not in a program that is given away, see the feature `test-feed`.
    #[cfg(any(test, feature = "test-feed"))]
    NotChecked,
}

impl Publisher {
    /// The one of this build.
    pub fn upfit() -> Self {
        Self::Profiles(PROFILES.iter().flatten().map(|p| (*p).to_owned()).collect())
    }

    /// `file` is the open file at `path`; the signature is read through it.
    pub fn check(&self, file: &File, path: &Path) -> Result<(), Failure> {
        match self {
            Self::Profiles(profiles) => signer(file, path).filter(|s| s.is_one_of(profiles)).map(|_| ()).ok_or(Failure::Publisher),
            #[cfg(any(test, feature = "test-feed"))]
            Self::NotChecked => Ok(()),
        }
    }
}

/// Who signed a file whose signature Windows accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Signer {
    /// The extended key usage values of the certificate.
    usages: Vec<String>,
    /// SHA-256 of the last certificate of the chain.
    root: [u8; 32],
    /// With a time stamp. Without one the signature ends with the certificate, after days.
    stamped: bool,
}

impl Signer {
    fn is_one_of(&self, profiles: &[String]) -> bool {
        self.stamped && self.root == ROOT && self.usages.iter().any(|usage| profiles.contains(usage))
    }
}

/// `None`: no signature, or one Windows does not accept.
#[cfg(not(windows))]
fn signer(_: &File, _: &Path) -> Option<Signer> {
    None
}

#[cfg(windows)]
use win::signer;

#[cfg(windows)]
mod win {
    use std::ffi::{c_void, CStr};
    use std::fs::File;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr::null_mut;

    use sha2::{Digest, Sha256};
    use windows_sys::Win32::Foundation::{CERT_E_REVOCATION_FAILURE, CRYPT_E_NO_REVOCATION_CHECK, CRYPT_E_REVOCATION_OFFLINE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Cryptography::{
        CertGetEnhancedKeyUsage, CERT_CONTEXT, CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG, CERT_TRUST_IS_REVOKED, CTL_USAGE,
    };
    use windows_sys::Win32::Security::WinTrust::{
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, CRYPT_PROVIDER_SGNR, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA,
        WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_DISABLE_MD2_MD4, WTD_REVOCATION_CHECK_CHAIN, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE,
        WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };

    use super::Signer;

    /// What to do after Windows was asked with the question "has it been revoked?".
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Next {
        Accept,
        /// The server that knows about revoked certificates cannot be reached: ask again without that question. Hash and two
        /// signatures still hold.
        WithoutRevocation,
        Refuse,
    }

    pub(super) fn next(answer: i32, known_revoked: bool) -> Next {
        match answer {
            _ if known_revoked => Next::Refuse,
            0 => Next::Accept,
            CERT_E_REVOCATION_FAILURE | CRYPT_E_REVOCATION_OFFLINE | CRYPT_E_NO_REVOCATION_CHECK => Next::WithoutRevocation,
            _ => Next::Refuse,
        }
    }

    pub(super) fn signer(file: &File, path: &Path) -> Option<Signer> {
        let first = Answer::ask(file, path, true);
        match next(first.code, first.known_revoked()) {
            Next::Accept => first.signer(),
            Next::WithoutRevocation => {
                drop(first);
                let second = Answer::ask(file, path, false);
                if second.code == 0 {
                    second.signer()
                } else {
                    None
                }
            }
            Next::Refuse => None,
        }
    }

    /// What Windows says about one file, with the certificates it found. They are freed when this is dropped.
    struct Answer {
        code: i32,
        data: Box<WINTRUST_DATA>,
        // `data` points to these
        _info: Box<WINTRUST_FILE_INFO>,
        _path: Vec<u16>,
    }

    impl Answer {
        fn ask(file: &File, path: &Path, revocation: bool) -> Self {
            let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            let mut info = Box::new(WINTRUST_FILE_INFO {
                cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
                pcwszFilePath: path.as_ptr(),
                hFile: file.as_raw_handle(),
                pgKnownSubject: null_mut(),
            });
            let (question, flag) = if revocation { (WTD_REVOKE_WHOLECHAIN, WTD_REVOCATION_CHECK_CHAIN) } else { (WTD_REVOKE_NONE, WTD_REVOCATION_CHECK_NONE) };
            let mut data = Box::new(WINTRUST_DATA {
                cbStruct: size_of::<WINTRUST_DATA>() as u32,
                dwUIChoice: WTD_UI_NONE,
                fdwRevocationChecks: question,
                dwUnionChoice: WTD_CHOICE_FILE,
                Anonymous: WINTRUST_DATA_0 { pFile: &raw mut *info },
                dwStateAction: WTD_STATEACTION_VERIFY,
                dwProvFlags: flag | WTD_DISABLE_MD2_MD4,
                ..WINTRUST_DATA::default()
            });
            let code = Self::call(&mut data);
            Self { code, data, _info: info, _path: path }
        }

        fn call(data: &mut WINTRUST_DATA) -> i32 {
            let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
            // SAFETY: no window (INVALID_HANDLE_VALUE with WTD_UI_NONE); `data` and what it points to live in `Answer`, and the
            // file stays open for the whole call.
            unsafe { WinVerifyTrust(INVALID_HANDLE_VALUE, &raw mut action, (&raw mut *data).cast::<c_void>()) }
        }

        /// The first signer. Its memory belongs to this answer.
        fn first(&self) -> Option<&CRYPT_PROVIDER_SGNR> {
            // SAFETY: the state is the one the call above left (null is answered with null), and lives until `drop`.
            unsafe {
                let found = WTHelperProvDataFromStateData(self.data.hWVTStateData);
                if found.is_null() {
                    return None;
                }
                WTHelperGetProvSignerFromChain(found, 0, 0, 0).as_ref()
            }
        }

        fn known_revoked(&self) -> bool {
            // SAFETY: null or a chain that belongs to this answer.
            let chain = self.first().and_then(|s| unsafe { s.pChainContext.as_ref() });
            chain.is_some_and(|c| c.TrustStatus.dwErrorStatus & CERT_TRUST_IS_REVOKED != 0)
        }

        fn signer(&self) -> Option<Signer> {
            let s = self.first()?;
            if s.pasCertChain.is_null() || s.csCertChain == 0 {
                return None;
            }
            // SAFETY: Windows gives an array of this length, which lives as long as the answer.
            let chain = unsafe { std::slice::from_raw_parts(s.pasCertChain, s.csCertChain as usize) };
            // SAFETY: null or a certificate that belongs to this answer.
            let certificate = |c: &windows_sys::Win32::Security::WinTrust::CRYPT_PROVIDER_CERT| unsafe { c.pCert.as_ref() };
            let (own, top) = (certificate(chain.first()?)?, certificate(chain.last()?)?);
            // SAFETY: a certificate holds its bytes in the length it says.
            let bytes = unsafe { std::slice::from_raw_parts(top.pbCertEncoded, top.cbCertEncoded as usize) };
            // SAFETY: null, or an array with as many entries as `csCounterSigners` says.
            let stamp = if s.csCounterSigners == 0 { None } else { unsafe { s.pasCounterSigners.as_ref() } };
            Some(Signer { usages: usages(own)?, root: Sha256::digest(bytes).into(), stamped: stamp.is_some_and(|t| t.dwError == 0) })
        }
    }

    impl Drop for Answer {
        fn drop(&mut self) {
            self.data.dwStateAction = WTD_STATEACTION_CLOSE;
            Self::call(&mut self.data);
        }
    }

    /// The extended key usage values, only those written in the certificate itself.
    fn usages(certificate: &CERT_CONTEXT) -> Option<Vec<String>> {
        let mut size = 0;
        // SAFETY: with a null buffer only the size is written.
        if unsafe { CertGetEnhancedKeyUsage(certificate, CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG, null_mut(), &raw mut size) } == 0 {
            return None;
        }
        // u64 for the alignment; at least one structure long
        let mut buffer = vec![0_u64; (size as usize).max(size_of::<CTL_USAGE>()).div_ceil(8)];
        let usage = buffer.as_mut_ptr().cast::<CTL_USAGE>();
        // SAFETY: the buffer has at least `size` bytes.
        if unsafe { CertGetEnhancedKeyUsage(certificate, CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG, usage, &raw mut size) } == 0 {
            return None;
        }
        // SAFETY: the call filled the structure; it points to an array of zero-terminated texts inside `buffer`, or is empty.
        unsafe {
            let CTL_USAGE { cUsageIdentifier: count, rgpszUsageIdentifier: texts } = *usage;
            if count == 0 || texts.is_null() {
                return Some(Vec::new());
            }
            let texts = std::slice::from_raw_parts(texts, count as usize);
            Some(texts.iter().map(|text| CStr::from_ptr((*text).cast()).to_string_lossy().into_owned()).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ours() -> Signer {
        Signer { usages: ["1.3.6.1.5.5.7.3.3", PROFILES[0].unwrap()].map(str::to_owned).to_vec(), root: ROOT, stamped: true }
    }

    fn accepts(signer: &Signer) -> bool {
        let Publisher::Profiles(profiles) = Publisher::upfit() else { panic!() };
        signer.is_one_of(&profiles)
    }

    #[test]
    fn profile_root_and_time_stamp_are_all_needed() {
        assert!(accepts(&ours()));
        let general = vec!["1.3.6.1.5.5.7.3.3".to_owned(), "1.3.6.1.4.1.311.97.1.0".to_owned()];
        assert!(!accepts(&Signer { usages: general, ..ours() }), "another customer of the same service");
        assert!(!accepts(&Signer { usages: vec![format!("{}1", PROFILES[0].unwrap())], ..ours() }), "a number that only begins the same");
        assert!(!accepts(&Signer { usages: vec![], ..ours() }));
        assert!(!accepts(&Signer { root: [0; 32], ..ours() }));
        assert!(!accepts(&Signer { stamped: false, ..ours() }));
        assert!(!ours().is_one_of(&[]));
    }

    #[test]
    fn the_profiles_are_our_own_numbers() {
        for profile in PROFILES.iter().flatten() {
            let own = profile.strip_prefix("1.3.6.1.4.1.311.97.").unwrap();
            assert!(own.split('.').count() == 4 && own.split('.').all(|n| n.parse::<u32>().is_ok()), "{profile}");
        }
    }
}

/// With real files, read only. What is not on this PC is left out, and the test says so.
#[cfg(all(test, windows))]
mod files {
    use std::path::PathBuf;

    use super::win::{next, Next};
    use super::*;
    use crate::system;
    use crate::test_server::{folder, released_setup};

    fn check(path: &Path, publisher: &Publisher) -> Result<(), Failure> {
        let (file, real) = system::lock(path)?;
        publisher.check(&file, &real)
    }

    fn who(path: &Path) -> Option<Signer> {
        // files of Windows have several names, which `lock` refuses
        signer(&File::open(path).unwrap(), path)
    }

    #[test]
    fn the_released_installer_is_ours() {
        let Some(setup) = released_setup() else { return };
        assert_eq!(check(&setup, &Publisher::upfit()), Ok(()));
        let found = who(&setup).unwrap();
        assert!(found.stamped && found.root == ROOT && found.usages.iter().any(|u| u == PROFILES[0].unwrap()), "{found:?}");
        // the same good signature, when somebody else is expected
        let other = Publisher::Profiles(vec!["1.3.6.1.4.1.311.97.1.2.3.4".into()]);
        assert_eq!(check(&setup, &other), Err(Failure::Publisher));
    }

    #[test]
    fn the_released_installer_with_one_byte_changed_is_not() {
        let Some(setup) = released_setup() else { return };
        let mut bytes = std::fs::read(setup).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        let path = folder().join("changed.exe");
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(check(&path, &Publisher::upfit()), Err(Failure::Publisher));
        assert_eq!(who(&path), None);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn unsigned_files_are_refused() {
        // this test program itself, and something that is no program
        let copy = folder().join("unsigned.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &copy).unwrap();
        let text = folder().join("text.exe");
        std::fs::write(&text, "not a program").unwrap();
        for path in [copy, text] {
            assert_eq!(check(&path, &Publisher::upfit()), Err(Failure::Publisher), "{path:?}");
            assert_eq!(who(&path), None);
            std::fs::remove_file(path).unwrap();
        }
    }

    /// Windows accepts the signature, and it is still refused.
    #[test]
    fn a_file_signed_by_somebody_else_is_refused() {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let mut tried = 0;
        for name in ["ntdll.dll", "kernel32.dll", "crypt32.dll", "wintrust.dll"] {
            let path = system.join(name);
            let Some(signer) = who(&path) else { continue };
            tried += 1;
            assert!(!signer.usages.is_empty(), "{name}");
            assert_eq!(Publisher::upfit().check(&File::open(&path).unwrap(), &path), Err(Failure::Publisher), "{name}");
        }
        assert!(tried > 0, "no file of Windows with a signature inside was found");
    }

    #[test]
    fn a_revoked_certificate_is_refused_and_a_server_out_of_reach_is_not_fatal() {
        use windows_sys::Win32::Foundation::{
            CERT_E_EXPIRED, CERT_E_REVOCATION_FAILURE, CERT_E_REVOKED, CERT_E_UNTRUSTEDROOT, CRYPT_E_REVOCATION_OFFLINE, CRYPT_E_REVOKED, TRUST_E_BAD_DIGEST,
            TRUST_E_NOSIGNATURE,
        };
        assert_eq!(next(0, false), Next::Accept);
        for offline in [CERT_E_REVOCATION_FAILURE, CRYPT_E_REVOCATION_OFFLINE] {
            assert_eq!(next(offline, false), Next::WithoutRevocation);
            assert_eq!(next(offline, true), Next::Refuse, "one certificate is known to be revoked, about another nobody answers");
        }
        for bad in [CERT_E_REVOKED, CRYPT_E_REVOKED, CERT_E_UNTRUSTEDROOT, CERT_E_EXPIRED, TRUST_E_BAD_DIGEST, TRUST_E_NOSIGNATURE, 1, -1] {
            assert_eq!(next(bad, false), Next::Refuse, "{bad:x}");
        }
    }
}
