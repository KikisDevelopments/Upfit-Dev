//! Listing and reading, on archives built here from the format description.

mod common;

use common::Node::*;
use common::*;
use upfit_rage::{Yft, Ytd};
use upfit_rpf::{Archive, Blocked, Encryption, Entry, Error, Kind};

fn open(b: &[u8]) -> Archive {
    Archive::from_bytes(b.to_vec()).unwrap()
}
fn read(a: &Archive, path: &str) -> Vec<u8> {
    a.read(a.find(path).unwrap_or_else(|| panic!("no {path}"))).unwrap()
}

/// Written byte by byte from the tables, without the builder of the other tests.
#[test]
fn an_archive_written_by_hand() {
    let mut b = Vec::new();
    b.extend(b"7FPR");
    b.extend([3, 0, 0, 0, 16, 0, 0, 0]);
    b.extend(b"OPEN");
    b.extend([0, 0, 0, 0, 0x00, 0xFF, 0xFF, 0x7F, 1, 0, 0, 0, 2, 0, 0, 0]); // root: 2 entries from entry 1
    b.extend([1, 0, 0, 0, 0, 1, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0]); // "a.txt", stored 0, block 1, size 5
    b.extend([7, 0, 0x14, 0, 0, 2, 0, 0x80, 0x01, 0, 0x02, 0xA0, 0x02, 0, 0, 0x20]); // "b.yft", stored 20, block 2 + top bit, flags
    b.extend(b"\0a.txt\0b.yft\0\0\0\0");
    b.resize(512, 0);
    b.extend(b"hello");
    b.resize(1024, 0);
    b.extend([0xEE; 16]);
    b.extend([1, 2, 3, 4]);

    let a = open(&b);
    let paths: Vec<&str> = a.entries().iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["", "a.txt", "b.yft"]);
    assert_eq!(read(&a, "a.txt"), b"hello");
    let y = a.find("b.yft").unwrap();
    assert_eq!((y.offset, y.stored_size, y.size, y.resource_version()), (1024, 20, 20, Some(162)));
    assert_eq!(y.kind, Kind::Resource { system_flags: 0xA002_0001, graphics_flags: 0x2000_0002 });
    assert_eq!(read(&a, "b.yft"), [b"RSC7".as_slice(), &[162, 0, 0, 0, 1, 0, 2, 0xA0, 2, 0, 0, 0x20, 1, 2, 3, 4]].concat());
    assert!(a.problems().is_empty());
}

#[test]
fn a_pack_with_nested_archives() {
    let b = dlc();
    let a = open(&b);
    let mut paths: Vec<&str> = a.entries().iter().map(|e| e.path.as_str()).collect();
    paths.sort_unstable();
    let want = [
        "",
        "common",
        "common/data",
        "common/data/handling.meta",
        "common/data/vehicles.meta",
        "content.xml",
        "setup2.xml",
        "x64",
        "x64/vehiclemods",
        "x64/vehiclemods/poccar_mods.rpf",
        "x64/vehiclemods/poccar_mods.rpf/poccar_bumper.yft",
        "x64/vehicles.rpf",
        "x64/vehicles.rpf/POCCAR_hi.yft",
        "x64/vehicles.rpf/poccar+hi.ytd",
        "x64/vehicles.rpf/poccar.yft",
        "x64/vehicles.rpf/poccar.ytd",
    ];
    assert_eq!(paths, want);
    assert!(a.problems().is_empty(), "{:?}", a.problems());
    let (xml, plain) = (b"<CVehicleModelInfo__InitDataList/>".repeat(40), b"<CHandlingDataMgr/>");
    assert_eq!(read(&a, "common/data/vehicles.meta"), xml);
    assert_eq!(read(&a, "\\Common\\DATA\\handling.META"), plain, "separators and case do not matter");
    let e = a.find("common/data/vehicles.meta").unwrap();
    assert_eq!((e.kind, e.size), (Kind::Binary { compressed: true }, xml.len() as u64));
    assert_eq!(e.stored_size, deflate(&xml).len() as u64);
    // positions are those of the opened file, also two archives deep
    let yft = a.find("x64/vehicles.rpf/poccar.yft").unwrap();
    assert_eq!(b[yft.offset as usize + 16..][..yft.stored_size as usize - 16], car_file("poccar")[16..]);
    // a nested archive comes out whole and opens by itself
    let inner = a.find("x64/vehicles.rpf").unwrap();
    assert_eq!((inner.kind, a.children(inner).len()), (Kind::Archive, 4));
    let inner = open(&a.read(inner).unwrap());
    assert_eq!(read(&inner, "poccar.yft"), read(&a, "x64/vehicles.rpf/poccar.yft"));
    assert!(a.find("x64/none").is_none() && a.find("setup2.xml/x").is_none());
    assert!(matches!(a.read(a.find("x64").unwrap()), Err(Error::Folder(_))));
}

