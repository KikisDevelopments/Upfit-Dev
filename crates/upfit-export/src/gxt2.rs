//! GXT2, the text table of the game: texts by the hash of their key.
//!
//! Written from the public description (gtamods.com/wiki/GXT2). All numbers are little-endian `u32`:
//!
//! ```text
//! "2TXG"  number of texts   (hash of the key, offset of the text from the start of the file) for each, sorted by hash
//! "2TXG"  size of the file  the texts: UTF-8, each with a zero byte at its end
//! ```
//!
//! The game looks a text up with a binary search, so the order matters.

use std::collections::BTreeMap;

use upfit_rage::common::joaat;

const MAGIC: &[u8; 4] = b"2TXG";

/// The table for `(key, text)`. The case of a key does not matter. Of two equal keys the first one counts. A control character
/// becomes a space: a zero byte would end the text.
pub fn write(entries: &[(String, String)]) -> Vec<u8> {
    let mut sorted: BTreeMap<u32, String> = BTreeMap::new();
    for (key, text) in entries {
        sorted.entry(joaat(key)).or_insert_with(|| text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect());
    }
    let first = 8 + 8 * sorted.len() + 8;
    let mut index = vec![];
    let mut texts = vec![];
    for (hash, text) in &sorted {
        index.extend(hash.to_le_bytes());
        index.extend(((first + texts.len()) as u32).to_le_bytes());
        texts.extend(text.as_bytes());
        texts.push(0);
    }
    let mut out = MAGIC.to_vec();
    out.extend((sorted.len() as u32).to_le_bytes());
    out.extend(index);
    out.extend(MAGIC);
    out.extend(((first + texts.len()) as u32).to_le_bytes());
    out.extend(texts);
    out
}

/// `(hash, text)` in the order of the file. `None` for anything the description above does not allow.
pub fn read(b: &[u8]) -> Option<Vec<(u32, String)>> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?));
    if !b.starts_with(MAGIC) {
        return None;
    }
    let second = (u32_at(4)? as usize).checked_mul(8)?.checked_add(8)?;
    if b.get(second..second.checked_add(4)?)? != MAGIC || u32_at(second + 4)? as usize != b.len() {
        return None;
    }
    let mut out: Vec<(u32, String)> = vec![];
    for at in (8..second).step_by(8) {
        let (hash, from) = (u32_at(at)?, u32_at(at + 4)? as usize);
        if from < second + 8 || out.last().is_some_and(|l| l.0 >= hash) {
            return None;
        }
        let text = b.get(from..)?;
        let text = &text[..text.iter().position(|c| *c == 0)?];
        out.push((hash, String::from_utf8(text.to_vec()).ok()?));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(k: &str, t: &str) -> (String, String) {
        (k.into(), t.into())
    }

    #[test]
    fn two_texts_byte_for_byte() {
        // VEH = 0x4103B703, ACME = 0x81102871: given in the other order, written by hash
        let b = write(&[e("acme", "Ac"), e("VEH", "Car")]);
        #[rustfmt::skip]
        let want = [
            b'2', b'T', b'X', b'G', 2, 0, 0, 0,
            0x03, 0xB7, 0x03, 0x41, 32, 0, 0, 0,
            0x71, 0x28, 0x10, 0x81, 36, 0, 0, 0,
            b'2', b'T', b'X', b'G', 39, 0, 0, 0,
            b'C', b'a', b'r', 0, b'A', b'c', 0,
        ];
        assert_eq!(b, want);
        assert_eq!(read(&b).unwrap(), [(0x4103_B703, "Car".to_string()), (0x8110_2871, "Ac".to_string())]);
    }

    #[test]
    fn what_is_written_reads_back() {
        let many: Vec<_> = (0..200).map(|i| e(&format!("KEY{i}"), &format!("Zürich 日本 {i}"))).collect();
        let back = read(&write(&many)).unwrap();
        assert!(back.windows(2).all(|w| w[0].0 < w[1].0), "sorted by hash");
        for (k, t) in &many {
            assert_eq!(back.iter().find(|x| x.0 == joaat(k)).map(|x| &x.1), Some(t));
        }
        assert_eq!(read(&write(&[])).unwrap(), []);
        assert_eq!(read(&write(&[e("a", "one\0two\n"), e("A", "other")])).unwrap(), [(joaat("a"), "one two ".to_string())]);
    }

    #[test]
    fn damaged_tables_are_refused() {
        let good = write(&[e("VEH", "Car"), e("ACME", "Ac")]);
        for n in 0..good.len() {
            assert!(read(&good[..n]).is_none(), "cut at {n}");
        }
        // a huge count, an offset outside, the wrong order
        for (at, v) in [(4, u32::MAX), (12, 5000), (12, 0), (8, u32::MAX)] {
            let mut b = good.clone();
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            assert!(read(&b).is_none(), "{at} {v}");
        }
    }
}
