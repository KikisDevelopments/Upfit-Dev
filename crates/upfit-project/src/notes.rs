//! The user's notes, the checklist and "where you left off", kept in `notes.json` next
//! to `project.json`.
//!
//! A file of its own, so the scene format does not change: builds from older versions never look
//! at it and open, save and compact the project as always. It is outside the undo journal on
//! purpose: a note is not a change of the car, and Ctrl+Z on a part must not eat a sentence.
//! Fields a newer build adds are kept when this one writes the file.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::atomic::{atomic_write, FaultInjector};

pub const NOTES_FILE: &str = "notes.json";
pub const VERSION: u32 = 1;
const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// changes kept of one session
const MAX_CHANGES: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notes {
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

fn one() -> u32 {
    1
}

impl Default for Notes {
    fn default() -> Self {
        Notes { version: VERSION, text: String::new(), items: vec![], session: None, other: Map::new() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// What a checklist item points at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Link {
    /// `id` = the part's id in the project (never reused); `name` = its name when linked
    Part { id: u64, name: String },
    /// a finding of the Preflight checks
    Finding { check: String, #[serde(default)] subject: String, message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartRef {
    pub id: u64,
    pub name: String,
}

/// The last session that changed something, and where the user was when it was last open.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// UTC, RFC 3339: last save or clean exit of a session with changes
    #[serde(default)]
    pub worked_at: String,
    /// host name of that machine; nothing else about it or its user is kept
    #[serde(default)]
    pub machine: String,
    /// labels of the changes, oldest first
    #[serde(default)]
    pub changes: Vec<String>,
    /// undo depth of the project's journal when this was written: deeper steps came later
    #[serde(default)]
    pub depth: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<PartRef>,
    /// workspace, views and cameras, as the app wrote them
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub view: Value,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Session {
    /// The session's changes plus what the journal got after it was written (a crash before the
    /// next save, or work in a build that does not write sessions). `undo` = labels, oldest first.
    pub fn with_later(&self, undo: &[String]) -> Vec<String> {
        self.changes.iter().chain(undo.get(self.depth..).unwrap_or_default()).cloned().collect()
    }

    /// Note a save or exit. A session without changes keeps what the one before it did.
    pub fn record(&mut self, changes: Vec<String>, depth: usize, machine: String, now: String) {
        if !changes.is_empty() {
            let cut = changes.len().saturating_sub(MAX_CHANGES);
            self.changes = changes[cut..].to_vec();
            self.machine = machine;
            self.worked_at = now;
        }
        self.depth = depth;
    }
}

/// Host name (Windows and most shells export it).
pub fn machine_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"].iter().find_map(|k| std::env::var(k).ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "this computer".into())
}

/// Read the notes; a project without them has empty ones. On `Err` the file must not be written.
pub fn load(root: &Path) -> Result<Notes, String> {
    let p = root.join(NOTES_FILE);
    let m = match std::fs::metadata(&p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Notes::default()),
        Err(e) => return Err(format!("{NOTES_FILE} cannot be read: {e}")),
    };
    if m.len() > MAX_BYTES {
        return Err(format!("{NOTES_FILE} is too large ({} MB)", m.len() >> 20));
    }
    let t = std::fs::read_to_string(&p).map_err(|e| format!("{NOTES_FILE} cannot be read: {e}"))?;
    // the version first: a newer file may hold things this build cannot read at all
    let v: Value = serde_json::from_str(&t).map_err(|e| format!("{NOTES_FILE} is damaged: {e}"))?;
    if v.get("version").and_then(Value::as_u64).unwrap_or(1) > VERSION as u64 {
        return Err(format!("{NOTES_FILE} was written by a newer Upfit"));
    }
    serde_json::from_value(v).map_err(|e| format!("{NOTES_FILE} is damaged: {e}"))
}

/// Write the notes in one step (temporary file, then rename).
pub fn save(root: &Path, n: &Notes) -> Result<(), String> {
    let t = serde_json::to_string_pretty(n).map_err(|e| e.to_string())?;
    let p = root.join(NOTES_FILE);
    if std::fs::read(&p).is_ok_and(|old| old == t.as_bytes()) {
        return Ok(());
    }
    atomic_write(&p, t.as_bytes(), &FaultInjector::none()).map_err(|e| format!("{NOTES_FILE} was not written: {e}"))
}

/// "3 hours ago" for an RFC 3339 UTC time as this crate writes it. Needs no time zone.
pub fn ago(then: &str, now: &str) -> Option<String> {
    let secs = seconds(now)? - seconds(then)?;
    let n = |k: i64, unit: &str| format!("{k} {unit}{} ago", if k == 1 { "" } else { "s" });
    Some(match secs {
        i64::MIN..60 => "just now".into(),
        60..3600 => n(secs / 60, "minute"),
        3600..86_400 => n(secs / 3600, "hour"),
        86_400..1_209_600 => n(secs / 86_400, "day"),
        1_209_600..5_184_000 => n(secs / 604_800, "week"),
        _ => n(secs / 2_592_000, "month"),
    })
}

fn seconds(t: &str) -> Option<i64> {
    let f = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (f(0, 4)?, f(5, 7)?, f(8, 10)?);
    // days since 1970-01-01 (H. Hinnant)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + f(11, 13)? * 3600 + f(14, 16)? * 60 + f(17, 19)?)
}

// ------------------------------------------------------------------------------ plain words

/// What a journal label is about: (group, name of the thing).
fn classify(l: &str) -> (&'static str, String) {
    let low = l.to_ascii_lowercase();
    let after = |p: &str| l.get(p.len()..).unwrap_or("").trim().trim_matches('"').to_string();
    let starts = |p: &str| low.starts_with(p);
    if starts("rename model") {
        return ("", String::new());
    }
    if starts("rename ") {
        let to = l.rsplit("-> ").next().filter(|_| l.contains("-> ")).map(str::to_string).unwrap_or_else(|| after("rename to "));
        return ("rename", to);
    }
    if starts("add material ") {
        return ("madd", after("add material "));
    }
    if starts("edit material ") {
        return ("medit", after("edit material "));
    }
    if starts("remove material ") || starts("delete material ") {
        return ("mdel", after("remove material "));
    }
    if starts("auto-lod") {
        return ("lod", String::new());
    }
    if starts("vertex paint") || starts("paint stroke") {
        return ("paint", String::new());
    }
    if starts("assign ") {
        return ("assign", String::new());
    }
    if ["transform", "move", "rotate", "scale"].contains(&low.as_str()) {
        return ("move", String::new());
    }
    // one word after the verb = the name of a part; "Add 3 missing bones" is a sentence of its own
    let one = |p: &str| starts(p) && !after(p).is_empty() && !after(p).contains(' ');
    if one("add ") {
        return ("add", after("add "));
    }
    if one("delete ") {
        return ("del", after("delete "));
    }
    if low.contains("siren") {
        return ("siren", l.to_string());
    }
    ("", String::new())
}

fn list(names: &[String], one: &str, many: &str) -> String {
    match names.len() {
        1..=3 => format!("{one}{}", names.join(", ")),
        n => format!("{many}").replace("{n}", &n.to_string()),
    }
}

/// Journal labels (oldest first) as lines in plain words: repeats become one line with a count, the
/// newest first.
pub fn summarise(labels: &[String]) -> Vec<String> {
    // (group or label, times, names) in the order of the last change of each
    let mut groups: Vec<(String, usize, Vec<String>)> = vec![];
    for l in labels {
        let (g, name) = classify(l);
        let key = if g.is_empty() { format!("={l}") } else { g.to_string() };
        let mut e = groups.iter().position(|x| x.0 == key).map(|i| groups.remove(i)).unwrap_or((key, 0, vec![]));
        e.1 += 1;
        if !name.is_empty() && !e.2.contains(&name) {
            e.2.push(name);
        }
        groups.push(e);
    }
    let times = |n: usize| if n == 1 { String::new() } else { format!(" ({n} times)") };
    groups
        .iter()
        .rev()
        .map(|(g, n, names)| match g.as_str() {
            "rename" => list(names, if names.len() == 1 { "renamed a part to " } else { "renamed parts to " }, "renamed {n} parts"),
            "add" => list(names, "added ", "added {n} parts"),
            "del" => list(names, "deleted ", "deleted {n} parts"),
            "madd" => list(names, "added material ", "added {n} materials"),
            "medit" => list(names, "edited material ", "edited {n} materials"),
            "mdel" => list(names, "removed material ", "removed {n} materials"),
            "siren" if *n == 1 => format!("1 siren edit: {}", names[0]),
            "siren" => format!("{n} siren edits"),
            "lod" => format!("generated LODs{}", times(*n)),
            "paint" if *n == 1 => "1 vertex paint edit".into(),
            "paint" => format!("{n} vertex paint edits"),
            "assign" => format!("assigned materials{}", times(*n)),
            "move" => format!("moved or turned parts{}", times(*n)),
            l => format!("{}{}", &l[1..], times(*n)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn labels_become_plain_words() {
        let l = v(&["Rename a -> bonnet", "Siren 3 faces Front", "Recoloured siren 4", "Rename to \"boot\"", "Add siren1", "Transform", "Transform", "Rename c -> d", "Rename e -> f", "Auto-LOD (Balanced, police)", "Add 3 missing bones", "Edit material glass"]);
        assert_eq!(
            summarise(&l),
            ["edited material glass", "Add 3 missing bones", "generated LODs", "renamed 4 parts", "moved or turned parts (2 times)", "added siren1", "2 siren edits"]
        );
        assert_eq!(summarise(&v(&["Bone properties", "Bone properties"])), ["Bone properties (2 times)"]);
        assert_eq!(summarise(&v(&["Add misc_a", "Add misc_b"])), ["added misc_a, misc_b"]);
        assert_eq!(summarise(&v(&["Siren limit 32"])), ["1 siren edit: Siren limit 32"]);
        assert!(summarise(&[]).is_empty());
        // labels are user text: nothing in them may break the cutting
        summarise(&v(&["", "Rename ", "Add é", "Delete  ", "rename -> ", "Édit"]));
    }

    #[test]
    fn a_session_without_changes_keeps_the_one_before() {
        let mut s = Session::default();
        s.record(v(&["Add a"]), 5, "PC-1".into(), "2026-12-20T10:00:00.000Z".into());
        s.record(vec![], 5, "PC-2".into(), "2026-12-21T10:00:00.000Z".into());
        assert_eq!((s.machine.as_str(), &s.worked_at[..10], s.changes.len()), ("PC-1", "2026-12-20", 1));
        // two steps reached the journal after that: a crash
        let undo = v(&["1", "2", "3", "4", "Add a", "Transform", "Add b"]);
        assert_eq!(s.with_later(&undo), v(&["Add a", "Transform", "Add b"]));
        assert_eq!(s.with_later(&undo[..2]), v(&["Add a"]), "undone below it");
    }

    #[test]
    fn times_in_words() {
        let now = "2026-12-22T12:00:00.000Z";
        for (t, w) in [("2026-12-22T11:59:30.000Z", "just now"), ("2026-12-22T11:00:00.000Z", "1 hour ago"), ("2026-12-19T12:00:00.000Z", "3 days ago"), ("2026-11-22T12:00:00.000Z", "4 weeks ago"), ("2027-01-01T00:00:00.000Z", "just now")] {
            assert_eq!(ago(t, now).as_deref(), Some(w), "{t}");
        }
        assert_eq!(ago("nonsense", now), None);
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(951_782_400);
        assert_eq!(seconds(&crate::time::rfc3339(t)), Some(951_782_400));
    }
}
