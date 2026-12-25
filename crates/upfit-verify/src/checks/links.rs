//! Level 3: links between the game metas of a pack, the other scanned packs and the base game.

use std::collections::{BTreeMap, HashMap, HashSet};

use upfit_meta::siren_limit::RESERVED_SIREN_IDS;

use super::{rockstar, same_pack, show, signature, At, Ctx, Setting};
use crate::fix::{Action, Renumber};
use crate::game;
use crate::{FileKind, Severity, SirenLimit};

pub(super) fn run(c: &mut Ctx) {
    cars(c);
    variations(c);
    duplicates(c);
    settings(c);
}

pub(super) struct Out {
    pub check: &'static str,
    pub file: usize,
    pub at: u32,
    pub about: String,
    pub message: String,
    pub effect: String,
    pub hint: String,
    pub level: Option<Severity>,
    pub action: Option<Action>,
}

pub(super) fn flush(c: &mut Ctx, out: Vec<Out>) {
    for o in out {
        if let Some(x) = c.add(o.check, o.file, o.at, o.message, o.effect, o.hint) {
            x.about(&o.about);
            if let Some(l) = o.level {
                x.level(l);
            }
            if let Some(a) = o.action {
                x.fix(a);
            }
        }
    }
}

/// Packs that ship at least one model file; with none, the models were left out of the scan.
fn packs_with(c: &Ctx, ext: &str) -> HashSet<usize> {
    c.scan.entries.iter().zip(&c.entry_pack).filter(|(e, _)| e.ext() == ext).map(|(_, p)| *p).collect()
}

fn cars(c: &mut Ctx) {
    let (handling, layouts, varied) = (c.can_link(FileKind::Handling), c.can_link(FileKind::Layouts), c.can_link(FileKind::Carvariations));
    let with_yft = packs_with(c, "yft");
    let with_ytd = packs_with(c, "ytd");
    let scope = c.scope();
    let mut out = Vec::new();
    let mut no_models = HashSet::new();
    for car in &c.ix.cars {
        let (f, d) = (car.at.file, c.doc(car.at.file));
        let n = car.at.node;
        let on_game = game::MODELS.contains(car.model.as_str());
        let name = show(&d.child_text(n, "modelName").unwrap_or_default());
        let pack = c.files[f].pack;
        let mut push = |check, node, message, effect: &str, hint: &str, level| out.push(Out { check, file: f, at: d.at(node), about: name.clone(), message, effect: effect.into(), hint: hint.into(), level, action: None });
        if car.model.is_empty() {
            continue;
        }
        if layouts {
            if let Some(e) = d.child(n, "layout") {
                let t = d.text(e).to_uppercase();
                if !t.is_empty() && !game::LAYOUTS.contains(t.as_str()) && !c.ix.layouts.contains(&t) {
                    let ty = d.child_text(n, "type").unwrap_or_default();
                    let nobody = matches!(&*ty, "VEHICLE_TYPE_TRAILER" | "VEHICLE_TYPE_TRAIN");
                    let (level, effect) = if nobody {
                        (Some(Severity::Info), "Nobody sits in this vehicle, and such ones are reported to work anyway.")
                    } else if c.incomplete {
                        (Some(Severity::Info), "If no file defines it, the game crashes when somebody gets in. Some files were not read, so it may be defined there.")
                    } else {
                        (None, "The game crashes when somebody gets in, or already when the car spawns.")
                    };
                    let hint = match game::closest(&t, game::LAYOUTS.iter().copied()) {
                        Some(k) => format!("Did you mean {k}? Or add the vehiclelayouts.meta that came with the car."),
                        None => "Add the vehiclelayouts.meta that came with the car, or use a layout of the game such as LAYOUT_STANDARD.".into(),
                    };
                    push("link.layout", e, format!("The seat layout {} is not defined {scope}.", show(&t)), effect, &hint, level);
                }
            }
        }
        if handling {
            if let Some(e) = d.child(n, "handlingId") {
                let t = d.text(e);
                let k = t.to_lowercase();
                if !k.is_empty() && !game::HANDLING.contains(k.as_str()) && !c.ix.handling.contains_key(&k) {
                    push("link.handling", e, format!("handlingId {} is not defined {scope}.", show(&t)), "The car drives like an Adder (the game's stand-in). One guide says it may not spawn at all.", "Add the handling.meta that came with the car, or write the handling name of a game car.", None);
                }
            }
        }
        if with_yft.contains(&pack) {
            if !on_game && !c.ix.yft.contains(&car.model) {
                let level = c.incomplete.then_some(Severity::Info);
                push("link.yft", n, format!("There is no model file {}.yft {scope}.", car.model), "The car cannot spawn.", "Add the .yft, or make modelName and the file name the same.", level);
            }
        } else if !on_game && !c.ix.yft.contains(&car.model) {
            no_models.insert(pack);
        }
        if with_ytd.contains(&pack) {
            if let Some(e) = d.child(n, "txdName") {
                let t = d.text(e).to_lowercase();
                if !t.is_empty() && t != "null" && !game::TXDS.contains(t.as_str()) && !c.ix.ytd.contains(&t) {
                    push("link.txd", e, format!("There is no texture file {}.ytd {scope}.", show(&t)), "Parts of the car have no textures.", "Add the .ytd, or make txdName and the file name the same.", c.incomplete.then_some(Severity::Info));
                }
            }
        }
        if varied && !c.ix.varied.contains(&car.model) && !on_game {
            push("link.variation", n, format!("{name} has no entry in a carvariations.meta."), "The car spawns without its colours, mod kits and siren lights.", "Add an entry for it to carvariations.meta.", None);
        }
    }
    // shared texture files
    for f in c.of_kind(FileKind::Vehicles) {
        if !with_ytd.contains(&c.files[f].pack) {
            continue;
        }
        let d = c.doc(f);
        for n in d.list("txdRelationships") {
            let Some(e) = d.child(n, "parent") else { continue };
            let t = d.text(e).to_lowercase();
            if !t.is_empty() && t != "null" && !game::TXDS.contains(t.as_str()) && !c.ix.ytd.contains(&t) {
                out.push(Out {
                    check: "link.txd",
                    file: f,
                    at: d.at(e),
                    about: d.child_text(n, "child").unwrap_or_default().to_string(),
                    message: format!("There is no texture file {}.ytd {scope} (named as a parent).", show(&t)),
                    effect: "Textures the car takes from it are missing.".into(),
                    hint: "Use vehshare, or add the .ytd.".into(),
                    level: c.incomplete.then_some(Severity::Info),
                    action: None,
                });
            }
        }
    }
    if !no_models.is_empty() {
        let mut names: Vec<_> = no_models.iter().map(|p| c.packs[*p].name.as_str()).collect();
        names.sort_unstable();
        let more = names.len().saturating_sub(5);
        names.truncate(5);
        c.notes.insert(format!("No model files (.yft) were found next to these cars, so missing models were not looked for: {}{}.", names.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }));
    }
    flush(c, out);
}

