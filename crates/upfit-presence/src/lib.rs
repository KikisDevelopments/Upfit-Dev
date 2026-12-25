//! Discord Rich Presence for the Upfit desktop app.
//!
//! Talks to the Discord client on the same computer through its local pipe
//! (`\\?\pipe\discord-ipc-0` to `-9`; on macOS and Linux a Unix domain socket `discord-ipc-0` to `-9`).
//!
//! ```no_run
//! use upfit_presence::{Activity, Config, Presence, Product, State, APP_ID};
//! let started = std::time::SystemTime::now(); // once per session, not once per frame
//! let presence = Presence::new(Config { app_id: APP_ID.map(str::to_owned), enabled: true });
//! presence.set(Activity { product: Product::Studio, state: State::EditingVehicle, since: Some(started) });
//! ```
//!
//! **What it promises**
//!
//! - `set`, `clear` and `status` never wait for Discord: they only touch a small shared slot. All
//!   pipe work is on one thread of its own. Calling `set` every frame is fine: an unchanged
//!   activity does nothing, and of several changes in a row only the latest is sent.
//! - With `enabled: false` or no application id nothing is opened and no thread is started.
//! - No document data can leave: an [`Activity`] is two closed enums and a start time. Every text
//!   that is sent is a constant in this crate. Nothing Discord answers about its user is kept.
//! - No network use. Windows, macOS and Linux; on anything else this is a no-op.

use std::time::SystemTime;

use worker::{Settings, Worker};

mod config;
mod frame;
mod message;
mod pipe;
mod worker;

pub use message::{IMAGE_CHECK, IMAGE_SIRENS, IMAGE_STUDIO};

/// Upfit's Discord application id. **This is the one place it goes.** It is public, not a secret.
///
/// With `None` presence reports
/// [`Status::NoAppId`] and does nothing.
pub const APP_ID: Option<&str> = Some("1585928239661191283");

/// The part of Upfit that is in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Product {
    Studio,
    Sirens,
    Check,
}

/// What the user is doing, in general terms only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Idle,
    EditingVehicle,
    PaintingSirenPattern,
    CheckingFiles,
    Exporting,
}

/// Everything that can be shown. There is deliberately no field for text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activity {
    pub product: Product,
    pub state: State,
    /// Start of the "elapsed" clock, or `None` for no clock. Keep one value per session: a new
    /// time on every call would count as a new activity. Sent in whole seconds.
    pub since: Option<SystemTime>,
}

/// Settings for [`Presence::new`]. To change one, drop the `Presence` and make a new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// Discord application id; normally `APP_ID.map(str::to_owned)`.
    pub app_id: Option<String>,
    /// The user's setting.
    pub enabled: bool,
}

/// For the settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Switched off, or not supported on this system.
    Off,
    /// Switched on, but there is no application id.
    NoAppId,
    /// No Discord found (yet). It is looked for again quietly.
    DiscordNotRunning,
    /// Discord accepted the connection.
    Connected,
    /// Something went wrong; short text for the user. Retried quietly where that can help.
    Error(String),
}

/// The connection to Discord. Keep one for the whole run of the app.
///
/// Dropping it clears the activity. The drop waits for that for at most about 0.3 s, normally a
/// few hundredths of a second.
#[derive(Debug)]
pub struct Presence {
    /// Only there when switched on with a usable id.
    worker: Option<Worker>,
    /// The status while there is no worker.
    idle: Status,
}

impl Presence {
    /// Starts looking for Discord in the background and returns at once.
    pub fn new(config: Config) -> Self {
        Self::with_settings(config, Settings::default())
    }

    fn with_settings(config: Config, settings: Settings) -> Self {
        let worker = config::usable_app_id(&config)
            .and_then(|app_id| Worker::start(app_id, settings).map_err(|error| Status::Error(format!("The presence thread did not start: {error}"))));
        match worker {
            Ok(worker) => Self { worker: Some(worker), idle: Status::Off },
            Err(idle) => Self { worker: None, idle },
        }
    }

    /// Shows this activity. Never waits; cheap to call every frame.
    pub fn set(&self, activity: Activity) {
        if let Some(worker) = &self.worker {
            worker.want(Some(activity.into()));
        }
    }

    /// Shows nothing, but stays connected. Never waits.
    pub fn clear(&self) {
        if let Some(worker) = &self.worker {
            worker.want(None);
        }
    }

    /// The state of the connection. Never waits.
    pub fn status(&self) -> Status {
        self.worker.as_ref().map_or_else(|| self.idle.clone(), Worker::status)
    }
}
