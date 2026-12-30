//! Files for the scripted tests of encrypted packs (scripts/ui/shots_221.sh). No real key is involved.
//!
//!   test_pack program <GTA5.exe>                 a stand-in for the game program with a new random key in it
//!   test_pack aes <program> <in.rpf> <out.rpf>   encrypt an open archive with that key, its table and its files
//!   test_pack ng <in.rpf> <out.rpf>              only the marker of the header; nothing in it is really encrypted
//!   test_pack leaks <program> <folder>...        look for the key in every file: as it is, as hex, as a list of numbers

#[path = "../tests/common/mod.rs"]
mod common;

use std::error::Error;
use std::path::Path;

use upfit_rpf::TEST_PROGRAM;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn new_key() -> [u8; 32] {
    use std::hash::{BuildHasher, RandomState};
    let mut key = [0; 32];
    for part in key.chunks_mut(8) {
        part.copy_from_slice(&RandomState::new().hash_one(1).to_le_bytes());
    }
    key
}

fn key_of(program: &str) -> Result<[u8; 32]> {
    let b = std::fs::read(program)?;
    Ok(*b.strip_prefix(TEST_PROGRAM).and_then(|b| b.first_chunk()).ok_or("not a program made by this tool")?)
}

/// The shapes in which a key could end up in a file.
fn shapes(key: &[u8; 32]) -> Vec<Vec<u8>> {
    let join = |f: &dyn Fn(&u8) -> String, by: &str| key.iter().map(f).collect::<Vec<_>>().join(by).into_bytes();
    let mut v = vec![key.to_vec()];
    for by in ["", " ", ", ", ","] {
        v.push(join(&|b| format!("{b:02x}"), by));
        v.push(join(&|b| format!("{b:02X}"), by));
        if !by.is_empty() {
            v.push(join(&|b| b.to_string(), by));
        }
    }
    v
}

fn search(folder: &Path, shapes: &[Vec<u8>], files: &mut usize, hits: &mut Vec<String>) -> Result<()> {
    for e in std::fs::read_dir(folder)? {
        let p = e?.path();
        if p.is_dir() {
            search(&p, shapes, files, hits)?;
        } else {
            let b = std::fs::read(&p)?;
            *files += 1;
            if shapes.iter().any(|s| b.windows(s.len()).any(|w| w == s)) {
                hits.push(p.display().to_string());
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["program", out] => {
            let mut b = [TEST_PROGRAM, &new_key()].concat();
            b.resize(4096, 0);
            std::fs::write(out, b)?;
        }
        ["aes", program, input, out] => {
            let b = std::fs::read(input)?;
            // every file but the archives inside, which stay readable in place
            let a = upfit_rpf::Archive::from_bytes(b.clone())?;
            let n = u32::from_le_bytes(b[4..8].try_into()?) as usize;
            let nested: Vec<u64> = a.entries().iter().filter(|e| e.kind == upfit_rpf::Kind::Archive).map(|e| e.offset / 512).collect();
            let files: Vec<usize> = (1..n)
                .filter(|&i| {
                    let w1 = common::peek(&b, i, 1);
                    w1 != 0x7FFF_FF00 && w1 >> 31 == 0 && !nested.contains(&((w1 >> 8) as u64))
                })
                .collect();
            std::fs::write(out, common::lock(b, &key_of(program)?, &files))?;
        }
        ["ng", input, out] => {
            let mut b = std::fs::read(input)?;
            b[12..16].copy_from_slice(&common::NG.to_le_bytes());
            std::fs::write(out, b)?;
        }
        ["leaks", program, ref folders @ ..] if !folders.is_empty() => {
            let shapes = shapes(&key_of(program)?);
            let (mut files, mut hits) = (0, vec![]);
            for f in folders {
                search(Path::new(f), &shapes, &mut files, &mut hits)?;
            }
            println!("{files} files searched, the key is in {}: {}", hits.len(), hits.join(", "));
        }
        _ => return Err("see the first lines of examples/test_pack.rs".into()),
    }
    Ok(())
}
