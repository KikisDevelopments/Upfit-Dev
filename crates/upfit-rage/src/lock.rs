//! The author lock of Upfit: a small record inside a `.yft` that the game ignores.
//!
//! It is Upfit's own format (`UPFT`), 16-byte aligned, the last content of the system segment:
//!
//! ```text
//! +0   u32   magic "UPFT"
//! +4   u16   version (1)
//! +6   u16   flags (bit 0 = locked, the others are 0)
//! +8   u16   author length n (0..=256)
//! +10  n     author, UTF-8
//! +..  32    key id (sha256 of the author's public key; zeros = anonymous)
//! +..  64    Ed25519 signature (zeros = unsigned)
//! +..  u64   time, unix seconds
//! +..        zeros up to a multiple of 16
//! ```
//!
//! ZModeler's own lock is a different mark. The crate `upfit-lockmark` recognises it, and also sets it on Upfit's locked
//! exports so that ZModeler refuses them (`upfit_export::lock::seal`).
//!
//! A lock is a request by the author, not a protection: any tool can ignore or remove it. The
//! signature field is there for provenance and tamper evidence, not for access control. Version
//! 1 writes unsigned records and does not verify signatures.

pub const UPFIT_MAGIC: [u8; 4] = *b"UPFT";
pub const UPFIT_VERSION: u16 = 1;
/// Longest author name stored (bytes).
pub const MAX_AUTHOR: usize = 256;
const FLAG_LOCKED: u16 = 1;
/// Version numbers above this are taken as ordinary data that happens to start with the magic
/// (a texture or bone name), not as a record.
const MAX_PLAUSIBLE_VERSION: u16 = 15;

/// Result of looking for one kind of record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found<T> {
    None,
    Record(T),
    /// A record is there but does not have the known layout (why).
    Unrecognised(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpfitRecord {
    /// Offset in the inflated resource.
    pub offset: usize,
    pub locked: bool,
    pub author: Option<String>,
    pub key_id: [u8; 32],
    pub signature: [u8; 64],
    /// Unix seconds.
    pub time: u64,
}

/// What a locked export records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LockInfo {
    pub author: Option<String>,
    /// Unix seconds; the same `LockInfo` always produces the same record.
    pub time: u64,
}

impl LockInfo {
    /// `author` (blank = none) with the current time.
    pub fn now(author: Option<&str>) -> LockInfo {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        LockInfo { author: author.map(str::trim).filter(|a| !a.is_empty()).map(str::to_string), time }
    }
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}
// ------------------------------------------------------------------------------- Upfit

/// The Upfit record of a locked export (unsigned).
pub fn upfit_record(info: &LockInfo) -> Vec<u8> {
    let mut a = info.author.as_deref().unwrap_or("").replace(char::is_control, " ");
    let mut cut = a.len().min(MAX_AUTHOR);
    while !a.is_char_boundary(cut) {
        cut -= 1;
    }
    a.truncate(cut);
    let mut v = UPFIT_MAGIC.to_vec();
    v.extend(UPFIT_VERSION.to_le_bytes());
    v.extend(FLAG_LOCKED.to_le_bytes());
    v.extend((a.len() as u16).to_le_bytes());
    v.extend(a.as_bytes());
    v.extend([0u8; 32 + 64]);
    v.extend(info.time.to_le_bytes());
    v.resize(v.len().next_multiple_of(16), 0);
    v
}