fn variations(c: &mut Ctx) {
    let (carcols, vehicles) = (c.can_link(FileKind::Carcols), c.can_link(FileKind::Vehicles));
    let _ = vehicles; // an entry for a car nobody has is harmless; only counted by the reader
    if !carcols {
        return;
    }
    let scope = c.scope();
    let have = |s: &[Setting]| s.iter().filter_map(|s| s.id).collect::<HashSet<u32>>();
    let (sirens, lights) = (have(&c.ix.sirens), have(&c.ix.lights));
    let mut out = Vec::new();
    for v in &c.ix.variations {
        let d = c.doc(v.at.file);
        let mut push = |check, node, message: String, effect: &str, hint: &str| out.push(Out { check, file: v.at.file, at: d.at(node), about: v.model.clone(), message, effect: effect.into(), hint: hint.into(), level: None, action: None });
        if let Some(l) = d.child(v.at.node, "kits") {
            for k in d.items(l) {
                let t = d.text(k);
                let h = game::name_hash(&t);
                if !t.is_empty() && !c.ix.kit_hashes.contains(&h) && !game::KIT_HASHES.contains(&h) {
                    push("link.kit", k, format!("The mod kit {} is not defined {scope}.", show(&t)), "The car has no tuning parts from this kit.", "Add the carcols.meta that came with the car, or write 0_default_modkit.");
                }
            }
        }
        if let Some(id) = v.siren.filter(|i| *i != 0 && !sirens.contains(i) && !game::SIRENS.contains_key(i)) {
            let n = d.child(v.at.node, "sirenSettings").unwrap_or(v.at.node);
            push("link.siren", n, format!("Siren setting {id} is not defined {scope}."), "The emergency lights stay dark.", "Add the carcols.meta that came with the car, or use the id of a setting you have.");
        }
        if let Some(id) = v.light.filter(|i| *i != 0 && !lights.contains(i) && !game::LIGHTS.contains_key(i)) {
            let n = d.child(v.at.node, "lightSettings").unwrap_or(v.at.node);
            push("link.light", n, format!("Light setting {id} is not defined {scope}."), "The car gets other headlights and tail lights than planned, or none.", "Add the carcols.meta that came with the car, or use 1.");
        }
    }
    flush(c, out);
}

