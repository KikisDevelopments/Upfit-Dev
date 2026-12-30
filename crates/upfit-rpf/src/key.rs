//! The AES key, found at run time in the user's own game program.
//!
//! Nothing here holds a key. The program carries only a fingerprint (SHA-1) that recognises the key when it is seen. The key
//! stays in memory: it is never written, logged or shown, and is wiped when its last user is dropped.

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use aes::cipher::{BlockCipherDecrypt, KeyInit};
use upfit_limits::{check_count, vec_with_capacity, MIB};
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, Result};

const KEY: usize = 32;
/// Largest program that is searched. The game's is about 50 MB.
const MAX_EXE: usize = 512 * MIB as usize;

/// SHA-1 of the AES key: a hash, not a key. Published in CodeWalker, `CodeWalker.Core/GameFiles/Utils/GTAKeys.cs`,
/// `GTA5KeyHashes.PC_AES_KEY_HASH`, commit 485d56bec00262ed7fa472261cce7bbc6202b96e.
const FINGERPRINT: Sha1 = [0xA079_6128, 0xA775_720A, 0xC204_D981, 0x9F68_C172, 0xE395_2C6D];

type Sha1 = [u32; 5];

/// Wiped on drop. In a box, so that moving it leaves no copies behind.
struct Secret(Box<[u8; KEY]>);

impl Secret {
    fn copy_of(bytes: &[u8]) -> Secret {
        let mut s = Secret(Box::new([0; KEY]));
        s.0.copy_from_slice(bytes);
        s
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
        #[cfg(test)]
        DROPPED.with(|d| d.borrow_mut().push(*self.0));
    }
}

#[cfg(test)]
thread_local! {
    /// What the keys dropped on this thread held at the very end.
    pub static DROPPED: std::cell::RefCell<Vec<[u8; KEY]>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The key for AES-encrypted archives. Clones share one copy.
#[derive(Clone)]
pub struct KeySource(Arc<Secret>);

/// Says nothing about the key.
impl fmt::Debug for KeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeySource")
    }
}

impl KeySource {
    /// Search the user's `GTA5.exe`, which is only read. [`Error::KeyNotFound`] when this file does not hold the key.
    pub fn from_game_exe(path: impl AsRef<Path>) -> Result<KeySource> {
        let mut file = File::open(path)?;
        let len = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
        check_count("bytes in the game program", len, MAX_EXE)?;
        // allocated once at full size: growing would leave copies behind
        let mut exe = Zeroizing::new(vec_with_capacity("game program", len)?);
        exe.resize(len, 0);
        file.read_exact(&mut exe)?;
        #[cfg(feature = "test-key")]
        if let Some(key) = test_key(&exe) {
            return Ok(key);
        }
        find(&exe, &FINGERPRINT).ok_or(Error::KeyNotFound)
    }

    /// Only in the tests of this crate and in builds for the scripted tests, see the feature `test-key`.
    #[cfg(any(test, feature = "test-key"))]
    pub fn from_test_key(key: [u8; KEY]) -> KeySource {
        KeySource(Arc::new(Secret::copy_of(&key)))
    }

    /// AES-256, each block on its own. Bytes after the last whole block are not encrypted.
    pub(crate) fn decrypt(&self, data: &mut [u8]) {
        let cipher = aes::Aes256Dec::new((&*self.0 .0).into());
        cipher.decrypt_blocks(aes::Block::cast_slice_from_core_mut(data.as_chunks_mut().0));
    }
}

/// The program of a scripted test is a small file that holds a made-up key behind this text (`examples/test_pack.rs`).
/// Only in builds with the feature `test-key`; check_exe.py looks for the text.
#[cfg(feature = "test-key")]
pub const TEST_PROGRAM: &[u8] = b"UPFIT_TEST_RPF_KEY:";

#[cfg(feature = "test-key")]
fn test_key(exe: &[u8]) -> Option<KeySource> {
    // black_box: else the compiler takes the text apart, and check_exe.py does not find it in the program
    let key = exe.strip_prefix(std::hint::black_box(TEST_PROGRAM))?.first_chunk::<KEY>()?;
    Some(KeySource::from_test_key(*key))
}

/// The 32 bytes with this fingerprint, at any position.
fn find(bytes: &[u8], fingerprint: &Sha1) -> Option<KeySource> {
    let windows = bytes.len().checked_sub(KEY)? + 1;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let part = windows.div_ceil(threads);
    let done = AtomicBool::new(false);
    let search = |first: usize| {
        let mut schedule = Zeroizing::new([0; 80]);
        for at in first..windows.min(first + part) {
            if at % 4096 == 0 && done.load(Ordering::Relaxed) {
                break;
            }
            let window = &bytes[at..at + KEY];
            if sha1(window, &mut schedule) == *fingerprint {
                done.store(true, Ordering::Relaxed);
                return Some(KeySource(Arc::new(Secret::copy_of(window))));
            }
        }
        None
    };
    std::thread::scope(|s| {
        let search = &search;
        let parts: Vec<_> = (0..windows).step_by(part).map(|first| s.spawn(move || search(first))).collect();
        parts.into_iter().filter_map(|p| p.join().ok().flatten()).next()
    })
}

