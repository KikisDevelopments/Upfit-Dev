//! The user's settings survive an update, and a step back to an older Upfit.
//!
//! - A file is read value by value: one that is missing or that this Upfit cannot read takes its own default, the
//!   others stay.
//! - A file that cannot be read, or not whole, is copied to `<name>.bak-<version>` before anything is written. Such a
//!   copy is never overwritten or deleted. The user is told once.
//! - Values this Upfit does not know (a newer one wrote them) stay in the file.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Trees of panels and views: half of one mixed with half of the default is worse than either.
const WHOLE: [&str; 2] = ["dock", "tree"];

static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn say(text: String) {
    log::warn!("{text}");
    if let Ok(mut said) = SAID.lock() {
        said.push(text);
    }
}

/// What the user has to know since the last call, as one text.
pub fn notices() -> Option<String> {
    let said = std::mem::take(&mut *SAID.lock().ok()?);
    (!said.is_empty()).then(|| said.join("\n\n"))
}

/// Copy a file to `<name>.bak-<version>`, or `-2`, `-3`... when there is another one already. A file with the same
/// content is not copied twice.
pub fn keep_aside(p: &Path) -> std::io::Result<PathBuf> {
    let now = std::fs::read(p)?;
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    for n in 1..1000 {
        let to = p.with_file_name(if n == 1 { format!("{name}.bak-{VERSION}") } else { format!("{name}.bak-{VERSION}-{n}") });
        match std::fs::read(&to) {
            Ok(old) if old == now => return Ok(to),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {
                std::fs::write(&to, &now)?;
                return Ok(to);
            }
            Err(e) => return Err(e),
        }
    }
    Err(Error::other("too many copies"))
}

/// Keep a copy of a file that could not be used, or not whole, and say so. `why` is a sentence.
pub fn set_aside(p: &Path, why: &str) -> bool {
    match keep_aside(p) {
        Ok(to) => say(format!("{why}\nThe file was kept as {}", to.display())),
        Err(e) => {
            say(format!("{why}\nIt could not be copied ({e}) and stays where it is: {}", p.display()));
            return false;
        }
    }
    true
}

/// The same for a file nothing can be read from: only the copy stays, so that the next start has nothing to say.
pub fn move_aside(p: &Path, why: &str) {
    if set_aside(p, why) {
        let _ = std::fs::remove_file(p);
    }
}

/// As much of `raw` as fits `T`, the rest as in `default`. Also the names of the values that did not fit.
pub fn fit<T: Serialize + DeserializeOwned>(raw: &Value, default: T) -> (T, Vec<String>) {
    if let Ok(t) = T::deserialize(raw) {
        return (t, vec![]);
    }
    let (Ok(mut doc), Some(raw)) = (serde_json::to_value(&default), raw.as_object()) else { return (default, vec!["all of it".into()]) };
    let mut skipped = vec![];
    mend(&mut doc, &mut vec![], raw, &|v| T::deserialize(v).is_ok(), &mut skipped);
    (T::deserialize(&doc).unwrap_or(default), skipped)
}

/// Put the values of `raw` into the object at `path` of `doc` one at a time, and take back each that spoils it.
fn mend(doc: &mut Value, path: &mut Vec<String>, raw: &Map<String, Value>, good: &dyn Fn(&Value) -> bool, skipped: &mut Vec<String>) {
    for (k, v) in raw {
        let Some(o) = object_at(doc, path) else { return };
        let before = o.insert(k.clone(), v.clone());
        if good(doc) {
            continue;
        }
        let Some(o) = object_at(doc, path) else { return };
        let deeper = before.as_ref().is_some_and(Value::is_object);
        match before {
            Some(b) => drop(o.insert(k.clone(), b)),
            None => drop(o.remove(k)),
        }
        path.push(k.clone());
        match v.as_object() {
            Some(inner) if deeper && !WHOLE.contains(&k.as_str()) => mend(doc, path, inner, good, skipped),
            _ => skipped.push(path.join(" > ")),
        }
        path.pop();
    }
}

fn object_at<'a>(doc: &'a mut Value, path: &[String]) -> Option<&'a mut Map<String, Value>> {
    path.iter().try_fold(doc, |v, k| v.get_mut(k))?.as_object_mut()
}

