//! Kit preflight findings. Each finding says what is wrong in plain words and
//! how to fix it.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use upfit_meta::carvariations::CarVariationsMeta;
use upfit_meta::kits::{is_mod_bone_name, is_visible_mod_type, kit_name_for, KIT_ID_MAX, KIT_ID_MAX_SINGLE_PLAYER};
use upfit_scene::Scene;

use crate::edit::{scene_bone_names, PROP_CARVARIATIONS};
use crate::naming::{check_model_name, VANILLA_MAX_MODEL_NAME};
use crate::scan::IdScan;
use crate::{kits, mod_of, mod_parts};

/// Most entries of one slot type in any vanilla kit (VERIFIED, DLC survey: VMT_LIVERY_MOD 46).
/// No game limit is verified; more than this is reported as Info only.
pub const VANILLA_MAX_PER_SLOT: usize = 46;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    /// Stable id (`63/K01` ..).
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub hint: String,
    pub kit: Option<usize>,
    pub entry: Option<usize>,
    pub nodes: Vec<usize>,
}

/// Extra inputs; everything optional.
#[derive(Debug, Clone, Default)]
pub struct ValidateContext<'a> {
    /// Vehicle model name (for the carvariations link and kit-name convention checks).
    pub model: Option<&'a str>,
    /// Result of [`crate::scan_ids`] over the user's server / mods folder.
    pub scan: Option<&'a IdScan>,
    /// File names written into the package's stream folder (after an export); enables the
    /// "model not exported" check.
    pub package_files: Option<&'a [String]>,
    /// carvariations.meta text to check the link against (None = the project's own).
    pub carvariations: Option<&'a str>,
    /// The project's siren setting id (for the siren id clash check).
    pub siren_id: Option<u32>,
}

struct Out(Vec<Finding>);

impl Out {
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, code: &'static str, severity: Severity, kit: Option<usize>, entry: Option<usize>, nodes: Vec<usize>, message: String, hint: &str) {
        self.0.push(Finding { code, severity, message, hint: hint.to_string(), kit, entry, nodes });
    }
}

