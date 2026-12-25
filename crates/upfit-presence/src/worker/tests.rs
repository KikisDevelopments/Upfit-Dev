//! The whole client against a fake Discord: a real named pipe (Windows) or Unix domain socket (macOS, Linux) with a
//! name only this test uses. Nothing here can reach a real Discord, because the prefix is always a test one.

use serde_json::{json, Value};

use super::*;
use crate::frame::Frame;
use crate::{Activity, Config, Presence, Product, State};
use stand_in::StandIn;

/// Discord's end of the pipe. `read_available` is an error while there is no client.
#[cfg(windows)]
mod stand_in {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io;
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use std::ptr;

    use crate::pipe::Pipe;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, instances: u32, out: u32, input: u32, timeout: u32, security: *const c_void) -> RawHandle;
    }

    pub(super) type StandIn = Pipe;

    pub(super) fn prefix(test: &str) -> String {
        format!(r"\\?\pipe\upfit-presence-test-{}-{test}-", std::process::id())
    }

    pub(super) fn listen(path: &str) -> StandIn {
        let name: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // SAFETY: `name` is a zero-terminated string that outlives the call; no security attributes.
        // 3 = duplex, 8 = byte mode, local clients only; one instance.
        let handle = unsafe { CreateNamedPipeW(name.as_ptr(), 3, 8, 1, 65536, 65536, 0, ptr::null()) };
        assert_ne!(handle as isize, -1, "{path}: {}", io::Error::last_os_error());
        // SAFETY: the handle was just made, is valid, and nothing else owns it.
        Pipe::from_file(unsafe { File::from_raw_handle(handle) })
    }
}

/// Discord's end of the socket. `read_available` is an error while there is no client.
#[cfg(unix)]
mod stand_in {
    use std::fs;
    use std::io;
    use std::os::unix::net::UnixListener;

    use crate::pipe::Pipe;

    pub(super) struct StandIn {
        listener: UnixListener,
        path: String,
        client: Option<Pipe>,
    }

    /// Short: a socket's path may have no more than 103 bytes on macOS, and its temporary folder needs 49.
    pub(super) fn prefix(test: &str) -> String {
        format!("{}/upfit-{}-{test}-", std::env::temp_dir().display().to_string().trim_end_matches('/'), std::process::id())
    }

    pub(super) fn listen(path: &str) -> StandIn {
        let _ = fs::remove_file(path);
        let listener = UnixListener::bind(path).unwrap_or_else(|error| panic!("{path}: {error}"));
        listener.set_nonblocking(true).unwrap();
        StandIn { listener, path: path.to_owned(), client: None }
    }

    impl StandIn {
        fn client(&mut self) -> io::Result<&mut Pipe> {
            if self.client.is_none() {
                self.client = Some(Pipe::from_stream(self.listener.accept()?.0)?);
            }
            self.client.as_mut().ok_or_else(|| io::ErrorKind::NotConnected.into())
        }

        pub(super) fn read_available(&mut self) -> io::Result<Vec<u8>> {
            self.client()?.read_available()
        }

        pub(super) fn write(&mut self, frame: &[u8]) -> io::Result<()> {
            self.client()?.write(frame)
        }
    }

    impl Drop for StandIn {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

const PATIENCE: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_millis(250);

/// One Discord, good for one client. Dropping it is Discord quitting.
struct FakeDiscord {
    pipe: StandIn,
    decoder: Decoder,
}

impl FakeDiscord {
    fn start(path: &str) -> Self {
        Self { pipe: stand_in::listen(path), decoder: Decoder::default() }
    }

    /// The next frame, or `None` if none came in time or the client has gone.
    fn receive(&mut self, patience: Duration) -> Option<Frame> {
        let end = Instant::now() + patience;
        loop {
            if let Some(frame) = self.decoder.next_frame().unwrap() {
                return Some(frame);
            }
            // Errors here mean "no client yet" or "client gone": both are waited out.
            let bytes = self.pipe.read_available().unwrap_or_default();
            if bytes.is_empty() {
                if Instant::now() > end {
                    return None;
                }
                thread::sleep(Duration::from_millis(2));
            }
            self.decoder.push(&bytes);
        }
    }

