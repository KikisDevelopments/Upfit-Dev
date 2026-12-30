//! Display names in the package.
//!
//! The game shows a car by two keys of vehicles.meta: `gameName` (the car) and
//! `vehicleMakeName` (the make). Without a text for the key a menu shows the key itself or
//! `NULL`. A project that sets a display name and / or a make name gets, in the FiveM resource, a
//! client script [`SCRIPT`] that registers the texts with `AddTextEntry` (the FiveM convention)
//! and is listed in `fxmanifest.lua`; an empty key is filled in vehicles.meta.
//! A project that sets neither is packaged byte for byte as before.
//!
//! Single player: a car's texts live in a `global.gxt2` inside a language `.rpf` of its DLC pack.
//! [`crate::dlc`] writes them into the `dlc.rpf`. The LML package gets the
//! keys only: LML documents no way to add texts from loose files.

use upfit_meta::template::{PROP_DISPLAY_NAME, PROP_MAKE_NAME};
use upfit_meta::vehicles::{self, VehiclesMeta};

/// Client script in the FiveM resource.
pub const SCRIPT: &str = "vehicle_names.lua";
const HEADER: &str = "-- Written by Upfit: the names the game shows for this car.\n";

/// The project's texts, trimmed; at least one is set.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DisplayNames {
    /// "Cruiser Utility"
    pub display: String,
    /// "Vapid"
    pub make: String,
}

impl DisplayNames {
    /// None when the project sets neither.
    pub fn from_props(props: &[(String, String)]) -> Option<DisplayNames> {
        let get = |k: &str| props.iter().find(|(x, _)| x == k).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
        let n = DisplayNames { display: get(PROP_DISPLAY_NAME), make: get(PROP_MAKE_NAME) };
        (n != DisplayNames::default()).then_some(n)
    }
}

/// What [`plan`] decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamePlan {
    /// vehicles.meta with the empty keys filled; everything else unchanged.
    pub vehicles: String,
    /// (key, text) for `AddTextEntry` and `global.gxt2`.
    pub entries: Vec<(String, String)>,
    pub notes: Vec<String>,
}

/// Is `key` a make of a base-game car? Its text is in the game already.
fn is_vanilla_make(key: &str) -> bool {
    !key.is_empty() && upfit_meta::vanilla::vehicles().iter().any(|v| v.make.eq_ignore_ascii_case(key))
}

/// Upper-case letters and digits of a text.
fn key_of(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase()
}

/// Keys and texts for `model` in `vehicles_meta`.
pub fn plan(vehicles_meta: &str, model: &str, names: &DisplayNames) -> NamePlan {
    let mut out = NamePlan { vehicles: vehicles_meta.to_string(), ..Default::default() };
    let Ok(mut v) = VehiclesMeta::parse(vehicles_meta) else { return out };
    let Some(i) = vehicles::model_index(&v, model) else {
        out.notes.push(format!("display names: vehicles.meta has no entry for {model}, no names written"));
        return out;
    };
    let get = |v: &VehiclesMeta, f: &str| v.get(i, f).map(|t| t.trim().to_string()).unwrap_or_default();
    let mut changed = false;
    if !names.display.is_empty() {
        let mut key = get(&v, "gameName");
        if key.is_empty() {
            key = key_of(model);
            changed |= v.set(i, "gameName", &key);
        }
        out.notes.extend(vehicles::game_name_problems(&key).into_iter().map(|p| format!("display names: {}", p.1)));
        if upfit_meta::vanilla::vehicles().iter().any(|x| x.model.eq_ignore_ascii_case(&key)) {
            out.notes.push(format!("display names: {key} is also the name of a base-game car, which gets the text \"{}\" too; use another gameName", names.display));
        }
        out.entries.push((key, names.display.clone()));
    }
    if !names.make.is_empty() {
        let mut key = get(&v, "vehicleMakeName");
        if key.is_empty() {
            key = key_of(&names.make).chars().take(vehicles::GAME_NAME_MAX).collect();
            if !key.is_empty() {
                changed |= v.set(i, "vehicleMakeName", &key);
            }
        }
        if key.is_empty() {
            out.notes.push(format!("display names: the make \"{}\" has no letter A-Z or digit to make a key from: type a vehicleMakeName yourself", names.make));
        } else if is_vanilla_make(&key) {
            out.notes.push(format!("display names: {key} is a base-game make, the game's own text is used"));
        } else if out.entries.iter().any(|e| e.0.eq_ignore_ascii_case(&key)) {
            out.notes.push(format!("display names: gameName and vehicleMakeName are both {key}, so the make cannot have its own text: change one of them"));
        } else {
            out.entries.push((key, names.make.clone()));
        }
    }
    if changed {
        out.vehicles = v.to_string();
    }
    if !out.entries.is_empty() {
        out.notes.push("display names: written for FiveM; in single player only a dlc.rpf from the Export tab has them, the package for Lenny's Mod Loader has the keys alone".into());
    }
    out
}