/// Read a settings file. `None`: there is none, or nothing in it can be used. `what` names it for the user, as in
/// "Your view settings".
pub fn read<T: Serialize + DeserializeOwned>(p: &Path, what: &str, default: T) -> Option<T> {
    let raw = match std::fs::read(p) {
        Ok(b) => serde_json::from_slice::<Value>(&b),
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => {
            say(format!("{what} could not be read ({e}): {}", p.display()));
            return None;
        }
    };
    let Ok(raw) = raw else {
        move_aside(p, &format!("{what} could not be read, because the file is damaged. Upfit uses its defaults for them."));
        return None;
    };
    let (t, skipped) = fit(&raw, default);
    if !skipped.is_empty() {
        let kept = set_aside(p, &format!("Upfit could not read a part of this file and uses its default there: {what} ({}). Everything else is as you left it.", skipped.join(", ")));
        // written at once, so that this is said once
        if let Some(e) = kept.then(|| write(p, &t)).and_then(Result::err) {
            log::warn!("{} not repaired: {e}", p.display());
        }
    }
    Some(t)
}

/// A settings file that another crate reads whole or not at all: make it readable before that happens.
pub fn repair<T: Serialize + DeserializeOwned>(p: &Path, what: &str, default: impl FnOnce() -> T) {
    if std::fs::read(p).ok().is_none_or(|b| serde_json::from_slice::<T>(&b).is_ok()) {
        return;
    }
    // only a value is missing: no reason to say anything
    read(p, what, default()).and_then(|t| write(p, &t).err()).inspect(|e| log::warn!("{} not repaired: {e}", p.display()));
}

/// Write a settings file. Values on its first level that `t` does not have stay as they are in the file.
pub fn write(p: &Path, t: &impl Serialize) -> std::io::Result<()> {
    let mut new = serde_json::to_value(t)?;
    match std::fs::read(p) {
        Ok(b) => match (serde_json::from_slice::<Value>(&b), new.as_object_mut()) {
            (Ok(Value::Object(old)), Some(new)) => {
                for (k, v) in old {
                    new.entry(k).or_insert(v);
                }
            }
            (Ok(_), None) => {}
            _ => drop(keep_aside(p)?),
        },
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        // it is there and cannot be read now: do not replace what nobody has seen
        Err(e) => return Err(e),
    }
    write_text(p, &serde_json::to_string_pretty(&new)?)
}

/// Written beside the file and moved over it, so that a crash never leaves half a file.
pub fn write_text(p: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, p)
}

/// The parts of `raw` that are missing in `known`, or null.
pub fn unknown(raw: &Value, known: &Value) -> Value {
    let (Some(raw), Some(known)) = (raw.as_object(), known.as_object()) else { return Value::Null };
    let mut out = Map::new();
    for (k, v) in raw {
        let u = match known.get(k) {
            None => v.clone(),
            Some(_) if WHOLE.contains(&k.as_str()) => Value::Null,
            Some(w) => unknown(v, w),
        };
        if !u.is_null() {
            out.insert(k.clone(), u);
        }
    }
    if out.is_empty() { Value::Null } else { out.into() }
}

/// Put them back. What `into` has itself wins.
pub fn add_unknown(into: &mut Value, unknown: &Value) {
    let (Some(o), Some(u)) = (into.as_object_mut(), unknown.as_object()) else { return };
    for (k, v) in u {
        match o.get_mut(k) {
            Some(w) => add_unknown(w, v),
            None => drop(o.insert(k.clone(), v.clone())),
        }
    }
}

/// For a list field: an entry that cannot be read is left out, the others stay.
pub fn list<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Vec::<Value>::deserialize(d)?.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

