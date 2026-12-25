//! Level 3: what makes a pack load: content.xml / setup2.xml / dlclist.xml in single player,
//! the manifest in FiveM.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::{show, Ctx};
use crate::lua::{self, glob};
use crate::reader::{Doc, NodeId};
use crate::{game, FileKind, PackKind, Severity};

pub(super) fn run(c: &mut Ctx) {
    dlc(c);
    devices(c);
    dlclist(c);
    for f in c.of_kind(FileKind::Manifest) {
        manifest(c, f);
    }
}

type Row = (&'static str, usize, u32, String, String, String);

fn flush(c: &mut Ctx, out: Vec<Row>) {
    for (check, f, at, m, e, h) in out {
        let own = matches!(check, "dlc.not_enabled" | "dlc.changeset") && super::rockstar(c, f);
        if let (Some(x), true) = (c.add(check, f, at, m, e, h), own) {
            x.level(Severity::Info);
        }
    }
}

/// Text of every descendant list item below elements with this name.
fn items_of(d: &Doc, name: &str) -> Vec<NodeId> {
    d.all().filter(|n| d.name(*n) == name).flat_map(|n| d.items(n).collect::<Vec<_>>()).collect()
}

fn norm(s: &str) -> String {
    s.trim().replace('\\', "/").to_lowercase()
}

fn dlc(c: &mut Ctx) {
    let mut out: Vec<Row> = Vec::new();
    for f in c.of_kind(FileKind::Content) {
        let d = c.doc(f);
        let pack = c.files[f].pack;
        let files: Vec<(NodeId, String)> = d.list("dataFiles").into_iter().filter_map(|n| d.child(n, "filename").map(|e| (e, norm(&d.text(e))))).filter(|(_, t)| !t.is_empty()).collect();
        let listed: HashSet<&str> = files.iter().map(|(_, t)| t.as_str()).collect();
        let enabled: Vec<(NodeId, String)> = items_of(d, "filesToEnable").into_iter().map(|n| (n, norm(&d.text(n)))).filter(|(_, t)| !t.is_empty()).collect();
        let on: HashSet<&str> = enabled.iter().map(|(_, t)| t.as_str()).collect();
        for (n, t) in &files {
            if !on.contains(t.as_str()) {
                out.push(("dlc.not_enabled", f, d.at(*n), format!("{} is listed but no change set switches it on.", show(&d.text(*n))), "The game never loads this file.".into(), "Add it to filesToEnable of the change set that starts with the game.".into()));
            }
        }
        for (n, t) in &enabled {
            if !listed.contains(t.as_str()) {
                let hint = match game::closest(t, listed.iter().copied()) {
                    Some(k) => format!("Did you mean {k}?"),
                    None => "Add it to dataFiles, or remove the line.".into(),
                };
                out.push(("dlc.enable_unknown", f, d.at(*n), format!("filesToEnable names {}, which is not in dataFiles.", show(&d.text(*n))), "The line does nothing; the file is not loaded.".into(), hint));
            }
        }
        absent(c, f, &files, &mut out);
        let setup = c.of_kind(FileKind::Setup2).into_iter().find(|s| c.files[*s].pack == pack);
        let Some(s) = setup else { continue };
        let sd = c.doc(s);
        let Some(root) = sd.root() else { continue };
        let sets: HashSet<String> = d.list("contentChangeSets").into_iter().filter_map(|n| d.child_text(n, "changeSetName")).map(|t| norm(&t)).collect();
        for n in items_of(sd, "ContentChangeSets") {
            let t = norm(&sd.text(n));
            if !t.is_empty() && !sets.contains(&t) {
                let hint = match game::closest(&t, sets.iter().map(String::as_str)) {
                    Some(k) => format!("Did you mean {k}?"),
                    None => "Use the changeSetName that stands in content.xml.".into(),
                };
                out.push(("dlc.changeset", s, sd.at(n), format!("setup2.xml starts the change set {}, which content.xml does not have.", show(&sd.text(n))), "The files of that change set are never loaded.".into(), hint));
            }
        }
        // one report per foreign name: a copied content.xml has it in every line
        if let Some(dev) = sd.child(root, "deviceName") {
            let name = norm(&sd.text(dev));
            let mut told = HashSet::new();
            for (n, t) in &files {
                let Some((pre, _)) = t.split_once(":/") else { continue };
                // the title update and the game's own drives
                let own = pre == name || pre.strip_suffix("crc") == Some(name.as_str()) || matches!(pre, "update" | "common" | "platform" | "platformcrc" | "commoncrc");
                if !own && !name.is_empty() && told.insert(pre.to_string()) {
                    let count = files.iter().filter(|(_, x)| x.split_once(":/").is_some_and(|p| p.0 == pre)).count();
                    out.push((
                        "dlc.device",
                        f,
                        d.at(*n),
                        format!("{} start with \"{}:\", but setup2.xml calls the pack \"{}\".", super::plural(count, "file name does", "file names do").replace(" does", "").replace(" do", ""), show(pre), show(&sd.text(dev))),
                        "The files are not found. A modding wiki reports a crash while loading (not tested by us).".into(),
                        format!("Use the same name in both files: {}:/...", show(&sd.text(dev))),
                    ));
                }
            }
        }
    }
    flush(c, out);
}

/// Files content.xml names that the pack folder does not hold.
fn absent(c: &Ctx, f: usize, files: &[(NodeId, String)], out: &mut Vec<Row>) {
    let d = c.doc(f);
    let root = norm(&c.pack_of(f).path);
    let mine: BTreeSet<String> = c.scan.entries.iter().zip(&c.entry_pack).filter(|(_, p)| **p == c.files[f].pack).map(|(e, _)| norm(&e.path)).collect();
    if mine.len() < 3 {
        return; // only the two xml files were given
    }
    for (n, t) in files {
        let Some((_, rel)) = t.split_once(":/") else { continue };
        let rel = rel.replace("%platform%", "x64");
        let p = format!("{root}/{rel}");
        // an unpacked archive is a folder; sound files are listed without their real ending
        // (`x_game.dat` is `x_game.dat151.rel`)
        let p = p.trim_end_matches('/');
        let there = mine.range(p.to_string()..).next().is_some_and(|m| m.starts_with(p));
        if !there {
            out.push(("dlc.file_absent", f, d.at(*n), format!("{} is not in the pack folder.", show(&d.text(*n))), "Sources disagree: usually nothing happens, one source says some file types stop the load.".into(), "Remove the entry (in dataFiles and filesToEnable), or add the file.".into()));
        }
    }
}

fn devices(c: &mut Ctx) {
    let mut out: Vec<Row> = Vec::new();
    for key in ["deviceName", "nameHash"] {
        let mut seen: HashMap<String, usize> = HashMap::new();
        for f in c.of_kind(FileKind::Setup2) {
            let d = c.doc(f);
            let Some(e) = d.root().and_then(|r| d.child(r, key)) else { continue };
            let t = norm(&d.text(e));
            if t.is_empty() {
                continue;
            }
            match seen.get(&t) {
                Some(first) if !super::same_pack(c, *first, f) => {
                    out.push(("dlc.dup_device", f, d.at(e), format!("{key} \"{}\" is also used by the pack {}.", show(&d.text(e)), c.pack_of(*first).name), "The game mixes the two packs up; one of them does not load.".into(), format!("Give one of them its own {key}, and change its content.xml to match.")));
                }
                Some(_) => {}
                None => {
                    seen.insert(t, f);
                }
            }
        }
    }
    flush(c, out);
}

fn dlclist(c: &mut Ctx) {
    // folders below any scanned `dlcpacks`
    let mut folders: HashMap<String, usize> = HashMap::new();
    let mut any = false;
    for (i, e) in c.scan.entries.iter().enumerate() {
        let p = norm(&e.path);
        if let Some(k) = p.find("/dlcpacks/").map(|k| k + 10).or_else(|| p.starts_with("dlcpacks/").then_some(9)) {
            any = true;
            if let Some((name, _)) = p[k..].split_once('/') {
                folders.entry(name.to_string()).or_insert(i);
            }
        }
    }
    let lists = c.of_kind(FileKind::DlcList);
    if !any || lists.is_empty() {
        return;
    }
    let mut out: Vec<Row> = Vec::new();
    let mut named = HashSet::new();
    for f in &lists {
        let d = c.doc(*f);
        for n in d.list("Paths") {
            let t = norm(&d.text(n));
            let Some(name) = t.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()) else { continue };
            named.insert(name.to_string());
            if !folders.contains_key(name) && !game::DLCPACKS.contains(name) {
                out.push(("dlclist.folder", *f, d.at(n), format!("dlclist.xml lists {}, but there is no such folder in dlcpacks.", show(name)), "Sources disagree: harmless according to one, a crash while loading according to another.".into(), "Remove the line, or put the pack back.".into()));
            }
        }
    }
    let mut missing: Vec<_> = folders.iter().filter(|(n, _)| !named.contains(*n) && !game::DLCPACKS.contains(n.as_str())).map(|(n, _)| n.clone()).collect();
    missing.sort_unstable();
    for n in missing {
        out.push(("dlclist.unlisted", lists[0], super::WHOLE, format!("The pack folder {} is not in dlclist.xml.", show(&n)), "The game does not know the pack: nothing in it exists in game.".into(), format!("Add <Item>dlcpacks:/{n}/</Item>.")));
    }
    flush(c, out);
}

