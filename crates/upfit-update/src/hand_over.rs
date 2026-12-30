//! From the checked installer to the new version, and back when that fails.
//!
//! Upfit starts Setup first and closes second. They talk through empty files in the folder of the update:
//!
//! | File | By | Says |
//! |---|---|---|
//! | `ready` | Setup | I run. If Windows blocks Setup, this never comes, and Upfit is still open |
//! | `go` | Upfit | I end now. Setup waits until that has happened, then installs |
//! | `stop` | Upfit | Not after all. Setup ends without having changed anything |
//! | `result` | Setup | `ok`, `busy` (Upfit did not end) or `failed` (the old programs are back) |
//!
//! `<updates>/pending.json` tells the next start what has happened. The other half is `[Code]` in `installer/upfit.iss`.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{system, Failure, Installer, Show};

/// The argument with which Setup starts Upfit when it is done, well or not.
pub const AFTER_UPDATE: &str = "--after-update";

const PENDING: &str = "pending.json";
/// Until Setup says `ready`. A virus scanner may look at it first.
const START: Duration = Duration::from_secs(60);

/// Setup was started and has not said yet that it runs. Dropping it calls the update off and deletes the installer.
#[derive(Debug)]
pub struct HandOver {
    /// `None` only after `go`.
    running: Option<(Installer, Child)>,
    since: Instant,
    limit: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Ask again.
    Starting,
    /// Setup runs and waits for [`HandOver::go`].
    Ready,
    Failed(Failure),
}

/// What the new version needs to know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Next {
    /// Opened again afterwards.
    pub open: Option<PathBuf>,
    /// What is new, as it was in the manifest.
    pub notes: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Pending {
    from: Version,
    to: Version,
    /// Name of the folder of the update in `updates`.
    folder: String,
    #[serde(default)]
    open: Option<PathBuf>,
    #[serde(default)]
    notes: String,
}

/// After `go`: Upfit should end now. Until it has, it asks [`Self::given_up`].
#[derive(Debug)]
pub struct Left {
    updates: PathBuf,
    folder: PathBuf,
}

/// What a start of Upfit finds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Arrival {
    /// Nothing about an update.
    #[default]
    Nothing,
    /// Setup is still working, and this start came from the user: end again at once, or files could not be replaced. Setup
    /// opens Upfit when it is done.
    TooEarly,
    Updated { to: Version, next: Next },
    /// The old version is still there.
    NotUpdated { to: Version, next: Next, log: Option<PathBuf> },
}

impl HandOver {
    /// Starts Setup.
    #[cfg(windows)]
    pub fn start(installer: Installer) -> Result<Self, Failure> {
        // an error here is Windows, Smart App Control or a virus scanner saying no; the installer is deleted
        let child = installer.command(Show::Progress).spawn().map_err(|_| Failure::Blocked)?;
        Ok(Self { running: Some((installer, child)), since: Instant::now(), limit: START })
    }

    #[cfg(not(windows))]
    pub fn start(installer: Installer) -> Result<Self, Failure> {
        let _ = installer.arguments(Show::Progress);
        Err(Failure::WindowsOnly)
    }

    /// Every frame. Never waits.
    pub fn poll(&mut self) -> Wait {
        let Some((installer, child)) = &mut self.running else { return Wait::Failed(Failure::Blocked) };
        // first the process: a Setup that has ended installs nothing, whatever it said before
        if !matches!(child.try_wait(), Ok(None)) || self.since.elapsed() > self.limit {
            Wait::Failed(Failure::Blocked)
        } else if installer.folder().join("ready").is_file() {
            Wait::Ready
        } else {
            Wait::Starting
        }
    }

    /// Only after [`Wait::Ready`]. From here on Setup waits for the end of this process.
    pub fn go(mut self, updates: &Path, from: &Version, next: Next) -> Result<Left, Failure> {
        let Some((installer, _)) = &self.running else { return Err(Failure::Blocked) };
        let folder = installer.folder().to_owned();
        let name = folder.file_name().and_then(|n| n.to_str()).filter(|n| system::is_own_name(n)).ok_or(Failure::Folder)?;
        let pending = Pending { from: from.clone(), to: installer.version().clone(), folder: name.to_owned(), open: next.open, notes: next.notes };
        let text = serde_json::to_vec_pretty(&pending).map_err(|_| Failure::Disk)?;
        // after an error `self` is dropped, which calls it off
        std::fs::write(updates.join(PENDING), text).map_err(|_| Failure::Disk)?;
        if std::fs::write(folder.join("go"), "").is_err() {
            forget(updates);
            return Err(Failure::Disk);
        }
        if let Some((installer, _)) = self.running.take() {
            installer.hand_over();
        }
        Ok(Left { updates: updates.to_owned(), folder })
    }
}

