//! What the app holds: when to check, what to show, what to remember. The app only draws it.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use semver::Version;

use crate::check::{self, fetch_manifest};
use crate::settings::{Settings, Store};
use crate::{Channel, Failure, LastCheck, Manifest, Release, Source};

/// Seconds since 1970, as the PC's clock has it.
pub type Moment = u64;

/// Runs the update check. With no source every method does nothing.
#[derive(Debug, Default)]
pub struct Checker(Option<Active>);

#[derive(Debug)]
struct Active {
    source: Source,
    current: Version,
    store: Option<Store>,
    settings: Settings,
    /// The file is there but cannot be read: nobody knows whether the check was switched off.
    unsure: bool,
    /// The text that names the server had been on screen when this start began.
    announced_before: bool,
    job: Option<Job>,
    notice: Option<Release>,
    message: Option<String>,
    time: Duration,
}

#[derive(Debug)]
struct Job {
    answer: Receiver<Result<Manifest, Failure>>,
    since: Instant,
    /// The user pressed the button and wants to hear about it, whatever it is.
    asked: bool,
}

impl Checker {
    /// `current` is the running version, `file` where the settings of the check are kept. Without a file nothing is
    /// checked by itself.
    pub fn new(source: Option<Source>, current: &str, file: Option<PathBuf>) -> Self {
        let (Some(source), Ok(current)) = (source, Version::parse(current)) else { return Self(None) };
        let store = file.map(|path| Store { path, version: current.to_string() });
        let read = store.as_ref().map(Store::read);
        let unsure = matches!(read, Some(Err(_)));
        let settings = read.and_then(Result::ok).unwrap_or_default();
        let announced_before = settings.announced();
        Self(Some(Active { source, current, store, settings, unsure, announced_before, job: None, notice: None, message: None, time: check::TIME }))
    }

    /// `false`: this Upfit has no update check, and nothing of it may be shown.
    pub fn is_available(&self) -> bool {
        self.0.is_some()
    }

    /// Once, when the app starts. Nothing is sent until the user has seen [`Self::announced`] in an earlier start, so
    /// never at the first one. `wake` is called on another thread when [`Self::poll`] has something to do.
    pub fn start(&mut self, now: Moment, wake: impl FnOnce() + Send + 'static) {
        let Some(a) = &mut self.0 else { return };
        if a.unsure || !a.announced_before || !a.settings.is_due(now) {
            return;
        }
        // The time is on the disk before the request goes out. If it cannot be, there would be a request at every start.
        if a.change(|s| s.set_last_check(now)) {
            a.run(false, wake);
        }
    }

    /// The text that says what is contacted, and where to switch it off, is on screen. From the next start on the check
    /// runs by itself. Every frame is fine: it is written once.
    pub fn announced(&mut self) {
        if let Some(a) = self.0.as_mut().filter(|a| !a.unsure && !a.settings.announced()) {
            a.change(Settings::set_announced);
        }
    }

    /// The user has not seen that text yet, and there is something to say.
    pub fn must_announce(&self) -> bool {
        self.0.as_ref().is_some_and(|a| !a.unsure && !a.announced_before && a.settings.on())
    }

    /// The button.
    pub fn check_now(&mut self, now: Moment, wake: impl FnOnce() + Send + 'static) {
        let Some(a) = &mut self.0 else { return };
        a.message = None;
        if let Some(job) = &mut a.job {
            job.asked = true;
            return;
        }
        a.change(|s| s.set_last_check(now));
        a.run(true, wake);
    }

