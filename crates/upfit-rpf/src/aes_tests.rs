//! AES archives, encrypted here with a random key. No real key is involved.
//!
//! These are unit tests because `KeySource::from_test_key` exists only in this crate's own test build.

#[path = "../tests/common/mod.rs"]
mod common;
#[path = "../../upfit-limits/support/hostile.rs"]
mod hostile;

use common::Node::*;
use common::*;

use crate::key::{random_key, KeySource};
use crate::{Archive, Blocked, Encryption, Error, Kind};

fn with(b: &[u8], key: &[u8; 32]) -> crate::Result<Archive> {
    Archive::from_reader_with(std::io::Cursor::new(b.to_vec()), &KeySource::from_test_key(*key))
}
fn read(a: &Archive, path: &str) -> Vec<u8> {
    a.read(a.find(path).unwrap_or_else(|| panic!("no {path}"))).unwrap()
}

/// Files of all kinds; the script has the resource header in front.
fn script() -> Vec<u8> {
    [b"RSC7".as_slice(), &[10, 0, 0, 0, 1, 0, 2, 0, 8, 0, 8, 0xA0], &[0x33; 57]].concat()
}
fn plain() -> Vec<u8> {
    build(vec![
        Deflated("a.meta", b"<CHandlingDataMgr/>".repeat(30)),
        Plain("b.txt", (0..45).collect()),
        Res("c.yft", car_file("poccar")),
        Res("d.ysc", script()),
        Deflated("e.meta", b"not encrypted ".repeat(9)),
        Dir("f", vec![Plain("in.rpf", build(vec![Plain("g.txt", vec![7; 20])]))]),
    ])
}

#[test]
fn an_aes_archive_reads_like_the_open_one() {
    let key = random_key();
    let (open, locked) = (plain(), lock(plain(), &key, &[1, 2, 4]));
    assert_ne!(open[16..32], locked[16..32]);
    let (want, got) = (Archive::from_bytes(open).unwrap(), with(&locked, &key).unwrap());
    assert!(got.problems().is_empty(), "{:?}", got.problems());
    assert_eq!(want.entries().len(), got.entries().len());
    for (w, g) in want.entries().iter().zip(got.entries()) {
        assert_eq!((&w.path, w.kind, w.offset, w.stored_size, w.size), (&g.path, g.kind, g.offset, g.stored_size, g.size));
        assert_eq!(g.encrypted, ["a.meta", "b.txt", "d.ysc"].contains(&g.name()), "{}", g.path);
        if g.is_file() && g.name() != "d.ysc" {
            assert_eq!(want.read(w).unwrap(), got.read(g).unwrap(), "{}", g.path);
        }
    }
    // the open archive does not give out the script; its data is known here
    assert_eq!(want.find("d.ysc").unwrap().blocked, Some(Blocked::Encrypted));
    let head = [b"RSC7".as_slice(), &10u32.to_le_bytes(), &script()[8..16]].concat();
    assert_eq!(read(&got, "d.ysc"), [&head[..], &[0x33; 57]].concat());
    assert_eq!(read(&got, "f/in.rpf/g.txt"), [7; 20]);
    assert!(upfit_rage::Yft::read(&read(&got, "c.yft")).is_ok());
}

/// Whole blocks are encrypted; the last few bytes are stored as they are.
#[test]
fn the_rest_after_the_last_block_is_plain() {
    let key = random_key();
    let b = lock(build(vec![Plain("b.txt", (0..45).collect())]), &key, &[1]);
    assert_eq!(b[512 + 32..512 + 45], (32..45).collect::<Vec<u8>>()[..]);
    assert_ne!(b[512..512 + 32], (0..32).collect::<Vec<u8>>()[..]);
    assert_eq!(read(&with(&b, &key).unwrap(), "b.txt"), (0..45).collect::<Vec<u8>>());
}

#[test]
fn a_wrong_key_and_no_key() {
    let (key, other) = (random_key(), random_key());
    let b = lock(plain(), &key, &[1]);
    let e = with(&b, &other).unwrap_err();
    assert!(matches!(e, Error::WrongKey), "{e:?}");
    assert_eq!(e.to_string(), "this archive is encrypted (AES), and the key from the game program does not open it");
    assert!(matches!(Archive::from_bytes(b.clone()), Err(Error::Encrypted(Encryption::Aes))));
    // the key changes nothing for the other kinds
    let ng = build_with(vec![], NG, 0);
    assert!(matches!(with(&ng, &key), Err(Error::Encrypted(Encryption::Ng))));
    assert_eq!(read(&with(&plain(), &key).unwrap(), "b.txt"), (0..45).collect::<Vec<u8>>());
    // an open archive does not say which cipher a file has
    let mut odd = plain();
    poke(&mut odd, 2, 3, 1);
    assert_eq!(with(&odd, &key).unwrap().find("b.txt").unwrap().blocked, Some(Blocked::Encrypted));
}