impl Drop for HandOver {
    fn drop(&mut self) {
        let Some((installer, mut child)) = self.running.take() else { return };
        let _ = std::fs::write(installer.folder().join("stop"), "");
        // the installer can be deleted only when Setup has ended, and the caller does not wait for that
        let wait = move || {
            let end = Instant::now() + Duration::from_secs(5);
            while matches!(child.try_wait(), Ok(None)) {
                if Instant::now() > end {
                    // it hangs, perhaps with an error message of its own
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            drop(installer);
        };
        let _ = std::thread::Builder::new().name("upfit-update".into()).spawn(wait);
    }
}

impl Left {
    /// Setup did not want to wait any longer, and Upfit is still open. Then nothing was changed.
    pub fn given_up(&self) -> bool {
        let busy = result(&self.folder).is_some_and(|r| r == "busy");
        if busy {
            forget(&self.updates);
        }
        busy
    }
}

fn result(folder: &Path) -> Option<String> {
    std::fs::read_to_string(folder.join("result")).ok().map(|text| text.trim().to_owned())
}

fn forget(updates: &Path) {
    let _ = std::fs::remove_file(updates.join(PENDING));
}

/// Once at the start of an installed copy, before anything is opened. `by_setup`: with [`AFTER_UPDATE`]. What it finds is
/// told once.
pub fn arrive(updates: &Path, current: &Version, by_setup: bool) -> Arrival {
    arrive_while(updates, current, by_setup, system::is_held(system::UPDATES))
}

fn arrive_while(updates: &Path, current: &Version, by_setup: bool, setup_works: bool) -> Arrival {
    let Ok(bytes) = std::fs::read(updates.join(PENDING)) else { return Arrival::Nothing };
    if setup_works && !by_setup {
        return Arrival::TooEarly;
    }
    forget(updates);
    let Ok(pending) = serde_json::from_slice::<Pending>(&bytes) else { return Arrival::Nothing };
    let next = Next { open: pending.open, notes: pending.notes };
    if *current == pending.to {
        Arrival::Updated { to: pending.to, next }
    } else if *current == pending.from {
        let log = Some(pending.folder).filter(|n| system::is_own_name(n)).map(|n| updates.join(n).join("setup.log")).filter(|p| p.is_file());
        Arrival::NotUpdated { to: pending.to, next, log }
    } else {
        // another version was installed by hand meanwhile
        Arrival::Nothing
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::publisher::Publisher;
    use crate::test_server::{asset, folder};

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    /// Windows' `hostname.exe` or `cmd.exe` in place of Setup, in a folder as the updater makes it.
    fn held(program: &str) -> (PathBuf, Installer) {
        let updates = folder().join("updates");
        let path = system::new_folder(&updates).unwrap().join("setup.exe");
        let body = std::fs::read(PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join(program)).unwrap();
        std::fs::write(&path, &body).unwrap();
        (updates, Installer::check(&path, &asset("setup.exe", &body), &Publisher::NotChecked, &v("0.2.0")).unwrap())
    }

    /// A Setup that runs until it is killed: `cmd.exe` waits for the end of a pipe that stays open.
    fn waiting() -> (PathBuf, HandOver) {
        let (updates, installer) = held("cmd.exe");
        let child = std::process::Command::new(installer.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        (updates, HandOver { running: Some((installer, child)), since: Instant::now(), limit: START })
    }

    fn until_empty(updates: &Path) {
        let end = Instant::now() + Duration::from_secs(20);
        while std::fs::read_dir(updates).unwrap().flatten().any(|e| e.path().join("setup.exe").exists()) {
            assert!(Instant::now() < end, "the installer is still there");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn next() -> Next {
        Next { open: Some("C:/a/car.upfit".into()), notes: "New things.".into() }
    }

    #[test]
    fn a_setup_that_cannot_be_started_or_ends_at_once_is_blocked() {
        let updates = folder().join("updates");
        let path = system::new_folder(&updates).unwrap().join("setup.exe");
        std::fs::write(&path, "not a program").unwrap();
        let installer = Installer::check(&path, &asset("setup.exe", b"not a program"), &Publisher::NotChecked, &v("0.2.0")).unwrap();
        assert_eq!(HandOver::start(installer).unwrap_err(), Failure::Blocked);
        assert!(!path.exists());

        let (updates, installer) = held("hostname.exe");
        let folder = installer.folder().to_owned();
        let mut h = HandOver::start(installer).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while h.poll() == Wait::Starting {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
        // also when it had said that it is ready
        std::fs::write(folder.join("ready"), "").unwrap();
        assert_eq!(h.poll(), Wait::Failed(Failure::Blocked));
        drop(h);
        until_empty(&updates);
        assert!(!updates.join(PENDING).exists());
    }

    #[test]
    fn a_setup_that_never_says_ready_is_given_up() {
        let (updates, mut h) = waiting();
        assert_eq!(h.poll(), Wait::Starting);
        h.limit = Duration::ZERO;
        assert_eq!(h.poll(), Wait::Failed(Failure::Blocked));
        let begin = Instant::now();
        drop(h);
        assert!(begin.elapsed() < Duration::from_millis(500), "the caller does not wait");
        until_empty(&updates);
    }

    #[test]
    fn ready_then_go() {
        let (updates, mut h) = waiting();
        let folder = h.running.as_ref().unwrap().0.folder().to_owned();
        std::fs::write(folder.join("ready"), "").unwrap();
        assert_eq!(h.poll(), Wait::Ready);
        // end the stand-in, or it would outlive the test
        h.running.as_mut().unwrap().1.kill().unwrap();
        let left = h.go(&updates, &v("0.1.0"), next()).unwrap();
        assert!(folder.join("go").exists() && !folder.join("stop").exists() && folder.join("setup.exe").exists());
        assert!(!left.given_up());
        std::fs::write(folder.join("result"), "ok\r\n").unwrap();
        assert!(!left.given_up() && updates.join(PENDING).exists());
        std::fs::write(folder.join("result"), "busy\r\n").unwrap();
        assert!(left.given_up() && !updates.join(PENDING).exists());
    }

    #[test]
    fn called_off_setup_is_told_to_stop() {
        let (updates, h) = waiting();
        let folder = h.running.as_ref().unwrap().0.folder().to_owned();
        drop(h);
        assert!(folder.join("stop").exists() && !folder.join("go").exists());
        until_empty(&updates);
    }

    #[test]
    fn what_the_next_start_finds() {
        let updates = folder().join("updates");
        std::fs::create_dir(&updates).unwrap();
        let name = "try-00000000000000ab";
        let write = || {
            let p = Pending { from: v("0.1.0"), to: v("0.2.0"), folder: name.into(), open: next().open, notes: next().notes };
            std::fs::write(updates.join(PENDING), serde_json::to_vec(&p).unwrap()).unwrap();
        };
        let gone = || !updates.join(PENDING).exists();
        assert_eq!(arrive(&updates, &v("0.1.0"), true), Arrival::Nothing);

        // the user is faster than Setup, whichever program is there by then
        write();
        for version in ["0.1.0", "0.2.0"] {
            assert_eq!(arrive_while(&updates, &v(version), false, true), Arrival::TooEarly);
            assert!(!gone());
        }
        // Setup starts it while it is finishing itself
        assert_eq!(arrive_while(&updates, &v("0.2.0"), true, true), Arrival::Updated { to: v("0.2.0"), next: next() });
        assert!(gone(), "told once");
        assert_eq!(arrive_while(&updates, &v("0.2.0"), false, false), Arrival::Nothing);
        // it did not open by itself: the next start says it
        write();
        assert_eq!(arrive_while(&updates, &v("0.2.0"), false, false), Arrival::Updated { to: v("0.2.0"), next: next() });

        write();
        assert_eq!(arrive_while(&updates, &v("0.1.0"), true, true), Arrival::NotUpdated { to: v("0.2.0"), next: next(), log: None });
        write();
        std::fs::create_dir(updates.join(name)).unwrap();
        std::fs::write(updates.join(name).join("setup.log"), "x").unwrap();
        let log = Some(updates.join(name).join("setup.log"));
        assert_eq!(arrive_while(&updates, &v("0.1.0"), false, false), Arrival::NotUpdated { to: v("0.2.0"), next: next(), log });

        write();
        assert_eq!(arrive_while(&updates, &v("0.3.0"), false, false), Arrival::Nothing);
        assert!(gone());
        std::fs::write(updates.join(PENDING), "{ broken").unwrap();
        assert_eq!(arrive_while(&updates, &v("0.1.0"), false, false), Arrival::Nothing);
        assert!(gone());
        // a name that leads elsewhere is not followed
        let elsewhere = updates.join("../x");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("setup.log"), "x").unwrap();
        std::fs::write(updates.join(PENDING), r#"{"from":"0.1.0","to":"0.2.0","folder":"../x"}"#).unwrap();
        assert_eq!(arrive_while(&updates, &v("0.1.0"), false, false), Arrival::NotUpdated { to: v("0.2.0"), next: Next::default(), log: None });
    }

    /// The two halves use the same names.
    #[test]
    fn the_installer_script_says_the_same() {
        let script = include_str!("../../../installer/upfit.iss");
        for text in [
            format!("AppMutex={}", system::RUNS),
            format!("AppRuns = '{}';", system::RUNS),
            format!("UpdateRuns = '{}';", system::UPDATES),
            format!("Parameters: \"{AFTER_UPDATE}\""),
            format!("'{AFTER_UPDATE}'"),
            "{param:UPFITUPDATE|}".into(),
            system::UNINSTALL.replace("{6B", "{{6B").split_once("Uninstall\\").unwrap().1.trim_end_matches("_is1").into(),
        ] {
            assert!(script.contains(&text), "{text}");
        }
        for file in ["ready", "go", "stop", "result"] {
            assert!(script.contains(&format!("UpdateDir + '\\{file}'")), "{file}");
        }
        for word in ["ok", "busy", "failed"] {
            assert!(script.contains(&format!("Report('{word}')")), "{word}");
        }
    }
}
