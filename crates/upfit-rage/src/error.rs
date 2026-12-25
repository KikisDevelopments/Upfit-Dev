//! Error type for the whole crate.

use thiserror::Error;

/// Result alias.
pub type Result<T> = std::result::Result<T, Error>;

/// Everything that can go wrong while reading or writing a RAGE resource.
#[derive(Debug, Error)]
pub enum Error {
    #[error("not an RSC7 resource (magic {0:#010x})")]
    BadMagic(u32),
    #[error("file too short: {0}")]
    Truncated(&'static str),
    #[error("deflate stream error: {0}")]
    Decompress(String),
    #[error("decompressed size {got} does not match page flags size {expected}")]
    SizeMismatch { expected: usize, got: usize },
    #[error("pointer {ptr:#x} (+{len} bytes) is outside the resource while reading {what}")]
    BadPointer { ptr: u64, len: usize, what: &'static str },
    #[error("unexpected resource version {got} for {what} (expected {expected})")]
    Version { what: &'static str, expected: u32, got: u32 },
    #[error("invalid data in {what}: {msg}")]
    Invalid { what: &'static str, msg: String },
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The file asks for more than a size, count or depth limit allows.
    #[error("{0}")]
    Limit(#[from] upfit_limits::LimitError),
}

impl Error {
    pub(crate) fn invalid(what: &'static str, msg: impl Into<String>) -> Self {
        Error::Invalid { what, msg: msg.into() }
    }
}
