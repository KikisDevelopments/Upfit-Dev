//! The writer. Everything is written in cargo's folder for test files.

mod common;
#[path = "../../upfit-limits/support/hostile.rs"]
mod hostile;

use std::fs;
use std::path::PathBuf;

use common::*;
use upfit_rpf::{Archive, ArchiveWriter, Content, Existing, Kind, LimitError, Store, WriteError, MAX_NESTING};

/// An empty folder of its own for one test. Emptied at the start, kept at the end.
fn folder(name: &str) -> PathBuf {
    let f = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&f).unwrap();
    for e in fs::read_dir(&f).unwrap() {
        fs::remove_file(e.unwrap().path()).unwrap();
    }
    f
}
fn files(f: &PathBuf) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(f).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}
fn bytes(b: impl Into<Vec<u8>>) -> Content {
    Content::Bytes(b.into())
}
fn writer(list: &[(&str, &[u8])]) -> ArchiveWriter {
    let mut w = ArchiveWriter::new();
    for (path, b) in list {
        w.add(path, bytes(*b), Store::Auto).unwrap();
    }
    w
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

#[test]
fn a_pack_comes_back_as_it_went_in() {
    let f = folder("pack");
    let (car, hi, ytd, meta) = (car_file("poccar"), car_file("poccar_hi"), ytd_file(), b"<CVehicleModelInfo__InitDataList/>".repeat(40));
    fs::write(f.join("car.yft"), &car).unwrap();
    let mut w = ArchiveWriter::new();
    w.add("setup2.xml", bytes(*b"<SSetupData/>"), Store::Auto).unwrap();
    w.add("x64\\Vehicles.RPF\\POCCAR.yft", Content::File(f.join("car.yft")), Store::Auto).unwrap();
    w.add("x64/vehicles.rpf/poccar_hi.yft", bytes(hi.clone()), Store::Resource).unwrap();
    w.add("x64/vehicles.rpf/poccar.ytd", bytes(ytd.clone()), Store::Auto).unwrap();
    w.add("data/vehicles.meta", bytes(meta.clone()), Store::Auto).unwrap();
    w.add("data/plain.txt", bytes(*b"as it is"), Store::Stored).unwrap();
    w.add("audio/horn.awc", bytes([1; 700]), Store::Auto).unwrap();
    w.add("empty.txt", bytes([]), Store::Auto).unwrap();
    w.add("ready.rpf", bytes(dlc()), Store::Auto).unwrap();
    w.add_folder("x64/mods/empty_mods.rpf").unwrap();
    w.add_folder("nothing").unwrap();
    let target = f.join("dlc.rpf");
    let done = w.write_to(&target, Existing::Refuse).unwrap();
    assert_eq!((done.files, done.bytes), (9, fs::metadata(&target).unwrap().len()));
    assert_eq!(files(&f), ["car.yft", "dlc.rpf"], "no temporary file stays");

    let a = Archive::open(&target).unwrap();
    assert!(a.problems().is_empty(), "{:?}", a.problems());
    let get = |p: &str| a.read(a.find(p).unwrap()).unwrap();
    assert_eq!(get("x64/vehicles.rpf/poccar.yft"), car);
    assert_eq!(get("x64/vehicles.rpf/poccar_hi.yft"), hi);
    assert_eq!(get("x64/vehicles.rpf/poccar.ytd"), ytd);
    assert_eq!(get("data/vehicles.meta"), meta);
    assert_eq!(get("data/plain.txt"), b"as it is");
    assert_eq!(get("audio/horn.awc"), [1; 700]);
    assert!(get("empty.txt").is_empty());
    assert_eq!(get("ready.rpf"), dlc());
    assert_eq!(get("ready.rpf/x64/vehicles.rpf/poccar.yft"), car);
    let kind = |p: &str| a.find(p).unwrap().kind;
    assert_eq!(
        (kind("data/vehicles.meta"), kind("data/plain.txt"), kind("audio/horn.awc")),
        (Kind::Binary { compressed: true }, Kind::Binary { compressed: false }, Kind::Binary { compressed: false })
    );
    assert_eq!((kind("x64/mods/empty_mods.rpf"), kind("nothing"), kind("x64/vehicles.rpf")), (Kind::Archive, Kind::Folder, Kind::Archive));
    let pack = a.find_vehicles();
    assert!(pack.vehicles.iter().any(|v| v.name == "poccar" && v.hi.is_some() && v.ytd.is_some()));
}

/// The layout rules, read from the bytes and not through the reader.
#[test]
fn the_layout() {
    let f = folder("layout");
    let target = f.join("a.rpf");
    let w = writer(&[("b_c.txt", b"1"), ("ba.txt", b"2"), ("B.txt", b"3"), ("d/x.txt", b"4"), ("b+c.txt", b"5"), ("in.rpf/x.txt", b"6"), ("e/x.txt", b"7")]);
    w.write_to(&target, Existing::Refuse).unwrap();
    let b = fs::read(&target).unwrap();
    assert_eq!(b.len() % 512, 0);
    assert_eq!((&b[..4], &b[12..16]), (&b"7FPR"[..], &b"OPEN"[..]));
    let (n, names_len) = (u32_at(&b, 4) as usize, u32_at(&b, 8) as usize);
    assert_eq!((n, names_len % 16), (10, 0));
    let names = &b[16 + n * 16..][..names_len];
    let name = |i: usize| {
        let at = (peek(&b, i, 0) & if peek(&b, i, 1) == 0x7FFF_FF00 { u32::MAX } else { 0xFFFF }) as usize;
        std::str::from_utf8(&names[at..at + names[at..].iter().position(|b| *b == 0).unwrap()]).unwrap()
    };
    assert_eq!((name(0), peek(&b, 0, 1), peek(&b, 0, 2), peek(&b, 0, 3)), ("", 0x7FFF_FF00, 1, 7));
    assert_eq!((1..8).map(name).collect::<Vec<_>>(), ["b+c.txt", "b.txt", "b_c.txt", "ba.txt", "d", "e", "in.rpf"], "byte order, lower case");
    assert_eq!((peek(&b, 5, 2), peek(&b, 5, 3), peek(&b, 6, 2), peek(&b, 6, 3)), (8, 1, 9, 1));
    assert_eq!((name(8), peek(&b, 8, 0) & 0xFFFF), (name(9), peek(&b, 9, 0) & 0xFFFF), "one name is stored once");
    // the archive inside begins on a block, and its positions count from there
    let inner = &b[(peek(&b, 7, 1) >> 8) as usize * 512..][..peek(&b, 7, 2) as usize];
    assert_eq!((&inner[..4], inner.len() % 512, peek(inner, 1, 1) >> 8), (&b"7FPR"[..], 0, 1));
}

#[test]
fn resources_of_16_mb_and_more() {
    let f = folder("large");
    for (i, len) in [0xFF_FFFEusize, 0xFF_FFFF, 0x123_4567].into_iter().enumerate() {
        let mut file = [b"RSC7".as_slice(), &[13, 0, 0, 0, 1, 0, 2, 0, 8, 0, 8, 0xD0]].concat();
        file.extend((0..len - 16).map(|i| (i * 7 + i / 300) as u8));
        let target = f.join(format!("{i}.rpf"));
        writer(&[("big.ytd", &file)]).write_to(&target, Existing::Refuse).unwrap();
        let b = fs::read(&target).unwrap();
        assert_eq!((peek(&b, 1, 0) >> 16 | (peek(&b, 1, 1) & 0xFF) << 16) as usize, len.min(0xFF_FFFF));
        if len >= 0xFF_FFFF {
            assert_eq!(u32::from_le_bytes([b[512 + 7], b[512 + 14], b[512 + 5], b[512 + 2]]) as usize, len);
        }
        let a = Archive::open(&target).unwrap();
        assert!(a.read(&a.entries()[1]).unwrap() == file);
    }
}

/// Deflated data over 16 MB does not fit the size field, so the file is stored.
#[test]
fn large_files_that_do_not_compress() {
    let mut rng = hostile::Rng::new(3);
    let noise: Vec<u8> = (0..(17usize << 20) / 8).flat_map(|_| rng.next().to_le_bytes()).collect();
    let target = folder("noise").join("a.rpf");
    writer(&[("noise.dat", &noise)]).write_to(&target, Existing::Refuse).unwrap();
    let a = Archive::open(&target).unwrap();
    assert_eq!(a.entries()[1].kind, Kind::Binary { compressed: false });
    assert!(a.read(&a.entries()[1]).unwrap() == noise);
}

#[test]
fn an_existing_file_is_kept_unless_told() {
    let f = folder("exists");
    let target = f.join("a.rpf");
    fs::write(&target, "mine").unwrap();
    let w = writer(&[("a.txt", b"new")]);
    assert!(matches!(w.write_to(&target, Existing::Refuse), Err(WriteError::Exists(_))));
    assert_eq!(fs::read(&target).unwrap(), b"mine");
    w.write_to(&target, Existing::Replace).unwrap();
    assert_eq!(Archive::open(&target).unwrap().entries().len(), 2);
    // a failure leaves the old file and nothing else
    let before = fs::read(&target).unwrap();
    let mut w = writer(&[("a.txt", b"newer")]);
    w.add("b.txt", Content::File(f.join("missing.txt")), Store::Auto).unwrap();
    let e = w.write_to(&target, Existing::Replace).unwrap_err();
    assert!(matches!(&e, WriteError::Io { path, .. } if path.ends_with("missing.txt")), "{e}");
    assert_eq!((fs::read(&target).unwrap(), files(&f)), (before, vec!["a.rpf".to_owned()]));
    // refused before any work: the missing file is not even looked for
    assert!(matches!(w.write_to(&target, Existing::Refuse), Err(WriteError::Exists(_))));
    assert!(matches!(w.write_to(f.join("no/folder/a.rpf"), Existing::Refuse), Err(WriteError::Io { .. })));
}

/// The table is right, but the archive as a whole goes over a limit of the reader. Only reading it back shows that.
#[test]
fn an_archive_that_does_not_read_back_is_discarded() {
    let f = folder("unreadable");
    let mut b = build((0..200).map(|_| Node::Plain("f", vec![])).collect());
    for _ in 0..3 {
        let mut outer = build((0..200).map(|i| Node::Plain("n.rpf", if i == 0 { b.clone() } else { vec![] })).collect());
        for i in 1..=200 {
            let first = peek(&outer, 1, 1);
            poke(&mut outer, i, 1, first);
            poke(&mut outer, i, 2, b.len() as u32);
        }
        b = outer;
    }
    let e = writer(&[("n.rpf", &b)]).write_to(f.join("a.rpf"), Existing::Refuse).unwrap_err();
    assert!(matches!(e, WriteError::Check(_)), "{e}");
    assert!(files(&f).is_empty(), "{:?}", files(&f));
}

/// A finished archive may be encrypted or damaged inside. That is reported by the reader, not here.
#[test]
fn finished_archives_are_taken_as_they_are() {
    let target = folder("finished").join("a.rpf");
    let locked = build_with(vec![Node::Plain("a", vec![1])], NG, 0);
    let with_script = build(vec![Node::Res("s.ysc", vec![0; 40])]);
    writer(&[("locked.rpf", &locked), ("s.rpf", &with_script)]).write_to(&target, Existing::Refuse).unwrap();
    let a = Archive::open(&target).unwrap();
    assert_eq!(a.problems().len(), 2);
    assert_eq!(a.read(a.find("locked.rpf").unwrap()).unwrap(), locked);
}

#[test]
fn paths_that_are_refused() {
    let long = "n".repeat(256);
    let deep = "f/".repeat(600) + "x";
    let mut w = ArchiveWriter::new();
    for p in ["", "/a", "a//b", "a/", ".", "..", "a/../b", "c:x", "a\nb", "caf\u{e9}", "a*", "a\"", "<a", "a|", "a?", "a.", "a ", &long, &deep] {
        assert!(matches!(w.add(p, bytes([]), Store::Auto), Err(WriteError::Path { .. })), "{p:?}");
        assert!(matches!(w.add_folder(p), Err(WriteError::Path { .. })), "{p:?}");
    }
    w.add("a/b.txt", bytes([]), Store::Auto).unwrap();
    assert!(matches!(w.add("A/B.TXT", bytes([]), Store::Auto), Err(WriteError::Twice(_))));
    assert!(matches!(w.add("a", bytes([]), Store::Auto), Err(WriteError::Twice(_))));
    assert!(matches!(w.add("a/b.txt/c", bytes([]), Store::Auto), Err(WriteError::Path { .. })));
    w.add_folder("a").unwrap();
    let nested = "n.rpf/".repeat(MAX_NESTING);
    w.add(&format!("{nested}x"), bytes([]), Store::Auto).unwrap();
    assert!(matches!(w.add(&format!("{nested}n.rpf/x"), bytes([]), Store::Auto), Err(WriteError::Limit(LimitError::Depth { .. }))));
    w.write_to(folder("paths").join("a.rpf"), Existing::Refuse).unwrap();
}

#[test]
fn contents_that_are_refused() {
    let f = folder("contents");
    let car = car_file("poccar");
    let mut other_version = car.clone();
    other_version[4] ^= 1;
    for (path, b, store, why) in [
        ("a.yft", &b"locked"[..], Store::Auto, "no resource header"),
        ("a.yft", b"RSC7", Store::Auto, "not a resource"),
        ("a.dat", b"0123456789abcdef", Store::Resource, "not a resource"),
        ("a.yft", &other_version, Store::Auto, "version"),
        ("a.ysc", &car, Store::Auto, "scripts"),
        ("a.rpf", b"text", Store::Auto, "not an archive"),
        ("a.rpf", b"text", Store::Deflated, "not an archive"),
        ("a.rpf", &car, Store::Resource, "not an archive"),
    ] {
        let mut w = ArchiveWriter::new();
        w.add(path, bytes(b), store).unwrap();
        let e = w.write_to(f.join("a.rpf"), Existing::Refuse).unwrap_err();
        assert!(matches!(e, WriteError::Content { .. }) && e.to_string().contains(why), "{path}: {e}");
    }
    assert!(files(&f).is_empty());
}

#[test]
fn too_much_for_one_archive() {
    let f = folder("limits");
    // names over 64 KB
    let mut w = ArchiveWriter::new();
    for i in 0..300 {
        w.add(&format!("{i:0>250}"), bytes([]), Store::Auto).unwrap();
    }
    assert!(matches!(w.write_to(f.join("a.rpf"), Existing::Refuse), Err(WriteError::TooLarge(_))));
    // a file over 1 GiB is refused by its size, before it is read; the file is sparse
    let big = f.join("big.dat");
    fs::File::create(&big).unwrap().set_len((1 << 30) + 1).unwrap();
    let mut w = ArchiveWriter::new();
    w.add("big.dat", Content::File(big), Store::Stored).unwrap();
    let (r, mem) = hostile::peak(|| w.write_to(f.join("a.rpf"), Existing::Refuse));
    assert!(matches!(r, Err(WriteError::Limit(LimitError::Single { .. }))), "{r:?}");
    assert!(mem < 500 << 20, "{mem}"); // other tests of this file run at the same time
    fs::remove_file(f.join("big.dat")).unwrap();
    // too many entries, files or folders
    let mut w = ArchiveWriter::new();
    let full = (0..=upfit_rpf::MAX_ENTRIES).map(|i| w.add(&format!("{i}"), bytes([]), Store::Auto)).find_map(|r| r.err());
    assert!(matches!(full, Some(WriteError::Limit(LimitError::Count { .. }))));
    let mut w = ArchiveWriter::new();
    let full = (0..=upfit_rpf::MAX_ENTRIES).map(|i| w.add_folder(&format!("{i}"))).find_map(|r| r.err());
    assert!(matches!(full, Some(WriteError::Limit(LimitError::Count { .. }))));
    assert!(files(&f).is_empty());
}

/// Random trees. `write_to` compares every file itself; here the list is compared once more from outside.
#[test]
fn random_trees() {
    let target = folder("random").join("a.rpf");
    let (car, words) = (car_file("poccar"), ["a", "b_c", "bc", "x.rpf", "data", "z.meta", "+", "1.yft"]);
    let n = hostile::rounds(300);
    for seed in 0..n as u64 {
        let mut rng = hostile::Rng::new(seed + 1);
        let mut w = ArchiveWriter::new();
        let mut want = Vec::new();
        for _ in 0..rng.below(30) {
            let mut path: Vec<&str> = (0..1 + rng.below(4)).map(|_| words[rng.below(words.len())]).collect();
            if path.last() == Some(&"x.rpf") {
                path.push("end");
            }
            let path = path.join("/");
            let resource = path.ends_with(".yft");
            let data = if resource { car.clone() } else { (0..rng.below(3000)).map(|i| (i as u64 ^ (rng.next() % 3)) as u8).collect() };
            let store = if resource { Store::Auto } else { [Store::Auto, Store::Stored, Store::Deflated][rng.below(3)] };
            if w.add(&path, bytes(data.clone()), store).is_ok() {
                want.push((path, data));
            }
        }
        w.write_to(&target, Existing::Replace).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        let a = Archive::open(&target).unwrap();
        let files = a.entries().iter().filter(|e| e.is_file() && e.kind != Kind::Archive).count();
        assert_eq!(files, want.len(), "seed {seed}");
        for (path, data) in want {
            assert!(a.read(a.find(&path).unwrap()).unwrap() == data, "seed {seed}: {path}");
        }
    }
    println!("{n} random trees");
}
