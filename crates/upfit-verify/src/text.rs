//! Bytes -> text: encoding detection (UTF-8 with or without a byte order mark, UTF-16 LE / BE,
//! single-byte text as a last resort) and the way back, so a fix keeps the file's encoding.

use serde::Serialize;

/// How the bytes were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Not valid UTF-8: every byte above 127 was read as Latin-1.
    SingleByte,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 with a byte order mark",
            Encoding::Utf16Le => "UTF-16 (little endian)",
            Encoding::Utf16Be => "UTF-16 (big endian)",
            Encoding::SingleByte => "single-byte text (not UTF-8)",
        }
    }
}

/// A decoded file.
#[derive(Debug, Clone)]
pub struct Text {
    pub text: String,
    pub encoding: Encoding,
    /// A UTF-16 file without a byte order mark, or with broken surrogates / an odd length.
    pub damaged: bool,
}

/// NUL bytes in the first part of a file that is not UTF-16: binary, do not read as text.
pub fn looks_binary(b: &[u8]) -> bool {
    if matches!(b, [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]) {
        return false;
    }
    let head = &b[..b.len().min(1024)];
    let nul = head.iter().filter(|c| **c == 0).count();
    nul > 0 && utf16_guess(head).is_none()
}

/// UTF-16 without a mark: `<` or whitespace first and nearly every second byte zero.
fn utf16_guess(b: &[u8]) -> Option<Encoding> {
    if b.len() < 8 {
        return None;
    }
    let n = b.len() / 2;
    let even = b.iter().step_by(2).filter(|c| **c == 0).count();
    let odd = b.iter().skip(1).step_by(2).filter(|c| **c == 0).count();
    if odd * 10 >= n * 9 && even * 10 < n {
        Some(Encoding::Utf16Le)
    } else if even * 10 >= n * 9 && odd * 10 < n {
        Some(Encoding::Utf16Be)
    } else {
        None
    }
}

fn utf16(b: &[u8], le: bool) -> (String, bool) {
    let units = b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) });
    let mut damaged = b.len() % 2 != 0;
    let s = char::decode_utf16(units)
        .map(|r| {
            r.unwrap_or_else(|_| {
                damaged = true;
                char::REPLACEMENT_CHARACTER
            })
        })
        .collect();
    (s, damaged)
}

/// Decode a file. Never fails: the worst case is [`Encoding::SingleByte`].
pub fn decode(b: Vec<u8>) -> Text {
    match b.as_slice() {
        [0xEF, 0xBB, 0xBF, rest @ ..] => {
            if let Ok(s) = std::str::from_utf8(rest) {
                return Text { text: s.to_string(), encoding: Encoding::Utf8Bom, damaged: false };
            }
            Text { text: rest.iter().map(|c| *c as char).collect(), encoding: Encoding::SingleByte, damaged: true }
        }
        [0xFF, 0xFE, rest @ ..] => {
            let (text, damaged) = utf16(rest, true);
            Text { text, encoding: Encoding::Utf16Le, damaged }
        }
        [0xFE, 0xFF, rest @ ..] => {
            let (text, damaged) = utf16(rest, false);
            Text { text, encoding: Encoding::Utf16Be, damaged }
        }
        _ => {
            if let Some(e) = utf16_guess(&b[..b.len().min(1024)]) {
                let (text, _) = utf16(&b, e == Encoding::Utf16Le);
                return Text { text, encoding: e, damaged: true };
            }
            match String::from_utf8(b) {
                Ok(text) => Text { text, encoding: Encoding::Utf8, damaged: false },
                Err(e) => Text { text: e.as_bytes().iter().map(|c| *c as char).collect(), encoding: Encoding::SingleByte, damaged: false },
            }
        }
    }
}

/// Encode text back the way [`decode`] found it. `None` when that would lose something
/// (damaged input), so the caller refuses to write.
pub fn encode(t: &str, like: &Text) -> Option<Vec<u8>> {
    if like.damaged {
        return None;
    }
    Some(match like.encoding {
        Encoding::Utf8 => t.as_bytes().to_vec(),
        Encoding::Utf8Bom => [&[0xEF, 0xBB, 0xBF], t.as_bytes()].concat(),
        Encoding::Utf16Le => [0xFF, 0xFE].into_iter().chain(t.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        Encoding::Utf16Be => [0xFE, 0xFF].into_iter().chain(t.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
        Encoding::SingleByte => t.chars().map(|c| u8::try_from(c as u32).ok()).collect::<Option<Vec<u8>>>()?,
    })
}

/// Lines of a file around a finding, for reading only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Excerpt {
    /// (line number from 1, text)
    pub lines: Vec<(u32, String)>,
}

/// Characters shown of one line: some files are one line of many megabytes.
const LINE_CHARS: usize = 220;

/// `around` lines before and after `line`. A very long line is cut to the part around `column`.
pub fn excerpt(path: &std::path::Path, line: u32, column: u32, around: u32) -> std::io::Result<Excerpt> {
    if std::fs::metadata(path)?.len() as usize > crate::reader::MAX_BYTES {
        return Err(std::io::Error::other("the file is larger than 64 MB"));
    }
    let b = std::fs::read(path)?;
    if looks_binary(&b) {
        return Err(std::io::Error::other("this is not a text file"));
    }
    let t = decode(b).text;
    let t = t.strip_suffix('\n').unwrap_or(&t);
    let first = line.saturating_sub(around).max(1);
    let lines = t
        .split('\n')
        .enumerate()
        .skip(first as usize - 1)
        .take((line + around + 1).saturating_sub(first) as usize)
        .map(|(i, l)| {
            let n = i as u32 + 1;
            let from = if n == line { (column as usize).saturating_sub(LINE_CHARS / 2) } else { 0 };
            let mut c = l.trim_end_matches('\r').chars().skip(from).map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control());
            let mut s: String = c.by_ref().take(LINE_CHARS).collect();
            if c.next().is_some() {
                s.push('…');
            }
            (n, if from > 0 { format!("…{s}") } else { s })
        })
        .collect();
    Ok(Excerpt { lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let s = "<a>caf\u{e9}</a>\r\n";
        for b in [
            s.as_bytes().to_vec(),
            [&[0xEF, 0xBB, 0xBF], s.as_bytes()].concat(),
            [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
            [0xFE, 0xFF].into_iter().chain(s.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
            s.chars().map(|c| c as u8).collect::<Vec<u8>>(),
        ] {
            let t = decode(b.clone());
            assert_eq!(t.text, s, "{:?}", t.encoding);
            assert_eq!(encode(&t.text, &t).unwrap(), b);
        }
    }

    #[test]
    fn unmarked_utf16_is_read_but_never_rewritten() {
        let b: Vec<u8> = "<Model></Model>".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let t = decode(b);
        assert_eq!((t.text.as_str(), t.encoding), ("<Model></Model>", Encoding::Utf16Le));
        assert!(encode("x", &t).is_none());
        assert!(looks_binary(b"RSC7\0\0\0\x01abc"));
        assert!(!looks_binary(b"<a/>"));
    }
}
