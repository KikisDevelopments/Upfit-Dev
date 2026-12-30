//! From "Update now" to an installer that may be started. The app draws [`State`] and calls [`Updater::poll`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use semver::Version;

use crate::check::{self, fetch_approved};
use crate::fetch::Time;
use crate::settings::Seen;
use crate::{download, system, Failure, Installer, Source};

/// For the whole download: 25 MB over a very slow line.
const DOWNLOAD: Duration = Duration::from_secs(2 * 60 * 60);
/// Without a single byte.
const IDLE: Duration = Duration::from_secs(30);
/// Between two reports of the progress.
const REPORT: Duration = Duration::from_millis(100);
/// An empty folder this new may belong to another Upfit that is about to download into it.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// Free space for the installer, what it unpacks, the new programs and a copy of the old ones. The sentence of
/// `Failure::NoSpace` names it too.
const SPACE: u64 = 300 * 1000 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: u64,
    /// 0 until the manifest was read again.
    pub total: u64,
}

/// Where the update is. There is something that can be started only in `Ready`.
#[derive(Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Downloading(Progress),
    /// Size, SHA-256 and code signature. A few seconds.
    Verifying,
    Ready(Installer),
    /// `Display` is the sentence for the user. What had been downloaded is deleted.
    Failed(Failure),
}

/// Made by `Checker::updater`. Dropping it cancels.
#[derive(Debug)]
pub struct Updater {
    plan: Plan,
    state: State,
    job: Option<Job>,
}

#[derive(Clone, Debug)]
struct Plan {
    source: Source,
    current: Version,
    seen: Seen,
    wanted: Version,
    updates: PathBuf,
    elevated: fn() -> bool,
    free_space: fn(&Path) -> Option<u64>,
    download: Duration,
    idle: Duration,
}

#[derive(Debug)]
struct Job {
    steps: Receiver<Step>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug)]
enum Step {
    Downloading(Progress),
    Verifying,
    End(Result<Installer, Failure>),
}

impl Updater {
    pub(crate) fn new(source: Source, current: Version, seen: Seen, wanted: Version, updates: PathBuf) -> Self {
        let plan = Plan { source, current, seen, wanted, updates, elevated: system::elevated, free_space: system::free_space, download: DOWNLOAD, idle: IDLE };
        Self { plan, state: State::Idle, job: None }
    }

    /// The version it is about.
    pub fn version(&self) -> &Version {
        &self.plan.wanted
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// *Update now* and *Try again*. Does nothing while it is running or ready. `wake` is called on another thread whenever
    /// [`Self::poll`] has something to do, during the download about ten times a second.
    pub fn start(&mut self, wake: impl Fn() + Send + 'static) {
        if !matches!(self.state, State::Idle | State::Failed(_)) {
            return;
        }
        let (send, steps) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (plan, stop) = (self.plan.clone(), Arc::clone(&cancel));
        let thread = std::thread::Builder::new().name("upfit-update".into()).spawn(move || {
            let mut say = |step| {
                // an installer nobody takes any more is dropped here, which deletes it
                let heard = !stop.load(Ordering::SeqCst) && send.send(step).is_ok();
                wake();
                heard
            };
            let end = plan.run(&mut say, &stop);
            say(Step::End(end));
        });
        // without a thread the sender is gone, which `poll` reports as a failure
        drop(thread);
        self.state = State::Downloading(Progress::default());
        self.job = Some(Job { steps, cancel });
    }

    /// Every frame. Never waits for the network. `true` when something changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(job) = &self.job {
            let step = match job.steps.try_recv() {
                Ok(step) => step,
                Err(TryRecvError::Disconnected) => Step::End(Err(Failure::Interrupted)),
                Err(TryRecvError::Empty) => break,
            };
            changed = true;
            self.state = match step {
                Step::Downloading(progress) => State::Downloading(progress),
                Step::Verifying => State::Verifying,
                Step::End(end) => {
                    self.job = None;
                    end.map_or_else(State::Failed, State::Ready)
                }
            };
        }
        changed
    }

    /// Back to the beginning, from every state. A finished installer is deleted at once; a running download ends by itself
    /// soon after and deletes what it had.
    pub fn cancel(&mut self) {
        self.job = None;
        self.state = State::Idle;
    }

    /// The installer, to start it. Afterwards the state is `Idle`. `None` in every state but `Ready`.
    pub fn take(&mut self) -> Option<Installer> {
        match std::mem::take(&mut self.state) {
            State::Ready(installer) => Some(installer),
            other => {
                self.state = other;
                None
            }
        }
    }
}

