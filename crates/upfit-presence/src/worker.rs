//! The thread that talks to Discord, and the one-place slot the app leaves its wish in.
//!
//! The slot holds only the latest activity, so a burst collapses by itself. The lock is never held
//! during pipe work, which is why the app can never be made to wait by Discord.

use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::frame::{self, Decoder};
use crate::message::{self, Answer, Shown};
use crate::pipe::{self, Pipe};
use crate::Status;

#[derive(Clone, Debug)]
pub(crate) struct Settings {
    /// The pipes' paths without the digit at the end, in the order to look. Windows has one.
    pub pipe_prefixes: Vec<String>,
    /// Smallest time between two updates.
    pub update_interval: Duration,
    /// Pause after finding no pipe; doubles up to `retry_max`.
    pub retry_first: Duration,
    /// Also the pause after Discord refused the connection.
    pub retry_max: Duration,
    /// Pause after a working connection ended.
    pub after_loss: Duration,
    /// How long Discord may take for an answer.
    pub answer_timeout: Duration,
    /// How often an idle connection is looked at (pings, a closed Discord).
    pub idle_tick: Duration,
    /// How often the pipe is looked at while an answer is due.
    pub poll: Duration,
    /// The longest a drop may take.
    pub drop_wait: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pipe_prefixes: pipe::prefixes(),
            // Discord allows 5 updates in 20 s. This gives at most 4 in any 20 s, which leaves
            // room for the one clear at the end that does not wait its turn.
            update_interval: Duration::from_millis(5_250),
            retry_first: Duration::from_secs(5),
            retry_max: Duration::from_secs(60),
            // Discord is said to slow down clients that connect more than twice a minute.
            after_loss: Duration::from_secs(30),
            answer_timeout: Duration::from_secs(10),
            idle_tick: Duration::from_secs(1),
            poll: Duration::from_millis(15),
            drop_wait: Duration::from_millis(300),
        }
    }
}

#[derive(Debug)]
struct Slot {
    wanted: Option<Shown>,
    /// Counts changes of `wanted`, so the thread can wait for the next one.
    change: u64,
    status: Status,
    stop: bool,
    finished: bool,
}

#[derive(Debug)]
struct Shared {
    slot: Mutex<Slot>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait_while(&self, timeout: Duration, condition: impl FnMut(&mut Slot) -> bool) {
        drop(self.wake.wait_timeout_while(self.lock(), timeout, condition));
    }

    fn stopping(&self) -> bool {
        self.lock().stop
    }

    fn set_status(&self, status: Status) {
        self.lock().status = status;
    }
}

/// The app's side. Dropping it ends the thread.
#[derive(Debug)]
pub(crate) struct Worker {
    shared: Arc<Shared>,
    drop_wait: Duration,
}

impl Worker {
    pub(crate) fn start(app_id: String, settings: Settings) -> io::Result<Self> {
        let slot = Slot { wanted: None, change: 0, status: Status::DiscordNotRunning, stop: false, finished: false };
        let shared = Arc::new(Shared { slot: Mutex::new(slot), wake: Condvar::new() });
        let drop_wait = settings.drop_wait;
        let client = Client { shared: Arc::clone(&shared), settings, app_id, last_update: None, next_nonce: 1 };
        thread::Builder::new().name("discord-presence".to_owned()).spawn(move || client.run())?;
        Ok(Self { shared, drop_wait })
    }

    pub(crate) fn want(&self, wanted: Option<Shown>) {
        let mut slot = self.shared.lock();
        if slot.wanted != wanted {
            slot.wanted = wanted;
            slot.change = slot.change.wrapping_add(1);
            drop(slot);
            self.shared.wake.notify_all();
        }
    }

    pub(crate) fn status(&self) -> Status {
        self.shared.lock().status.clone()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
        // Long enough for the clear to go out. If Discord hangs, the thread is left behind.
        self.shared.wait_while(self.drop_wait, |slot| !slot.finished);
    }
}

