//! Builds a new, unencrypted archive. An archive that exists is never opened for writing.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use upfit_limits::{check_count, check_depth, read_up_to, LimitError};

use crate::table::{BLOCK, FOLDER, MAGIC, RECORD, SIZE_ELSEWHERE};
use crate::{Archive, Entry, Kind, MAX_ENTRIES, MAX_FILE, MAX_NAME, MAX_NESTING};

const OPEN: u32 = 0x4E45_504F;
const MAX_PATH: usize = 1024;
/// Not used, nor anything after it: the field has 23 bits, and with all of them set a small file reads as a folder.
const MAX_BLOCK: u64 = 0x7F_FFFF;
/// Files that are resources in every pack. Without a resource header they are locked or damaged.
const RESOURCES: [&str; 5] = [".yft", ".ytd", ".ydr", ".ydd", ".ybn"];

/// Where the bytes of a file come from. A file on disk is read when the archive is written.
#[derive(Debug, Clone)]
pub enum Content {
    Bytes(Vec<u8>),
    File(PathBuf),
}

/// How a file is kept in the archive. A finished archive (`.rpf`) is always kept as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Store {
    /// By content and name: resource, audio (`.awc`) as it is, everything else deflated.
    Auto,
    Deflated,
    /// Not compressed.
    Stored,
    /// A loose RSC7 file.
    Resource,
}