/// A Lua string literal in single quotes. Every text in a generated Lua file goes through here.
pub(crate) fn lua(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\'' => o.push_str("\\'"),
            c if c.is_control() => o.push(' '),
            c => o.push(c),
        }
    }
    o.push('\'');
    o
}

/// Text of [`SCRIPT`].
pub fn script(entries: &[(String, String)]) -> String {
    let mut s = format!("{HEADER}-- Keys: gameName and vehicleMakeName in data/vehicles.meta.\nCreateThread(function()\n");
    for (k, t) in entries {
        s.push_str(&format!("    AddTextEntry({}, {})\n", lua(k), lua(t)));
    }
    s.push_str("end)\n");
    s
}

/// Was this file written by [`script`]?
pub(crate) fn is_ours(text: &str) -> bool {
    text.starts_with(HEADER)
}

/// fxmanifest line for a client script.
pub(crate) fn manifest_line(file: &str) -> String {
    format!("client_script '{file}'")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(d: &str, m: &str) -> DisplayNames {
        DisplayNames { display: d.into(), make: m.into() }
    }

    #[test]
    fn keys_and_texts() {
        let t = vehicles::police_template("mycar");
        // the template has a gameName and no make
        let p = plan(&t, "mycar", &n("Cruiser", "Acme"));
        assert_eq!(p.entries, [("MYCAR".to_string(), "Cruiser".to_string()), ("ACME".to_string(), "Acme".to_string())]);
        assert_eq!(p.vehicles, t.replace("<vehicleMakeName />", "<vehicleMakeName>ACME</vehicleMakeName>"));
        // keys the project typed itself stay
        let mut v = VehiclesMeta::parse(&t).unwrap();
        v.set(0, "gameName", "CAR2020");
        v.set(0, "vehicleMakeName", "20ACME");
        let own = v.to_string();
        let p = plan(&own, "mycar", &n("Cruiser", "Acme"));
        assert_eq!((p.vehicles.as_str(), p.entries[0].0.as_str(), p.entries[1].0.as_str()), (own.as_str(), "CAR2020", "20ACME"));
        // an empty gameName is filled
        v.set(0, "gameName", "");
        let p = plan(&v.to_string(), "mycar", &n("Cruiser", ""));
        assert!(p.vehicles.contains("<gameName>MYCAR</gameName>") && p.entries.len() == 1);
        // base-game makes keep their text; a make without a usable key is skipped with a note
        let p = plan(&t, "mycar", &n("", "Vapid"));
        assert!(p.entries.is_empty() && p.vehicles.contains("<vehicleMakeName>VAPID</vehicleMakeName>"));
        let p = plan(&t, "mycar", &n("", "日産"));
        assert!(p.entries.is_empty() && p.vehicles == t && p.notes[0].contains("no letter"));
        // the same key twice
        let p = plan(&vehicles::police_template("acme"), "acme", &n("Cruiser", "Acme"));
        assert_eq!(p.entries.len(), 1);
        assert!(DisplayNames::from_props(&[(PROP_DISPLAY_NAME.into(), "  ".into())]).is_none());
    }

    #[test]
    fn texts_are_escaped() {
        let s = script(&[("A".into(), "Bob's \\ \"car\"\nx".into())]);
        assert!(s.contains("AddTextEntry('A', 'Bob\\'s \\\\ \"car\" x')"), "{s}");
        assert!(is_ours(&s));
    }
}
