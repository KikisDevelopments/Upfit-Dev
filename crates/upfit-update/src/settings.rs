//! What is remembered between starts, in one small file.
//!
//! Every value is read by itself: a missing or odd one gets its own default and the others stay. Fields of a later
//! version are kept when the file is written.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use semver::Version;
use serde_json::{Map, Value};

use crate::manifest::Channel;

pub(crate) const DAY: u64 = 24 * 60 * 60;

/// The highest version announced so far, per channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub stable: Option<Version>,
    pub beta: Option<Version>,
}

/// How the last check ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastCheck {
    /// There was no newer version.
    Current,
    /// This version was newer.
    Available(Version),
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Settings(Map<String, Value>);

impl Settings {
    /// Check by itself. On unless switched off; something that is neither on nor off counts as off.
    pub fn on(&self) -> bool {
        self.0.get("check_at_start").is_none_or(|v| v.as_bool() == Some(true))
    }

    pub fn set_on(&mut self, on: bool) {
        self.set("check_at_start", on);
    }

    /// Offer to install an update from inside Upfit. On unless switched off; something that is neither on nor off counts as
    /// off.
    pub fn installs(&self) -> bool {
        self.0.get("install_updates").is_none_or(|v| v.as_bool() == Some(true))
    }

    pub fn set_installs(&mut self, on: bool) {
        self.set("install_updates", on);
    }