/// Which meta belongs to which data_file type.
fn type_for(k: FileKind) -> Option<&'static str> {
    Some(match k {
        FileKind::Vehicles => "VEHICLE_METADATA_FILE",
        FileKind::Carcols => "CARCOLS_FILE",
        FileKind::Carvariations => "VEHICLE_VARIATION_FILE",
        FileKind::Handling => "HANDLING_FILE",
        FileKind::Layouts => "VEHICLE_LAYOUTS_FILE",
        _ => return None,
    })
}

/// data_file types documented by FiveM (docs.fivem.net, "Data files", read 2026-12-22) that the
/// game's own content.xml files do not use.
const FIVEM_TYPES: &[&str] = &[
    "ACTION_TABLE_DEFINITIONS", "ALTERNATE_VARIATIONS_FILE", "AMB_PROCEDURAL_BLOOD_FILE", "AMBIENT_PED_MODEL_SET_FILE", "AMBIENT_PROP_MODEL_SET_FILE", "AMBIENT_VEHICLE_MODEL_SET_FILE", "AUDIO_CURVEDATA", "AUDIO_DYNAMIXDATA", "AUDIO_GAMEDATA",
    "AUDIO_SOUNDDATA", "AUDIO_SPEECHDATA", "AUDIO_SYNTHDATA", "AUDIO_WAVEPACK", "CARCOLS_FILE", "CLIP_SETS_FILE", "COMBAT_BEHAVIOUR_OVERRIDE_FILE", "CONDITIONAL_ANIMS_FILE", "CONTENT_UNLOCKING_META_FILE", "DLC_ITYP_REQUEST", "DLC_POP_GROUPS",
    "DLC_SCRIPT_METAFILE", "DLC_WEAPON_PICKUPS", "DRIVER_RULES_STD_FILE", "EVENTS_OVERRIDE_FILE", "EXPLOSION_INFO_FILE", "EXPLOSIONFX_FILE", "EXPRESSION_SETS_FILE", "EXTRA_FOLDER_MOUNT_DATA", "EXTRA_TITLE_UPDATE_DATA", "FACIAL_CLIPSET_GROUPS_FILE",
    "GTXD_PARENTING_DATA", "HANDLING_FILE", "INTERIOR_PROXY_ORDER_FILE", "LEVEL_STREAMING_FILE", "LOADOUTS_FILE", "MOVE_NETWORK_DEFS", "MP_STATS_DISPLAY_LIST_FILE", "MP_STATS_UI_LIST_FILE", "NM_TUNING_FILE", "OVERLAY_INFO_FILE", "PED_BOUNDS_FILE",
    "PED_BRAWLING_STYLE_FILE", "PED_COMPONENT_SETS_FILE", "PED_DAMAGE_APPEND_FILE", "PED_DAMAGE_OVERRIDE_FILE", "PED_FIRST_PERSON_ALTERNATE_DATA", "PED_FIRST_PERSON_ASSET_DATA", "PED_METADATA_FILE", "PED_OVERLAY_FILE", "PED_PERCEPTION_FILE",
    "PED_PERSONALITY_FILE", "PED_TASK_DATA_FILE", "PEDSTREAM_FILE", "PERMANENT_ITYP_FILE", "POPSCHED_FILE", "PTFXASSETINFO_FILE", "PTXCLIPREGIONS_FILE", "RPF_FILE", "SCALEFORM_DLC_FILE", "SCALEFORM_PREALLOC_FILE", "SCENARIO_INFO_FILE", "SCENARIO_POINTS_FILE",
    "SCENARIO_POINTS_OVERRIDE_FILE", "SCENARIO_POINTS_OVERRIDE_PSO_FILE", "SCENARIO_POINTS_PSO_FILE", "SCRIPT_BRAIN_FILE", "SCRIPTFX_FILE", "SHOP_PED_APPAREL_META_FILE", "SP_STATS_DISPLAY_LIST_FILE", "SP_STATS_UI_LIST_FILE", "STREAMING_REQUEST_LISTS_FILE",
    "TATTOO_SHOP_DLC_FILE", "TEXTFILE_METAFILE", "TIMECYCLEMOD_FILE", "TRAINCONFIGS_FILE", "TRAINTRACK_FILE", "VEHICLE_LAYOUTS_FILE", "VEHICLE_METADATA_FILE", "VEHICLE_SHOP_DLC_FILE", "VEHICLE_VARIATION_FILE", "VEHICLEEXTRAS_FILE", "VFXVEHICLEINFO_FILE",
    "WEAPON_ANIMATIONS_FILE", "WEAPON_METADATA_FILE", "WEAPON_SHOP_INFO_METADATA_FILE", "WEAPONCOMPONENTSINFO_FILE", "WEAPONINFO_FILE", "WEAPONINFO_FILE_PATCH", "ZONEBIND_FILE",
];

