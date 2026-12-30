//! Header, entry table and names of an archive and of the archives inside it, as one listing.

use upfit_limits::{check_count, check_depth, Budget, Limits};

use crate::key::KeySource;
use crate::source::Source;
use crate::{Blocked, Encryption, Entry, Error, Kind, Problem, Result, MAX_ENTRIES, MAX_LISTING, MAX_NAME, MAX_NESTING};

pub const MAGIC: [u8; 4] = *b"7FPR";
pub const RECORD: u64 = 16;
pub const BLOCK: u64 = 512;
pub const FOLDER: u32 = 0x7FFF_FF00;
/// Stored size of a resource whose real size does not fit the field.
pub const SIZE_ELSEWHERE: u64 = 0xFF_FFFF;

const LISTING: Limits = Limits { single_alloc: MAX_LISTING, total: MAX_LISTING, ratio: 1, floor: MAX_LISTING };

#[derive(Debug, PartialEq)]
struct Header {
    entries: u32,
    names_len: u32,
    name_shift: u32,
    aes: bool,
}

impl Header {
    /// The marker is judged before the other fields, so an encrypted archive is named as such whatever else is in it.
    fn parse(b: &[u8], has_key: bool) -> Result<Header> {
        let magic = [b[0], b[1], b[2], b[3]];
        if magic != MAGIC {
            return Err(Error::NotRpf7(magic));
        }
        let aes = match word(b, 3) {
            0 | 0x4E45_504F => false, // none, "OPEN"
            0x0FFF_FFF9 if has_key => true,
            0x0FFF_FFF9 => return Err(Error::Encrypted(Encryption::Aes)),
            0x0FEF_FFFF => return Err(Error::Encrypted(Encryption::Ng)),
            other => return Err(Error::UnknownMarker(other)),
        };
        let names = word(b, 2);
        if names >> 31 != 0 {
            return Err(Error::Console);
        }
        Ok(Header { entries: word(b, 1), names_len: names & 0x0FFF_FFFF, name_shift: names >> 28, aes })
    }
}

/// 32-bit word `i` of a header or entry record.
fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])
}

/// An archive that is still to be read: its place in the opened file and the entry its contents belong to.
struct Place {
    start: u64,
    len: u64,
    owner: usize,
    depth: usize,
}

struct Listing<'a> {
    source: &'a Source,
    key: Option<&'a KeySource>,
    budget: Budget,
    /// Table entries read so far, listed or not.
    records: usize,
    entries: Vec<Entry>,
    problems: Vec<Problem>,
}

pub fn read_all(source: &Source, key: Option<&KeySource>) -> Result<(Vec<Entry>, Vec<Problem>)> {
    let root = Entry { path: String::new(), kind: Kind::Folder, offset: 0, stored_size: 0, size: 0, encrypted: false, blocked: None, children: 0..0 };
    let mut l = Listing { source, key, budget: Budget::new(LISTING, 0), records: 0, entries: vec![root], problems: Vec::new() };
    let mut todo = l.read_archive(&Place { start: 0, len: source.len, owner: 0, depth: 0 })?;
    while let Some(place) = todo.pop() {
        let (entries, problems) = (l.entries.len(), l.problems.len());
        let result = check_depth("archives inside archives", place.depth, MAX_NESTING).map_err(Error::Limit).map(|()| l.read_archive(&place));
        let error = match result {
            Ok(Ok(more)) => {
                l.entries[place.owner].kind = Kind::Archive;
                todo.extend(more);
                continue;
            }
            // a limit on everything together, or a failing disk, is not the fault of one nested archive
            Ok(Err(e @ (Error::Limit(_) | Error::Io(_)))) => return Err(e),
            Ok(Err(e)) | Err(e) => e,
        };
        l.entries.truncate(entries);
        l.problems.truncate(problems);
        l.entries[place.owner].children = 0..0;
        l.problem(place.owner, error);
    }
    Ok((l.entries, l.problems))
}