    /// Every frame. Never waits. `true` when something changed.
    pub fn poll(&mut self) -> bool {
        let Some(a) = &mut self.0 else { return false };
        let Some(job) = &a.job else { return false };
        let answer = match job.answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Disconnected) => Err(Failure::NoConnection),
            // the thread ends by itself, but up to 4 s later, because WinHTTP is not exact. Its late answer goes nowhere
            Err(TryRecvError::Empty) if job.since.elapsed() > a.time => Err(Failure::TimedOut),
            Err(TryRecvError::Empty) => return false,
        };
        if let Some(job) = a.job.take() {
            a.finish(answer, job.asked);
        }
        true
    }

    pub fn is_running(&self) -> bool {
        self.0.as_ref().is_some_and(|a| a.job.is_some())
    }

    /// The release to tell the user about.
    pub fn notice(&self) -> Option<&Release> {
        self.0.as_ref()?.notice.as_ref()
    }

    /// The answer to the button, one sentence.
    pub fn message(&self) -> Option<&str> {
        self.0.as_ref()?.message.as_deref()
    }

    /// Close the notice. The next check shows it again.
    pub fn later(&mut self) {
        if let Some(a) = &mut self.0 {
            a.notice = None;
        }
    }

    /// Do not tell about this version again; the next one is shown.
    pub fn skip(&mut self) {
        let Some(a) = &mut self.0 else { return };
        if let Some(release) = a.notice.take() {
            a.change(|s| s.set_skipped(&release.version));
        }
    }

    /// Gets and checks the release of [`Self::notice`] when it is started. `updates` is the folder for everything about
    /// updates, `<settings folder>/updates`. `None`: there is no notice, or this Upfit cannot install by itself. Then only
    /// the download page is offered.
    #[cfg(any(test, feature = "self-install"))]
    pub fn updater(&self, updates: PathBuf) -> Option<crate::Updater> {
        let a = self.0.as_ref().filter(|a| a.source.can_install())?;
        Some(crate::Updater::new(a.source.clone(), a.current.clone(), a.settings.seen(), a.notice.as_ref()?.version.clone(), updates))
    }

    pub fn is_on(&self) -> bool {
        self.0.as_ref().is_some_and(|a| !a.unsure && a.settings.on())
    }

    pub fn set_on(&mut self, on: bool) {
        if let Some(a) = &mut self.0 {
            a.change(|s| s.set_on(on));
        }
    }

    /// The channel of the running version.
    pub fn channel(&self) -> Channel {
        self.0.as_ref().map_or(Channel::Stable, |a| Channel::of(&a.current))
    }

    pub fn wants_betas(&self) -> bool {
        self.0.as_ref().is_some_and(Active::betas)
    }

    /// Only matters for a stable version: a beta always hears of the next one.
    pub fn set_betas(&mut self, betas: bool) {
        if let Some(a) = &mut self.0 {
            a.change(|s| s.set_betas(betas));
        }
    }

    pub fn last_check(&self) -> Option<(Moment, Option<LastCheck>)> {
        let a = self.0.as_ref()?;
        Some((a.settings.last_check()?, a.settings.last_result()))
    }

    /// The host that is contacted, for the texts.
    pub fn host(&self) -> &str {
        self.0.as_ref().map_or("", |a| a.source.host())
    }

    /// The page to open for a release. Always under the fixed prefix.
    pub fn page(&self) -> &str {
        let Some(a) = &self.0 else { return "" };
        a.notice.as_ref().map(|r| r.page.as_str()).filter(|p| crate::url::is_under(a.source.page_prefix(), p)).unwrap_or(a.source.page_prefix())
    }
}

impl Active {
    fn betas(&self) -> bool {
        Channel::of(&self.current) == Channel::Beta || self.settings.betas()
    }

    /// Changes the settings in memory and in the file. `false`: they are not in the file.
    fn change(&mut self, change: impl Fn(&mut Settings)) -> bool {
        match self.store.as_ref().map(|store| store.change(&change)) {
            Some(Ok(settings)) => {
                self.settings = settings;
                self.unsure = false;
                true
            }
            Some(Err(_)) | None => {
                change(&mut self.settings);
                false
            }
        }
    }

    fn run(&mut self, asked: bool, wake: impl FnOnce() + Send + 'static) {
        let (send, answer) = mpsc::channel();
        let (source, current, seen, time) = (self.source.clone(), self.current.clone(), self.settings.seen(), self.time);
        let thread = std::thread::Builder::new().name("upfit-update".into()).spawn(move || {
            let _ = send.send(fetch_manifest(&source, &current, &seen, time));
            wake();
        });
        // without a thread the sender is gone, which `poll` reports as a failure
        drop(thread);
        self.job = Some(Job { answer, since: Instant::now(), asked });
    }

