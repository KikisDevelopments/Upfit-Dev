//! Why a check gave no answer, or an update was not installed.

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

    // From here on only while an update is installed, see `Updater`.
    /// The connection broke or stalled after the first bytes of the installer.
    Interrupted,
    /// The server does not have the installer.
    Missing,
    NoSpace,
    /// The install key has not signed this manifest: not yet, or not any more.
    NotApproved,
    /// The version the user was told about is no longer in the manifest.
    Withdrawn,
    /// The same version or an older one.
    NotNewer,
    /// No code signature, one Windows does not accept, or not the one of Upfit's signing profile.
    Publisher,
    /// This Upfit runs as administrator.
    Elevated,
    /// The folder for the download is a link, or others can write to it.
    Folder,
    /// Not on this system.
    WindowsOnly,
    /// This is not the copy the installer made: unpacked from the zip, or built from the source.
    Portable,
    /// The user does not want updates to be installed from inside Upfit.
    SwitchedOff,
    /// Upfit still works on this.
    Busy(&'static str),
    /// Another Upfit or `upfit-cli` from the same folder runs.
    OtherWindow,
    /// The copy of the settings could not be made.
    Backup,
    /// Setup did not start, or never said that it runs.
    Blocked,
    /// Setup waited for Upfit to end, and gave up.
    StillOpen,
    /// By the user. Never shown.
    Cancelled,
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
            Self::WrongFile => "The downloaded file is not the one that was announced and was deleted. Nothing was changed.",
            Self::Disk => "The download could not be saved.",
            Self::Unsupported => "Upfit uses the program curl to check for updates, and this system does not have it.",
            Self::Interrupted => "The download was interrupted. Nothing was changed.",
            Self::Missing => "The update server does not have the installer. Please use the download page.",
            Self::NoSpace => "There is not enough free space for the update. It needs about 300 MB. Nothing was changed.",
            Self::NotApproved => "Upfit cannot install this update by itself yet. Please use the download page.",
            Self::Withdrawn => "This update is no longer offered. Please check for updates again.",
            Self::NotNewer => "This version is not newer than the one you have. Nothing was changed.",
            Self::Publisher => "Windows could not confirm that this update comes from Upfit. It was deleted. Please use the download page.",
            Self::Elevated => "Upfit is running as administrator and does not install updates then. Start it normally, or use the download page.",
            Self::Folder => "The folder for the update cannot be used safely. Nothing was changed. Please use the download page.",
            Self::WindowsOnly => "Upfit can install updates by itself only on Windows. Please use the download page.",
            Self::Portable => "This is the portable version. Download the new zip and unpack it into a new folder. Your settings stay.",
            Self::SwitchedOff => "Installing updates from inside Upfit is switched off. Please use the download page.",
            Self::Busy(work) => return write!(f, "Upfit is still {work}. The update can start when that is finished."),
            Self::OtherWindow => "Upfit is open in another window, or upfit-cli is running. Close it first, so that nothing in it is lost.",
            Self::Backup => "Upfit could not make a copy of your settings, so the update was not started. Nothing was changed.",
            Self::Blocked => "Windows or your antivirus did not let the installer start. Your version still works. Please use the download page.",
            Self::StillOpen => "The update could not start, because Upfit was still busy. Nothing was changed.",
            Self::Cancelled => "The update was cancelled. Nothing was changed.",
        })
    }
}

impl std::error::Error for Failure {}