fn manifest(c: &mut Ctx, f: usize) {
    let l = &c.files[f];
    let m = lua::manifest(l.lua.as_deref().unwrap_or(""));
    let shown = l.path.clone();
    let mut out: Vec<(Row, Option<Severity>)> = Vec::new();
    if let Some(e) = &m.error {
        // a file script would not parse either, but FiveM's wording is not known: a warning
        c.add("file.tree_loose", f, e.at, format!("The manifest has {}.", e.what), "FiveM cannot read the manifest, so the resource does not start.", "Repair the line.");
        return;
    }
    if c.pack_of(f).kind != PackKind::FivemResource {
        return;
    }
    let pack = l.pack;
    let root = format!("{}/", c.packs[pack].path);
    // everything in the resource, relative to the manifest
    let mine: Vec<&str> = c.scan.entries.iter().zip(&c.entry_pack).filter(|(_, p)| **p == pack).filter_map(|(e, _)| e.path.strip_prefix(root.as_str())).collect();
    for (ty, path) in &m.data_files {
        let known = game::words("fileType").contains(ty.text.as_str()) || FIVEM_TYPES.contains(&ty.text.as_str());
        if !known && !ty.text.starts_with("FIVEM_LOVES_YOU") {
            let near = game::closest(&ty.text, FIVEM_TYPES.iter().copied());
            let hint = near.map_or("Look the type up in FiveM's list of data files.".to_string(), |k| format!("Did you mean {k}?"));
            // no similar word: it may be a type we do not know
            let level = near.is_none().then_some(Severity::Warning);
            out.push((("fx.type", f, ty.at, format!("\"{}\" is not a data_file type FiveM documents.", show(&ty.text)), "FiveM writes \"invalid type\" to the log and does not load the file.".into(), hint), level));
        }
        // paths into other resources or into the game cannot be judged here
        if path.text.contains('@') || path.text.contains(":/") {
            continue;
        }
        let hits: Vec<&&str> = mine.iter().filter(|p| glob(&path.text, p)).collect();
        let audio = ty.text.starts_with("AUDIO_");
        if hits.is_empty() && !audio && !m.dynamic && !c.scan.files_only && type_for_name(&ty.text).is_some() {
            out.push((("fx.path", f, path.at, format!("data_file names {}, but there is no such file.", show(&path.text)), "FiveM skips the line. If the car needs that file, its data is missing.".into(), "Remove the line, or correct the path.".into()), None));
        }
        for h in hits {
            let full = format!("{root}{h}");
            let Some(t) = c.files.iter().position(|x| x.path == full) else { continue };
            let want = type_for_name(&ty.text);
            let k = c.files[t].kind;
            if want.is_some_and(|w| w != k) && k != FileKind::Unknown {
                out.push((("file.root_type", f, ty.at, format!("{} is loaded as {}, but it holds the content of a {}.", show(h), ty.text, k.label()), "FiveM hands it to the wrong loader: nothing in it is used.".into(), type_for(k).map_or("Use the type that fits.".into(), |t| format!("Use data_file '{t}'."))), None));
            }
        }
    }
    if m.dynamic {
        c.notes.insert(format!("{shown} uses variables or loops: which files it loads could not be worked out."));
    } else {
        for l in c.files.iter().enumerate().filter(|(_, l)| l.pack == pack) {
            let (i, l) = l;
            let (Some(ty), Some(rel)) = (type_for(l.kind), l.path.strip_prefix(root.as_str())) else { continue };
            let listed = m.files.iter().any(|p| glob(&p.text, rel));
            let data = m.data_files.iter().any(|(_, p)| glob(&p.text, rel));
            let m = match (data, listed) {
                (true, true) => continue,
                (true, false) => format!("{rel} has a data_file line in the manifest but is not in files {{ }}."),
                (false, true) => format!("{rel} is in files {{ }} but has no data_file line in the manifest."),
                (false, false) => format!("The manifest does not mention {rel}."),
            };
            // neither listed nor loaded: most likely a left-over the author switched off
            let level = (!data && !listed).then_some(Severity::Warning);
            out.push((("fx.not_loaded", i, super::WHOLE, m, "FiveM never loads this file.".into(), format!("Add '{rel}' to files {{ }} and the line data_file '{ty}' '{rel}', or delete the file if it is not needed.")), level));
        }
    }
    for ((check, i, at, m, e, h), level) in out {
        if let (Some(x), Some(l)) = (c.add(check, i, at, m, e, h), level) {
            x.level(l);
        }
    }
}

fn type_for_name(t: &str) -> Option<FileKind> {
    [FileKind::Vehicles, FileKind::Carcols, FileKind::Carvariations, FileKind::Handling, FileKind::Layouts].into_iter().find(|k| type_for(*k) == Some(t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::by_root;

    #[test]
    fn types_and_roots_agree() {
        for r in ["CVehicleModelInfo__InitDataList", "CHandlingDataMgr", "CVehicleMetadataMgr", "CVehicleModelInfoVarGlobal", "CVehicleModelInfoVariation"] {
            let k = by_root(r).unwrap();
            assert_eq!(type_for_name(type_for(k).unwrap()), Some(k));
            assert!(FIVEM_TYPES.contains(&type_for(k).unwrap()));
        }
    }
}