/// At start, before the crates that own these files read them.
pub fn repair_shared(addons: &Path) {
    #[cfg(windows)]
    use upfit_export::game::GameSettings;
    use upfit_library::LibrarySettings;
    use std::collections::{BTreeMap, BTreeSet};

    /// As the add-on manager writes it.
    #[derive(Default, Serialize, Deserialize)]
    struct Addons {
        #[serde(default)]
        enabled: BTreeMap<String, bool>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        edit_consent: BTreeSet<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        script_consent: BTreeSet<String>,
    }

    // the file does not parse when the default is asked for, so this is what was detected on the PC
    #[cfg(windows)]
    repair(&GameSettings::path(), "Your game folder settings", GameSettings::load_or_detect);
    if let Some(p) = upfit_export::game::library_settings_file() {
        repair(&p, "Your library settings", LibrarySettings::default);
    }
    repair(&addons.join("addons.json"), "Your add-on settings", Addons::default);
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// A new empty folder.
    pub fn folder() -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("upfit-settings-{}-{t}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// One function names the folders. On Windows it must name those the other crates have always used.
    #[cfg(windows)]
    #[test]
    fn nobodys_files_move() {
        assert_eq!(upfit_export::game::addons_dir(), upfit_addons::AddonManager::default_root());
        assert_eq!(upfit_export::game::library_settings_file(), upfit_library::LibrarySettings::path());
        let f = upfit_export::game::folders();
        assert!(f.data == f.config && f.cache == f.config && f.state == f.config);
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Inner {
        a: u8,
        b: Vec<u8>,
    }

    /// Strict on purpose: no field has a default of its own.
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Set {
        on: bool,
        name: String,
        inner: Inner,
    }

    fn set() -> Set {
        Set { on: true, name: "default".into(), inner: Inner { a: 1, b: vec![1] } }
    }

    fn json_of(p: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    }

    #[test]
    fn missing_and_unreadable_values_cost_only_themselves() {
        let (s, skipped) = fit(&json!({ "name": "mine", "inner": { "a": 300, "b": [7] }, "later": 1 }), set());
        assert_eq!((s, skipped), (Set { on: true, name: "mine".into(), inner: Inner { a: 1, b: vec![7] } }, vec!["inner > a".to_string()]));
        let (s, skipped) = fit(&json!({ "on": false, "inner": 5 }), set());
        assert_eq!((s.on, s.inner, skipped), (false, set().inner, vec!["inner".to_string()]));
        assert_eq!(fit(&json!([1]), set()).0, set());
    }

    #[test]
    fn an_unreadable_file_is_kept_and_never_replaced() {
        let p = folder().join("s.json");
        for (n, bad) in ["{ broken", "", "{ broken again"].into_iter().enumerate() {
            std::fs::write(&p, bad).unwrap();
            keep_aside(&p).unwrap();
            assert_eq!(read(&p, "Test", set()), None, "a second look makes no second copy");
            assert_eq!(read(&p, "Test", set()), None);
            assert!(!p.exists());
            write(&p, &set()).unwrap();
            assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), n + 2);
        }
        let kept = |e: &str| std::fs::read_to_string(p.with_file_name(format!("s.json.bak-{VERSION}{e}"))).unwrap();
        assert_eq!([kept(""), kept("-2"), kept("-3")], ["{ broken", "", "{ broken again"]);
    }

    #[test]
    fn a_partly_readable_file_is_kept_too() {
        let p = folder().join("s.json");
        std::fs::write(&p, r#"{"on":false,"name":7}"#).unwrap();
        let s = read(&p, "Test", set()).unwrap();
        assert_eq!((s.on, s.name.as_str()), (false, "default"));
        assert_eq!(json_of(&p)["name"], "default", "the file is whole again");
        assert_eq!(std::fs::read_to_string(p.with_file_name(format!("s.json.bak-{VERSION}"))).unwrap(), r#"{"on":false,"name":7}"#);
    }

    #[test]
    fn values_of_a_newer_version_stay() {
        let p = folder().join("s.json");
        std::fs::write(&p, r#"{"on":false,"later":{"x":[1]}}"#).unwrap();
        write(&p, &set()).unwrap();
        assert_eq!((&json_of(&p)["on"], &json_of(&p)["later"]["x"][0]), (&json!(true), &json!(1)));
    }

    #[test]
    fn a_file_for_another_crate_is_made_readable() {
        let p = folder().join("s.json");
        repair(&p, "Test", set);
        assert!(!p.exists());
        std::fs::write(&p, r#"{"name":"mine","later":1}"#).unwrap();
        repair(&p, "Test", set);
        let v = json_of(&p);
        assert_eq!((&v["name"], &v["on"], &v["later"]), (&json!("mine"), &json!(true), &json!(1)));
        let before = std::fs::read(&p).unwrap();
        repair(&p, "Test", || -> Set { unreachable!("it is fine now") });
        assert_eq!(std::fs::read(&p).unwrap(), before);
    }

    #[test]
    fn unknown_parts_go_back_where_they_were() {
        let raw = json!({ "a": 1, "new": 2, "in": { "b": 1, "new": [3] }, "dock": { "other": 1 } });
        let mut known = json!({ "a": 5, "in": { "b": 6 }, "dock": { "tabs": 1 } });
        let u = unknown(&raw, &known);
        assert_eq!(u, json!({ "new": 2, "in": { "new": [3] } }));
        add_unknown(&mut known, &u);
        assert_eq!(known, json!({ "a": 5, "new": 2, "in": { "b": 6, "new": [3] }, "dock": { "tabs": 1 } }));
        assert!(unknown(&known, &known).is_null());
    }
}
