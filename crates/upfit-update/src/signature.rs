//! The detached signature: Ed25519 over the exact bytes of the manifest file, written as 128 hex digits.

use ed25519_dalek::{Signature, VerifyingKey};

use crate::Failure;

/// 32 bytes, as `update_manifest new-key` prints them.
pub type PublicKey = [u8; 32];

/// Is `bytes` signed by one of the keys?
pub fn verify(bytes: &[u8], signature: &[u8], keys: &[PublicKey]) -> Result<(), Failure> {
    let signature = std::str::from_utf8(signature).ok().and_then(|text| from_hex::<64>(text.trim_ascii_end())).ok_or(Failure::BadSignature)?;
    let signature = Signature::from_bytes(&signature);
    // strict: refuses weak keys and signatures that could be written in a second way
    let good = keys.iter().filter_map(|key| VerifyingKey::from_bytes(key).ok()).any(|key| key.verify_strict(bytes, &signature).is_ok());
    if good {
        Ok(())
    } else {
        Err(Failure::BadSignature)
    }
}

/// Exactly `N` bytes as lower case hex digits.
pub(crate) fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    if text.len() != 2 * N {
        return None;
    }
    let mut out = [0; N];
    for (to, pair) in out.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *to = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn key(n: u8) -> (SigningKey, PublicKey) {
        let key = SigningKey::from_bytes(&[n; 32]);
        let public = key.verifying_key().to_bytes();
        (key, public)
    }

    /// RFC 8032, section 7.1, test 2.
    #[test]
    fn agrees_with_the_published_example() {
        let public = from_hex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c").unwrap();
        let signature =
            concat!("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da", "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00");
        assert_eq!(verify(&[0x72], signature.as_bytes(), &[public]), Ok(()));
        assert_eq!(verify(&[0x73], signature.as_bytes(), &[public]), Err(Failure::BadSignature));
    }

    #[test]
    fn either_key_will_do_and_no_other() {
        let ((a, pa), (b, pb), (c, _)) = (key(1), key(2), key(3));
        let sign = |k: &SigningKey| hex(&k.sign(b"text").to_bytes()).into_bytes();
        assert_eq!(verify(b"text", &sign(&a), &[pa, pb]), Ok(()));
        assert_eq!(verify(b"text", &sign(&b), &[pa, pb]), Ok(()));
        assert_eq!(verify(b"text", &sign(&c), &[pa, pb]), Err(Failure::BadSignature));
        assert_eq!(verify(b"text", &sign(&a), &[]), Err(Failure::BadSignature));
    }

    #[test]
    fn one_changed_byte_is_enough() {
        let (k, public) = key(1);
        let good = hex(&k.sign(b"some text").to_bytes());
        assert_eq!(verify(b"some text", format!("{good}\r\n").as_bytes(), &[public]), Ok(()), "a line end after it is fine");
        assert_eq!(verify(b"some text\n", good.as_bytes(), &[public]), Err(Failure::BadSignature));
        for i in 0..good.len() {
            let mut bad = good.clone().into_bytes();
            bad[i] = if bad[i] == b'0' { b'1' } else { b'0' };
            assert_eq!(verify(b"some text", &bad, &[public]), Err(Failure::BadSignature), "digit {i}");
        }
        for bad in ["", "00", &good[1..], &good.to_uppercase(), &format!(" {good}"), &format!("{good}00")] {
            assert_eq!(verify(b"some text", bad.as_bytes(), &[public]), Err(Failure::BadSignature), "{bad}");
        }
        assert_eq!(verify(b"some text", &[0xff; 128], &[public]), Err(Failure::BadSignature));
    }

    /// The identity point as key accepts such a signature for every text, unless the check is the strict one.
    #[test]
    fn a_weak_key_verifies_nothing() {
        let mut weak = [0; 32];
        weak[0] = 1;
        let mut signature = [0; 64];
        signature[0] = 1;
        assert_eq!(verify(b"anything", hex(&signature).as_bytes(), &[weak]), Err(Failure::BadSignature));
    }
}
