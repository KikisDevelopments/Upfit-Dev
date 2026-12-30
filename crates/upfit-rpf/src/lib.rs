//! Reader and writer for RPF7 archives (`.rpf`, `dlc.rpf`).
//!
//! Clean-room: written from a description of the format. This crate holds no keys.
//!
//! - Unencrypted archives: [`Archive::open`]. New ones, always unencrypted: [`ArchiveWriter`].
//! - AES: [`Archive::open_with`] and the key from the user's own game program ([`KeySource`]).
//! - NG, the cipher of the PC game's own archives: never. Like AES without a key it is the ordinary result
//!   [`Error::Encrypted`], known from the 16 bytes of the header.
//!
//! ```text
//! +0        header       magic "7FPR", entry count, names length + name shift, encryption marker
//! +16       entries      16 bytes each; entry 0 is the root folder
//! +16+16n   names        zero-terminated
//! k*512     file data    all positions count from the archive's own first byte, also when it is nested
//! ```
//!
//! ```no_run
//! let archive = upfit_rpf::Archive::open("dlc.rpf")?;
//! for car in archive.find_vehicles().vehicles {
//!     let yft = archive.read(car.yft)?; // a complete RSC7 file, ready for `upfit_rage::Yft::read`
//!     println!("{}: {} bytes", car.name, yft.len());
//! }
//! # Ok::<(), upfit_rpf::Error>(())
//! ```
//!
//! Opening reads the tables of the archive and of every archive inside it, not the files. Everything in the file is a
//! claim: sizes and positions are checked against the bytes present before anything is allocated.
// The allocation counter of the tests needs `unsafe`.
#![cfg_attr(not(test), forbid(unsafe_code))]

mod key;
mod source;
mod table;
mod vehicles;
mod writer;

#[cfg(test)]
mod aes_tests;

use std::fmt;
use std::io::{Read, Seek};
use std::ops::Range;
use std::path::Path;

pub use key::KeySource;
#[cfg(feature = "test-key")]
pub use key::TEST_PROGRAM;
use source::Source;
pub use upfit_limits::LimitError;
use upfit_limits::{read_up_to, Budget, Limits, DEFLATE_MAX_RATIO, MIB};
pub use vehicles::{Pack, Vehicle};
pub use writer::{ArchiveWriter, Content, Existing, Store, WriteError, Written};

/// Archives inside archives: this many levels below the opened file are read.
pub const MAX_NESTING: usize = 8;
/// Most table entries of the opened archive and all archives inside it together.
pub const MAX_ENTRIES: usize = 500_000;
/// Most bytes that the tables and the full paths made from them may take, all archives together.
pub const MAX_LISTING: u64 = 128 * MIB;
/// Largest file [`Archive::read`] returns.
pub const MAX_FILE: u64 = 1024 * MIB;
/// Longest name of one entry, in bytes.
pub const MAX_NAME: usize = 255;

const READ: Limits = Limits { single_alloc: MAX_FILE, total: 2 * MAX_FILE, ratio: 1, floor: 2 * MAX_FILE };

pub type Result<T> = std::result::Result<T, Error>;

/// The cipher named by the header of an encrypted archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    Aes,
    /// The game's own cipher, normal for the archives of the PC game.
    Ng,
}

impl fmt::Display for Encryption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Encryption::Aes => "AES",
            Encryption::Ng => "NG",
        })
    }
}

