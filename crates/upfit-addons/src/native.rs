//! Native built-in add-ons: tools whose code is Rust inside Upfit (no Lua script)
//! but that are listed, switched on / off and scoped exactly like the Lua built-ins (ULC, ELS,
//! DLS): user flag in `<root>/addons.json`, project override in `upfit.addons.enabled`.
//!
//! The only one today is the mod kit builder ([`MODKITS`]). Its data is NOT the usual
//! `upfit.addon.<id>` prop: it lives in `upfit.kits` (kits) and the node prop `upfit.kit.mod`
//! (parts marked as mod parts). Switching the add-on off never touches that data; the host
//! reads [`kit_summary`] to tell the user that the project holds kits while the tool is off
//! ([`off_notice`] / [`off_finding`], owned by the host, not by the add-on).

use std::path::Path;

use upfit_meta::kits::{KitsData, NODE_PROP_MOD, PROP_KITS};
use upfit_scene::Scene;
use upfit_sdk::{Finding, Manifest, Severity};

/// Id of the mod kit builder add-on.
pub const MODKITS: &str = "modkits";

/// Code of the host's "project has kits but the add-on is off" finding.
pub const OFF_CODE: &str = "addons/modkits-off";

/// One native built-in: manifest facts only (the code is compiled into Upfit).
pub struct NativeBuiltin {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub default_enabled: bool,
}

pub const NATIVE_BUILTINS: &[NativeBuiltin] = &[NativeBuiltin {
    id: MODKITS,
    name: "Mod kits",
    description: "Turns parts of your car into mod shop options (light bars, push bars, antennas, spotlights ...): the Mod kits panel, the 'Make a mod part' wizard, the mod shop preview, kit id checks, and the export step that writes each mod part as its own .yft file plus the Kits section of carcols.meta and the kit link in carvariations.meta. Switching it off hides all of that; kits already stored in a project are kept untouched and come back when you switch it on again.",
    default_enabled: true,
}];

pub fn get(id: &str) -> Option<&'static NativeBuiltin> {
    NATIVE_BUILTINS.iter().find(|n| n.id == id)
}

pub fn is_native(id: &str) -> bool {
    get(id).is_some()
}

/// Manifest shown in the Add-ons panel (no entry script, no capabilities: the host draws it).
pub fn manifest(n: &NativeBuiltin) -> Manifest {
    Manifest {
        id: n.id.into(),
        name: n.name.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        authors: vec!["Upfit".into()],
        licence: "MIT".into(),
        description: n.description.into(),
        upfit_api: "native".into(),
        entry: String::new(),
        capabilities: vec![],
        homepage: None,
    }
}

/// The user's own switch for `id` from `<root>/addons.json`, read WITHOUT creating the root
/// (None = never switched: the default applies).
pub fn user_flag(root: &Path, id: &str) -> Option<bool> {
    let t = std::fs::read_to_string(root.join("addons.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&t).ok()?;
    v.get("enabled")?.get(id)?.as_bool()
}

/// Effective state of a native built-in for a project: off when the user switched it off, else the
/// project override, else the default. Same order as [`crate::AddonManager::is_enabled_for`].
pub fn enabled_for(id: &str, user_flag: Option<bool>, scene: Option<&Scene>) -> bool {
    if user_flag == Some(false) {
        return false;
    }
    if let Some(v) = scene.and_then(|s| crate::manager::project_overrides(s).get(id).copied()) {
        return v;
    }
    user_flag.unwrap_or_else(|| get(id).is_some_and(|n| n.default_enabled))
}

/// What a project holds for the mod kit builder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KitSummary {
    pub kits: usize,
    /// mod options (visible mods) over all kits
    pub options: usize,
    /// top scene nodes marked as mod parts
    pub mod_parts: usize,
    /// the `upfit.kits` text could not be read (still kept as it is)
    pub unreadable: bool,
}

impl KitSummary {
    pub fn is_empty(&self) -> bool {
        self.kits == 0 && self.mod_parts == 0 && !self.unreadable
    }
}

/// Kit data in a project (None when it has none).
pub fn kit_summary(scene: &Scene) -> Option<KitSummary> {
    let mut s = KitSummary::default();
    match KitsData::from_prop(scene.prop(PROP_KITS)) {
        Ok(k) => {
            s.kits = k.kits.len();
            s.options = k.kits.iter().map(|k| k.visible_mods.len()).sum();
        }
        Err(_) => s.unreadable = true,
    }
    let flagged = |i: usize| scene.nodes[i].props.iter().any(|(k, v)| k == NODE_PROP_MOD && !v.is_empty());
    s.mod_parts = (0..scene.nodes.len()).filter(|&i| flagged(i) && !scene.nodes[i].parent.is_some_and(flagged)).count();
    (!s.is_empty()).then_some(s)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The one plain notice for a project that holds kits while the add-on is off.
pub fn off_notice(s: &KitSummary) -> String {
    format!(
        "This project has {} with {}{}, but the Mod kits add-on is off: the kits are kept untouched in the project, but they are not shown, not checked and not exported. Switch Mod kits on to work with them again.",
        plural(s.kits, "mod kit", "mod kits"),
        plural(s.options, "option", "options"),
        if s.mod_parts > 0 { format!(" ({} marked as mod parts)", plural(s.mod_parts, "part", "parts")) } else { String::new() }
    )
}

/// Host-owned Info finding (exactly one, or none when the add-on is on / there are no kits).
pub fn off_finding(scene: &Scene, enabled: bool) -> Option<Finding> {
    if enabled {
        return None;
    }
    let s = kit_summary(scene)?;
    Some(Finding { severity: Severity::Info, code: OFF_CODE.into(), message: off_notice(&s), form: None, field: None, item: None })
}

/// Line the build report carries for an "Export anyway as a plain car" build.
pub fn plain_car_note(s: &KitSummary) -> String {
    format!(
        "Mod kits add-on is off: built as a plain car. {} left out of the package and no kits written ({} with {} kept in the project).",
        plural(s.mod_parts, "mod part was", "mod parts were"),
        plural(s.kits, "mod kit", "mod kits"),
        plural(s.options, "option", "options")
    )
}

/// What a package build does about mod kits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KitExport {
    /// The add-on is on, or the project has no kit data: build exactly as before.
    Normal,
    /// Off + kit data + no explicit choice: do not build (the sentence says why).
    Refused(String),
    /// Off + kit data + "Export anyway as a plain car": `export_vehicle_plain`, no kits in
    /// the package; the note goes into the build report.
    PlainCar(String),
}

/// The conservative export rule: with the add-on off, a project holding kits is
/// never built silently; mod parts never change where they end up without an explicit choice.
pub fn kit_export(scene: &Scene, enabled: bool, plain_car: bool) -> KitExport {
    if enabled {
        return KitExport::Normal;
    }
    match kit_summary(scene) {
        None => KitExport::Normal,
        Some(s) if plain_car => KitExport::PlainCar(plain_car_note(&s)),
        Some(s) => KitExport::Refused(export_refusal(&s)),
    }
}

/// The refusal sentence (app export dialog, CLI `package`).
pub fn export_refusal(s: &KitSummary) -> String {
    format!(
        "Export stopped: {} Choose 'Switch Mod kits on', or 'Export anyway as a plain car' (mod parts are left out and no kits are written).",
        off_notice(s)
    )
}
