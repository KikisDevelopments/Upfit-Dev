//! Damaged and hostile archives: an error is fine; a panic, a hang or a large allocation is not.

mod common;
#[path = "../../upfit-limits/support/hostile.rs"]
mod hostile;

use common::Node::*;
use common::*;
use hostile::{mutate, peak, rounds, smoke};
use upfit_rpf::{Archive, Blocked, Error, LimitError, MAX_NESTING};

const MIB: usize = 1 << 20;

/// Taken by every test: the counter behind `peak` sees the whole program.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE_TEST.lock().unwrap_or_else(|e| e.into_inner())
}

fn open(b: &[u8]) -> Result<Archive, Error> {
    Archive::from_bytes(b.to_vec())
}
fn damaged(b: &[u8]) -> &'static str {
    match open(b) {
        Err(Error::Damaged(why)) => why,
        other => panic!("{other:?}"),
    }
}
fn use_all(b: &[u8]) {
    if let Ok(a) = open(b) {
        for e in a.entries() {
            let _ = a.read(e);
            let _ = a.children(e).len();
        }
        let _ = a.find_vehicles().vehicles.len();
        for p in a.problems() {
            let _ = p.error.to_string();
        }
    }
}

#[test]
fn every_cut_of_a_small_archive() {
    let _alone = alone();
    let inner = build(vec![Deflated("b.txt", vec![9; 300])]);
    let b = build(vec![Dir("d", vec![Plain("in.rpf", inner)]), Deflated("a.txt", vec![5; 900])]);
    let whole = open(&b).unwrap();
    assert!(whole.problems().is_empty());
    let table = 16 + 16 * 4;
    for n in 0..b.len() {
        use_all(&b[..n]);
        if n < table {
            assert!(open(&b[..n]).is_err(), "{n}");
        }
    }
}

#[test]
fn every_byte_of_the_tables_changed() {
    let _alone = alone();
    let b = build(vec![Dir("d", vec![Plain("in.rpf", build(vec![Deflated("b.txt", vec![9; 300])]))]), Res("c.yft", car_file("poccar"))]);
    for at in (0..512).chain(1024..1024 + 128) {
        for v in [0, 1, 0x7F, 0x80, 0xFF] {
            let mut m = b.clone();
            if let Some(x) = m.get_mut(at) {
                *x = v;
            }
            use_all(&m);
        }
    }
}

#[test]
fn random_damage() {
    let _alone = alone();
    let small = build(vec![Dir("d", vec![Plain("in.rpf", build(vec![Deflated("b.txt", vec![9; 300])]))]), Deflated("a.xml", vec![5; 900])]);
    smoke("rpf", &[("dlc".into(), dlc()), ("small".into(), small)], rounds(3000), |b| b, use_all);
    // the nested table is damaged while the outer one is whole
    let inner = build(vec![Dir("e", vec![Deflated("b.txt", vec![9; 300])]), Plain("c.txt", vec![1])]);
    let mut rng = hostile::Rng::new(7);
    for _ in 0..rounds(3000) {
        use_all(&build(vec![Plain("in.rpf", mutate(&inner, &mut rng))]));
    }
}

#[test]
fn counts_are_checked_before_allocating() {
    let _alone = alone();
    let good = build(vec![Plain("a.txt", vec![1])]);
    for (at, v) in [(4usize, 0xFFFF_FFFFu32), (4, 0x0FFF_FFFF), (8, 0x0FFF_FFFF)] {
        let mut b = good.clone();
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let (r, mem) = peak(|| open(&b));
        assert!(matches!(r, Err(Error::Damaged("its table of contents is longer than the file"))), "{r:?}");
        assert!(mem < MIB, "{mem}");
    }
    let mut b = good.clone();
    b[4..8].fill(0);
    assert_eq!(damaged(&b), "its first entry is not a folder");
    // a folder that claims four billion children
    let mut b = good.clone();
    poke(&mut b, 0, 3, u32::MAX);
    assert_eq!(damaged(&b), "a folder lists entries outside the table");
}