/// Why one file of a readable archive cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// The entry says its data is encrypted, or it is a game script (`.ysc`), which always is.
    Encrypted,
    /// The data would lie past the end of the archive: a damaged or incomplete download.
    PastEnd,
    /// The data would lie inside the archive's own table.
    InTable,
    /// A field of the entry has a value the format does not know.
    BadField(&'static str),
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Blocked::Encrypted => f.write_str("the file is encrypted"),
            Blocked::PastEnd => f.write_str("the file lies past the end of the archive (damaged or incomplete download)"),
            Blocked::InTable => f.write_str("the file lies inside the archive's table of contents"),
            Blocked::BadField(what) => write!(f, "invalid {what}"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this archive is encrypted ({0}); Upfit cannot open it")]
    Encrypted(Encryption),
    #[error("this archive is encrypted (AES), and the key from the game program does not open it")]
    WrongKey,
    #[error("the key for encrypted archives was not found in this game program")]
    KeyNotFound,
    #[error("not an RPF7 archive (it starts with {0:02x?})")]
    NotRpf7([u8; 4]),
    #[error("unknown encryption marker {0:#010x}; Upfit cannot open this archive")]
    UnknownMarker(u32),
    #[error("this is an archive for a game console; Upfit reads PC archives only")]
    Console,
    #[error("damaged archive: {0}")]
    Damaged(&'static str),
    #[error("the archive inside is stored compressed or encrypted, so it was not opened")]
    PackedArchive,
    #[error("{0} table entries belong to no folder and are not listed")]
    Unlisted(usize),
    #[error("{path}: {why}")]
    Blocked { path: String, why: Blocked },
    #[error("{0} is a folder, not a file")]
    Folder(String),
    #[error("{path}: cannot be decompressed ({why})")]
    Decompress { path: String, why: String },
    #[error("{0}")]
    Limit(#[from] LimitError),
    #[error("cannot read the archive: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    /// An archive inside this one whose table was read: its files are its [`Archive::children`].
    Archive,
    /// Metas, XML, text and everything else that is not a game resource.
    Binary {
        compressed: bool,
    },
    /// `.yft`, `.ytd`, ...; the page flags are the words `upfit_rage::PageFlags` decodes.
    Resource {
        system_flags: u32,
        graphics_flags: u32,
    },
}

/// One folder or file.
#[derive(Debug)]
pub struct Entry {
    /// Path from the opened archive, through nested archives: `x64/vehicles.rpf/car.yft`. The root has an empty path.
    /// A label for people and for [`Archive::find`]: names come from the file, so do not use it as a disk path.
    pub path: String,
    pub kind: Kind,
    /// Position of the stored data in the **opened** file.
    pub offset: u64,
    /// Bytes the data takes in the archive.
    pub stored_size: u64,
    /// Bytes [`Archive::read`] returns. For a resource that is the loose RSC7 file, not the inflated pages.
    pub size: u64,
    /// The stored data is encrypted and [`Archive::read`] decrypts it. Only in AES archives opened with a key.
    pub encrypted: bool,
    /// `Some` when the file is listed but cannot be read.
    pub blocked: Option<Blocked>,
    children: Range<usize>,
}

impl Entry {
    /// Last part of the path.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
    /// Path of the folder or archive the entry lies in.
    pub fn parent(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(p, _)| p)
    }
    pub fn is_file(&self) -> bool {
        self.kind != Kind::Folder
    }
    /// Resource type version (162 `.yft`, 13 `.ytd`), which the entry keeps in the top bits of the page flags.
    pub fn resource_version(&self) -> Option<u32> {
        match self.kind {
            Kind::Resource { system_flags, graphics_flags } => Some((system_flags >> 28) << 4 | graphics_flags >> 28),
            _ => None,
        }
    }
}

/// Something that is wrong with a part of an archive while the rest is usable.
#[derive(Debug)]
pub struct Problem {
    pub path: String,
    pub error: Error,
}

/// An opened archive with the listing of everything in it.
#[derive(Debug)]
pub struct Archive {
    source: Source,
    key: Option<KeySource>,
    entries: Vec<Entry>,
    problems: Vec<Problem>,
}

impl Archive {
    /// Open an archive on disk, for reading only.
    pub fn open(path: impl AsRef<Path>) -> Result<Archive> {
        Archive::from_reader(std::fs::File::open(path)?)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Archive> {
        Archive::from_reader(std::io::Cursor::new(bytes))
    }

    pub fn from_reader(reader: impl Read + Seek + Send + 'static) -> Result<Archive> {
        Archive::new(reader, None)
    }

    /// Like [`Archive::open`], and AES-encrypted archives open too, the outer one or any inside. The archive shares the key
    /// until it is dropped.
    pub fn open_with(path: impl AsRef<Path>, key: &KeySource) -> Result<Archive> {
        Archive::from_reader_with(std::fs::File::open(path)?, key)
    }

    pub fn from_reader_with(reader: impl Read + Seek + Send + 'static, key: &KeySource) -> Result<Archive> {
        Archive::new(reader, Some(key.clone()))
    }

    fn new(reader: impl Read + Seek + Send + 'static, key: Option<KeySource>) -> Result<Archive> {
        let source = Source::new(reader)?;
        let (entries, problems) = table::read_all(&source, key.as_ref())?;
        Ok(Archive { source, key, entries, problems })
    }

    /// Everything, folders included; a folder comes before its contents. The first one is the root.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Files that are listed but unreadable, and nested archives that could not be opened (for example because they are
    /// encrypted). Such an archive stays in the listing as [`Kind::Binary`].
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// What lies directly in a folder or nested archive.
    pub fn children(&self, entry: &Entry) -> &[Entry] {
        self.entries.get(entry.children.clone()).unwrap_or(&[])
    }

    /// Entry at `path`, with `/` or `\\` between the parts; upper and lower case are the same.
    pub fn find(&self, path: &str) -> Option<&Entry> {
        let mut at = self.entries.first()?;
        for part in path.split(['/', '\\']).filter(|p| !p.is_empty()) {
            at = self.children(at).iter().find(|e| e.name().eq_ignore_ascii_case(part))?;
        }
        Some(at)
    }

    /// The bytes of a file as it would lie on disk: a compressed file is inflated; a resource gets the RSC7 header a loose
    /// file has (built from its entry) in front of its stored data, which stays compressed; a nested archive comes whole.
    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        if let Some(why) = entry.blocked {
            return Err(Error::Blocked { path: entry.path.clone(), why });
        }
        let budget = Budget::new(READ, 0);
        budget.charge("file in the archive", entry.stored_size)?;
        match entry.kind {
            Kind::Folder => Err(Error::Folder(entry.path.clone())),
            Kind::Archive | Kind::Binary { compressed: false } => self.stored(entry),
            Kind::Binary { compressed: true } => {
                let want = budget.inflated("file in the archive", entry.size, entry.stored_size as usize, DEFLATE_MAX_RATIO)?;
                let bad = |why: String| Error::Decompress { path: entry.path.clone(), why };
                let stored = self.stored(entry)?;
                // one byte more than declared, to notice a stream that goes on
                let data = read_up_to("file in the archive", flate2::read::DeflateDecoder::new(&stored[..]), want + 1)?.map_err(|e| bad(e.to_string()))?;
                if data.len() != want {
                    let than = if data.len() > want { "more" } else { "less" };
                    return Err(bad(format!("it holds {than} than the {want} bytes the archive declares")));
                }
                Ok(data)
            }
            Kind::Resource { system_flags, graphics_flags } => {
                // the 16 bytes in front are never encrypted, but they are replaced here anyway
                let mut data = self.stored(entry)?;
                let words = [u32::from_le_bytes(*b"RSC7"), entry.resource_version().unwrap_or(0), system_flags, graphics_flags];
                for (to, word) in data.as_chunks_mut::<4>().0.iter_mut().zip(words) {
                    *to = word.to_le_bytes();
                }
                Ok(data)
            }
        }
    }

    /// The bytes in the archive, decrypted.
    fn stored(&self, entry: &Entry) -> Result<Vec<u8>> {
        let mut data = self.source.read(entry.offset, entry.stored_size)?;
        if entry.encrypted {
            let key = self.key.as_ref().ok_or(Error::Encrypted(Encryption::Aes))?;
            key.decrypt(&mut data);
        }
        Ok(data)
    }

    /// The cars of an add-on pack, matched by file name.
    pub fn find_vehicles(&self) -> Pack<'_> {
        vehicles::find(&self.entries)
    }
}