/// All kit findings for the project.
pub fn validate(scene: &Scene, ctx: &ValidateContext) -> Vec<Finding> {
    use Severity::*;
    let mut o = Out(vec![]);
    let d = match kits(scene) {
        Ok(d) => d,
        Err(e) => {
            o.push("63/K01", Error, None, None, vec![], e.to_string(), "Undo the last change or re-import the kits from a carcols file.");
            return o.0;
        }
    };
    let parts = mod_parts(scene);
    let bones = scene_bone_names(scene);
    let scan_ids: BTreeMap<u32, Vec<String>> = ctx.scan.map(|s| {
        let mut m: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        for u in &s.kits {
            m.entry(u.id).or_default().push(format!("{} ({})", u.name, u.file.display()));
        }
        m
    }).unwrap_or_default();
    let mut seen_models: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (ki, k) in d.kits.iter().enumerate() {
        let kn = &k.kit_name;
        if d.kits.iter().enumerate().any(|(j, x)| j != ki && x.id == k.id) {
            o.push("63/K02", Error, Some(ki), None, vec![], format!("Kit '{kn}' uses id {} and so does another kit in this project.", k.id), "Give each kit its own id (Pick free id).");
        }
        if k.id == 0 || k.id > KIT_ID_MAX {
            o.push("63/K03", Error, Some(ki), None, vec![], format!("Kit '{kn}' has id {}, which the game cannot use (0 is the vanilla default kit, 65535 means 'no kit', larger does not fit).", k.id), "Pick an id between 1000 and 1023 (Pick free id).");
        } else if upfit_meta::kits::is_game_kit_id(k.id) {
            o.push("63/K03", Warning, Some(ki), None, vec![], format!("Kit '{kn}' has id {}, which one of the game's own cars uses: the two kits can replace each other.", k.id), "Pick an id between 1000 and 1023 (Pick free id).");
        } else if k.id > KIT_ID_MAX_SINGLE_PLAYER {
            o.push("63/K21", Warning, Some(ki), None, vec![], format!("Kit '{kn}' has id {}: single player only has room for ids up to {KIT_ID_MAX_SINGLE_PLAYER}, unless a kit limit adjuster is installed. FiveM is fine.", k.id), "For single player use an id from 1000 to 1023. For FiveM only, leave it and switch this check off (63/K21).");
        }
        if let Some(users) = scan_ids.get(&k.id) {
            let others: Vec<&String> = users.iter().filter(|u| !u.starts_with(&format!("{kn} "))).collect();
            if !others.is_empty() {
                o.push("63/K04", Error, Some(ki), None, vec![], format!("Kit id {} is already used in your folder by {}.", k.id, others.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")), "Two cars with the same kit id break each other's mods in game: pick a free id (Pick free id).");
            }
        }
        if kn.trim().is_empty() {
            o.push("63/K05", Error, Some(ki), None, vec![], format!("Kit {} has no name.", k.id), "carvariations.meta links kits by name: give it one (Rockstar uses <id>_<vehicle>_modkit).");
        } else if let Some(m) = ctx.model {
            if !kn.eq_ignore_ascii_case(&kit_name_for(k.id, m)) && !kn.starts_with(&format!("{}_", k.id)) {
                o.push("63/K05", Info, Some(ki), None, vec![], format!("Kit name '{kn}' does not follow Rockstar's '<id>_<vehicle>_modkit' pattern."), "Optional: rename it to keep the id visible in the name (the community fixes clashes by searching for it).");
            }
        }
        let mut per_type: BTreeMap<&str, usize> = BTreeMap::new();
        let link_names: BTreeSet<&str> = k.link_mods.iter().map(|l| l.model_name.as_str()).collect();
        let mut used_links: BTreeSet<&str> = BTreeSet::new();
        for (ei, m) in k.visible_mods.iter().enumerate() {
            let mn = &m.model_name;
            *per_type.entry(m.mod_type.as_str()).or_default() += 1;
            if let Err(why) = check_model_name(mn) {
                o.push("63/K15", Error, Some(ki), Some(ei), vec![], format!("Mod model name '{mn}' is not usable: {why}."), "Rename the mod (it is also the file name).");
            } else if mn.len() > VANILLA_MAX_MODEL_NAME {
                o.push("63/K15", Info, Some(ki), Some(ei), vec![], format!("Mod model name '{mn}' is longer than any vanilla mod name ({VANILLA_MAX_MODEL_NAME} characters)."), "Probably fine; shorten it if the mod does not show in game.");
            }
            if let Some(&(pk, pe)) = seen_models.get(&mn.to_ascii_lowercase()) {
                o.push("63/K14", Error, Some(ki), Some(ei), vec![], format!("Mod model name '{mn}' is used twice (also kit {pk} entry {pe})."), "Each mod needs its own model name: rename one.");
            }
            seen_models.insert(mn.to_ascii_lowercase(), (ki, ei));
            if !is_visible_mod_type(&m.mod_type) {
                o.push("63/K16", Error, Some(ki), Some(ei), vec![], format!("Mod '{mn}' has slot type '{}', which cannot hold a model.", m.mod_type), "Pick a slot between VMT_SPOILER and VMT_LIGHTBAR (or use a template).");
            }
            let own = parts.get(mn).cloned().unwrap_or_default();
            let in_pkg = ctx.package_files.map(|f| f.iter().any(|x| x.eq_ignore_ascii_case(&format!("{mn}.yft"))));
            if own.is_empty() {
                let sev = if in_pkg == Some(true) { Info } else { Error };
                o.push("63/K06", sev, Some(ki), Some(ei), vec![], format!("Mod '{mn}' has no parts in the model, so Upfit has nothing to export for it."), "Select the parts and press \"Make a mod part…\", or remove the entry (an imported kit can point at files you add by hand).");
            } else if in_pkg == Some(false) {
                o.push("63/K07", Error, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}' is in the kit but {mn}.yft is not in the package."), "Export again; if it still fails, check the export report for this part.");
            }
            for (what, b) in [("attachment bone", &m.bone), ("collision bone", &m.collision_bone)] {
                if b.is_empty() {
                    o.push("63/K08", Error, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}' has no {what}."), "Pick the bone the part hangs on (usually chassis).");
                } else if !is_mod_bone_name(b) {
                    o.push("63/K08", Error, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}': {what} '{b}' is not a bone name the game accepts for mods."), "Use chassis, bumper_f, bonnet, boot, misc_a..z, mod_col_1..16 or another vehicle bone.");
                } else if !bones.contains(&b.to_ascii_lowercase()) {
                    o.push("63/K08", Error, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}': the car has no '{b}' bone ({what})."), "Add the bone in the Rig tab or pick one the car has.");
                }
            }
            for b in &m.turn_off_bones {
                if !is_mod_bone_name(b) {
                    o.push("63/K09", Error, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}' hides '{b}', which is not a bone name the game accepts for mods."), "Stock parts you want hidden must sit on a misc_a..z / extra / named bone the game knows.");
                } else if !bones.contains(&b.to_ascii_lowercase()) {
                    o.push("63/K09", Warning, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}' hides bone '{b}', but the car has no such bone, so nothing is hidden."), "Remove it from the hidden bones, or rename the stock part's bone to it.");
                }
            }
            if m.mod_shop_label.trim().is_empty() {
                o.push("63/K10", Warning, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}' has no mod shop label."), "Type a label (e.g. LIGHTBAR); without one the menu shows an empty name.");
            }
            for l in &m.linked_models {
                used_links.insert(l.as_str());
                if !link_names.contains(l.as_str()) {
                    o.push("63/K17", Warning, Some(ki), Some(ei), own.clone(), format!("Mod '{mn}' links model '{l}', but the kit's linkMods list has no such model."), "Add it to the linked models (Make mod with linked parts does this) or remove the link.");
                } else if !parts.contains_key(l) && ctx.package_files.map(|f| f.iter().any(|x| x.eq_ignore_ascii_case(&format!("{l}.yft")))) != Some(true) {
                    o.push("63/K06", Error, Some(ki), Some(ei), vec![], format!("Linked model '{l}' of mod '{mn}' has no parts in the model."), "Mark parts for it or remove the link.");
                }
            }
        }
        for l in &k.link_mods {
            if !used_links.contains(l.model_name.as_str()) {
                o.push("63/K17", Info, Some(ki), None, vec![], format!("Linked model '{}' is listed in the kit but no mod uses it.", l.model_name), "Remove it, or list it in a mod's linked models.");
            }
        }
        for (t, n) in per_type {
            if n > VANILLA_MAX_PER_SLOT {
                o.push("63/K11", Info, Some(ki), None, vec![], format!("Kit '{kn}' has {n} mods in {t}; no vanilla kit has more than {VANILLA_MAX_PER_SLOT} in one slot."), "The game's real limit is not known: check in game that the last ones show.");
            }
        }
    }
    // parts flagged for a model no kit lists
    let listed: BTreeSet<String> = d.model_names().into_iter().map(|(_, m)| m).collect();
    for (m, roots) in &parts {
        if !listed.contains(m) {
            o.push("63/K13", Warning, None, None, roots.clone(), format!("Parts are marked as mod '{m}', but no kit lists that mod: they are left out of the car AND not exported."), "Use Back to normal part, or add the mod to a kit.");
        }
    }
    // a normal part that looks like a mod model (left in the base car)
    for (i, n) in scene.nodes.iter().enumerate() {
        if mod_of(scene, i).is_none() {
            let b = upfit_export::rig::bone_name(n);
            if listed.contains(&b) {
                o.push("63/K13", Warning, None, None, vec![i], format!("'{}' is named like mod '{b}' but is still part of the car itself.", n.name), "If it is a copy of the mod, delete or rename it; otherwise it is exported with the base car.");
            }
        }
    }
    // carvariations link
    let cv_text = ctx.carvariations.map(str::to_string).or_else(|| scene.prop(PROP_CARVARIATIONS).map(str::to_string));
    if let (Some(t), false) = (cv_text, d.kits.is_empty()) {
        if let Ok(cv) = CarVariationsMeta::parse(&t) {
            let idx = ctx.model.and_then(|m| cv.find(m)).or(if cv.items().len() == 1 { Some(0) } else { None });
            if let Some(v) = idx.and_then(|i| cv.variation(i)) {
                for (ki, k) in d.kits.iter().enumerate() {
                    if !v.kits.iter().any(|x| x.eq_ignore_ascii_case(&k.kit_name)) {
                        o.push("63/K12", Info, Some(ki), None, vec![], format!("Kit '{}' is not listed in carvariations.meta yet.", k.kit_name), "The package build adds it; use Link kits to carvariations to see it in the Meta tab.");
                    }
                }
                for name in &v.kits {
                    if !d.kits.iter().any(|k| k.kit_name.eq_ignore_ascii_case(name)) && !name.eq_ignore_ascii_case("0_default_modkit") {
                        o.push("63/K12", Warning, None, None, vec![], format!("carvariations.meta lists kit '{name}', which this project does not define."), "Fine if another resource defines it; otherwise remove it from the kits list in the Meta tab.");
                    }
                }
            }
        }
    }
    if let Some(s) = ctx.scan {
        for (id, users) in s.kit_clashes() {
            o.push("63/K18", Warning, None, None, vec![], format!("In your folder, kit id {id} is used more than once: {}.", users.iter().map(|u| format!("{} ({})", u.name, u.file.display())).collect::<Vec<_>>().join(", ")), "Those cars already break each other's mods; give one of them a new id.");
        }
        if let Some(sid) = ctx.siren_id {
            let users: Vec<String> = s.sirens.iter().filter(|u| u.id == sid).map(|u| u.file.display().to_string()).collect();
            if !users.is_empty() {
                o.push("63/K19", Warning, None, None, vec![], format!("Siren setting id {sid} is also used by {}.", users.join(", ")), "Two cars with the same siren id share one light pattern: change the id in the Lighting tab.");
            }
        }
        for (p, e) in &s.errors {
            o.push("63/K20", Info, None, None, vec![], format!("Could not read {}: {e}", p.display()), "Ids in that file were not checked.");
        }
    }
    o.0
}