    fn send(&mut self, opcode: u32, json: &Value) {
        self.pipe.write(&frame::encode(opcode, json.to_string().as_bytes())).unwrap();
    }

    fn accept(&mut self) -> Value {
        let hello = self.receive(PATIENCE).expect("no handshake");
        assert_eq!(hello.opcode, frame::HANDSHAKE);
        self.send(frame::FRAME, &json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1, "user": { "username": "Mason" } } }));
        serde_json::from_slice(&hello.payload).unwrap()
    }

    /// The next `SET_ACTIVITY`, not yet answered.
    fn command(&mut self, patience: Duration) -> Option<Value> {
        let frame = self.receive(patience)?;
        assert_eq!(frame.opcode, frame::FRAME);
        let json: Value = serde_json::from_slice(&frame.payload).unwrap();
        assert_eq!(json["cmd"], "SET_ACTIVITY");
        assert_eq!(json["args"]["pid"], std::process::id());
        Some(json)
    }

    /// The state text of the next activity (`null` for a clear), answered as Discord does.
    fn activity(&mut self) -> Value {
        let json = self.command(PATIENCE).expect("no activity");
        self.send(frame::FRAME, &json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": json["nonce"], "data": {} }));
        json["args"]["activity"]["state"].clone()
    }

    fn assert_quiet(&mut self) {
        assert_eq!(self.receive(QUIET), None);
    }
}

fn settings(test: &str) -> Settings {
    Settings {
        pipe_prefixes: vec![stand_in::prefix(test)],
        update_interval: Duration::from_millis(20),
        retry_first: Duration::from_millis(20),
        retry_max: Duration::from_millis(80),
        after_loss: Duration::from_millis(40),
        answer_timeout: Duration::from_secs(5),
        idle_tick: Duration::from_millis(20),
        poll: Duration::from_millis(2),
        drop_wait: Duration::from_secs(2),
    }
}

fn pipe(settings: &Settings, digit: u32) -> String {
    format!("{}{digit}", settings.pipe_prefixes[0])
}

fn config() -> Config {
    Config { app_id: Some("1234".to_owned()), enabled: true }
}

fn doing(state: State) -> Activity {
    Activity { product: Product::Studio, state, since: None }
}

fn wait_for(presence: &Presence, wanted: impl Fn(&Status) -> bool) {
    let end = Instant::now() + PATIENCE;
    while !wanted(&presence.status()) {
        assert!(Instant::now() < end, "status stayed {:?}", presence.status());
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn shakes_hands_then_shows_changes_and_clears() {
    let settings = settings("basic");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::EditingVehicle));
    assert_eq!(discord.accept(), json!({ "v": 1, "client_id": "1234" }));
    assert_eq!(discord.activity(), "Editing a vehicle");
    wait_for(&presence, |s| *s == Status::Connected);
    presence.set(doing(State::Exporting));
    assert_eq!(discord.activity(), "Exporting");
    presence.clear();
    assert_eq!(discord.activity(), Value::Null);
}

#[test]
fn connects_but_sends_nothing_until_there_is_an_activity() {
    let settings = settings("nothing");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    discord.accept();
    wait_for(&presence, |s| *s == Status::Connected);
    presence.clear();
    discord.assert_quiet();
}

#[test]
fn finds_discord_on_the_last_pipe() {
    let settings = settings("last");
    let mut discord = FakeDiscord::start(&pipe(&settings, 9));
    let presence = Presence::with_settings(config(), settings);
    discord.accept();
    wait_for(&presence, |s| *s == Status::Connected);
}

#[test]
fn the_same_activity_again_costs_nothing() {
    let settings = settings("same");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::Idle));
    discord.accept();
    assert_eq!(discord.activity(), "Idle");
    for _ in 0..1000 {
        presence.set(doing(State::Idle));
    }
    discord.assert_quiet();
}

#[test]
fn a_burst_becomes_the_first_and_the_last_and_keeps_the_interval() {
    let interval = Duration::from_millis(400);
    let settings = Settings { update_interval: interval, ..settings("burst") };
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::Idle));
    discord.accept();
    assert_eq!(discord.activity(), "Idle");
    let first = Instant::now();
    for _ in 0..200 {
        presence.set(doing(State::EditingVehicle));
        presence.set(doing(State::CheckingFiles));
    }
    presence.set(doing(State::Exporting));
    assert_eq!(discord.activity(), "Exporting");
    // `first` was taken a little after the first update left, hence the allowance.
    assert!(first.elapsed() > interval - Duration::from_millis(60), "{:?}", first.elapsed());
    discord.assert_quiet();
}