    /// The user has seen, in an earlier start or this one, what is contacted and where to switch it off.
    pub fn announced(&self) -> bool {
        self.0.get("announced").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn set_announced(&mut self) {
        self.set("announced", true);
    }

    /// A stable version also hears of betas.
    pub fn betas(&self) -> bool {
        self.0.get("betas").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn set_betas(&mut self, betas: bool) {
        self.set("betas", betas);
    }

    pub fn skipped(&self) -> Option<Version> {
        self.version("skipped")
    }

    pub fn set_skipped(&mut self, version: &Version) {
        self.set("skipped", version.to_string());
    }

    /// Seconds since 1970.
    pub fn last_check(&self) -> Option<u64> {
        self.0.get("last_check").and_then(Value::as_u64)
    }

    pub fn set_last_check(&mut self, now: u64) {
        self.set("last_check", now);
    }

    pub fn last_result(&self) -> Option<LastCheck> {
        match self.0.get("last_result")?.as_str()? {
            "current" => Some(LastCheck::Current),
            "failed" => Some(LastCheck::Failed),
            version => Version::parse(version).ok().map(LastCheck::Available),
        }
    }

    pub fn set_last_result(&mut self, result: &LastCheck) {
        let text = match result {
            LastCheck::Current => "current".to_owned(),
            LastCheck::Failed => "failed".to_owned(),
            LastCheck::Available(version) => version.to_string(),
        };
        self.set("last_result", text);
    }

    pub fn seen(&self) -> Seen {
        Seen { stable: self.version("seen_stable"), beta: self.version("seen_beta") }
    }

    pub fn set_seen(&mut self, channel: Channel, version: &Version) {
        self.set(if channel == Channel::Stable { "seen_stable" } else { "seen_beta" }, version.to_string());
    }

    /// At most once a day. A time in the future comes from a wrong clock, now or then, and must not stop the checks.
    pub fn is_due(&self, now: u64) -> bool {
        self.on() && self.last_check().is_none_or(|last| last > now || now - last >= DAY)
    }

    fn version(&self, name: &str) -> Option<Version> {
        Version::parse(self.0.get(name)?.as_str()?).ok()
    }

    fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.0.insert(name.to_owned(), value.into());
    }
}

/// The file. It is read again before every change, because a second Upfit may have written it.
#[derive(Clone, Debug)]
pub(crate) struct Store {
    pub path: PathBuf,
    /// Named in the file that a damaged one is kept as.
    pub version: String,
}

impl Store {
    /// No file gives the defaults. `Err`: there is one, but it cannot be read.
    pub fn read(&self) -> io::Result<Settings> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Settings).map_err(Into::into),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e),
        }
    }

    /// Changes some values and leaves the rest of the file as it is on the disk now.
    pub fn change(&self, change: impl FnOnce(&mut Settings)) -> io::Result<Settings> {
        let mut settings = match self.read() {
            Ok(settings) => settings,
            Err(e) if e.kind() == ErrorKind::InvalidData || e.kind() == ErrorKind::UnexpectedEof => {
                std::fs::rename(&self.path, self.free_backup())?;
                Settings::default()
            }
            Err(e) => return Err(e),
        };
        change(&mut settings);
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // written beside it and moved over it, so that a crash leaves the old file or the new one
        let new = self.beside("new");
        std::fs::write(&new, serde_json::to_vec_pretty(&settings.0)?)?;
        std::fs::rename(&new, &self.path)?;
        Ok(settings)
    }

    fn beside(&self, ending: &str) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_owned();
        name.push(".");
        name.push(ending);
        self.path.with_file_name(name)
    }

    fn free_backup(&self) -> PathBuf {
        let first = self.beside(&format!("bak-{}", self.version));
        let more = (2..1000).map(|n| self.beside(&format!("bak-{}-{n}", self.version)));
        std::iter::once(first.clone()).chain(more).find(|p| !Path::exists(p)).unwrap_or(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::folder;

    fn read(text: &str) -> Settings {
        Settings(serde_json::from_str(text).unwrap())
    }

    fn store() -> Store {
        Store { path: folder().join("update_check.json"), version: "0.1.0".into() }
    }

    #[test]
    fn once_a_day_and_never_when_off() {
        const T: u64 = 1_800_000_000;
        assert!(read("{}").is_due(T), "never checked");
        let last = |t: u64| read(&format!(r#"{{"last_check":{t}}}"#));
        assert!(!last(T).is_due(T) && !last(T).is_due(T + DAY - 1) && last(T).is_due(T + DAY));
        // clock in 1970 or far ahead, then and now
        assert!(last(T + 1).is_due(T) && last(u64::MAX).is_due(T) && last(T).is_due(0) && last(0).is_due(u64::MAX));
        assert!(!read(r#"{"check_at_start":false}"#).is_due(T));
    }

    #[test]
    fn a_bad_value_costs_only_itself() {
        let s = read(r#"{"check_at_start":"no","last_check":-5,"skipped":7,"seen_beta":"x","seen_stable":"0.1.0","betas":true,"last_result":"0.2.0"}"#);
        assert!(!s.on() && s.installs(), "not clearly on is off");
        assert!(!read(r#"{"install_updates":1}"#).installs() && !read(r#"{"install_updates":false}"#).installs());
        assert_eq!((s.last_check(), s.skipped(), s.betas()), (None, None, true));
        assert_eq!(s.seen(), Seen { stable: Some(Version::new(0, 1, 0)), beta: None });
        assert_eq!(s.last_result(), Some(LastCheck::Available(Version::new(0, 2, 0))));
    }

    #[test]
    fn fields_of_a_later_version_and_changes_of_another_window_stay() {
        let store = store();
        std::fs::write(&store.path, r#"{"later":{"a":1},"check_at_start":true}"#).unwrap();
        store.read().unwrap();
        // the other window switches it off
        store.change(|s| s.set_on(false)).unwrap();
        store.change(|s| s.set_last_check(5)).unwrap();
        let s = store.read().unwrap();
        assert!(!s.on() && s.last_check() == Some(5) && s.0["later"]["a"] == 1);
    }

    #[test]
    fn a_damaged_file_is_kept_aside_every_time() {
        let store = store();
        for damaged in ["{ broken", "", "[1]"] {
            std::fs::write(&store.path, damaged).unwrap();
            assert!(store.read().is_err());
            store.change(|s| s.set_betas(true)).unwrap();
            assert!(store.read().unwrap().betas());
        }
        let kept = |ending: &str| std::fs::read_to_string(store.beside(ending)).unwrap();
        assert_eq!([kept("bak-0.1.0"), kept("bak-0.1.0-2"), kept("bak-0.1.0-3")], ["{ broken", "", "[1]"]);
    }
}