/// The thread's side.
struct Client {
    shared: Arc<Shared>,
    settings: Settings,
    app_id: String,
    last_update: Option<Instant>,
    next_nonce: u64,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shared.lock().finished = true;
        self.shared.wake.notify_all();
    }
}

/// Why the thread is no longer talking to a Discord it had found.
enum End {
    /// The app wants to stop.
    Stopped,
    /// The other end went away, as when Discord quits.
    Gone,
    /// Something to tell the user.
    Failed(String),
}

impl From<io::Error> for End {
    fn from(_: io::Error) -> Self {
        Self::Gone
    }
}

impl Client {
    fn run(mut self) {
        let mut retry = self.settings.retry_first;
        while !self.shared.stopping() {
            let (status, pause) = match self.connect() {
                Ok(Some(mut connection)) => {
                    retry = self.settings.retry_first;
                    self.shared.set_status(Status::Connected);
                    match self.serve(&mut connection) {
                        End::Stopped => return,
                        End::Gone => (Status::DiscordNotRunning, self.settings.after_loss),
                        End::Failed(why) => (Status::Error(why), self.settings.after_loss),
                    }
                }
                Ok(None) => {
                    let pause = retry;
                    retry = (retry * 2).min(self.settings.retry_max);
                    (Status::DiscordNotRunning, pause)
                }
                Err(End::Stopped) => return,
                Err(End::Gone) => (Status::DiscordNotRunning, self.settings.after_loss),
                Err(End::Failed(why)) => (Status::Error(why), self.settings.retry_max),
            };
            self.shared.set_status(status);
            self.shared.wait_while(pause, |slot| !slot.stop);
        }
    }

    /// The first of the pipes that completes the handshake. `None`: there is no pipe at all.
    fn connect(&self) -> Result<Option<Connection>, End> {
        let mut failure = None;
        let paths = self.settings.pipe_prefixes.iter().flat_map(|prefix| (0..10).map(move |digit| format!("{prefix}{digit}")));
        for path in paths {
            let attempt = match Pipe::open(&path) {
                Ok(pipe) => self.shake_hands(pipe),
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => Err(End::Failed(match error.raw_os_error() {
                    Some(code) => format!("Discord's pipe did not open (system error {code})"),
                    None => "Discord's pipe did not open".to_owned(),
                })),
            };
            match attempt {
                Ok(connection) => return Ok(Some(connection)),
                Err(End::Stopped) => return Err(End::Stopped),
                // Keep the first reason: the lowest pipe is the Discord that was started first.
                Err(end) => failure = failure.or(Some(end)),
            }
        }
        failure.map_or(Ok(None), Err)
    }

    fn shake_hands(&self, pipe: Pipe) -> Result<Connection, End> {
        let mut connection = Connection { pipe, decoder: Decoder::default() };
        connection.pipe.write(&frame::encode(frame::HANDSHAKE, message::handshake(&self.app_id).to_string().as_bytes()))?;
        let deadline = Instant::now() + self.settings.answer_timeout;
        loop {
            for (answer, payload) in connection.receive()? {
                match answer.event.as_deref() {
                    Some("READY") => return Ok(connection),
                    Some("ERROR") => return Err(refused(&payload)),
                    _ => {}
                }
            }
            if self.shared.stopping() {
                return Err(End::Stopped);
            }
            if Instant::now() > deadline {
                return Err(no_answer());
            }
            thread::sleep(self.settings.poll);
        }
    }

    /// Keeps Discord showing what the slot says until something ends.
    fn serve(&mut self, connection: &mut Connection) -> End {
        match self.serve_until_error(connection) {
            Ok(()) => End::Stopped,
            Err(end) => end,
        }
    }