fn duplicates(c: &mut Ctx) {
    let mut out = Vec::new();
    for (check, map, what) in [("dup.model", &c.ix.models, "car"), ("dup.handling", &c.ix.handling, "handling")] {
        for (name, at) in map {
            let first = at[0];
            let mut told = HashSet::new();
            for a in &at[1..] {
                if name.is_empty() || same_pack(c, first.file, a.file) || !told.insert(c.files[a.file].pack) {
                    continue;
                }
                // the same handling shipped twice changes nothing
                if check == "dup.handling" && signature(c.doc(first.file), first.node, &[]) == signature(c.doc(a.file), a.node, &[]) {
                    continue;
                }
                let level = rockstar(c, a.file).then_some(Severity::Info);
                let other = c.pack_of(first.file).name.clone();
                let (m, e, h) = if check == "dup.model" {
                    (format!("The {what} name {name} is also used by the pack {other}."), "Only one of the two cars exists in game; the pack that loads last most likely wins.", "Rename one of them (model files, vehicles.meta and carvariations.meta together), or remove one pack.")
                } else {
                    (format!("The {what} name {name} is also used by the pack {other}."), "Both cars drive with one of the two settings.", "Rename one of them in handling.meta and in the handlingId of its cars.")
                };
                out.push(Out { check, file: a.file, at: c.doc(a.file).at(a.node), about: name.clone(), message: m, effect: e.into(), hint: h.into(), level, action: None });
            }
        }
    }
    flush(c, out);
}