    fn finish(&mut self, answer: Result<Manifest, Failure>, asked: bool) {
        let manifest = match answer {
            Ok(manifest) => manifest,
            Err(failure) => {
                self.change(|s| s.set_last_result(&LastCheck::Failed));
                self.message = asked.then(|| failure.to_string());
                return;
            }
        };
        let newer = manifest.newer_than(&self.current, self.betas()).cloned();
        let result = newer.as_ref().map_or(LastCheck::Current, |r| LastCheck::Available(r.version.clone()));
        self.change(|s| {
            s.set_last_result(&result);
            for release in &manifest.releases {
                s.set_seen(release.channel, &release.version);
            }
        });
        self.message = asked.then(|| match &newer {
            Some(r) => format!("Upfit {} is available.", crate::friendly(&r.version.to_string())),
            None => "You have the newest version.".to_owned(),
        });
        // asked for, a skipped version is shown again
        self.notice = newer.filter(|r| asked || self.settings.skipped().as_ref() != Some(&r.version));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DAY;
    use crate::test_server::{folder, signed, source, Answer, Server};

    const T: Moment = 1_800_000_000;
    const V: &str = "0.1.0-beta.1";

    fn wait(c: &mut Checker) {
        let end = Instant::now() + Duration::from_secs(15);
        while c.is_running() {
            assert!(Instant::now() < end, "no answer");
            std::thread::sleep(Duration::from_millis(5));
            c.poll();
        }
    }

    /// A start of the app that is not the first one.
    fn later_start(server: &Server, file: &std::path::Path, version: &str) -> Checker {
        let new = || Checker::new(Some(source(server)), version, Some(file.to_owned()));
        new().announced();
        new()
    }

    /// The same; returns it when the check, if there is one, is over.
    fn start(server: &Server, file: &std::path::Path, version: &str, now: Moment) -> Checker {
        let mut c = later_start(server, file, version);
        c.start(now, || {});
        wait(&mut c);
        c
    }

    fn ask(c: &mut Checker, now: Moment) -> Option<String> {
        c.check_now(now, || {});
        wait(c);
        c.message().map(str::to_owned)
    }

    fn shown(c: &Checker) -> Option<String> {
        c.notice().map(|r| r.version.to_string())
    }

    #[test]
    fn without_a_source_nothing_happens() {
        let file = folder().join("s.json");
        let mut c = Checker::new(None, V, Some(file.clone()));
        c.start(T, || panic!("a thread was started"));
        c.check_now(T, || panic!("a thread was started"));
        c.set_on(true);
        c.set_betas(true);
        c.skip();
        c.announced();
        assert!(!c.must_announce() && !c.is_available() && !c.is_running() && !c.is_on() && !c.poll());
        assert_eq!((c.notice(), c.message(), c.last_check(), c.host(), c.page()), (None, None, None, "", ""));
        assert!(!file.exists());
    }

    #[test]
    fn nothing_is_asked_before_the_user_was_told() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        let begin = || {
            let mut c = Checker::new(Some(source(&server)), V, Some(file.clone()));
            c.start(T, || {});
            wait(&mut c);
            c
        };
        // however often it starts without having said it
        for _ in 0..3 {
            assert!(begin().must_announce());
        }
        assert!(!file.exists() && server.requests().is_empty());
        let mut c = begin();
        c.announced();
        c.announced();
        // still the same start: the text stays, and nothing is asked
        c.start(T, || panic!("a thread was started"));
        assert!(c.must_announce() && !c.is_running() && server.requests().is_empty());
        let c = begin();
        assert_eq!((shown(&c).as_deref(), c.must_announce(), server.requests().len()), (Some("0.1.0-beta.2"), false, 2));
        begin();
        assert_eq!(server.requests().len(), 2, "once a day");
    }