/// SHA-1 (FIPS 180-4) of exactly 32 bytes, which is one block. `w` is work space the caller wipes.
fn sha1(message: &[u8], w: &mut [u32; 80]) -> Sha1 {
    for (to, from) in w.iter_mut().zip(message.as_chunks().0) {
        *to = u32::from_be_bytes(*from);
    }
    w[8..16].copy_from_slice(&[0x8000_0000, 0, 0, 0, 0, 0, 0, KEY as u32 * 8]);
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    const START: Sha1 = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let [mut a, mut b, mut c, mut d, mut e] = START;
    for (i, w) in w.iter().enumerate() {
        let (f, k) = match i / 20 {
            0 => ((b & c) | (!b & d), 0x5A82_7999),
            1 => (b ^ c ^ d, 0x6ED9_EBA1),
            2 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6u32),
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
        (a, b, c, d, e) = (t, a, b.rotate_left(30), c, d);
    }
    let end = [a, b, c, d, e];
    std::array::from_fn(|i| START[i].wrapping_add(end[i]))
}

#[cfg(test)]
pub fn random_key() -> [u8; KEY] {
    use std::hash::{BuildHasher, RandomState};
    let mut key = [0; KEY];
    for part in key.chunks_mut(8) {
        part.copy_from_slice(&RandomState::new().hash_one(1).to_le_bytes());
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values from Python's hashlib.
    #[test]
    fn sha1_of_32_bytes() {
        let count: Vec<u8> = (0..32).collect();
        let w = &mut [0; 80];
        assert_eq!(sha1(&[0; 32], w), [0xDE8A_847B, 0xFF8C_343D, 0x69B8_53A2, 0x15E6_EE77, 0x5EF2_EF96]);
        assert_eq!(sha1(&count, w), [0xAE5B_D8EF, 0xEA53_22C4, 0xD998_6D06, 0x680A_7813, 0x92F9_A642]);
    }

    /// FIPS 197, appendix C.3. Two blocks and a rest, which stays as it is.
    #[test]
    fn aes_256_block_by_block() {
        let key = KeySource::from_test_key(std::array::from_fn(|i| i as u8));
        let block = [0x8E, 0xA2, 0xB7, 0xCA, 0x51, 0x67, 0x45, 0xBF, 0xEA, 0xFC, 0x49, 0x90, 0x4B, 0x49, 0x60, 0x89];
        let mut data = [&block[..], &block, &[1, 2, 3]].concat();
        key.decrypt(&mut data);
        let plain: Vec<u8> = (0..16).map(|i| i * 0x11).collect();
        assert_eq!(data, [&plain[..], &plain, &[1, 2, 3]].concat());
    }

    #[test]
    fn a_key_is_found_anywhere_in_a_file() {
        let key = random_key();
        let print = sha1(&key, &mut [0; 80]);
        let plain: Vec<u8> = (0..50_000u32).map(|i| (i.wrapping_mul(i) >> 3) as u8).collect();
        assert!(find(&plain, &print).is_none());
        for at in (0..50_000 - KEY).step_by(1237).chain([1, 50_000 - KEY]) {
            let mut exe = plain.clone();
            exe[at..at + KEY].copy_from_slice(&key);
            assert!(find(&exe, &print).is_some_and(|k| *k.0 .0 == key), "{at}");
        }
        for len in [0, 1, KEY - 1, KEY] {
            assert_eq!(find(&key[..len], &print).is_some(), len == KEY);
        }
    }

    #[test]
    fn a_program_without_the_key() {
        let r = KeySource::from_game_exe(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
        assert!(matches!(r, Err(Error::KeyNotFound)));
        assert!(matches!(KeySource::from_game_exe("no/such/GTA5.exe"), Err(Error::Io(_))));
        // too large for a game program: refused by its size (a sparse file)
        let big = std::env::current_exe().unwrap().with_file_name(format!("big-{}.tmp", std::process::id()));
        File::create(&big).unwrap().set_len(MAX_EXE as u64 + 1).unwrap();
        let r = KeySource::from_game_exe(&big);
        std::fs::remove_file(big).unwrap();
        assert!(matches!(r, Err(Error::Limit(_))));
    }

    /// Looked at in the moment before the memory is given back.
    #[test]
    fn the_key_is_wiped_with_its_last_user() {
        DROPPED.take();
        let key = KeySource::from_test_key([0xA5; KEY]);
        let clone = key.clone();
        drop(key);
        assert!(DROPPED.take().is_empty() && *clone.0 .0 == [0xA5; KEY]);
        drop(clone);
        assert_eq!(DROPPED.take(), [[0; KEY]]);
    }

    #[test]
    fn debug_is_silent() {
        let key = KeySource::from_test_key([0xA5; KEY]);
        assert_eq!(format!("{key:?} {key:#?}"), "KeySource KeySource");
    }
}
