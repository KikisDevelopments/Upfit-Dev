//! Error types.

use crate::hash::BlobHash;
use std::fmt;
use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error on {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path} is not a valid Upfit project file: {msg}")]
    Format { path: PathBuf, msg: String },
    #[error("{path} was written by a newer Upfit (format {found}, this build reads <= {supported})")]
    TooNew { path: PathBuf, found: u32, supported: u32 },
    #[error("project integrity check failed: {0}")]
    Integrity(IntegrityReport),
    #[error("injected fault at step #{index} ({step})")]
    InjectedFault { index: usize, step: String },
    #[error("operation not applicable: {0}")]
    Op(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io { path: path.into(), source }
    }
    pub fn format(path: impl Into<PathBuf>, msg: impl Into<String>) -> Self {
        Error::Format { path: path.into(), msg: msg.into() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobKind {
    Mesh,
    Texture,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobProblemKind {
    /// File does not exist.
    Missing,
    /// File exists but its content hashes to something else (bit rot,
    /// truncated copy, hand-edited file).
    HashMismatch { actual: BlobHash },
    /// File exists but cannot be decoded (bad header, decompression error,
    /// size mismatch).
    Corrupt(String),
    /// I/O error while reading.
    Unreadable(String),
}

/// One blob referenced by scene.json that could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobProblem {
    pub kind: BlobKind,
    /// Index into `Scene::meshes` / `Scene::textures`.
    pub index: usize,
    /// Mesh / texture name (for the user-facing message).
    pub name: String,
    pub hash: BlobHash,
    pub path: PathBuf,
    pub problem: BlobProblemKind,
}

impl fmt::Display for BlobProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            BlobKind::Mesh => "mesh",
            BlobKind::Texture => "texture",
        };
        let why = match &self.problem {
            BlobProblemKind::Missing => "file missing".to_string(),
            BlobProblemKind::HashMismatch { actual } => format!("content hash mismatch (file hashes to {actual})"),
            BlobProblemKind::Corrupt(m) => format!("corrupt: {m}"),
            BlobProblemKind::Unreadable(m) => format!("unreadable: {m}"),
        };
        write!(f, "{what} #{} {:?} -> {}: {why}", self.index, self.name, self.path.display())
    }
}

/// All blob problems found while opening/verifying a project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrityReport {
    pub problems: Vec<BlobProblem>,
}

impl IntegrityReport {
    pub fn is_ok(&self) -> bool {
        self.problems.is_empty()
    }
}

impl fmt::Display for IntegrityReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} blob(s) missing or corrupt (open with OpenOptions {{ best_effort: true, .. }} to load the rest, or recover() a snapshot):",
            self.problems.len()
        )?;
        for p in &self.problems {
            write!(f, "\n  {p}")?;
        }
        Ok(())
    }
}