fn parse_upfit(d: &[u8], off: usize) -> Result<UpfitRecord, String> {
    let short = || "the record is cut short".to_string();
    let version = u16_at(d, off + 4).ok_or_else(short)?;
    if version != UPFIT_VERSION {
        return Err(format!("record version {version} is not known"));
    }
    let flags = u16_at(d, off + 6).ok_or_else(short)?;
    if flags & !FLAG_LOCKED != 0 {
        return Err(format!("record flags {flags:#06x} are not known"));
    }
    let n = u16_at(d, off + 8).ok_or_else(short)? as usize;
    if n > MAX_AUTHOR {
        return Err(format!("author length {n} is out of range"));
    }
    let a = off + 10;
    let end = a + n + 32 + 64 + 8;
    let body = d.get(a..off + (end - off).next_multiple_of(16)).ok_or_else(short)?;
    let author = std::str::from_utf8(&body[..n]).ok().filter(|s| !s.contains(char::is_control)).ok_or("the author name is not readable text")?;
    let rest = &body[n..];
    if rest[104..].iter().any(|b| *b != 0) {
        return Err("the record does not end where it should".into());
    }
    Ok(UpfitRecord {
        offset: off,
        locked: flags & FLAG_LOCKED != 0,
        author: (!author.is_empty()).then(|| author.to_string()),
        key_id: rest[..32].try_into().expect("32 bytes"),
        signature: rest[32..96].try_into().expect("64 bytes"),
        time: u64::from_le_bytes(rest[96..104].try_into().expect("8 bytes")),
    })
}

/// Find the Upfit record in an inflated resource: every 16-byte aligned magic with a plausible
/// version is checked; a locked record wins, then an unreadable one, then an open one.
pub fn find_upfit(d: &[u8]) -> Found<UpfitRecord> {
    let mut best = Found::None;
    for off in (0..d.len()).step_by(16) {
        if !d[off..].starts_with(&UPFIT_MAGIC) || !u16_at(d, off + 4).is_some_and(|v| (1..=MAX_PLAUSIBLE_VERSION).contains(&v)) {
            continue;
        }
        match parse_upfit(d, off) {
            Ok(r) if r.locked => return Found::Record(r),
            Ok(r) if best == Found::None => best = Found::Record(r),
            Ok(_) => {}
            Err(e) => best = Found::Unrecognised(e),
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> LockInfo {
        LockInfo { author: Some("Jörg".into()), time: 1_766_000_000 }
    }
    #[test]
    fn upfit_record_reads_back_and_tampering_shows() {
        let rec = upfit_record(&info());
        assert_eq!(rec.len() % 16, 0);
        let mut d = vec![0u8; 0x60];
        d.extend(&rec);
        d.extend([0; 32]);
        let Found::Record(r) = find_upfit(&d) else { panic!() };
        assert_eq!((r.offset, r.locked, r.author.as_deref(), r.time, r.key_id, r.signature), (0x60, true, Some("Jörg"), 1_766_000_000, [0; 32], [0; 64]));
        for (at, v) in [(4, 2u8), (6, 3), (7, 1), (8, 0xFF), (9, 0xFF), (10, 1), (rec.len() - 1, 9)] {
            let mut t = d.clone();
            t[0x60 + at] = v;
            assert!(matches!(find_upfit(&t), Found::Unrecognised(_)), "byte {at}");
        }
        assert!(matches!(find_upfit(&d[..0x60 + 40]), Found::Unrecognised(_)), "cut short");
        let mut t = d.clone();
        t[0x66] = 0;
        assert!(matches!(find_upfit(&t), Found::Record(r) if !r.locked));
        // names that start with the magic are not records
        for s in [&b"UPFT_lightbar\0"[..], b"UPFT\0", b"UPFT"] {
            let mut t = vec![0u8; 0x100];
            t[0x20..0x20 + s.len()].copy_from_slice(s);
            assert_eq!(find_upfit(&t), Found::None);
        }
    }

    #[test]
    fn long_author_is_cut_at_a_character() {
        let rec = upfit_record(&LockInfo { author: Some("é".repeat(200) + "x"), time: 1 });
        let Found::Record(r) = find_upfit(&rec) else { panic!() };
        assert_eq!(r.author.unwrap(), "é".repeat(128));
        assert!(matches!(find_upfit(&upfit_record(&LockInfo::default())), Found::Record(r) if r.author.is_none() && r.locked));
    }

    #[test]
    fn short_and_random_input_never_panics() {
        let mut x = 1u32;
        let d: Vec<u8> = (0..5000)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        for n in (0..400).chain([5000]) {
            assert_eq!(find_upfit(&d[..n]), Found::None);
        }
    }
}
