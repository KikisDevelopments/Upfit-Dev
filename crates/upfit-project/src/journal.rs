//! `history/journal.log`: append-only, line-oriented undo journal.
//!
//! ```text
//! <16 hex xxh3-64 of json> <json>\n
//! ```
//! First line is a header `{"t":"header","journal_id":..,"next_seq":..}`;
//! the rest are `{"t":"do","seq":N,"op":{..}}`, `{"t":"undo","seq":N}`,
//! `{"t":"redo","seq":N}`. Replaying the entries rebuilds the undo/redo
//! stacks; entries with `seq` greater than the scene's `state.journal_seq`
//! are edits made after the last save and are re-applied on open (crash
//! recovery). A torn or corrupt line ends the journal (everything before it
//! is kept, the file is truncated to the good prefix).
//!
//! After each save the journal is compacted (atomically rewritten): the undo
//! and redo stacks are re-encoded as `seq: 0` entries (= history, never
//! re-applied) and trimmed to `settings.undo_limit`.

use crate::atomic::{atomic_write, FaultInjector};
use crate::error::{Error, Result};
use crate::hash::line_checksum;
use crate::ops::Op;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const JOURNAL_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Entry {
    Header { journal_id: String, format_version: u32, next_seq: u64 },
    Do { seq: u64, op: Op },
    Undo { seq: u64 },
    Redo { seq: u64 },
}

impl Entry {
    pub fn seq(&self) -> u64 {
        match self {
            Entry::Header { .. } => 0,
            Entry::Do { seq, .. } | Entry::Undo { seq } | Entry::Redo { seq } => *seq,
        }
    }
}

pub fn encode_line(e: &Entry) -> Vec<u8> {
    let json = serde_json::to_string(e).expect("journal entry serializes");
    let mut line = format!("{:016x} ", line_checksum(json.as_bytes())).into_bytes();
    line.extend_from_slice(json.as_bytes());
    line.push(b'\n');
    line
}

/// Result of reading a journal file.
#[derive(Debug, Default)]
pub struct Parsed {
    pub journal_id: Option<String>,
    pub format_version: u32,
    pub header_next_seq: u64,
    /// (entry, byte offset where the line starts)
    pub entries: Vec<(Entry, u64)>,
    /// Length of the valid prefix in bytes.
    pub good_len: u64,
    /// Total file length.
    pub file_len: u64,
    /// Why parsing stopped early (torn tail, checksum mismatch, ...).
    pub problem: Option<String>,
}

pub fn parse(bytes: &[u8]) -> Parsed {
    let mut p = Parsed { file_len: bytes.len() as u64, ..Default::default() };
    let mut off = 0usize;
    let mut lineno = 0;
    while off < bytes.len() {
        lineno += 1;
        let Some(nl) = bytes[off..].iter().position(|&b| b == b'\n') else {
            p.problem = Some(format!("line {lineno}: torn (no newline; crash during append), {} bytes dropped", bytes.len() - off));
            break;
        };
        let line = &bytes[off..off + nl];
        let parsed = (|| -> std::result::Result<Entry, String> {
            if line.len() < 18 || line[16] != b' ' {
                return Err("malformed line".into());
            }
            let sum = std::str::from_utf8(&line[..16]).map_err(|e| e.to_string())?;
            let sum = u64::from_str_radix(sum, 16).map_err(|e| e.to_string())?;
            let json = &line[17..];
            if line_checksum(json) != sum {
                return Err("checksum mismatch".into());
            }
            serde_json::from_slice::<Entry>(json).map_err(|e| format!("bad entry: {e}"))
        })();
        match parsed {
            Ok(e) => {
                if p.journal_id.is_none() {
                    match &e {
                        Entry::Header { journal_id, format_version, next_seq } => {
                            p.journal_id = Some(journal_id.clone());
                            p.format_version = *format_version;
                            p.header_next_seq = *next_seq;
                        }
                        _ => {
                            p.problem = Some(format!("line {lineno}: journal does not start with a header"));
                            break;
                        }
                    }
                } else {
                    p.entries.push((e, off as u64));
                }
            }
            Err(msg) => {
                p.problem = Some(format!("line {lineno}: {msg}; {} bytes dropped", bytes.len() - off));
                break;
            }
        }
        off += nl + 1;
        p.good_len = off as u64;
    }
    p
}

/// Open journal: identity, sequence counter, undo/redo stacks, append handle.
pub struct Journal {
    pub path: PathBuf,
    pub id: String,
    pub next_seq: u64,
    pub undo: Vec<Op>,
    pub redo: Vec<Op>,
    pub fsync: bool,
    file: Option<File>,
}

