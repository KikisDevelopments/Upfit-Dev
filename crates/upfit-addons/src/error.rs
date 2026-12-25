use upfit_sdk::ManifestError;

pub type Result<T> = std::result::Result<T, AddonError>;

/// Every add-on failure is a value; the host never panics or hangs on a broken add-on.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AddonError {
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("no add-on `{0}`")]
    NotFound(String),
    #[error("{0}")]
    Manifest(#[from] ManifestError),
    #[error("i/o: {0}")]
    Io(String),
    #[error("install: {0}")]
    Install(String),
    /// Lua error (syntax, runtime, sandbox violation such as `io.open`). `message` = what went
    /// wrong, with the script's file and line; `traceback` = Lua's call stack, for a details view.
    #[error("add-on `{addon}`: {message}")]
    Script { addon: String, message: String, traceback: Option<String> },
    /// Instruction / time / memory budget exceeded.
    #[error("add-on `{addon}` exceeded its {what} limit")]
    Limit { addon: String, what: String },
    /// The script returned data of the wrong shape.
    #[error("add-on `{addon}` returned bad data: {message}")]
    Data { addon: String, message: String },
    #[error("add-on `{0}` lacks capability `{1}`")]
    Capability(String, String),
    /// v2: the host refused an action (bad edit, missing capability, no consent).
    #[error("add-on `{addon}`: {message}")]
    Refused { addon: String, message: String },
    #[error("project: {0}")]
    Project(String),
}

impl From<std::io::Error> for AddonError {
    fn from(e: std::io::Error) -> Self {
        AddonError::Io(e.to_string())
    }
}
