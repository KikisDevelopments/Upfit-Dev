//! Why a check gave no answer.

use std::fmt;

/// `Display` is one plain sentence for the user. It never holds text from the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No connection to the server.
    NoConnection,
    TimedOut,
    /// The system did not accept the server's certificate, or no encryption both sides know.
    NotSecure,
    /// The server answered with this HTTP status.
    Status(u32),
    /// A redirect that is not https, leads to an unknown host, or is one too many.
    Redirect,
    TooBig,
    BadSignature,
    /// Signed, but not a manifest this version understands.
    BadManifest,
    /// Written for a later Upfit.
    NewerFormat,
    /// Older than what was announced before.
    Outdated,
    /// This version cannot be replaced directly by the new one.
    TooOld,
    /// The answer to a download is not the file in the manifest.
    WrongFile,
    /// The file could not be written.
    Disk,
    /// macOS and Linux: the system has no `curl`.
    Unsupported,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoConnection => "Upfit could not reach the update server.",
            Self::TimedOut => "The update server took too long to answer.",
            Self::NotSecure => "Upfit could not make a secure connection to the update server.",
            Self::Status(404) => "The update server has no update information.",
            Self::Status(code) => return write!(f, "The update server answered with error {code}."),
            Self::Redirect => "The update server sent Upfit to an address it does not accept.",
            Self::TooBig => "The update server's answer was too long and was not read.",
            Self::BadSignature => "The update information is not signed by Upfit and was ignored.",
            Self::BadManifest => "The update information could not be read.",
            Self::NewerFormat => "The update information is for a newer Upfit. Please look at the download page.",
            Self::Outdated => "The update server sent old update information, which was ignored.",
            Self::TooOld => "This version is too old to be updated directly. Please use the download page.",
            Self::WrongFile => "The downloaded file is not the one that was announced and was deleted.",
            Self::Disk => "The download could not be saved.",
            Self::Unsupported => "Upfit uses the program curl to check for updates, and this system does not have it.",
        })
    }
}

impl std::error::Error for Failure {}