    #[test]
    fn the_button_works_at_the_first_start() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        let mut c = Checker::new(Some(source(&server)), V, Some(file.clone()));
        c.start(T, || {});
        assert_eq!(ask(&mut c, T).as_deref(), Some("Upfit Beta 2 is available."));
        // pressing it is not having read the text
        let mut c = Checker::new(Some(source(&server)), V, Some(file));
        c.start(T + DAY, || {});
        assert!(!c.is_running() && c.must_announce());
    }

    #[test]
    fn switched_off_or_damaged_there_is_nothing_to_announce() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        std::fs::write(&file, "{ broken").unwrap();
        let mut c = Checker::new(Some(source(&server)), V, Some(file.clone()));
        c.announced();
        assert!(!c.must_announce() && !c.is_on());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken", "it may say that the check is off");
        let mut c = Checker::new(Some(source(&server)), V, Some(folder().join("s.json")));
        c.set_on(false);
        assert!(!c.must_announce());
    }

    #[test]
    fn a_newer_version_is_shown_once_a_day() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        let mut c = start(&server, &file, V, T);
        assert_eq!(shown(&c).as_deref(), Some("0.1.0-beta.2"));
        assert_eq!((c.message(), c.page()), (None, "https://updates.example/releases/tag/v0.1.0-beta.2"));
        c.later();
        assert_eq!(shown(&c), None);
        assert_eq!(server.requests().len(), 2);
        assert_eq!(shown(&start(&server, &file, V, T + DAY - 1)), None);
        assert_eq!(server.requests().len(), 2, "not again on the same day");
        assert_eq!(shown(&start(&server, &file, V, T + DAY)).as_deref(), Some("0.1.0-beta.2"));
        assert_eq!(server.requests().len(), 4);
    }

    #[test]
    fn a_page_elsewhere_is_never_opened() {
        let mut c = start(&Server::start(signed(&["0.1.0-beta.2"])), &folder().join("s.json"), V, T);
        c.0.as_mut().unwrap().notice.as_mut().unwrap().page = "https://evil.example/".into();
        assert_eq!(c.page(), "https://updates.example/releases/");
    }

    #[test]
    fn same_and_older_versions_are_not_shown() {
        for version in ["0.1.0-beta.1", "0.1.0-alpha.7", "0.0.9"] {
            let c = start(&Server::start(signed(&[version])), &folder().join("s.json"), V, T);
            assert_eq!((shown(&c), c.last_check()), (None, Some((T, Some(LastCheck::Current)))), "{version}");
        }
    }

    #[test]
    fn a_skipped_version_stays_away_until_the_next_one() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        start(&server, &file, V, T).skip();
        let mut c = start(&server, &file, V, T + DAY);
        assert_eq!(shown(&c), None);
        assert_eq!(ask(&mut c, T + DAY).as_deref(), Some("Upfit Beta 2 is available."));
        assert_eq!(shown(&c).as_deref(), Some("0.1.0-beta.2"), "asked for, it is shown");
        server.now(signed(&["0.1.0-beta.3"]));
        assert_eq!(shown(&start(&server, &file, V, T + 2 * DAY)).as_deref(), Some("0.1.0-beta.3"));
    }

    #[test]
    fn switched_off_means_no_request() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        Checker::new(Some(source(&server)), V, Some(file.clone())).set_on(false);
        let mut c = start(&server, &file, V, T);
        assert!(!c.is_on() && server.requests().is_empty());
        assert_eq!(ask(&mut c, T).as_deref(), Some("Upfit Beta 2 is available."), "the button still works");
        assert!(!c.is_on());
    }

    #[test]
    fn a_failure_is_silent_unless_asked_and_waits_for_the_next_day() {
        let server = Server::start([Answer::status(500), Answer::status(500)]);
        let file = folder().join("s.json");
        let mut c = start(&server, &file, V, T);
        assert_eq!((c.message(), shown(&c), c.last_check()), (None, None, Some((T, Some(LastCheck::Failed)))));
        assert_eq!(server.requests().len(), 1, "one attempt");
        start(&server, &file, V, T + 60);
        assert_eq!(server.requests().len(), 1);
        assert_eq!(ask(&mut c, T + 60).as_deref(), Some("The update server answered with error 500."));
    }

    /// The state before the first release: the address is built in, the files are not there.
    #[test]
    fn a_feed_that_is_not_there_yet() {
        let server = Server::start([Answer::status(404), Answer::status(404)]);
        let file = folder().join("s.json");
        let mut c = start(&server, &file, V, T);
        assert_eq!((c.message(), shown(&c), c.last_check()), (None, None, Some((T, Some(LastCheck::Failed)))));
        for later in [1, 60, DAY - 1] {
            start(&server, &file, V, T + later);
        }
        assert_eq!(server.requests().len(), 1, "one request a day, however often it starts");
        assert_eq!(ask(&mut c, T + 60).as_deref(), Some("The update server has no update information."));
        assert_eq!(server.requests().len(), 2, "no second try");
        // the check at start stays on, and hears of the first release
        server.now(signed(&["0.1.0-beta.2"]));
        assert_eq!(shown(&start(&server, &file, V, T + 60 + DAY)).as_deref(), Some("0.1.0-beta.2"));
    }

    #[test]
    fn an_old_manifest_is_noticed_after_a_restart() {
        let server = Server::start(signed(&["0.1.0-beta.3"]));
        let file = folder().join("s.json");
        start(&server, &file, V, T);
        server.now(signed(&["0.1.0-beta.2"]));
        let mut c = start(&server, &file, V, T + DAY);
        assert_eq!(shown(&c), None);
        assert_eq!(ask(&mut c, T + DAY), Some(Failure::Outdated.to_string()));
    }

    #[test]
    fn a_wrong_clock_neither_stops_nor_repeats_the_check() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        for (now, requests) in [(T + 9000 * DAY, 2), (T, 4), (T + 5, 4), (0, 6), (u64::MAX, 8)] {
            start(&server, &file, V, now);
            assert_eq!(server.requests().len(), requests, "clock at {now}");
        }
    }

    #[test]
    fn a_damaged_or_unwritable_file_means_no_check_by_itself() {
        let server = Server::start(signed(&["0.1.0-beta.2"]));
        let file = folder().join("s.json");
        std::fs::write(&file, "{ broken").unwrap();
        assert!(!start(&server, &file, V, T).is_on());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken", "only looking changes nothing");
        // a folder cannot be made where a file is
        start(&server, &file.join("s.json"), V, T);
        let mut none = Checker::new(Some(source(&server)), V, None);
        none.start(T, || {});
        assert!(!none.is_running() && server.requests().is_empty());
    }

    /// "beta 1.1" only fixes beta 1. Beta 2 is a later one.
    #[test]
    fn a_fix_of_a_beta_is_between_two_betas() {
        const FIX: &str = "0.1.0-beta.1.1";
        for (installed, feed, expected) in [
            (V, FIX, Some(FIX)),
            (FIX, V, None),
            (FIX, FIX, None),
            (FIX, "0.1.0-beta.2", Some("0.1.0-beta.2")),
            ("0.1.0-beta.2", FIX, None),
            (FIX, "0.1.0", Some("0.1.0")),
        ] {
            let server = Server::start(signed(&[feed]));
            let mut c = start(&server, &folder().join("s.json"), installed, T);
            assert_eq!(shown(&c).as_deref(), expected, "{installed} -> {feed}");
            let said = expected.map_or("You have the newest version.".to_owned(), |v| format!("Upfit {} is available.", crate::friendly(v)));
            assert_eq!(ask(&mut c, T), Some(said), "{installed} -> {feed}");
            assert!(server.requests()[0].contains(&format!("User-Agent: Upfit/{installed}\r\n")), "{:?}", server.requests());
        }
    }

    /// The feed goes from beta 1.1 to beta 2 and, wrongly, back: the older file is not taken.
    #[test]
    fn beta_2_beats_a_skipped_fix_of_beta_1() {
        let server = Server::start(signed(&["0.1.0-beta.1.1"]));
        let file = folder().join("s.json");
        let mut c = start(&server, &file, V, T);
        assert_eq!(c.page(), "https://updates.example/releases/tag/v0.1.0-beta.1.1");
        c.skip();
        assert_eq!(shown(&start(&server, &file, V, T + DAY)), None);
        server.now(signed(&["0.1.0-beta.2"]));
        assert_eq!(shown(&start(&server, &file, V, T + 2 * DAY)).as_deref(), Some("0.1.0-beta.2"));
        server.now(signed(&["0.1.0-beta.1.1"]));
        let mut c = start(&server, &file, V, T + 3 * DAY);
        assert_eq!(shown(&c), None);
        assert!(ask(&mut c, T + 3 * DAY).unwrap().starts_with("The update server sent old update information"));
    }

    #[test]
    fn a_stable_version_and_its_channel() {
        let server = Server::start(signed(&["0.1.1", "0.2.0-beta.1"]));
        let file = folder().join("s.json");
        let mut c = start(&server, &file, "0.1.0", T);
        assert_eq!((shown(&c).as_deref(), c.channel(), c.wants_betas()), (Some("0.1.1"), Channel::Stable, false));
        c.set_betas(true);
        ask(&mut c, T);
        assert_eq!(shown(&c).as_deref(), Some("0.2.0-beta.1"));
    }

    #[test]
    fn a_click_during_the_check_at_start_is_answered() {
        let server = Server::start(signed(&["0.1.0-beta.1"]));
        let mut c = later_start(&server, &folder().join("s.json"), V);
        c.start(T, || {});
        assert_eq!(ask(&mut c, T).as_deref(), Some("You have the newest version."));
        assert_eq!(server.requests().len(), 2, "one check, not two");
    }

    #[test]
    fn a_slow_server_is_given_up_in_time() {
        let [m, s] = signed(&["0.1.0-beta.2"]);
        // a silent one holds WinHTTP for 4 s
        for first in [m.drip(), Answer::silent()] {
            let server = Server::start([first, s.clone()]);
            let mut c = Checker::new(Some(source(&server)), V, Some(folder().join("s.json")));
            c.0.as_mut().unwrap().time = Duration::from_millis(700);
            let begin = Instant::now();
            assert_eq!(ask(&mut c, T), Some(Failure::TimedOut.to_string()));
            assert!((700..1500).contains(&begin.elapsed().as_millis()), "{:?}", begin.elapsed());
        }
        assert_eq!(check::TIME, Duration::from_secs(20), "the limit in the program");
    }

    #[test]
    fn the_caller_never_waits() {
        let server = Server::start([Answer::silent(), Answer::silent()]);
        let mut c = later_start(&server, &folder().join("s.json"), V);
        let begin = Instant::now();
        c.start(T, || {});
        for _ in 0..1000 {
            c.poll();
        }
        assert!(c.is_running() && begin.elapsed() < Duration::from_millis(500), "{:?}", begin.elapsed());
    }
}