/// What to do when the target exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    Refuse,
    /// Put the finished and checked archive in its place.
    Replace,
}

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("{path}: {why}")]
    Path { path: String, why: &'static str },
    #[error("{0} is in the archive twice")]
    Twice(String),
    #[error("{path}: {why}")]
    Content { path: String, why: &'static str },
    #[error("too large for an archive: {0}")]
    TooLarge(&'static str),
    #[error("{} exists already", .0.display())]
    Exists(PathBuf),
    /// The finished file did not read back as what went in. The target was not touched.
    #[error("the new archive failed its check and was discarded: {0}")]
    Check(String),
    #[error("{0}")]
    Limit(#[from] LimitError),
    #[error("{}: {error}", .path.display())]
    Io { path: PathBuf, error: std::io::Error },
}

type Result<T> = std::result::Result<T, WriteError>;

/// What was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    /// Files, without the archives built from folders.
    pub files: usize,
    /// Size of the archive.
    pub bytes: u64,
}

/// Sorted by name in byte order, as the format needs. A folder with a name in `.rpf` is an archive.
type Folder = BTreeMap<String, Node>;

#[derive(Debug)]
enum Node {
    Folder(Folder),
    File(Content, Store),
}

/// Collects files, then writes them as one new archive.
///
/// Paths are those of [`crate::Entry`]: `x64/vehicles.rpf/car.yft` makes the archive `vehicles.rpf` inside. Names are
/// written in lower case, as in the packs seen so far.
#[derive(Debug, Default)]
pub struct ArchiveWriter {
    root: Folder,
    entries: usize,
}

impl ArchiveWriter {
    pub fn new() -> ArchiveWriter {
        ArchiveWriter::default()
    }

    pub fn add(&mut self, path: &str, content: Content, store: Store) -> Result<()> {
        let (parents, name) = split(path)?;
        let folder = self.folder(path, &parents)?;
        if folder.contains_key(&name) {
            return Err(WriteError::Twice(path.to_owned()));
        }
        folder.insert(name, Node::File(content, store));
        self.entries += 1;
        Ok(check_count("files in the archive", self.entries, MAX_ENTRIES)?)
    }

    /// Only needed for a folder, or an archive inside, that stays empty.
    pub fn add_folder(&mut self, path: &str) -> Result<()> {
        let (mut parts, name) = split(path)?;
        parts.push(name);
        self.folder(path, &parts).map(|_| ())
    }

    /// The folder at `parts`, made where it is missing.
    fn folder(&mut self, path: &str, parts: &[String]) -> Result<&mut Folder> {
        check_depth("archives inside archives", parts.iter().filter(|p| p.ends_with(".rpf")).count(), MAX_NESTING)?;
        let mut at = &mut self.root;
        for part in parts {
            self.entries += usize::from(!at.contains_key(part));
            match at.entry(part.clone()).or_insert_with(|| Node::Folder(Folder::new())) {
                Node::Folder(f) => at = f,
                Node::File(..) => return Err(WriteError::Path { path: path.to_owned(), why: "a file has the name of a folder in this path" }),
            }
        }
        check_count("files in the archive", self.entries, MAX_ENTRIES)?;
        Ok(at)
    }

    /// Write to a temporary file next to `target`, read it back, compare every file, and only then give it its name.
    pub fn write_to(&self, target: impl AsRef<Path>, existing: Existing) -> Result<Written> {
        let target = target.as_ref();
        let exists = || WriteError::Exists(target.to_owned());
        if existing == Existing::Refuse && target.symlink_metadata().is_ok() {
            return Err(exists());
        }
        let io = |error| WriteError::Io { path: target.to_owned(), error };
        if target.file_name().is_none() {
            return Err(io(ErrorKind::InvalidInput.into()));
        }
        let (temp, file) = Temp::create(target.parent().unwrap_or(Path::new(""))).map_err(io)?;
        let mut out = Out { file, path: target, done: Vec::new() };
        let bytes = out.archive(0, "", &self.root)?;
        out.file.set_len(bytes).and_then(|()| out.file.sync_all()).map_err(io)?;
        let Out { file, done, .. } = out;
        drop(file);
        check(&temp.0, &done)?;
        match existing {
            Existing::Replace => fs::rename(&temp.0, target).map_err(io)?,
            Existing::Refuse => publish_new(&temp.0, target)?,
        }
        Ok(Written { files: done.iter().filter(|d| d.what != What::Folder).count(), bytes })
    }
}

/// Give `temp` the name `target`, but never replace a file that appeared there in the meantime.
fn publish_new(temp: &Path, target: &Path) -> Result<()> {
    // a link does not replace; some drives have no links
    match fs::hard_link(temp, target) {
        Ok(()) => Ok(()),
        Err(_) if target.symlink_metadata().is_ok() => Err(WriteError::Exists(target.to_owned())),
        Err(_) => fs::rename(temp, target).map_err(|error| WriteError::Io { path: target.to_owned(), error }),
    }
}

/// Folders and name of a path, checked and in lower case.
fn split(path: &str) -> Result<(Vec<String>, String)> {
    let bad = |why| WriteError::Path { path: path.chars().take(MAX_PATH).collect(), why };
    if path.len() > MAX_PATH {
        return Err(bad("the path is too long"));
    }
    let mut parts = Vec::new();
    for part in path.split(['/', '\\']) {
        if part.is_empty() || part.len() > MAX_NAME {
            return Err(bad("a name in it is empty or too long"));
        }
        if part.ends_with(['.', ' ']) || part.bytes().any(|b| !(0x20..0x7F).contains(&b) || b":*?\"<>|".contains(&b)) {
            return Err(bad("a name in it has characters that are not allowed"));
        }
        parts.push(part.to_ascii_lowercase());
    }
    let name = parts.pop().unwrap_or_default();
    Ok((parts, name))
}

/// The temporary file. Removed on drop, unless it was renamed.
struct Temp(PathBuf);

impl Temp {
    fn create(folder: &Path) -> std::io::Result<(Temp, File)> {
        let mut n = 0;
        loop {
            let path = folder.join(format!(".upfit-rpf-{}-{n}.tmp", std::process::id()));
            match OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((Temp(path), file)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists && n < 1000 => n += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    /// Also an archive built from a folder.
    Folder,
    /// An archive added as a finished file. Its contents are its own affair.
    Finished,
    Binary,
    Resource,
}

/// What has to be found again at `path`.
struct Done {
    path: String,
    what: What,
    sha256: [u8; 32],
}

/// One line of a table while it is built.
struct Row<'a> {
    name: &'a str,
    path: String,
    /// What has to be written for it: `None` for a folder.
    node: Option<&'a Node>,
    words: [u32; 4],
}

struct Out<'a> {
    file: File,
    /// For messages.
    path: &'a Path,
    done: Vec<Done>,
}

impl Out<'_> {
    fn put(&mut self, at: u64, bytes: &[u8]) -> Result<()> {
        let r = self.file.seek(SeekFrom::Start(at)).and_then(|_| self.file.write_all(bytes));
        r.map_err(|error| WriteError::Io { path: self.path.to_owned(), error })
    }

    /// Write `root` as an archive that begins at `start`. Returns its length in whole blocks.
    fn archive(&mut self, start: u64, prefix: &str, root: &Folder) -> Result<u64> {
        let (mut rows, names) = table(prefix, root)?;
        let mut end = (RECORD + rows.len() as u64 * RECORD + names.len() as u64).next_multiple_of(BLOCK);
        for (i, row) in rows.iter_mut().enumerate() {
            let folder = |path: &str| Done { path: path.to_owned(), what: What::Folder, sha256: [0; 32] };
            let stored = match row.node {
                None if i == 0 => 0,
                None => {
                    self.done.push(folder(&row.path));
                    0
                }
                Some(Node::Folder(inside)) => {
                    let block = block(end)?;
                    let len = self.archive(start + end, &row.path, inside)?;
                    row.words[1] = block << 8;
                    row.words[2] = u32::try_from(len).map_err(|_| WriteError::TooLarge("an archive inside"))?;
                    self.done.push(folder(&row.path));
                    len
                }
                Some(Node::File(content, store)) => self.file(start + end, block(end)?, row, content, *store)?,
            };
            end = (end + stored).next_multiple_of(BLOCK);
        }
        let mut head = MAGIC.to_vec();
        for word in [rows.len() as u32, names.len() as u32, OPEN].iter().chain(rows.iter().flat_map(|r| &r.words)) {
            head.extend(word.to_le_bytes());
        }
        head.extend(names);
        self.put(start, &head)?;
        Ok(end)
    }

    /// Write one file, complete its row, and return the bytes it takes.
    fn file(&mut self, at: u64, block: u32, row: &mut Row, content: &Content, store: Store) -> Result<u64> {
        let path = row.path.clone();
        let bad = |why| WriteError::Content { path: path.clone(), why };
        let data = load(content)?;
        let name = row.name;
        let archive = name.ends_with(".rpf");
        let store = match store {
            _ if archive => {
                if !data.starts_with(&MAGIC) || store == Store::Resource {
                    return Err(bad("it is not an archive"));
                }
                Store::Stored
            }
            Store::Auto if data.starts_with(b"RSC7") => Store::Resource,
            Store::Auto if RESOURCES.iter().any(|e| name.ends_with(e)) => return Err(bad("it has no resource header; it may be locked or damaged")),
            Store::Auto if name.ends_with(".awc") => Store::Stored,
            Store::Auto => Store::Deflated,
            other => other,
        };
        let what = match store {
            Store::Resource => What::Resource,
            _ if archive => What::Finished,
            _ => What::Binary,
        };
        let size = data.len() as u32; // `load` allows no more than MAX_FILE
        let mut set_place = |stored: u32| {
            row.words[0] |= stored << 16;
            row.words[1] = stored >> 16 | block << 8;
        };
        let taken = if store == Store::Resource {
            let (mut head, system, graphics) = resource_head(&data).map_err(bad)?;
            if name.ends_with(".ysc") {
                return Err(bad("game scripts cannot be written"));
            }
            set_place(size.min(SIZE_ELSEWHERE as u32));
            row.words[1] |= 1 << 31;
            (row.words[2], row.words[3]) = (system, graphics);
            if size as u64 >= SIZE_ELSEWHERE {
                [head[7], head[14], head[5], head[2]] = size.to_le_bytes();
            }
            self.put(at, &head)?;
            self.put(at + head.len() as u64, &data[head.len()..])?;
            data.len()
        } else {
            let packed = if store == Store::Deflated && !data.is_empty() { deflate(&data) } else { Vec::new() };
            // stored size 0 means "not compressed", also for what does not fit the 24 bits
            let compressed = !packed.is_empty() && packed.len() as u64 <= SIZE_ELSEWHERE;
            set_place(if compressed { packed.len() as u32 } else { 0 });
            row.words[2] = size;
            let body = if compressed { &packed[..] } else { &data[..] };
            self.put(at, body)?;
            body.len()
        };
        self.done.push(Done { path, what, sha256: Sha256::digest(&data).into() });
        Ok(taken as u64)
    }
}

/// The 16 bytes in front of a loose resource, and its two words of page flags.
fn resource_head(data: &[u8]) -> std::result::Result<([u8; 16], u32, u32), &'static str> {
    let Some(head) = data.first_chunk::<16>().filter(|h| h.starts_with(b"RSC7")) else { return Err("it is not a resource file") };
    let word = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    let (version, system, graphics) = (word(4), word(8), word(12));
    // the archive keeps the version only in the flags
    if version != (system >> 28) << 4 | graphics >> 28 {
        return Err("its version does not match its page flags");
    }
    Ok((*head, system, graphics))
}

/// Block number of a position in an archive.
fn block(at: u64) -> Result<u32> {
    let block = at / BLOCK;
    if block >= MAX_BLOCK {
        return Err(WriteError::TooLarge("more than 4 GB"));
    }
    Ok(block as u32)
}

/// Rows and names of one archive. The children of a folder stand together; the first row is the root.
fn table<'a>(prefix: &str, root: &'a Folder) -> Result<(Vec<Row<'a>>, Vec<u8>)> {
    let mut rows = vec![Row { name: "", path: prefix.to_owned(), node: None, words: [0; 4] }];
    let mut folders = VecDeque::from([(0, root)]);
    while let Some((at, folder)) = folders.pop_front() {
        rows[at].words = [0, FOLDER, rows.len() as u32, folder.len() as u32];
        for (name, node) in folder {
            let parent = &rows[at].path;
            let path = if parent.is_empty() { name.clone() } else { format!("{parent}/{name}") };
            let node = match node {
                Node::Folder(inside) if !name.ends_with(".rpf") => {
                    folders.push_back((rows.len(), inside));
                    None
                }
                _ => Some(node),
            };
            rows.push(Row { name, path, node, words: [0; 4] });
        }
    }
    let mut names = Vec::new();
    let mut known = HashMap::new();
    for row in &mut rows {
        let at = *known.entry(row.name).or_insert(names.len());
        if at == names.len() {
            names.extend(row.name.as_bytes());
            names.push(0);
        }
        if row.node.is_some() && at > 0xFFFF {
            return Err(WriteError::TooLarge("the names of one archive take more than 64 KB"));
        }
        row.words[0] = at as u32;
    }
    names.resize(names.len().next_multiple_of(RECORD as usize), 0);
    Ok((rows, names))
}