#[test]
fn folders_must_form_a_tree() {
    let _alone = alone();
    let good = build(vec![Dir("a", vec![Plain("x", vec![1])]), Dir("b", vec![Plain("y", vec![2])])]);
    let two = "an entry belongs to two folders";
    for (entry, first, count, why) in [
        (1, 0, 1, two), // the root as a child
        (1, 1, 1, two), // a folder in itself
        (1, 4, 1, two), // the child of another folder
        (1, 5, 1, "a folder lists entries outside the table"),
        (1, u32::MAX, 2, "a folder lists entries outside the table"),
    ] {
        let mut b = good.clone();
        poke(&mut b, entry, 2, first);
        poke(&mut b, entry, 3, count);
        assert_eq!(damaged(&b), why, "{first} {count}");
    }
    let mut b = good.clone();
    poke(&mut b, 0, 1, 0);
    assert_eq!(damaged(&b), "its first entry is not a folder");
    // entries nobody lists are reported, not lost silently
    let mut b = good;
    poke(&mut b, 1, 3, 0);
    let a = open(&b).unwrap();
    assert!(matches!(a.problems()[0].error, Error::Unlisted(1)));
}

#[test]
fn names_cannot_be_paths() {
    let _alone = alone();
    let bad = "a name is empty or holds characters that are not allowed";
    for n in ["", ".", "..", "a/b", "a\\b", "c:x", "a\nb", "\u{7f}"] {
        assert_eq!(damaged(&build(vec![Plain(n, vec![1])])), bad, "{n:?}");
    }
    for n in ["a..b", "caf\u{e9}.yft", "x+hi.ytd", "a b"] {
        assert_eq!(open(&build(vec![Plain(n, vec![1])])).unwrap().entries()[1].path, n);
    }
    let long: &'static str = "n".repeat(255).leak();
    assert!(open(&build(vec![Plain(long, vec![1])])).is_ok());
    let longer: &'static str = "n".repeat(256).leak();
    assert_eq!(damaged(&build(vec![Plain(longer, vec![1])])), "a name is too long or has no end");
    let good = build(vec![Plain("abc", vec![1])]);
    let mut b = good.clone();
    b[48..64].fill(b'x');
    assert_eq!(damaged(&b), "a name is too long or has no end");
    let mut b = good.clone();
    b[32..34].copy_from_slice(&[0xFF, 0xFF]);
    assert_eq!(damaged(&b), "a name lies outside the name table");
    // not UTF-8: shown as Latin-1
    let mut b = good;
    b[49] = 0xE9;
    assert_eq!(open(&b).unwrap().entries()[1].path, "\u{e9}bc");
}

#[test]
fn deflate_streams_must_match_the_declared_size() {
    let _alone = alone();
    let good = build(vec![Deflated("a.txt", vec![5; 9000])]);
    let read = |size: u32| {
        let mut b = good.clone();
        poke(&mut b, 1, 2, size);
        let a = open(&b).unwrap();
        a.read(&a.entries()[1])
    };
    assert_eq!(read(9000).unwrap(), vec![5; 9000]);
    for (size, than) in [(8999, "more than"), (9001, "less than"), (0, "more than")] {
        let e = read(size).unwrap_err();
        assert!(matches!(e, Error::Decompress { .. }) && e.to_string().contains(than), "{size}: {e}");
    }
    // a declared size the stream cannot reach is refused before the memory is taken
    let (r, mem) = peak(|| read(u32::MAX));
    assert!(matches!(r, Err(Error::Limit(LimitError::Input { .. }))), "{r:?}");
    assert!(mem < MIB, "{mem}");
}

#[test]
fn nested_archives_have_a_depth_limit() {
    let _alone = alone();
    let mut b = build(vec![Plain("end.txt", vec![1])]);
    for _ in 0..MAX_NESTING {
        b = build(vec![Plain("n.rpf", b)]);
    }
    let a = open(&b).unwrap();
    assert!(a.problems().is_empty() && a.entries().last().unwrap().path.ends_with("end.txt"));
    let a = open(&build(vec![Plain("n.rpf", b)])).unwrap();
    assert!(matches!(a.problems()[0].error, Error::Limit(LimitError::Depth { .. })), "{:?}", a.problems());
}