/// Siren, light and kit ids against the game and against each other.
fn settings(c: &mut Ctx) {
    let mut out = Vec::new();
    // settings that carry the game's own id AND name: one note per file
    let mut copies: BTreeMap<(usize, &'static str), (u32, usize)> = BTreeMap::new();
    for s in &c.ix.sirens {
        let Some(id) = s.id else { continue };
        if rockstar(c, s.at.file) {
            continue;
        }
        let at = c.doc(s.at.file).at(s.at.node);
        // 0 is the game's own first setting, 255 and 65535 belong to nobody
        let check = if id != 0 && RESERVED_SIREN_IDS.contains(&id) { "id.siren.reserved" } else { "id.siren.game" };
        let mut push = |m: String, e: &str, h: &str, level, fix: bool| out.push(Out { check, file: s.at.file, at, about: s.name.clone(), message: m, effect: e.into(), hint: h.into(), level, action: fix.then_some(Action::Siren(Renumber { at: s.at, id })) });
        if RESERVED_SIREN_IDS.contains(&id) && !game_name(&game::SIRENS, id, &s.name) {
            push(format!("Siren id {id} is reserved."), "Cars with this id show no lights or the wrong ones.", "Pick a free id from 128 to 254.", None, true);
        } else if let Some(names) = game::SIRENS.get(&id) {
            if game_name(&game::SIRENS, id, &s.name) {
                copies.entry((s.at.file, "id.siren.game")).or_insert((at, 0)).1 += 1;
            } else {
                push(format!("Siren id {id} belongs to the game (\"{}\").", names[0]), "The lights of the game's own cars with this id are replaced, or this car shows theirs.", "Pick a free id such as 128 or more.", None, true);
            }
        }
    }
    for s in &c.ix.lights {
        let Some(id) = s.id else { continue };
        if rockstar(c, s.at.file) {
            continue;
        }
        if let Some(names) = game::LIGHTS.get(&id) {
            let at = c.doc(s.at.file).at(s.at.node);
            if game_name(&game::LIGHTS, id, &s.name) {
                copies.entry((s.at.file, "id.light.game")).or_insert((at, 0)).1 += 1;
                continue;
            }
            out.push(Out {
                check: "id.light.game",
                file: s.at.file,
                at,
                about: s.name.clone(),
                message: format!("Light id {id} belongs to the game (\"{}\").", names[0]),
                effect: "The headlights and tail lights of the game's own cars with this id are replaced, or this car gets theirs.".into(),
                hint: "Pick an id the game does not use, for example 218 to 254.".into(),
                level: None,
                action: Some(Action::Light(Renumber { at: s.at, id })),
            });
        }
    }
    for ((file, check), (at, n)) in copies {
        let what = if check == "id.siren.game" { super::plural(n, "siren setting", "siren settings") } else { super::plural(n, "light setting", "light settings") };
        out.push(Out {
            check,
            file,
            at,
            about: String::new(),
            message: format!("The file carries {what} with the id and name of the game's own."),
            effect: "Nothing changes if they are exact copies. If one was edited, every game car that uses it changes too.".into(),
            hint: "Delete the ones you did not edit.".into(),
            level: Some(Severity::Info),
            action: None,
        });
    }
    clash(c, "id.siren.clash", &c.ix.sirens, true, &mut out);
    clash(c, "id.kit.clash", &c.ix.kits, false, &mut out);
    for s in &c.ix.kits {
        let Some(id) = s.id else { continue };
        if rockstar(c, s.at.file) {
            continue;
        }
        if let Some(names) = game::KITS.get(&id) {
            if !names.iter().any(|n| game::name_hash(n) == game::name_hash(&s.name)) {
                out.push(Out {
                    check: "id.kit.clash",
                    file: s.at.file,
                    at: c.doc(s.at.file).at(s.at.node),
                    about: s.name.clone(),
                    message: format!("Mod kit id {id} belongs to the game's kit {}.", names[0]),
                    effect: "One of the two cars shows the other one's tuning parts, or none.".into(),
                    hint: "Pick a free id. 1000 to 1023 works everywhere.".into(),
                    level: None,
                    action: Some(Action::Kit(Renumber { at: s.at, id })),
                });
            }
        }
    }
    flush(c, out);
}

fn game_name(t: &game::Ids, id: u32, name: &str) -> bool {
    t.get(&id).is_some_and(|n| n.iter().any(|k| game::name_hash(k) == game::name_hash(name)))
}

/// The same id for different settings. Sirens: one byte without the limit adjuster, so ids are then
/// compared modulo 256.
fn clash(c: &Ctx, check: &'static str, all: &[Setting], siren: bool, out: &mut Vec<Out>) {
    let byte = siren && !c.siren_limit.is_some_and(SirenLimit::adjuster);
    let mut by: BTreeMap<u32, Vec<&Setting>> = BTreeMap::new();
    for s in all {
        if let Some(id) = s.id {
            by.entry(if byte { id % 256 } else { id }).or_default().push(s);
        }
    }
    for (_, l) in by {
        let mut told: HashMap<usize, ()> = HashMap::new();
        let first = l[0];
        for s in &l[1..] {
            // the same setting shipped by two packs is no clash
            let same = if siren { s.sig == first.sig && s.id == first.id } else { game::name_hash(&s.name) == game::name_hash(&first.name) };
            if same || told.insert(c.files[s.at.file].pack, ()).is_some() {
                continue;
            }
            // a patch of the same pack replaces it on purpose
            if c.files[s.at.file].pack != c.files[first.at.file].pack && same_pack(c, s.at.file, first.at.file) {
                continue;
            }
            let id = s.id.unwrap_or(0);
            // a kit that also sits on a game id gets that finding; one new id settles both
            if !siren && game::KITS.contains_key(&id) && !game_name(&game::KITS, id, &s.name) && !rockstar(c, s.at.file) {
                continue;
            }
            let twice = c.files[s.at.file].pack == c.files[first.at.file].pack;
            let what = if siren { "Siren id" } else { "Mod kit id" };
            let other = if first.id == s.id { String::new() } else { format!(" (as {}, which is the same to the game)", first.id.unwrap_or(0)) };
            let message = if twice {
                format!("{what} {id} is used twice in this pack{other}: for \"{}\" and \"{}\".", show(&first.name), show(&s.name))
            } else {
                format!("{what} {id} is also used by the pack {} (\"{}\"){other}.", c.pack_of(first.at.file).name, show(&first.name))
            };
            let r = Renumber { at: s.at, id };
            out.push(Out {
                check,
                file: s.at.file,
                at: c.doc(s.at.file).at(s.at.node),
                about: s.name.clone(),
                message,
                effect: if siren { "One of the two cars shows the other one's light pattern.".into() } else { "One of the two cars shows the other one's tuning parts, or none.".into() },
                hint: "Give one of them a free id, in every file that uses it.".into(),
                level: None,
                // twice in one pack: nothing says which car wants which setting
                // and two different ids that only meet in one byte are fine with the adjuster
                action: (!twice || !siren).then_some(if siren { Action::Siren(r) } else { Action::Kit(r) }).filter(|_| first.id == s.id || !(c.may_be_adjuster_id(id) || c.may_be_adjuster_id(first.id.unwrap_or(0)))),
            });
        }
    }
}

/// Every file:node pair is unique, so an action can be found again by its place.
impl std::hash::Hash for At {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        (self.file, self.node).hash(h);
    }
}