    fn serve_until_error(&mut self, connection: &mut Connection) -> Result<(), End> {
        // A new connection starts with nothing shown, so the wish is sent again after a restart.
        let mut shown: Option<Shown> = None;
        let mut due: Option<Due> = None;
        loop {
            for (answer, payload) in connection.receive()? {
                if due.as_ref().is_some_and(|due| answer.nonce.as_ref() == Some(&due.nonce)) {
                    due = None;
                    self.shared.set_status(match answer.event.as_deref() {
                        Some("ERROR") => Status::Error(format!("Discord refused: {}", message::reason(&payload).1)),
                        _ => Status::Connected,
                    });
                }
            }
            if due.as_ref().is_some_and(|due| Instant::now() > due.deadline) {
                return Err(no_answer());
            }

            let (wanted, change, stop) = {
                let slot = self.shared.lock();
                (slot.wanted, slot.change, slot.stop)
            };
            if stop {
                if shown.is_some() {
                    self.say_goodbye(connection)?;
                }
                return Ok(());
            }

            // One command at a time, and not sooner than the interval allows. Whatever is wanted
            // by then is what goes out; anything in between is never sent.
            let mut wait = self.settings.idle_tick;
            if due.is_some() {
                wait = self.settings.poll;
            } else if wanted != shown {
                let pause = self.last_update.map_or(Duration::ZERO, |at| self.settings.update_interval.saturating_sub(at.elapsed()));
                if pause.is_zero() {
                    due = Some(self.send(connection, wanted)?);
                    shown = wanted;
                    wait = self.settings.poll;
                } else {
                    wait = wait.min(pause);
                }
            }
            self.shared.wait_while(wait, |slot| !slot.stop && slot.change == change);
        }
    }

    fn send(&mut self, connection: &mut Connection, wanted: Option<Shown>) -> io::Result<Due> {
        let nonce = self.next_nonce.to_string();
        self.next_nonce = self.next_nonce.wrapping_add(1);
        let command = message::set_activity(wanted, std::process::id(), &nonce);
        connection.pipe.write(&frame::encode(frame::FRAME, command.to_string().as_bytes()))?;
        let now = Instant::now();
        self.last_update = Some(now);
        Ok(Due { nonce, deadline: now + self.settings.answer_timeout })
    }

    /// The clear at the end. Gives Discord a moment to confirm before the pipe closes.
    fn say_goodbye(&mut self, connection: &mut Connection) -> Result<(), End> {
        let due = self.send(connection, None)?;
        let deadline = Instant::now() + self.settings.drop_wait / 2;
        while Instant::now() < deadline {
            if connection.receive()?.iter().any(|(answer, _)| answer.nonce.as_ref() == Some(&due.nonce)) {
                break;
            }
            thread::sleep(self.settings.poll);
        }
        Ok(())
    }
}

/// A command Discord has not answered yet.
struct Due {
    nonce: String,
    deadline: Instant,
}

struct Connection {
    pipe: Pipe,
    decoder: Decoder,
}

impl Connection {
    /// Everything that has arrived, never waiting. Pings are answered here.
    fn receive(&mut self) -> Result<Vec<(Answer, Vec<u8>)>, End> {
        let bytes = self.pipe.read_available()?;
        self.decoder.push(&bytes);
        let mut answers = Vec::new();
        while let Some(frame) = self.decoder.next_frame().map_err(|_| not_discord())? {
            match frame.opcode {
                frame::FRAME => answers.push((message::answer(&frame.payload), frame.payload)),
                frame::PING => self.pipe.write(&frame::encode(frame::PONG, &frame.payload))?,
                frame::PONG => {}
                // 1000 is a normal goodbye.
                frame::CLOSE if message::reason(&frame.payload).0 == Some(1000) => return Err(End::Gone),
                frame::CLOSE => return Err(refused(&frame.payload)),
                _ => return Err(not_discord()),
            }
        }
        Ok(answers)
    }
}

fn refused(payload: &[u8]) -> End {
    End::Failed(format!("Discord refused: {}", message::reason(payload).1))
}

fn no_answer() -> End {
    End::Failed("Discord did not answer".to_owned())
}

fn not_discord() -> End {
    End::Failed("Discord's answer was not understood".to_owned())
}

#[cfg(all(test, any(windows, unix)))]
mod tests;