#[test]
fn a_nested_archive_stays_in_its_window() {
    let _alone = alone();
    let good = build(vec![Plain("in.rpf", build(vec![Plain("x", vec![1; 600])])), Plain("secret", vec![2; 4000])]);
    // the inner file asks for more than the inner archive has, but not more than the opened file has
    let mut b = good.clone();
    b[512 + 32 + 8..][..4].copy_from_slice(&3000u32.to_le_bytes());
    let a = open(&b).unwrap();
    assert_eq!(a.find("in.rpf/x").unwrap().blocked, Some(Blocked::PastEnd));
    // the inner table reaches past the inner archive
    let mut b = good.clone();
    b[512 + 8..][..4].copy_from_slice(&3000u32.to_le_bytes());
    assert!(matches!(open(&b).unwrap().problems()[0].error, Error::Damaged(_)));
    // the archive inside points at the table of the outer one, which would be itself
    let mut b = good;
    poke(&mut b, 1, 1, 0);
    let a = open(&b).unwrap();
    assert_eq!(a.find("in.rpf").unwrap().blocked, Some(Blocked::InTable));
}

/// A damaged inner archive leaves no half listing behind.
#[test]
fn a_broken_nested_archive_is_dropped_whole() {
    let _alone = alone();
    let mut inner = build(vec![Dir("d", vec![Plain("x", vec![1])]), Dir("e", vec![]), Res("s.ysc", vec![0; 40])]);
    poke(&mut inner, 1, 2, 77);
    let a = open(&build(vec![
        Plain("z.rpf", build(["ok", "b", "c", "d"].map(|n| Plain(n, vec![3])).into())),
        Plain("in.rpf", inner),
        Plain("junk.rpf", vec![9; 20]),
    ]))
    .unwrap();
    let in_rpf = a.find("in.rpf").unwrap();
    assert!(a.children(in_rpf).is_empty() && !a.entries().iter().any(|e| e.path.starts_with("in.rpf/")));
    assert_eq!(a.read(a.find("z.rpf/ok").unwrap()).unwrap(), [3]);
    let mut what: Vec<_> = a.problems().iter().map(|p| p.path.as_str()).collect();
    what.sort_unstable();
    assert_eq!(what, ["in.rpf", "junk.rpf"]);
    let a = open(&build(vec![Deflated("z.rpf", build(vec![]))])).unwrap();
    assert!(matches!(a.problems()[0].error, Error::PackedArchive));
}

/// Many entries that all name the same data: a small file that would list millions of files.
#[test]
fn repeated_nested_archives_hit_the_entry_limit() {
    let _alone = alone();
    let mut b = build((0..200).map(|_| Plain("f", vec![])).collect());
    for _ in 0..3 {
        let inner_len = b.len() as u32;
        let mut outer = build((0..200).map(|i| Plain("n.rpf", if i == 0 { b.clone() } else { vec![] })).collect());
        let block = peek(&outer, 1, 1);
        for i in 1..=200 {
            poke(&mut outer, i, 1, block);
            poke(&mut outer, i, 2, inner_len);
        }
        b = outer;
    }
    assert!(b.len() < 100_000);
    let (r, mem) = peak(|| open(&b));
    assert!(matches!(r, Err(Error::Limit(LimitError::Count { .. }))), "{:?}", r.map(|a| a.entries().len()));
    assert!(mem < 400 * MIB, "{mem}");
}

