use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {msg}")]
    Io { path: PathBuf, msg: String },
    #[error("{0}")]
    Project(#[from] upfit_project::Error),
    #[error("asset not found: {0}")]
    NotFound(String),
    #[error("{path}: {msg}")]
    Format { path: PathBuf, msg: String },
    /// Insert refused (e.g. siren limit); nothing was changed.
    #[error("not done: {0}")]
    Refused(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, e: impl std::fmt::Display) -> Error {
        Error::Io { path: path.into(), msg: e.to_string() }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