impl Plan {
    fn run(&self, say: &mut dyn FnMut(Step) -> bool, stop: &AtomicBool) -> Result<Installer, Failure> {
        if !cfg!(windows) {
            return Err(Failure::WindowsOnly);
        }
        // an administrator's program must not start a file from a folder that normal programs can write to
        if (self.elevated)() {
            return Err(Failure::Elevated);
        }
        let release = fetch_approved(&self.source, &self.current, &self.seen, &self.wanted, check::TIME)?;
        let asset = download::asset(&release)?;
        if stop.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled);
        }
        clean_updates(&self.updates);
        let folder = system::new_folder(&self.updates)?;
        if (self.free_space)(&folder).is_some_and(|free| free < SPACE) {
            let _ = std::fs::remove_dir(&folder);
            return Err(Failure::NoSpace);
        }
        let progress = |done| Step::Downloading(Progress { done, total: asset.size });
        let mut fetch = || {
            say(progress(0));
            let mut last = Instant::now();
            let time = Time { deadline: last + self.download, idle: self.idle };
            let path = download::installer(&self.source, &self.current, &release, &folder, time, &mut |done| {
                if done == asset.size || last.elapsed() >= REPORT {
                    last = Instant::now();
                    say(progress(done));
                }
                !stop.load(Ordering::SeqCst)
            })?;
            say(Step::Verifying);
            Installer::check(&path, asset, &self.source.install.publisher, &release.version)
        };
        let result = fetch();
        if result.is_err() {
            let _ = system::patiently(|| std::fs::remove_dir_all(&folder));
        }
        result
    }
}

/// Deletes what earlier updates left in `<settings folder>/updates`. Only folders the updater made; one whose installer is
/// in use, by Setup or by another Upfit, stays. Call it once the new version runs. An update calls it by itself.
pub fn clean_updates(updates: &Path) {
    clean(updates, SystemTime::now());
}

fn clean(updates: &Path, now: SystemTime) {
    if !system::is_plain_folder(updates) {
        return;
    }
    for entry in std::fs::read_dir(updates).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_name().to_str().is_some_and(system::is_own_name) && system::is_plain_folder(&path) {
            clean_one(&path, now);
        }
    }
}