impl Listing<'_> {
    fn problem(&mut self, entry: usize, error: Error) {
        self.problems.push(Problem { path: self.entries[entry].path.clone(), error });
    }

    /// Append the contents of one archive to the listing. Returns the archives found inside it.
    fn read_archive(&mut self, place: &Place) -> Result<Vec<Place>> {
        if place.len < RECORD {
            return Err(Error::Damaged("it is shorter than an archive header"));
        }
        let header = Header::parse(&self.source.read(place.start, RECORD)?, self.key.is_some())?;
        let records_len = header.entries as u64 * RECORD;
        let table_end = RECORD + records_len + header.names_len as u64;
        if table_end > place.len {
            return Err(Error::Damaged("its table of contents is longer than the file"));
        }
        self.budget.charge("archive tables", table_end)?;
        self.records += header.entries as usize;
        check_count("files in the archive", self.records, MAX_ENTRIES)?;
        let mut table = self.source.read(place.start + RECORD, records_len + header.names_len as u64)?;
        if let Some(key) = self.key.filter(|_| header.aes) {
            // Records and names are encrypted separately, but the records end with a whole block.
            key.decrypt(&mut table);
        }
        let (records, names) = table.split_at(records_len as usize);
        let records = records.as_chunks::<{ RECORD as usize }>().0;

        let root = records.first().filter(|r| word(*r, 1) == FOLDER).ok_or(if header.aes {
            Error::WrongKey
        } else {
            Error::Damaged("its first entry is not a folder")
        })?;
        let mut folders = vec![(place.owner, word(root, 2), word(root, 3))];
        let mut nested = Vec::new();
        // Every entry has one parent and the root has none. That also rules out loops.
        let mut listed = vec![false; records.len()];
        listed[0] = true;
        while let Some((owner, first, count)) = folders.pop() {
            let start = self.entries.len();
            for i in (first as usize..).take(count as usize) {
                let record = records.get(i).ok_or(Error::Damaged("a folder lists entries outside the table"))?;
                if std::mem::replace(&mut listed[i], true) {
                    return Err(Error::Damaged("an entry belongs to two folders"));
                }
                let name_at = if word(record, 1) == FOLDER { word(record, 0) } else { word(record, 0) & 0xFFFF };
                let name = name(names, (name_at as u64) << header.name_shift)?;
                let path = self.path(owner, &name)?;
                let at = self.entries.len();
                let entry = self.entry(record, path, place, table_end, header.aes)?;
                let (blocked, encrypted) = (entry.blocked, entry.encrypted);
                self.entries.push(entry);
                let entry = &self.entries[at];
                if entry.kind == Kind::Folder {
                    folders.push((at, word(record, 2), word(record, 3)));
                } else if let Some(why) = blocked {
                    let path = entry.path.clone();
                    self.problem(at, Error::Blocked { path, why });
                } else if name.to_ascii_lowercase().ends_with(".rpf") {
                    match entry.kind {
                        Kind::Binary { compressed: false } if !encrypted => {
                            nested.push(Place { start: entry.offset, len: entry.stored_size, owner: at, depth: place.depth + 1 })
                        }
                        _ => self.problem(at, Error::PackedArchive),
                    }
                }
            }
            self.entries[owner].children = start..self.entries.len();
        }
        let unlisted = listed.iter().filter(|l| !**l).count();
        if unlisted > 0 {
            self.problem(place.owner, Error::Unlisted(unlisted));
        }
        Ok(nested)
    }

    /// Path of `name` in `owner`. Charged, because nested folders can make long paths from a small table.
    fn path(&self, owner: usize, name: &str) -> Result<String> {
        let parent = &self.entries[owner].path;
        let len = parent.len() + 1 + name.len();
        self.budget.charge("paths in the archive", len as u64)?;
        let mut path = String::with_capacity(len);
        path.push_str(parent);
        if !parent.is_empty() {
            path.push('/');
        }
        path.push_str(name);
        Ok(path)
    }

    fn entry(&self, record: &[u8], path: String, place: &Place, table_end: u64, aes: bool) -> Result<Entry> {
        let mut e = Entry { path, kind: Kind::Folder, offset: 0, stored_size: 0, size: 0, encrypted: false, blocked: None, children: 0..0 };
        if word(record, 1) == FOLDER {
            return Ok(e);
        }
        let field = |at: usize| record[at] as u64 | (record[at + 1] as u64) << 8 | (record[at + 2] as u64) << 16;
        let (stored, block) = (field(2), field(5));
        // data `len` bytes long at `at` (from the archive's first byte)
        let misplaced = |at: u64, len: u64| {
            if len == 0 {
                None
            } else if at + len > place.len {
                Some(Blocked::PastEnd)
            } else if at < table_end {
                Some(Blocked::InTable)
            } else {
                None
            }
        };
        if block >> 23 == 0 {
            let at = block * BLOCK;
            let size = word(record, 2) as u64;
            // stored size 0 means "not compressed"
            (e.stored_size, e.size, e.offset) = (if stored == 0 { size } else { stored }, size, place.start + at);
            e.kind = Kind::Binary { compressed: stored != 0 };
            e.blocked = match word(record, 3) {
                0 => misplaced(at, e.stored_size),
                1 if aes => {
                    e.encrypted = true;
                    misplaced(at, e.stored_size)
                }
                1 => Some(Blocked::Encrypted),
                _ => Some(Blocked::BadField("encryption field")),
            };
        } else {
            let at = (block & 0x7F_FFFF) * BLOCK;
            e.kind = Kind::Resource { system_flags: word(record, 2), graphics_flags: word(record, 3) };
            (e.stored_size, e.offset) = (stored, place.start + at);
            e.blocked = misplaced(at, stored);
            if stored == SIZE_ELSEWHERE && e.blocked.is_none() {
                // 16 MB and more: the size is spread over the 16 bytes in front of the data
                let b = self.source.read(e.offset, RECORD)?;
                e.stored_size = u32::from_le_bytes([b[7], b[14], b[5], b[2]]) as u64;
                e.blocked = if e.stored_size < SIZE_ELSEWHERE { Some(Blocked::BadField("size of a large resource")) } else { misplaced(at, e.stored_size) };
            }
            if e.stored_size < RECORD {
                e.blocked = Some(Blocked::BadField("size of a resource"));
            }
            if e.path.to_ascii_lowercase().ends_with(".ysc") {
                e.encrypted = aes;
                if !aes {
                    e.blocked = Some(Blocked::Encrypted);
                }
            }
            e.size = e.stored_size;
        }
        Ok(e)
    }
}

/// The zero-terminated name at `at`. Bytes that are not UTF-8 are taken as Latin-1, so no two names become equal.
fn name(names: &[u8], at: u64) -> Result<String> {
    let rest = usize::try_from(at).ok().and_then(|at| names.get(at..)).ok_or(Error::Damaged("a name lies outside the name table"))?;
    let len = rest.iter().take(MAX_NAME + 1).position(|b| *b == 0).ok_or(Error::Damaged("a name is too long or has no end"))?;
    let raw = &rest[..len];
    if raw.is_empty() || raw == b"." || raw == b".." || raw.iter().any(|b| *b < 0x20 || matches!(b, b'/' | b'\\' | b':' | 0x7F)) {
        return Err(Error::Damaged("a name is empty or holds characters that are not allowed"));
    }
    Ok(std::str::from_utf8(raw).map_or_else(|_| raw.iter().map(|b| *b as char).collect(), str::to_owned))
}