/// Folders in folders: the paths grow with the square of the depth.
#[test]
fn deep_folders_hit_the_listing_limit() {
    let _alone = alone();
    let n = 1_500u32; // 226 MB of paths; more would only hurt when the limit is broken
    let mut b = Vec::new();
    for w in [0x5250_4637, n, 256, OPEN] {
        b.extend(u32::to_le_bytes(w));
    }
    for i in 0..n {
        for w in [u32::from(i > 0), 0x7FFF_FF00, i + 1, u32::from(i + 1 < n)] {
            b.extend(w.to_le_bytes());
        }
    }
    b.push(0);
    b.resize(b.len() + 200, b'd');
    b.resize(b.len() + 55, 0);
    let (r, mem) = peak(|| open(&b));
    assert!(matches!(r, Err(Error::Limit(LimitError::Total { .. }))), "{:?}", r.map(|a| a.entries().len()));
    assert!(mem < 200 * MIB, "{mem}");
}

/// The same trick with a large name table instead of many entries: every copy would be read again.
#[test]
fn repeated_name_tables_hit_the_listing_limit() {
    let _alone = alone();
    let mut inner = build(vec![]);
    inner[8..12].copy_from_slice(&(1u32 << 20).to_le_bytes());
    inner.resize(32 + (1 << 20), 0);
    let len = inner.len() as u32;
    let mut b = build((0..200).map(|i| Plain("n.rpf", if i == 0 { inner.clone() } else { vec![] })).collect());
    let block = peek(&b, 1, 1);
    for i in 1..=200 {
        poke(&mut b, i, 1, block);
        poke(&mut b, i, 2, len);
    }
    let r = open(&b);
    assert!(matches!(r, Err(Error::Limit(LimitError::Total { what: "archive tables", .. }))), "{:?}", r.map(|a| a.entries().len()));
}

/// A file that ends earlier than its length said, as on a network drive or while a download is still written.
#[test]
fn a_file_that_shrinks_is_an_io_error() {
    let _alone = alone();
    struct Short(std::io::Cursor<Vec<u8>>, u64);
    impl std::io::Read for Short {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(out)
        }
    }
    impl std::io::Seek for Short {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            match to {
                std::io::SeekFrom::End(_) => Ok(self.1),
                to => self.0.seek(to),
            }
        }
    }
    let short = |b: &[u8], keep: usize| Archive::from_reader(Short(std::io::Cursor::new(b[..keep].to_vec()), b.len() as u64));
    let b = build(vec![Plain("a.txt", vec![1; 100])]);
    let a = short(&b, 512 + 50).unwrap();
    assert!(matches!(a.read(&a.entries()[1]), Err(Error::Io(_))));
    // inside a nested table it stops the whole opening: the listing would be incomplete for a passing reason
    let b = build(vec![Plain("in.rpf", b)]);
    assert!(matches!(short(&b, 512 + 20), Err(Error::Io(_))));
}

/// An entry given to the wrong archive.
#[test]
fn an_entry_of_another_archive() {
    let _alone = alone();
    let big = open(&build(vec![Plain("a.bin", vec![1; 50 * MIB])])).unwrap();
    let small = open(&build(vec![Plain("a.bin", vec![1])])).unwrap();
    let (r, mem) = peak(|| small.read(&big.entries()[1]));
    assert!(matches!(r, Err(Error::Io(_))));
    assert!(mem < MIB, "{mem}");
}

/// A sparse 3 GB file is a valid archive with a file too large to return in one piece.
#[test]
fn very_large_files_are_refused_not_allocated() {
    let _alone = alone();
    struct Zeros(Vec<u8>, u64);
    impl std::io::Read for Zeros {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            for (i, o) in out.iter_mut().enumerate() {
                *o = self.0.get(self.1 as usize + i).copied().unwrap_or(0);
            }
            self.1 += out.len() as u64;
            Ok(out.len())
        }
    }
    impl std::io::Seek for Zeros {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            self.1 = match to {
                std::io::SeekFrom::Start(n) => n,
                _ => 3 << 30,
            };
            Ok(self.1)
        }
    }
    let mut b = build(vec![Plain("big.bin", vec![1])]);
    poke(&mut b, 1, 2, 2 << 30);
    let a = Archive::from_reader(Zeros(b, 0)).unwrap();
    let (r, mem) = peak(|| a.read(&a.entries()[1]));
    assert!(matches!(r, Err(Error::Limit(LimitError::Single { .. }))));
    assert!(mem < MIB, "{mem}");
}