fn clean_one(folder: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut empty = true;
    for path in entries.flatten().map(|e| e.path()) {
        empty = false;
        // the installer first: if that fails it is in use
        if path.extension().is_some_and(|e| e == "exe" || e == "part") && std::fs::remove_file(&path).is_err() {
            return;
        }
    }
    let age = std::fs::metadata(folder).and_then(|m| m.modified()).ok().and_then(|made| now.duration_since(made).ok());
    if empty && age.is_none_or(|age| age < FRESH) {
        return;
    }
    // does not follow links
    let _ = std::fs::remove_dir_all(folder);
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::publisher::Publisher;
    use crate::test_server::{self, asset, folder, public, released_setup, sign, signed, signed_with, Answer, Server, INSTALL_KEY, KEY, OTHER_KEY};
    use crate::{Checker, INSTALL_SIGNATURE, MANIFEST};

    const OLD: &str = "0.1.0-beta.1";
    const NEW: &str = "0.1.0-beta.2";
    const SETUP: &str = "upfit-0.1.0-beta.2-setup.exe";
    const BODY: &[u8] = b"the installer";

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    /// A manifest that promises `promised`, both signatures, and `answer` as installer.
    fn server(promised: &[u8], answer: Answer) -> Server {
        let files = signed_with(&[NEW], &[asset(SETUP, promised)]);
        let approval = sign(&files[0].body, INSTALL_KEY);
        let server = Server::start(files);
        server.serve(INSTALL_SIGNATURE, Answer::ok(approval));
        server.serve(SETUP, answer);
        server
    }

    fn good() -> Server {
        server(BODY, Answer::ok(BODY))
    }

    fn updater(server: &Server) -> Updater {
        let mut u = Updater::new(test_server::source(server), v(OLD), Seen::default(), v(NEW), folder().join("updates"));
        // the tests may run as administrator
        u.plan.elevated = || false;
        u
    }

    fn until(u: &mut Updater, done: impl Fn(&State) -> bool) {
        let end = Instant::now() + Duration::from_secs(40);
        while !done(&u.state) {
            assert!(Instant::now() < end, "still {:?}", u.state);
            std::thread::sleep(Duration::from_millis(5));
            u.poll();
        }
    }

    /// Runs it to the end.
    fn run(u: &mut Updater) -> Result<(), Failure> {
        u.start(|| {});
        until(u, |s| matches!(s, State::Ready(_) | State::Failed(_)));
        match &u.state {
            State::Failed(failure) => Err(*failure),
            _ => Ok(()),
        }
    }

    /// Every file under the folder for updates.
    fn left(u: &Updater) -> Vec<PathBuf> {
        fn walk(folder: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                out.push(entry.path());
                walk(&entry.path(), out);
            }
        }
        let mut out = Vec::new();
        walk(&u.plan.updates, &mut out);
        out
    }

    fn paths(server: &Server) -> Vec<String> {
        server.requests().iter().map(|r| r.split(' ').nth(1).unwrap().to_owned()).collect()
    }

    /// The failure, and that nothing is left that could be started.
    #[track_caller]
    fn refused(u: &mut Updater, failure: Failure) {
        assert_eq!(run(u), Err(failure));
        assert_eq!(left(u), Vec::<PathBuf>::new(), "{failure:?}");
        assert!(u.take().is_none());
        assert!(!failure.to_string().is_empty());
    }

    #[test]
    fn the_good_way() {
        let server = good();
        let mut u = updater(&server);
        assert!(matches!(u.state(), State::Idle) && !u.poll() && u.take().is_none());
        let leftover = u.plan.updates.join("try-00000000000000ff");
        std::fs::create_dir_all(&leftover).unwrap();
        std::fs::write(leftover.join("old.exe"), "x").unwrap();
        run(&mut u).unwrap();
        assert!(!leftover.exists(), "what an earlier try left is gone");
        assert_eq!(
            paths(&server),
            ["/feed/upfit-update.json", "/feed/upfit-update.json.sig", "/feed/upfit-update.json.install.sig", &format!("/download/v{NEW}/{SETUP}")]
        );
        let installer = u.take().unwrap();
        assert!(matches!(u.state(), State::Idle));
        assert_eq!((std::fs::read(installer.path()).unwrap(), installer.version()), (BODY.to_vec(), &v(NEW)));
        assert!(std::fs::write(installer.path(), "bad").is_err());
        assert_eq!(left(&u).len(), 2, "a folder with one file");
        drop(installer);
        assert_eq!(left(&u).len(), 0);
    }

    #[test]
    fn the_states_come_in_order() {
        let server = server(&[b'x'; 40], Answer::ok([b'x'; 40]).drip());
        let mut u = updater(&server);
        u.start(|| {});
        let (mut seen, end) = (Vec::new(), Instant::now() + Duration::from_secs(40));
        while !matches!(u.state, State::Ready(_)) {
            assert!(Instant::now() < end);
            seen.push(match &u.state {
                State::Downloading(p) => (1, p.done, p.total),
                State::Verifying => (2, 0, 0),
                other => panic!("{other:?}"),
            });
            std::thread::sleep(Duration::from_millis(1));
            u.poll();
        }
        assert!(seen.is_sorted(), "{seen:?}");
        assert!(seen.iter().any(|s| s.0 == 1 && s.1 > 0 && s.1 < 40 && s.2 == 40), "half way: {seen:?}");
    }

    #[test]
    fn wrong_files_are_deleted() {
        for (name, answer, failure) in [
            ("one byte changed", Answer::ok("the installes"), Failure::WrongFile),
            ("shorter", Answer::ok("the"), Failure::Interrupted),
            ("longer", Answer::ok("the installer and more"), Failure::TooBig),
            ("broken off", Answer::ok("the").header("Content-Length: 13").cut(), Failure::Interrupted),
            ("not there", Answer::status(404), Failure::Missing),
            ("to another host", Answer::status(302).header("Location: https://evil.example/x.exe"), Failure::Redirect),
            ("to plain http", Answer::status(302).header("Location: http://evil.example/x.exe"), Failure::Redirect),
        ] {
            println!("{name}");
            refused(&mut updater(&server(BODY, answer)), failure);
        }
    }

    #[test]
    fn a_manifest_by_an_unknown_key_ends_it_before_the_download() {
        let server = good();
        let [manifest, _] = signed_with(&[NEW], &[asset(SETUP, BODY)]);
        let signature = Answer::ok(sign(&manifest.body, OTHER_KEY));
        server.now([manifest, signature]);
        refused(&mut updater(&server), Failure::BadSignature);
        assert_eq!(server.requests().len(), 2);
    }

    /// The release key alone, which GitHub has, is not enough.
    #[test]
    fn without_the_right_approval_nothing_is_downloaded() {
        let bytes = signed_with(&[NEW], &[asset(SETUP, BODY)])[0].body.clone();
        let other_version = signed_with(&["0.1.0-beta.1.1"], &[asset(SETUP, BODY)])[0].body.clone();
        let other_file = signed_with(&[NEW], &[asset(SETUP, b"another one")])[0].body.clone();
        for (name, answer) in [
            ("missing", Answer::status(404)),
            ("empty", Answer::ok("")),
            ("by the release key", Answer::ok(sign(&bytes, KEY))),
            ("by an unknown key", Answer::ok(sign(&bytes, OTHER_KEY))),
            ("for another version", Answer::ok(sign(&other_version, INSTALL_KEY))),
            ("for another file", Answer::ok(sign(&other_file, INSTALL_KEY))),
        ] {
            println!("{name}");
            let server = good();
            server.serve(INSTALL_SIGNATURE, answer);
            refused(&mut updater(&server), Failure::NotApproved);
            assert!(!paths(&server).iter().any(|p| p.ends_with(".exe")), "{name}");
        }
        // trouble with the server is not "not approved"
        let server = good();
        server.serve(INSTALL_SIGNATURE, Answer::status(500));
        refused(&mut updater(&server), Failure::Status(500));
    }

    #[test]
    fn the_placeholder_key_opens_nothing() {
        let server = good();
        let mut u = updater(&server);
        // as in a real program: approved by the placeholder, which is the key the tests sign with
        u.plan.source.install.keys = crate::install_key::usable(&[Some(public(INSTALL_KEY))], &[]);
        refused(&mut u, Failure::NotApproved);
    }

    #[test]
    fn same_and_older_versions_are_refused_without_a_request() {
        for wanted in [OLD, "0.1.0-alpha.9", "0.0.9"] {
            let server = good();
            let mut u = updater(&server);
            u.plan.wanted = v(wanted);
            refused(&mut u, Failure::NotNewer);
            assert!(server.requests().is_empty());
        }
    }

    #[test]
    fn old_and_withdrawn_manifests_are_refused() {
        let server = good();
        let mut u = updater(&server);
        u.plan.seen = Seen { stable: None, beta: Some(v("0.1.0-beta.3")) };
        refused(&mut u, Failure::Outdated);
        let mut u = updater(&server);
        u.plan.wanted = v("0.1.0-beta.3");
        refused(&mut u, Failure::Withdrawn);
        let mut u = updater(&server);
        u.plan.current = v("0.0.9");
        refused(&mut u, Failure::TooOld);
        // the release has no installer
        let files = signed(&[NEW]);
        let server = Server::start(files.clone());
        server.serve(INSTALL_SIGNATURE, Answer::ok(sign(&files[0].body, INSTALL_KEY)));
        refused(&mut updater(&server), Failure::BadManifest);
    }

    #[test]
    fn an_administrator_gets_nothing_and_nothing_is_asked() {
        let server = good();
        let mut u = updater(&server);
        u.plan.elevated = || true;
        refused(&mut u, Failure::Elevated);
        assert!(server.requests().is_empty());
        let real = Updater::new(test_server::source(&server), v(OLD), Seen::default(), v(NEW), folder());
        assert!(std::ptr::fn_addr_eq(real.plan.elevated, system::elevated as fn() -> bool), "the program asks Windows");
    }

    #[test]
    fn too_little_space_is_said_before_the_download() {
        let server = good();
        let mut u = updater(&server);
        u.plan.free_space = |_| Some(SPACE - 1);
        refused(&mut u, Failure::NoSpace);
        assert_eq!(server.requests().len(), 3);
        assert!(Failure::NoSpace.to_string().contains(&format!("{} MB", SPACE / 1_000_000)));
        // enough, or Windows does not say
        for free in [|_: &Path| Some(SPACE), |_: &Path| None] {
            u.plan.free_space = free;
            assert_eq!(run(&mut u), Ok(()));
            u.cancel();
        }
    }

    /// Everything else is right: both signatures, size and hash.
    #[test]
    fn an_installer_without_upfits_code_signature_is_refused() {
        let unsigned = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        for body in [BODY, &unsigned] {
            let server = server(body, Answer::ok(body));
            let mut u = updater(&server);
            u.plan.source.install.publisher = Publisher::upfit();
            refused(&mut u, Failure::Publisher);
            assert_eq!(server.requests().len(), 4);
        }
    }

    /// The whole way with the real thing and the real publisher check.
    #[test]
    fn the_released_installer_becomes_ready() {
        let Some(setup) = released_setup() else { return };
        let body = std::fs::read(setup).unwrap();
        let server = server(&body, Answer::ok(body.clone()));
        let mut u = updater(&server);
        u.plan.source.install.publisher = Publisher::upfit();
        assert_eq!(run(&mut u), Ok(()));
        u.cancel();
        assert_eq!(left(&u).len(), 0);
    }

    #[test]
    fn cancel_in_the_middle() {
        let server = server(&[b'x'; 600], Answer::ok([b'x'; 600]).drip());
        let mut u = updater(&server);
        u.start(|| {});
        until(&mut u, |s| matches!(s, State::Downloading(p) if p.done > 0));
        assert!(!left(&u).is_empty());
        let begin = Instant::now();
        u.cancel();
        assert!(matches!(u.state(), State::Idle) && begin.elapsed() < Duration::from_millis(100), "the caller does not wait");
        while !left(&u).is_empty() {
            assert!(begin.elapsed() < Duration::from_secs(20), "{:?}", left(&u));
            std::thread::sleep(Duration::from_millis(20));
        }
        // nothing comes in late
        assert!(!u.poll() && matches!(u.state(), State::Idle));
    }

    #[test]
    fn a_ready_installer_that_is_not_wanted_is_deleted() {
        let server = good();
        let mut u = updater(&server);
        run(&mut u).unwrap();
        u.start(|| panic!("started again"));
        assert_eq!((left(&u).len(), server.requests().len()), (2, 4));
        u.cancel();
        assert_eq!(left(&u).len(), 0);
        // and dropping it does the same
        run(&mut u).unwrap();
        let updates = u.plan.updates.clone();
        drop(u);
        assert_eq!(std::fs::read_dir(updates).unwrap().count(), 0);
    }

    #[test]
    fn after_a_failure_it_can_be_tried_again() {
        let server = server(BODY, Answer::status(500));
        let mut u = updater(&server);
        refused(&mut u, Failure::Status(500));
        server.serve(SETUP, Answer::ok(BODY));
        assert_eq!(run(&mut u), Ok(()));
    }

    #[test]
    fn a_linked_folder_is_refused() {
        let server = good();
        let (mut u, real) = (updater(&server), folder());
        crate::system::tests::junction(&u.plan.updates, &real);
        assert_eq!(run(&mut u), Err(Failure::Folder));
        assert_eq!(std::fs::read_dir(real).unwrap().count(), 0);
    }

    #[test]
    fn the_caller_never_waits() {
        let server = server(BODY, Answer::ok(BODY));
        server.serve(MANIFEST, Answer::silent());
        let mut u = updater(&server);
        let begin = Instant::now();
        u.start(|| {});
        for _ in 0..1000 {
            u.poll();
        }
        assert!(matches!(u.state(), State::Downloading(Progress { done: 0, total: 0 })) && begin.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn cleaning_takes_only_own_folders_that_are_not_in_use() {
        let updates = folder();
        let make = |name: &str, file: &str| {
            let path = updates.join(name).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "x").unwrap();
            path
        };
        let old = make("try-0000000000000001", "previous/upfit.exe");
        make("try-0000000000000001", "a.exe");
        let used = make("try-0000000000000002", "a.exe");
        let log = make("try-0000000000000002", "0.log");
        let others = [make("settings-x", "a.exe"), make("mine", "a.exe"), make("try-1", "a.exe")];
        let fresh = updates.join("try-0000000000000003");
        std::fs::create_dir(&fresh).unwrap();
        let elsewhere = folder();
        std::fs::write(elsewhere.join("a.exe"), "x").unwrap();
        crate::system::tests::junction(&updates.join("try-0000000000000004"), &elsewhere);
        crate::system::tests::junction(&updates.join("try-0000000000000001").join("link"), &elsewhere);
        let lock = system::lock(&used).unwrap();
        clean_updates(&updates);
        assert!(!old.parent().unwrap().parent().unwrap().exists());
        assert!(used.exists() && log.exists() && fresh.exists() && others.iter().all(|p| p.exists()) && elsewhere.join("a.exe").exists());
        drop(lock);
        clean(&updates, SystemTime::now() + FRESH * 2);
        assert!(!log.exists() && !fresh.exists() && others.iter().all(|p| p.exists()) && elsewhere.join("a.exe").exists());
    }

    /// From the notice of the check to the updater.
    #[test]
    fn the_checker_makes_it_only_with_a_notice_and_a_key() {
        let server = good();
        let checker = |source| Checker::new(Some(source), OLD, Some(folder().join("s.json")));
        let ask = |mut c: Checker| {
            c.set_standing(None);
            c.check_now(1_800_000_000, || {});
            while c.is_running() {
                std::thread::sleep(Duration::from_millis(5));
                c.poll();
            }
            c
        };
        let source = test_server::source(&server);
        assert!(checker(source.clone()).updater(folder()).is_none(), "no notice yet");
        let mut u = ask(checker(source.clone())).updater(folder().join("updates")).unwrap();
        u.plan.elevated = || false;
        assert_eq!((u.version(), u.plan.seen.beta.as_ref()), (&v(NEW), Some(&v(NEW))));
        assert_eq!(run(&mut u), Ok(()));
        let mut without = source;
        without.install.keys.clear();
        let c = ask(checker(without));
        assert!(c.notice().is_some() && c.updater(folder()).is_none());
        // the approval is taken back between the notice and the click
        let mut u = ask(checker(test_server::source(&server))).updater(folder().join("updates")).unwrap();
        u.plan.elevated = || false;
        server.serve(INSTALL_SIGNATURE, Answer::status(404));
        refused(&mut u, Failure::NotApproved);
        assert!(Checker::new(None, OLD, None).updater(folder()).is_none());
    }
}

#[cfg(all(test, not(windows)))]
mod elsewhere {
    use super::*;
    use crate::test_server::{folder, signed, source, Server};

    #[test]
    fn other_systems_refuse() {
        let server = Server::start(signed(&["0.2.0"]));
        let mut u = Updater::new(source(&server), Version::new(0, 1, 0), Seen::default(), Version::new(0, 2, 0), folder());
        u.start(|| {});
        while !matches!(u.state(), State::Failed(Failure::WindowsOnly)) {
            std::thread::sleep(Duration::from_millis(5));
            u.poll();
        }
        assert!(server.requests().is_empty());
    }
}
