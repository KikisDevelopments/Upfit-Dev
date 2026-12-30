//! The checked installer, held so that nobody can change it until it has been started.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use semver::Version;
use sha2::{Digest, Sha256};

use crate::publisher::Publisher;
use crate::signature::from_hex;
use crate::{system, Asset, Failure};

/// What the user sees while Setup works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// A small window with a progress bar, no questions.
    Progress,
    /// Nothing. Only for an update that begins after the user closed Upfit.
    Nothing,
}

/// A downloaded installer that passed every check. While this exists the file can be read and started, but not changed,
/// renamed, replaced or deleted. Dropping it deletes the file; [`Self::hand_over`] leaves it there.
#[derive(Debug)]
pub struct Installer {
    /// `None` only after `hand_over`.
    file: Option<File>,
    path: PathBuf,
    folder: PathBuf,
    version: Version,
}

impl Installer {
    /// Locks the file at `path`, then checks it through the open file: size, SHA-256, code signature. `folder` is the one
    /// made for this download.
    pub(crate) fn check(path: &Path, asset: &Asset, publisher: &Publisher, version: &Version) -> Result<Self, Failure> {
        let (mut file, path) = system::lock(path)?;
        check(&mut file, &path, asset, Some(publisher))?;
        let folder = path.parent().ok_or(Failure::Folder)?.to_owned();
        Ok(Self { file: Some(file), path, folder, version: version.clone() })
    }

    /// The program to start: the real path, without links on the way.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The folder made for this update. Setup writes its log there.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn version(&self) -> &Version {
        &self.version
    }

    /// Everything after the program's name, exactly as Setup gets it. No folder and no tasks are named, so that Setup takes
    /// those of the installation that is there, and it is told never to close a program itself.
    pub fn arguments(&self, show: Show) -> String {
        // a path of Windows cannot hold a quotation mark, and neither of these ends with a backslash
        let (folder, log) = (self.folder.display(), self.folder.join("setup.log"));
        let silent = match show {
            Show::Progress => "/SILENT",
            Show::Nothing => "/VERYSILENT",
        };
        format!("{silent} /SUPPRESSMSGBOXES /NORESTART /SP- /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /LOG=\"{}\" /UPFITUPDATE=\"{folder}\"", log.display())
    }

    /// Starts the exact file, without a shell. **Not started here**, but in [`crate::HandOver`], which keeps `self` until
    /// Setup has said that it runs, and then calls [`Self::hand_over`]. If it does not start, `self` is dropped.
    #[cfg(windows)]
    pub(crate) fn command(&self, show: Show) -> std::process::Command {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        let mut command = std::process::Command::new(&self.path);
        command.raw_arg(self.arguments(show)).current_dir(&self.folder);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    /// Setup runs: let go of the file and leave it there. [`crate::clean_updates`] removes it later.
    pub(crate) fn hand_over(mut self) {
        self.file = None;
    }
}

impl Drop for Installer {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            drop(file);
            let _ = system::patiently(|| std::fs::remove_file(&self.path));
            // stays when Setup has left its log there
            let _ = std::fs::remove_dir(&self.folder);
        }
    }
}

/// Without `publisher` only size and SHA-256.
fn check(file: &mut File, path: &Path, asset: &Asset, publisher: Option<&Publisher>) -> Result<(), Failure> {
    let wanted = from_hex::<32>(&asset.sha256).ok_or(Failure::BadManifest)?;
    if file.metadata().map_err(|_| Failure::Disk)?.len() != asset.size {
        return Err(Failure::WrongFile);
    }
    let mut hash = Sha256::new();
    let mut piece = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut piece).map_err(|_| Failure::Disk)?;
        if read == 0 {
            break;
        }
        hash.update(&piece[..read]);
    }
    if hash.finalize()[..] != wanted {
        return Err(Failure::WrongFile);
    }
    file.rewind().map_err(|_| Failure::Disk)?;
    publisher.map_or(Ok(()), |p| p.check(file, path))
}