/// A file that claims to be encrypted is checked for its place like any other.
#[test]
fn encrypted_files_past_the_end() {
    let key = random_key();
    let mut b = build(vec![Plain("b.txt", vec![1; 40])]);
    poke(&mut b, 1, 2, 4000);
    poke(&mut b, 1, 3, 1);
    let b = lock(b, &key, &[]);
    assert_eq!(with(&b, &key).unwrap().find("b.txt").unwrap().blocked, Some(Blocked::PastEnd));
}

#[test]
fn archives_inside() {
    let (key, other) = (random_key(), random_key());
    let inner = build(vec![Deflated("x.txt", vec![5; 100])]);
    let outer = |inner: Vec<u8>| build(vec![Plain("in.rpf", inner), Plain("y.txt", vec![1])]);
    // locked in open, open in locked, locked in locked
    for b in [outer(lock(inner.clone(), &key, &[1])), lock(outer(inner.clone()), &key, &[]), lock(outer(lock(inner.clone(), &key, &[1])), &key, &[2])] {
        let a = with(&b, &key).unwrap();
        assert!(a.problems().is_empty(), "{:?}", a.problems());
        assert_eq!((read(&a, "in.rpf/x.txt"), read(&a, "y.txt")), (vec![5; 100], vec![1]));
    }
    // one with another key does not spoil the rest
    let a = with(&outer(lock(inner.clone(), &other, &[])), &key).unwrap();
    assert!(matches!(a.problems()[0].error, Error::WrongKey));
    assert_eq!((a.find("in.rpf").unwrap().kind, read(&a, "y.txt")), (Kind::Binary { compressed: false }, vec![1]));
    // encrypted as a file: not opened in place, but it can be taken out
    let a = with(&lock(outer(inner.clone()), &key, &[1]), &key).unwrap();
    assert!(matches!(a.problems()[0].error, Error::PackedArchive));
    assert_eq!(read(&a, "in.rpf"), inner);
}

#[test]
fn the_archive_does_not_show_the_key() {
    let key = [0xA5; 32];
    let a = with(&lock(plain(), &key, &[1]), &key).unwrap();
    let text = format!("{a:?}");
    assert!(text.contains("KeySource") && !text.contains("165, 165") && !text.to_lowercase().contains("a5, "), "{text}");
}

/// The archive keeps the key as long as it lives, and no longer.
#[test]
fn the_key_goes_with_the_archive() {
    crate::key::DROPPED.take();
    let key = random_key();
    let source = KeySource::from_test_key(key);
    let a = Archive::from_reader_with(std::io::Cursor::new(lock(plain(), &key, &[1])), &source).unwrap();
    drop(source);
    assert_eq!(read(&a, "a.meta"), b"<CHandlingDataMgr/>".repeat(30));
    assert!(crate::key::DROPPED.take().is_empty());
    drop(a);
    assert_eq!(crate::key::DROPPED.take(), [[0; 32]]);
}

#[test]
fn random_damage() {
    let key = random_key();
    let use_all = |b: &[u8]| {
        if let Ok(a) = with(b, &key) {
            for e in a.entries() {
                let _ = a.read(e);
            }
        }
    };
    let locked = lock(plain(), &key, &[1, 2, 4]);
    for n in 0..locked.len().min(2048) {
        use_all(&locked[..n]);
    }
    hostile::smoke("aes, damaged after encryption", &[("pack".into(), locked)], hostile::rounds(3000), |b| b, use_all);
    // damaged before encryption, so that the damage survives the decryption as it is
    let relock = |b: Vec<u8>| {
        let word = |at: usize| b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())) as usize;
        let table = word(4).saturating_mul(16).saturating_add(word(8)).saturating_add(16);
        if table <= b.len() {
            lock(b, &key, &[])
        } else {
            b
        }
    };
    hostile::smoke("aes, damaged before encryption", &[("pack".into(), plain())], hostile::rounds(3000), relock, use_all);
}