/// The proof that the existing readers take what `read` returns: identical to the loose files, and parsed.
#[test]
fn resources_load_with_upfit_rage() {
    let a = open(&dlc());
    for (path, loose) in [("poccar.yft", car_file("poccar")), ("poccar_hi.yft", car_file("poccar_hi"))] {
        let got = read(&a, &format!("x64/vehicles.rpf/{path}"));
        assert_eq!(got, loose, "{path}");
        assert!(Yft::read(&got).unwrap().drawable().is_some());
    }
    let ytd = Ytd::read(&read(&a, "x64/vehicles.rpf/poccar.ytd")).unwrap();
    assert_eq!(ytd.dictionary.textures[0].name(), "poccar_sign_1");
}

#[test]
fn vehicles_are_paired_by_name() {
    let a = open(&dlc());
    let pack = a.find_vehicles();
    assert_eq!(pack.vehicles.len(), 1);
    let v = &pack.vehicles[0];
    let path = |e: Option<&Entry>| e.map(|e| e.path.clone()).unwrap_or_default();
    assert_eq!((v.name, v.yft.path.as_str()), ("poccar", "x64/vehicles.rpf/poccar.yft"));
    assert_eq!([path(v.hi), path(v.ytd), path(v.hi_ytd)], ["POCCAR_hi.yft", "poccar.ytd", "poccar+hi.ytd"].map(|n| format!("x64/vehicles.rpf/{n}")));
    let mut metas: Vec<&str> = pack.metas.iter().map(|e| e.name()).collect();
    metas.sort_unstable();
    assert_eq!(metas, ["handling.meta", "vehicles.meta"]);
    assert_eq!((path(pack.setup), path(pack.content)), ("setup2.xml".into(), "content.xml".into()));
    assert_eq!(pack.mod_parts.iter().map(|e| e.name()).collect::<Vec<_>>(), ["poccar_bumper.yft"]);
}

#[test]
fn companions_come_from_the_same_folder_first() {
    let f = || Plain("car.yft", vec![1]);
    let a = open(&build(vec![
        Dir("a", vec![f(), Plain("car.ytd", vec![2])]),
        Dir("b", vec![f(), Plain("car.ytd", vec![3])]),
        Dir("c", vec![f(), Plain("only_hi.yft", vec![4])]),
    ]));
    let pack = a.find_vehicles();
    let of = |folder: &str| pack.vehicles.iter().find(|v| v.yft.parent() == folder).unwrap();
    assert_eq!(of("a").ytd.unwrap().path, "a/car.ytd");
    assert_eq!(of("b").ytd.unwrap().path, "b/car.ytd");
    assert!(of("c").ytd.is_some(), "from another folder of the pack");
    assert!(pack.vehicles.iter().any(|v| v.name == "only_hi"), "a high-detail model without a car is not dropped");
}

#[test]
fn encrypted_archives_are_an_ordinary_result() {
    for (marker, cipher, text) in [(AES, Encryption::Aes, "AES"), (NG, Encryption::Ng, "NG")] {
        let whole = build_with(vec![Plain("a.txt", vec![1])], marker, 0);
        // the header alone is enough, and what the other fields say does not matter
        let mut absurd = whole[..16].to_vec();
        absurd[4..12].fill(0xFF);
        for b in [&whole[..], &whole[..16], &absurd] {
            let e = Archive::from_bytes(b.to_vec()).unwrap_err();
            assert!(matches!(e, Error::Encrypted(c) if c == cipher), "{e:?}");
            assert_eq!(e.to_string(), format!("this archive is encrypted ({text}); Upfit cannot open it"));
        }
        // inside a readable archive: the rest stays usable, the inner archive can still be taken out
        let a = open(&build(vec![Plain("in.rpf", whole.clone()), Plain("b.txt", vec![2])]));
        assert_eq!(a.problems().len(), 1);
        assert!(a.problems()[0].path == "in.rpf" && matches!(a.problems()[0].error, Error::Encrypted(c) if c == cipher));
        assert_eq!(a.find("in.rpf").unwrap().kind, Kind::Binary { compressed: false });
        assert_eq!((read(&a, "in.rpf"), read(&a, "b.txt")), (whole, vec![2]));
    }
}

