//! Builds small archives from the format description. Not a writer for users: it does what the tests need.
#![allow(dead_code)]

use std::io::Write;

pub const OPEN: u32 = 0x4E45_504F;
pub const AES: u32 = 0x0FFF_FFF9;
pub const NG: u32 = 0x0FEF_FFFF;

pub enum Node {
    Dir(&'static str, Vec<Node>),
    /// Stored as it is; also used for nested archives.
    Plain(&'static str, Vec<u8>),
    Deflated(&'static str, Vec<u8>),
    /// A loose RSC7 file. Its header goes into the entry; the 16 bytes in the archive are filled with junk, as in the game's.
    Res(&'static str, Vec<u8>),
}
use Node::*;

pub fn deflate(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(b).unwrap();
    e.finish().unwrap()
}

/// AES-256 on every whole block, as in AES archives.
pub fn encrypt(key: &[u8; 32], data: &mut [u8]) {
    use aes::cipher::{BlockCipherEncrypt, KeyInit};
    let cipher = aes::Aes256Enc::new(key.into());
    for block in data.as_chunks_mut::<16>().0 {
        cipher.encrypt_block(block.into());
    }
}

/// Make an AES archive of an open one. The files with these entry numbers are encrypted as well.
pub fn lock(mut b: Vec<u8>, key: &[u8; 32], files: &[usize]) -> Vec<u8> {
    for &i in files {
        let (w0, w1) = (peek(&b, i, 0), peek(&b, i, 1));
        let stored = (w0 >> 16 | (w1 & 0xFF) << 16) as usize;
        let at = (w1 >> 8 & 0x7F_FFFF) as usize * 512;
        if w1 >> 31 == 1 {
            encrypt(key, &mut b[at + 16..at + stored]);
        } else {
            let len = if stored == 0 { peek(&b, i, 2) as usize } else { stored };
            encrypt(key, &mut b[at..at + len]);
            poke(&mut b, i, 3, 1);
        }
    }
    let (n, names) = (u32::from_le_bytes(b[4..8].try_into().unwrap()), u32::from_le_bytes(b[8..12].try_into().unwrap()));
    b[12..16].copy_from_slice(&AES.to_le_bytes());
    let (records, rest) = b[16..].split_at_mut(n as usize * 16);
    encrypt(key, records);
    encrypt(key, &mut rest[..names as usize]);
    b
}

pub fn build(root: Vec<Node>) -> Vec<u8> {
    build_with(root, OPEN, 0)
}

pub fn build_with(root: Vec<Node>, marker: u32, shift: u32) -> Vec<u8> {
    let mut names = vec![0u8; 1 << shift];
    let mut records: Vec<[u32; 4]> = vec![[0, 0x7FFF_FF00, 1, root.len() as u32]];
    let mut data: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut level = vec![(0usize, root)];
    while !level.is_empty() {
        let mut next = Vec::new();
        for (dir, nodes) in level {
            records[dir][2] = records.len() as u32;
            records[dir][3] = nodes.len() as u32;
            for node in nodes {
                let i = records.len();
                let name = match &node {
                    Dir(n, _) | Plain(n, _) | Deflated(n, _) | Res(n, _) => *n,
                };
                let at = (names.len() >> shift) as u32;
                names.extend(name.as_bytes());
                names.push(0);
                names.resize(names.len().next_multiple_of(1 << shift), 0);
                let sized = |stored: usize| [at | (stored as u32) << 16, stored as u32 >> 16, 0, 0];
                match node {
                    Dir(_, children) => {
                        records.push([at, 0x7FFF_FF00, 0, 0]);
                        next.push((i, children));
                    }
                    Plain(_, b) => {
                        records.push([at, 0, b.len() as u32, 0]);
                        data.push((i, b));
                    }
                    Deflated(_, b) => {
                        let z = deflate(&b);
                        let mut r = sized(z.len());
                        r[2] = b.len() as u32;
                        records.push(r);
                        data.push((i, z));
                    }
                    Res(_, mut b) => {
                        let mut r = sized(b.len().min(0xFF_FFFF));
                        r[2] = u32::from_le_bytes(b[8..12].try_into().unwrap());
                        r[3] = u32::from_le_bytes(b[12..16].try_into().unwrap());
                        r[1] |= 0x8000_0000;
                        records.push(r);
                        b[..16].fill(0xEE);
                        if b.len() >= 0xFF_FFFF {
                            let n = (b.len() as u32).to_le_bytes();
                            (b[7], b[14], b[5], b[2]) = (n[0], n[1], n[2], n[3]);
                        }
                        data.push((i, b));
                    }
                }
            }
        }
        level = next;
    }
    names.resize(names.len().next_multiple_of(16), 0);
    let mut out = Vec::new();
    for w in [0x5250_4637, records.len() as u32, names.len() as u32 | shift << 28, marker] {
        out.extend(w.to_le_bytes());
    }
    let mut body = Vec::new();
    let table = (16 + records.len() * 16 + names.len()).next_multiple_of(512);
    for (i, b) in data {
        records[i][1] |= (((table + body.len()) / 512) as u32) << 8;
        body.extend(b);
        body.resize(body.len().next_multiple_of(512), 0);
    }
    out.extend(records.iter().flatten().flat_map(|w| w.to_le_bytes()));
    out.extend(names);
    out.resize(table, 0);
    out.extend(body);
    out
}

/// Overwrite word `word` of table entry `entry`.
pub fn poke(b: &mut [u8], entry: usize, word: usize, v: u32) {
    let at = 16 + entry * 16 + word * 4;
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
pub fn peek(b: &[u8], entry: usize, word: usize) -> u32 {
    let at = 16 + entry * 16 + word * 4;
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

pub fn car_file(n: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../upfit-rage/tests/fixtures/box_car/{n}.yft", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// A texture dictionary with one 4 x 4 texture, written by Upfit.
pub fn ytd_file() -> Vec<u8> {
    use upfit_rage::{Texture, TextureFormat, Ytd};
    let t = Texture::new("poccar_sign_1", TextureFormat::DXT1, 4, 4, 1, vec![0x5A; 8]).unwrap();
    Ytd::from_textures(vec![t]).unwrap().write().unwrap()
}

/// A small `dlc.rpf` as add-on packs have it.
pub fn dlc() -> Vec<u8> {
    let cars = build(vec![
        Res("poccar+hi.ytd", ytd_file()),
        Res("poccar.yft", car_file("poccar")),
        Res("poccar.ytd", ytd_file()),
        Res("POCCAR_hi.yft", car_file("poccar_hi")),
    ]);
    let mods = build(vec![Res("poccar_bumper.yft", car_file("poccar"))]);
    build(vec![
        Deflated("content.xml", b"<CDataFileMgr__ContentsOfDataFileXml/>".to_vec()),
        Dir(
            "common",
            vec![Dir(
                "data",
                vec![Deflated("vehicles.meta", b"<CVehicleModelInfo__InitDataList/>".repeat(40)), Plain("handling.meta", b"<CHandlingDataMgr/>".to_vec())],
            )],
        ),
        Deflated("setup2.xml", b"<SSetupData/>".to_vec()),
        Dir("x64", vec![Plain("vehicles.rpf", cars), Dir("vehiclemods", vec![Plain("poccar_mods.rpf", mods)])]),
    ])
}
