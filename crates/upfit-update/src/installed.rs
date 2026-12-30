//! Is this the copy that the installer made? Only that one can be replaced by an installer. Everything else, from the zip or
//! built from the source, is portable and gets the notice only.

use std::path::{Path, PathBuf};

use crate::{system, Failure};

/// `None`: this copy may install updates. Otherwise why not; then nothing about an approval is asked and only the notice
/// is shown. `installed` is what [`installed_copy`] says.
pub fn standing(installed: bool) -> Option<Failure> {
    judge(cfg!(windows), installed, system::elevated)
}

fn judge(windows: bool, installed: bool, elevated: impl Fn() -> bool) -> Option<Failure> {
    if !windows {
        Some(Failure::WindowsOnly)
    } else if !installed {
        Some(Failure::Portable)
    } else {
        // an administrator's program must not start a file from a folder that normal programs can write to
        elevated().then_some(Failure::Elevated)
    }
}

/// Is the running program the one in the folder that the installer wrote into its entry in Windows Settings?
pub fn installed_copy() -> bool {
    #[cfg(feature = "test-feed")]
    if std::env::var_os("UPFIT_TEST_FEED_INSTALLED").is_some() {
        return true;
    }
    std::env::current_exe().is_ok_and(|exe| is_in(&exe, system::installed_folder()))
}

fn is_in(exe: &Path, folder: Option<PathBuf>) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let (Some(here), Some(there)) = (exe.parent().and_then(real), folder.as_deref().and_then(real)) else { return false };
    here == there
}

/// Is another `upfit.exe` or an `upfit-cli.exe` from the folder of this program running? Its files could not be replaced,
/// and work in it could be lost.
pub fn others_running() -> bool {
    let Some(folder) = std::env::current_exe().ok().and_then(|exe| std::fs::canonicalize(exe.parent()?).ok()) else { return true };
    system::processes(&["upfit.exe", "upfit-cli.exe"]).iter().any(|(id, path)| {
        let there = path.parent().and_then(|p| std::fs::canonicalize(p).ok());
        *id != std::process::id() && there.as_ref() == Some(&folder)
    })
}

/// The installed Upfit runs: the installer waits for that to end (`AppMutex` in `installer/upfit.iss`). Holds until the
/// process has ended. Call it once, and only for an installed copy.
pub fn say_that_upfit_runs() {
    system::hold(system::RUNS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::folder;

    #[test]
    fn who_may_install() {
        assert_eq!(judge(true, true, || false), None);
        assert_eq!(judge(true, true, || true), Some(Failure::Elevated));
        assert_eq!(judge(true, false, || false), Some(Failure::Portable));
        assert_eq!(judge(true, false, || true), Some(Failure::Portable));
        assert_eq!(judge(false, true, || false), Some(Failure::WindowsOnly));
        if cfg!(windows) {
            assert_eq!(standing(false), Some(Failure::Portable));
            assert_eq!(standing(true).is_some(), system::elevated());
        }
    }

    #[test]
    fn only_the_program_in_the_installers_folder_is_the_installed_one() {
        let (installed, elsewhere) = (folder(), folder());
        for f in [&installed, &elsewhere] {
            std::fs::create_dir(f.join("sub")).unwrap();
        }
        let exe = |f: &Path| f.join("upfit.exe");
        assert!(is_in(&exe(&installed), Some(installed.clone())));
        // as the installer writes it, and in another case
        let text = format!("{}{}", installed.display(), std::path::MAIN_SEPARATOR);
        assert!(is_in(&exe(&installed), Some(text.clone().into())));
        if cfg!(windows) {
            assert!(is_in(&exe(&installed), Some(text.to_uppercase().into())));
        }
        // the zip beside an installed Upfit, a folder in it, no installation, and one that was deleted by hand
        assert!(!is_in(&exe(&elsewhere), Some(installed.clone())));
        assert!(!is_in(&exe(&installed.join("sub")), Some(installed.clone())));
        assert!(!is_in(&exe(&installed), None));
        assert!(!is_in(&exe(&installed), Some(installed.join("gone"))));
        // the test program itself
        assert!(!installed_copy());
    }
}