#[test]
fn nothing_new_is_sent_while_an_answer_is_due() {
    let settings = settings("lockstep");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::Idle));
    discord.accept();
    let first = discord.command(PATIENCE).unwrap();
    presence.set(doing(State::Exporting));
    discord.assert_quiet();
    discord.send(frame::FRAME, &json!({ "cmd": "SET_ACTIVITY", "nonce": first["nonce"] }));
    assert_eq!(discord.activity(), "Exporting");
}

#[test]
fn comes_back_by_itself_after_discord_restarts() {
    let settings = settings("restart");
    let path = pipe(&settings, 0);
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::EditingVehicle));
    thread::sleep(Duration::from_millis(100));
    assert_eq!(presence.status(), Status::DiscordNotRunning);

    let mut discord = FakeDiscord::start(&path);
    discord.accept();
    assert_eq!(discord.activity(), "Editing a vehicle");
    wait_for(&presence, |s| *s == Status::Connected);

    drop(discord);
    wait_for(&presence, |s| *s == Status::DiscordNotRunning);
    presence.set(doing(State::Exporting));

    let mut discord = FakeDiscord::start(&path);
    discord.accept();
    assert_eq!(discord.activity(), "Exporting");
    wait_for(&presence, |s| *s == Status::Connected);
}

#[test]
fn shows_the_activity_again_after_a_restart_without_a_new_call() {
    let settings = settings("again");
    let path = pipe(&settings, 0);
    let mut discord = FakeDiscord::start(&path);
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::CheckingFiles));
    discord.accept();
    assert_eq!(discord.activity(), "Checking files");
    drop(discord);
    wait_for(&presence, |s| *s == Status::DiscordNotRunning);
    let mut discord = FakeDiscord::start(&path);
    discord.accept();
    assert_eq!(discord.activity(), "Checking files");
}

#[test]
fn dropping_clears_the_activity_first() {
    let settings = Settings { update_interval: Duration::from_secs(60), ..settings("drop") };
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::Idle));
    discord.accept();
    assert_eq!(discord.activity(), "Idle");
    let dropping = thread::spawn(move || drop(presence));
    assert_eq!(discord.activity(), Value::Null);
    dropping.join().unwrap();
}

#[test]
fn a_hanging_discord_holds_up_neither_calls_nor_drop() {
    let settings = Settings { drop_wait: Duration::from_millis(200), ..settings("hang") };
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::Idle));
    discord.accept();
    discord.command(PATIENCE).unwrap(); // and never an answer
    let start = Instant::now();
    for i in 0..1000 {
        presence.set(doing(if i % 2 == 0 { State::Exporting } else { State::Idle }));
        let _ = presence.status();
    }
    assert!(start.elapsed() < Duration::from_millis(500), "calls took {:?}", start.elapsed());
    let start = Instant::now();
    drop(presence);
    assert!(start.elapsed() < Duration::from_millis(700), "drop took {:?}", start.elapsed());
}

#[test]
fn drop_is_quick_when_discord_never_answers_the_handshake() {
    let settings = settings("mute");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    discord.receive(PATIENCE).expect("no handshake");
    let start = Instant::now();
    drop(presence);
    assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
}

#[test]
fn a_missing_answer_is_an_error() {
    let settings = Settings { answer_timeout: Duration::from_millis(50), ..settings("timeout") };
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    discord.receive(PATIENCE).expect("no handshake");
    wait_for(&presence, |s| *s == Status::Error("Discord did not answer".to_owned()));
}

#[test]
fn a_refused_id_is_reported_and_not_hammered() {
    let settings = Settings { retry_max: Duration::from_secs(60), ..settings("refused") };
    let path = pipe(&settings, 0);
    let mut discord = FakeDiscord::start(&path);
    let presence = Presence::with_settings(config(), settings);
    discord.receive(PATIENCE).expect("no handshake");
    discord.send(frame::CLOSE, &json!({ "code": 4000, "message": "Invalid Client ID" }));
    wait_for(&presence, |s| *s == Status::Error("Discord refused: Invalid Client ID (4000)".to_owned()));
    drop(discord);
    let mut discord = FakeDiscord::start(&path);
    discord.assert_quiet();
}