#[test]
fn headers_of_other_kinds() {
    let good = build(vec![Plain("a.txt", vec![1])]);
    let with = |at: usize, v: &[u8]| {
        let mut b = good.clone();
        b[at..at + v.len()].copy_from_slice(v);
        Archive::from_bytes(b)
    };
    assert!(with(12, &[0; 4]).is_ok(), "marker 0 is unencrypted");
    assert!(matches!(with(0, b"RPF7"), Err(Error::NotRpf7(_))));
    assert!(matches!(with(12, b"CFXP"), Err(Error::UnknownMarker(0x5058_4643))));
    assert!(matches!(with(11, &[0x80]), Err(Error::Console)));
    assert!(matches!(Archive::from_bytes(vec![]), Err(Error::Damaged(_))));
    assert!(matches!(Archive::open("no/such/file.rpf"), Err(Error::Io(_))));
}

#[test]
fn name_shift() {
    let a = open(&build_with(vec![Dir("folder", vec![Plain("one.txt", vec![1])]), Plain("two.txt", vec![2])], OPEN, 3));
    assert_eq!((read(&a, "folder/one.txt"), read(&a, "two.txt")), (vec![1], vec![2]));
}

/// A resource whose size does not fit the 24-bit field.
#[test]
fn resource_over_16_mb() {
    for len in [0xFF_FFFFusize, 0x123_4567] {
        let mut file = [b"RSC7".as_slice(), &[13, 0, 0, 0, 1, 0, 2, 0, 8, 0, 8, 0xD0]].concat();
        file.extend((0..len - 16).map(|i| (i * 7 + i / 300) as u8));
        let a = open(&build(vec![Res("big.ytd", file.clone())]));
        assert_eq!(a.find("big.ytd").unwrap().stored_size, len as u64);
        assert!(read(&a, "big.ytd") == file);
    }
    // the four size bytes in front of the data are a claim like any other
    let whole = build(vec![Res("big.ytd", vec![0; 0xFF_FFFF])]);
    let at = open(&whole).find("big.ytd").unwrap().offset as usize;
    for (byte, v, why) in [(5, 0xFE, Blocked::BadField("size of a large resource")), (2, 1, Blocked::PastEnd)] {
        let mut b = whole.clone();
        b[at + byte] = v;
        assert_eq!(open(&b).find("big.ytd").unwrap().blocked, Some(why));
    }
    // and a resource has at least those 16 bytes
    let mut b = build(vec![Res("a.ytd", vec![0; 40])]);
    let w = peek(&b, 1, 0) & 0xFFFF;
    poke(&mut b, 1, 0, w | 15 << 16);
    assert_eq!(open(&b).entries()[1].blocked, Some(Blocked::BadField("size of a resource")));
}

#[test]
fn blocked_files_are_listed_with_a_reason() {
    let good = build(vec![Plain("a.txt", vec![7; 600]), Plain("b.txt", vec![1]), Res("c.ysc", vec![0; 40]), Plain("empty", vec![])]);
    assert_eq!(open(&good).problems().len(), 1, "only the script");
    let why = |entry: usize, word: usize, v: u32| {
        let mut b = good.clone();
        poke(&mut b, entry, word, v);
        let a = open(&b);
        let e = &a.entries()[entry];
        let Err(Error::Blocked { why, .. }) = a.read(e) else { panic!("{e:?}") };
        assert!(a.problems().iter().any(|p| p.path == e.path));
        assert_eq!(e.blocked, Some(why));
        assert_eq!(read(&a, if entry == 2 { "a.txt" } else { "b.txt" }).len(), if entry == 2 { 600 } else { 1 }, "the others stay readable");
        why
    };
    assert_eq!(why(1, 3, 1), Blocked::Encrypted);
    assert!(matches!(why(1, 3, 2), Blocked::BadField(_)));
    assert_eq!(why(1, 1, 0x7F_FFFE << 8), Blocked::PastEnd);
    assert_eq!(why(2, 1, 0), Blocked::InTable);
    let mut b = good.clone();
    poke(&mut b, 4, 1, 0x7F_FFFE << 8);
    assert!(read(&open(&b), "empty").is_empty(), "an empty file has no position that matters");
    let a = open(&good);
    assert_eq!(a.find("c.ysc").unwrap().blocked, Some(Blocked::Encrypted));
    assert!(read(&a, "empty").is_empty());
}