impl Journal {
    pub fn new(path: PathBuf, id: String, next_seq: u64, fsync: bool) -> Self {
        Journal { path, id, next_seq: next_seq.max(1), undo: Vec::new(), redo: Vec::new(), fsync, file: None }
    }

    /// Seq of the last entry written (the scene state's `journal_seq`).
    pub fn last_seq(&self) -> u64 {
        self.next_seq - 1
    }

    fn take_seq(&mut self) -> u64 {
        let s = self.next_seq;
        self.next_seq += 1;
        s
    }

    fn append_entry(&mut self, e: &Entry) -> Result<()> {
        if self.file.is_none() {
            if !self.path.exists() {
                self.rewrite(usize::MAX, &FaultInjector::none())?;
            }
            let f = OpenOptions::new().append(true).open(&self.path).map_err(|e| Error::io(&self.path, e))?;
            self.file = Some(f);
        }
        let line = encode_line(e);
        let f = self.file.as_mut().unwrap();
        let r = f.write_all(&line).and_then(|_| f.flush()).and_then(|_| if self.fsync { f.sync_data() } else { Ok(()) });
        if let Err(err) = r {
            self.file = None;
            return Err(Error::io(&self.path, err));
        }
        Ok(())
    }

    /// Journal a newly executed op (clears the redo stack).
    pub fn record_do(&mut self, op: Op) -> Result<()> {
        let seq = self.take_seq();
        self.append_entry(&Entry::Do { seq, op: op.clone() })?;
        self.undo.push(op);
        self.redo.clear();
        Ok(())
    }

    pub fn record_undo(&mut self) -> Result<()> {
        let seq = self.take_seq();
        self.append_entry(&Entry::Undo { seq })?;
        let op = self.undo.pop().expect("undo stack checked by caller");
        self.redo.push(op);
        Ok(())
    }

    pub fn record_redo(&mut self) -> Result<()> {
        let seq = self.take_seq();
        self.append_entry(&Entry::Redo { seq })?;
        let op = self.redo.pop().expect("redo stack checked by caller");
        self.undo.push(op);
        Ok(())
    }

    /// Atomically rewrite the journal as header + the current stacks (all
    /// `seq: 0`), keeping at most `undo_limit` undo entries.
    pub fn rewrite(&mut self, undo_limit: usize, fault: &FaultInjector) -> Result<()> {
        if self.undo.len() > undo_limit {
            let cut = self.undo.len() - undo_limit;
            self.undo.drain(..cut);
        }
        let mut out = encode_line(&Entry::Header {
            journal_id: self.id.clone(),
            format_version: JOURNAL_FORMAT_VERSION,
            next_seq: self.next_seq,
        });
        for op in &self.undo {
            out.extend(encode_line(&Entry::Do { seq: 0, op: op.clone() }));
        }
        for op in self.redo.iter().rev() {
            out.extend(encode_line(&Entry::Do { seq: 0, op: op.clone() }));
        }
        for _ in &self.redo {
            out.extend(encode_line(&Entry::Undo { seq: 0 }));
        }
        self.file = None; // re-open after the rename
        if let Some(dir) = self.path.parent() {
            crate::atomic::ensure_dir(dir, fault)?;
        }
        atomic_write(&self.path, &out, fault)
    }

    /// Drop the append handle (e.g. before truncating/backing up the file).
    pub fn close(&mut self) {
        self.file = None;
    }
}

/// Copy a journal aside (`history/journal-<stamp>.log.bak`) before it is
/// truncated or replaced, so nothing is ever thrown away silently.
pub fn backup(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let stamp = crate::time::stamp(std::time::SystemTime::now());
    let dst = path.with_file_name(format!("journal-{stamp}.log.bak"));
    std::fs::copy(path, &dst).ok().map(|_| dst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::NodeId;

    #[test]
    fn parse_stops_at_torn_tail() {
        let mut b = encode_line(&Entry::Header { journal_id: "j".into(), format_version: 1, next_seq: 1 });
        let op = Op::Rename { node: NodeId(1), from: "a".into(), to: "b".into() };
        b.extend(encode_line(&Entry::Do { seq: 1, op: op.clone() }));
        let good = b.len();
        let l2 = encode_line(&Entry::Do { seq: 2, op });
        b.extend_from_slice(&l2[..l2.len() / 2]);
        let p = parse(&b);
        assert_eq!(p.journal_id.as_deref(), Some("j"));
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.good_len as usize, good);
        assert!(p.problem.unwrap().contains("torn"));
        // flipped byte -> checksum mismatch
        let mut c = b[..good].to_vec();
        let n = c.len() - 5;
        c[n] ^= 0x20;
        let p = parse(&c);
        assert_eq!(p.entries.len(), 0);
        assert!(p.problem.unwrap().contains("checksum"));
    }
}