#[test]
fn a_refused_activity_is_reported_and_the_next_one_still_goes_out() {
    let settings = settings("error");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::Idle));
    discord.accept();
    let command = discord.command(PATIENCE).unwrap();
    discord.send(frame::FRAME, &json!({ "cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": command["nonce"], "data": { "code": 4000, "message": "bad" } }));
    wait_for(&presence, |s| *s == Status::Error("Discord refused: bad (4000)".to_owned()));
    discord.assert_quiet();
    presence.set(doing(State::Exporting));
    assert_eq!(discord.activity(), "Exporting");
    wait_for(&presence, |s| *s == Status::Connected);
}

#[test]
fn answers_a_ping_with_the_same_payload() {
    let settings = settings("ping");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    let _presence = Presence::with_settings(config(), settings);
    discord.accept();
    discord.send(frame::PING, &json!({ "n": 5 }));
    assert_eq!(discord.receive(PATIENCE), Some(Frame { opcode: frame::PONG, payload: b"{\"n\":5}".to_vec() }));
}

#[test]
fn garbage_from_the_pipe_is_survived() {
    let settings = settings("garbage");
    let path = pipe(&settings, 0);
    let mut discord = FakeDiscord::start(&path);
    let presence = Presence::with_settings(config(), settings);
    presence.set(doing(State::Idle));
    discord.accept();
    discord.pipe.write(&[0xff; 64]).unwrap();
    wait_for(&presence, |s| matches!(s, Status::Error(_)));
    drop(discord);
    let mut discord = FakeDiscord::start(&path);
    discord.accept();
    assert_eq!(discord.activity(), "Idle");
}

#[test]
fn switched_off_or_without_an_id_opens_nothing() {
    let settings = settings("off");
    let mut discord = FakeDiscord::start(&pipe(&settings, 0));
    for (config, status) in [(Config { enabled: false, ..config() }, Status::Off), (Config { app_id: None, enabled: true }, Status::NoAppId)] {
        let presence = Presence::with_settings(config, settings.clone());
        presence.set(doing(State::Exporting));
        presence.clear();
        assert_eq!(presence.status(), status);
        assert!(presence.worker.is_none(), "no thread may be started");
        // "No client yet" is an error on the fake's side; a client would have made it `Ok`.
        thread::sleep(QUIET);
        assert!(discord.pipe.read_available().is_err(), "someone opened the pipe");
        discord.assert_quiet();
    }
}

/// As a Discord from Flatpak or Snap: nothing at the first place, a client at a later one.
#[test]
fn finds_discord_at_a_later_place() {
    let mut settings = settings("place");
    let path = pipe(&settings, 1);
    settings.pipe_prefixes.insert(0, stand_in::prefix("nobody"));
    let mut discord = FakeDiscord::start(&path);
    let presence = Presence::with_settings(config(), settings);
    discord.accept();
    wait_for(&presence, |s| *s == Status::Connected);
}

/// A Discord that crashed leaves its socket's file behind. That is "not running", not an error, and the next Discord is
/// found.
#[cfg(unix)]
#[test]
fn a_left_behind_socket_is_no_discord() {
    let settings = settings("stale");
    let path = pipe(&settings, 0);
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(std::path::Path::new(&path).exists());
    assert_eq!(Pipe::open(&path).unwrap_err().kind(), io::ErrorKind::NotFound);
    let presence = Presence::with_settings(config(), settings);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(presence.status(), Status::DiscordNotRunning);
    let mut discord = FakeDiscord::start(&path);
    discord.accept();
    wait_for(&presence, |s| *s == Status::Connected);
}

/// The real numbers against Discord's "5 updates per 20 seconds", counting the clear at the end.
#[test]
fn the_shipped_interval_keeps_discords_limit() {
    let interval = Settings::default().update_interval;
    let window = Duration::from_secs(20);
    let updates_in_window = window.as_millis() / interval.as_millis() + 1;
    assert!(updates_in_window < 5, "{updates_in_window} updates and one clear");
}