fn load(content: &Content) -> Result<Cow<'_, [u8]>> {
    let check_size = |need: u64| {
        if need > MAX_FILE {
            return Err(LimitError::Single { what: "file for the archive", need, limit: MAX_FILE });
        }
        Ok(())
    };
    match content {
        Content::Bytes(b) => {
            check_size(b.len() as u64)?;
            Ok(Cow::Borrowed(b))
        }
        Content::File(path) => {
            let io = |error| WriteError::Io { path: path.clone(), error };
            let mut file = File::open(path).map_err(io)?;
            let len = file.metadata().map_err(io)?.len();
            check_size(len)?;
            let data = read_up_to("file for the archive", &mut file, len as usize)?.map_err(io)?;
            Ok(Cow::Owned(data))
        }
    }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    // memory to memory: cannot fail, and the check of the finished archive would notice
    let _ = flate2::read::DeflateEncoder::new(data, flate2::Compression::default()).read_to_end(&mut out);
    out
}

/// Read the archive at `path` back and compare it with what went in: every file, and nothing else.
fn check(path: &Path, done: &[Done]) -> Result<()> {
    let bad = |what: String| WriteError::Check(what);
    let archive = Archive::open(path).map_err(|e| bad(e.to_string()))?;
    let finished: HashSet<&str> = done.iter().filter(|d| d.what == What::Finished).map(|d| d.path.as_str()).collect();
    let inside_finished = |p: &str| p.match_indices('/').any(|(i, _)| finished.contains(&p[..i]));
    let found: HashMap<&str, &Entry> = archive.entries().iter().skip(1).filter(|e| !inside_finished(&e.path)).map(|e| (e.path.as_str(), e)).collect();
    if found.len() != done.len() {
        return Err(bad(format!("{} entries instead of {}", found.len(), done.len())));
    }
    for d in done {
        let wrong = |why: &str| bad(format!("{}: {why}", d.path));
        let entry = found.get(d.path.as_str()).ok_or_else(|| wrong("missing"))?;
        let right_kind = match d.what {
            What::Folder => matches!(entry.kind, Kind::Folder | Kind::Archive),
            What::Finished => matches!(entry.kind, Kind::Archive | Kind::Binary { .. }),
            What::Binary => matches!(entry.kind, Kind::Binary { .. }),
            What::Resource => matches!(entry.kind, Kind::Resource { .. }),
        };
        if !right_kind {
            return Err(wrong("wrong kind"));
        }
        if d.what != What::Folder {
            let data = archive.read(entry).map_err(|e| bad(e.to_string()))?;
            if <[u8; 32]>::from(Sha256::digest(&data)) != d.sha256 {
                return Err(wrong("different contents"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name in the build folder, removed at the end.
    fn scratch(name: &str) -> Temp {
        Temp(std::env::current_exe().unwrap().with_file_name(format!("{name}-{}.tmp", std::process::id())))
    }

    #[test]
    fn the_last_block_is_not_used() {
        assert_eq!(block(0x7F_FFFE * 512).unwrap(), 0x7F_FFFE);
        assert!(matches!(block(0x7F_FFFF * 512), Err(WriteError::TooLarge(_))));
    }

    #[test]
    fn a_new_name_never_replaces_a_file() {
        let (temp, target) = (scratch("publish-a"), scratch("publish-b"));
        fs::write(&temp.0, "new").unwrap();
        fs::write(&target.0, "old").unwrap();
        assert!(matches!(publish_new(&temp.0, &target.0), Err(WriteError::Exists(_))));
        assert_eq!(fs::read(&target.0).unwrap(), b"old");
    }

    #[test]
    fn the_check_notices_changes() {
        let target = scratch("check");
        let mut out = Out { file: File::create(&target.0).unwrap(), path: &target.0, done: Vec::new() };
        let mut w = ArchiveWriter::new();
        w.add("a/one.txt", Content::Bytes(b"first".to_vec()), Store::Stored).unwrap();
        w.add("b.rpf/two.txt", Content::Bytes(vec![7; 500]), Store::Deflated).unwrap();
        w.add("three.ysc", Content::Bytes(vec![1]), Store::Stored).unwrap();
        let len = out.archive(0, "", &w.root).unwrap();
        out.file.set_len(len).unwrap();
        let mut done = out.done;
        drop(out.file);
        check(&target.0, &done).unwrap();
        let good = fs::read(&target.0).unwrap();
        let why = |b: &[u8], done: &[Done]| {
            fs::write(&target.0, b).unwrap();
            match check(&target.0, done) {
                Err(WriteError::Check(why)) => why,
                other => panic!("{other:?}"),
            }
        };
        let at = |text: &[u8]| good.windows(text.len()).position(|w| w == text).unwrap();
        for (at, expected) in [(at(b"first"), "different contents"), (at(b"one.txt"), "missing"), (0, "not an RPF7"), (at(b"b.rpf") + 4, "entries instead of")]
        {
            let mut b = good.clone();
            b[at] ^= 1;
            let why = why(&b, &done);
            assert!(why.contains(expected), "{why}");
        }
        assert!(why(&good, &done[1..]).contains("entries instead of"));
        // the archive inside becomes unreadable
        let mut b = good.clone();
        b[at(b"b.rpf") + 512 - at(b"b.rpf") % 512] = 0;
        why(&b, &done);
        // a plain file marked as encrypted: listed, but blocked
        let mut b = good.clone();
        let row = (1..=5).map(|i| i * 16).find(|r| good[r + 16 + 4..r + 16 + 8] != [0, 0xFF, 0xFF, 0x7F] && good[r + 16 + 8] == 1).unwrap() + 16;
        b[row + 12] = 1;
        assert!(why(&b, &done).contains("encrypted"));
        let i = done.iter().position(|d| d.what == What::Binary).unwrap();
        done[i].what = What::Resource;
        assert!(why(&good, &done).contains("wrong kind"));
    }
}