/// Is the file at `path` the one in the manifest, and signed by `publisher`? The same check as in the program, for the tool
/// that approves a release. The file is only read.
#[cfg(any(test, feature = "approve"))]
pub(crate) fn examine_as(path: &Path, asset: &Asset, publisher: Option<&Publisher>) -> Result<(), Failure> {
    let (mut file, path) = system::lock(path)?;
    check(&mut file, &path, asset, publisher)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::test_server::{asset, folder, released_setup};

    fn examine(path: &Path, asset: &Asset) -> Result<(), Failure> {
        examine_as(path, asset, Some(&Publisher::upfit()))
    }

    fn held(name: &str, body: &[u8]) -> Installer {
        let path = folder().join("a folder").join(name);
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        Installer::check(&path, &asset(name, body), &Publisher::NotChecked, &Version::new(0, 2, 0)).unwrap()
    }

    #[test]
    fn the_command_line() {
        let installer = held("upfit-0.2.0-setup.exe", b"x");
        let folder = installer.folder().display().to_string();
        assert!(folder.ends_with(r"\a folder"));
        let rest = "/SUPPRESSMSGBOXES /NORESTART /SP- /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS";
        let paths = format!(r#"/LOG="{folder}\setup.log" /UPFITUPDATE="{folder}""#);
        assert_eq!(installer.arguments(Show::Progress), format!("/SILENT {rest} {paths}"));
        assert_eq!(installer.arguments(Show::Nothing), format!("/VERYSILENT {rest} {paths}"));
        assert_eq!(installer.command(Show::Progress).get_program(), installer.path());
    }

    /// After the check nothing can be put in its place, and it can still be started.
    #[test]
    fn a_checked_file_cannot_be_swapped_but_started() {
        let program = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("hostname.exe");
        let installer = held("setup.exe", &std::fs::read(program).unwrap());
        let (path, folder) = (installer.path().to_owned(), installer.folder().to_owned());
        let other = folder.join("other.exe");
        std::fs::write(&other, "bad").unwrap();
        assert!(std::fs::write(&path, "bad").is_err(), "written over");
        assert!(std::fs::OpenOptions::new().append(true).open(&path).is_err(), "added to");
        assert!(std::fs::remove_file(&path).is_err(), "deleted");
        assert!(std::fs::rename(&path, folder.join("away.exe")).is_err(), "renamed");
        assert!(std::fs::rename(&other, &path).is_err(), "replaced");
        assert!(std::fs::rename(&folder, folder.with_file_name("elsewhere")).is_err(), "folder renamed");
        let out = std::process::Command::new(&path).output().unwrap();
        assert!(out.status.success() && !out.stdout.is_empty(), "{out:?}");
        std::fs::remove_file(other).unwrap();
        drop(installer);
        assert!(!folder.exists(), "deleted when it is not handed over");
    }

    #[test]
    fn handed_over_it_stays() {
        let installer = held("setup.exe", b"x");
        let path = installer.path().to_owned();
        installer.hand_over();
        assert_eq!(std::fs::read(&path).unwrap(), b"x");
    }

    /// Between the download and the lock somebody puts another file there.
    #[test]
    fn a_file_swapped_before_the_lock_is_noticed() {
        let path = folder().join("setup.exe");
        for bad in ["installes", "install", "installer2", ""] {
            std::fs::write(&path, bad).unwrap();
            let result = Installer::check(&path, &asset("setup.exe", b"installer"), &Publisher::NotChecked, &Version::new(0, 2, 0));
            assert_eq!(result.map(|_| ()), Err(Failure::WrongFile), "{bad:?}");
        }
    }

    #[test]
    fn the_right_file_without_a_signature_is_refused() {
        let path = folder().join("setup.exe");
        std::fs::write(&path, "installer").unwrap();
        assert_eq!(examine(&path, &asset("setup.exe", b"installer")), Err(Failure::Publisher));
        assert_eq!(examine_as(&path, &asset("setup.exe", b"installer"), None), Ok(()));
    }

    #[test]
    fn the_released_installer_passes_whole() {
        let Some(setup) = released_setup() else { return };
        let mut asset = asset("setup.exe", &std::fs::read(&setup).unwrap());
        assert_eq!(examine(&setup, &asset), Ok(()));
        asset.size += 1;
        assert_eq!(examine(&setup, &asset), Err(Failure::WrongFile));
        assert!(setup.exists());
    }
}
