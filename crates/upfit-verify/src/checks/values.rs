//! Level 2: values inside one file.

use std::collections::BTreeMap;

use super::{plural, show, Ctx};
use crate::fix::{Action, Edit, Renumber};
use crate::game::{self, Elem, Shape};
use crate::reader::{Doc, NodeId};
use crate::{FileKind, Platform, Severity};

pub(super) fn run(c: &mut Ctx) {
    for f in 0..c.files.len() {
        match c.files[f].kind {
            FileKind::Vehicles => vehicles(c, f),
            FileKind::Carcols => carcols(c, f),
            FileKind::Carvariations => carvariations(c, f),
            FileKind::DlcList => dlclist(c, f),
            _ => {}
        }
        if c.files[f].kind.is_game_meta() {
            schema(c, f);
        }
    }
    ids(c);
}

// ---------------------------------------------------------------- element names and values --

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Fault {
    Element,
    /// A misspelling the game's own files hold too.
    SlipElement,
    Value,
    /// Reads as a number up to the odd part, or a misspelled "false": harmless in the game's files.
    Slip,
    Array,
    Range,
}

struct Hit {
    at: u32,
    count: usize,
    message: String,
    effect: &'static str,
    hint: String,
    edits: Vec<Edit>,
    subject: String,
}

/// How a number text reads.
#[derive(Debug, PartialEq)]
enum Num {
    Ok(f64),
    /// `0.0.201800`, `-30.0f`: the front part is a number.
    Front(f64),
    /// `=0.030000`: a number with something in front.
    Inside(f64),
    Bad,
}

fn number(s: &str) -> Num {
    let t = s.trim();
    if let Ok(v) = t.parse::<f64>() {
        if t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')) {
            return Num::Ok(v);
        }
        return Num::Bad; // "nan", "inf"
    }
    if t.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("0x")) {
        return i64::from_str_radix(&t[2..], 16).map_or(Num::Bad, |v| Num::Ok(v as f64));
    }
    let end = t.bytes().take(40).position(|b| !(b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))).unwrap_or(t.len().min(40));
    if let Some(v) = (1..=end).rev().find_map(|e| t[..e].parse().ok()) {
        return Num::Front(v);
    }
    let rest = t.trim_start_matches(|c: char| !c.is_ascii_digit() && c != '-' && c != '.');
    rest.parse().ok().filter(|_| t.len() - rest.len() <= 2).map_or(Num::Bad, Num::Inside)
}

fn schema(c: &mut Ctx, f: usize) {
    let d = c.doc(f);
    let Some(root) = d.root() else { return };
    let Some(top) = game::SCHEMA.get(d.name(root)) else { return };
    let range = matches!(c.files[f].kind, FileKind::Handling | FileKind::Vehicles);
    // after a broken tag elements sit in the wrong place: names cannot be judged
    let names = d.tree_ok();
    let mut hits: BTreeMap<(Fault, String), Hit> = BTreeMap::new();
    let mut stack = vec![(root, top)];
    while let Some((n, e)) = stack.pop() {
        for ch in d.children(n) {
            let raw = d.name(ch);
            let name = if raw == "item" { "Item" } else { raw };
            let Some(known) = e.children.get(name) else {
                if names && !e.children.is_empty() {
                    unknown(d, ch, raw, n, e, &mut hits);
                }
                continue;
            };
            if names && game::GAME_SLIPS.contains(&raw) {
                let parent = d.name(n);
                hit(&mut hits, Fault::SlipElement, format!("{parent}/{raw}"), d, ch, || {
                    let near = e.children.keys().copied().filter(|k| !game::GAME_SLIPS.contains(k));
                    (format!("<{raw}> in <{parent}> is misspelled; some of the game's own files have the same slip."), "The game skips it: the setting does nothing.", game::closest(raw, near).map_or("Remove it.".into(), |k| format!("Write <{k}>.")))
                });
            }
            value(d, ch, raw, known, range, &mut hits);
            stack.push((ch, known));
        }
    }
    for ((fault, _), h) in hits {
        let check = match fault {
            Fault::Element | Fault::SlipElement => "meta.element",
            Fault::Value | Fault::Slip => "meta.value",
            Fault::Array => "meta.array",
            Fault::Range => "meta.range",
        };
        let mut m = h.message;
        if h.count > 1 {
            m.push_str(&format!(" The same in {} of this file.", plural(h.count - 1, "other place", "other places")));
        }
        if let Some(x) = c.add(check, f, h.at, m, h.effect, h.hint) {
            if matches!(fault, Fault::Slip | Fault::SlipElement) {
                x.level(Severity::Info);
            }
            if !h.subject.is_empty() {
                x.about(&h.subject);
            }
            if !h.edits.is_empty() {
                x.fix(Action::Edits(f, h.edits));
            }
        }
    }
}

/// The car, kit or handling entry an element sits in.
fn owner(d: &Doc, n: NodeId) -> String {
    let mut cur = Some(n);
    while let Some(x) = cur {
        for k in ["modelName", "handlingName", "kitName"] {
            if let Some(t) = d.child_text(x, k) {
                return show(&t);
            }
        }
        cur = d.parent(x);
    }
    String::new()
}

fn hit<'a>(hits: &'a mut BTreeMap<(Fault, String), Hit>, fault: Fault, key: String, d: &Doc, n: NodeId, make: impl FnOnce() -> (String, &'static str, String)) -> &'a mut Hit {
    let h = hits.entry((fault, key)).or_insert_with(|| {
        let (message, effect, hint) = make();
        Hit { at: d.at(n), count: 0, message, effect, hint, edits: Vec::new(), subject: owner(d, n) }
    });
    h.count += 1;
    if d.at(n) < h.at {
        h.at = d.at(n);
    }
    h
}

fn unknown(d: &Doc, n: NodeId, name: &str, parent: NodeId, e: &Elem, hits: &mut BTreeMap<(Fault, String), Hit>) {
    let shown = show(name);
    hit(hits, Fault::Element, format!("{}/{shown}", d.name(parent)), d, n, || {
        let near = game::closest(name, e.children.keys().copied());
        let hint = match near {
            Some(k) => format!("Did you mean <{k}>?"),
            None => "Remove it, or check the spelling against a car of the game.".into(),
        };
        (format!("<{shown}> in <{}> is not an element the game's own files use.", show(d.name(parent))), "The game skips it: the setting does nothing.", hint)
    });
}

fn value(d: &Doc, n: NodeId, name: &str, e: &Elem, range: bool, hits: &mut BTreeMap<(Fault, String), Hit>) {
    let bad = |v: &str| (format!("<{name}> has the value \"{}\", which is not a number.", show(v)), "The setting is not read as written; the car gets another value.", "Write a plain number, such as 1.0.".to_string());
    match e.shape {
        Shape::Num(lo, hi) => {
            let Some(v) = d.attr(n, "value") else {
                missing(d, n, name, hits);
                return;
            };
            match number(&v) {
                Num::Ok(x) => {
                    // outside by more than the whole range the game uses, or a tenth of its smallest
                    let far = x < lo - (hi - lo) || x > hi + (hi - lo) || (lo > 0.0 && x > 0.0 && x < lo / 10.0);
                    if range && lo < hi && far {
                        let who = owner(d, n);
                        hit(hits, Fault::Range, format!("{name}/{who}"), d, n, || {
                            (format!("<{name}> is {}; the game's own cars stay between {lo} and {hi}.", v.trim()), "It loads. The car may behave oddly, or this may be what the author wants.", "Compare with a similar car of the game.".into())
                        });
                    }
                }
                Num::Front(x) => {
                    hit(hits, Fault::Slip, format!("{name}={v}"), d, n, || (format!("<{name}> has the value \"{}\", which is not a clean number.", show(&v)), "It loads. The game most likely reads only the front part.", meant(&v, x)));
                }
                Num::Inside(x) => {
                    hit(hits, Fault::Slip, format!("{name}={v}"), d, n, || (format!("<{name}> has the value \"{}\", which is not a clean number.", show(&v)), "It loads. The game may read it as 0.", format!("Write {x}.")));
                }
                Num::Bad => {
                    hit(hits, Fault::Value, format!("{name}={}", show(&v)), d, n, || bad(&v));
                }
            }
        }
        Shape::Bool => {
            let Some(v) = d.attr(n, "value") else {
                missing(d, n, name, hits);
                return;
            };
            let t = v.trim();
            if matches!(t, "true" | "false") {
                return;
            }
            let near = game::closest(t, ["true", "false"]).unwrap_or(if t == "1" { "true" } else { "false" });
            // the game's own files hold "flase": read as false, which was meant
            let slip = near == "false" && !t.is_empty();
            hit(hits, if slip { Fault::Slip } else { Fault::Value }, format!("{name}={}", show(t)), d, n, || {
                let effect = if slip { "It loads and most likely counts as false." } else { "The setting is most likely read as false." };
                (format!("<{name}> has the value \"{}\"; only true and false are used by the game.", show(t)), effect, format!("Write {near}."))
            });
        }
        Shape::Hex => {
            if let Some(v) = d.attr(n, "value") {
                if number(&v) == Num::Bad {
                    hit(hits, Fault::Value, format!("{name}={}", show(&v)), d, n, || (format!("<{name}> has the value \"{}\", which is not a colour number.", show(&v)), "The colour is not read as written.", "Write a number such as 0xFFFF0000.".into()));
                }
            }
        }
        Shape::Vec => {
            for a in ["x", "y", "z", "w"] {
                let Some(v) = d.attr(n, a) else { continue };
                match number(&v) {
                    Num::Ok(_) => {}
                    Num::Front(x) => {
                        hit(hits, Fault::Slip, format!("{name}.{a}={v}"), d, n, || (format!("{a} of <{name}> is \"{}\", which is not a clean number.", show(&v)), "It loads. The game most likely reads only the front part.", meant(&v, x)));
                    }
                    Num::Inside(x) => {
                        hit(hits, Fault::Slip, format!("{name}.{a}={v}"), d, n, || (format!("{a} of <{name}> is \"{}\", which is not a clean number.", show(&v)), "It loads (some of the game's own cars have the same slip). The game may read it as 0.", format!("Write {x}.")));
                    }
                    Num::Bad => {
                        hit(hits, Fault::Value, format!("{name}.{a}={}", show(&v)), d, n, || bad(&v));
                    }
                }
            }
        }
        Shape::Array => {
            let t = d.text(n);
            if d.attr_span(n, "content").is_none() && !t.is_empty() {
                let edits = if name == "indices" { array_edit(d, n, &t) } else { Vec::new() };
                let effect = if name == "indices" { "The game reads an empty list: the car comes out black (seen in game)." } else { "The game most likely reads an empty list." };
                let kind = if name == "indices" { "char_array" } else { "float_array" };
                hit(hits, Fault::Array, name.to_string(), d, n, || (format!("The number list <{name}> lacks content=\"{kind}\"."), effect, format!("Write <{name} content=\"{kind}\"> with one number per line."))).edits.extend(edits);
            }
        }
        // liveries: a list of <Item value="..." />
        Shape::Struct | Shape::Empty if name == "liveries" => {
            let t = d.text(n);
            if !t.is_empty() && t.split_whitespace().all(|w| w.parse::<i64>().is_ok()) {
                let (span, nl, pad) = layout(d, n);
                let items: String = t.split_whitespace().map(|w| format!("{nl}{pad}  <Item value=\"{}\" />", w != "0")).collect();
                let edit = Edit { start: span.0, end: span.1, new: format!("{items}{nl}{pad}") };
                hit(hits, Fault::Array, name.to_string(), d, n, || ("<liveries> holds bare numbers instead of <Item value=\"true\" /> lines.".into(), "The game reads an empty list: no livery on the car (seen in game).", "Write one <Item value=\"true\" /> or <Item value=\"false\" /> per livery.".into())).edits.push(edit);
            }
        }
        _ => {}
    }
}

/// `<fMass>1500</fMass>`: the number is in the wrong place.
fn missing(d: &Doc, n: NodeId, name: &str, hits: &mut BTreeMap<(Fault, String), Hit>) {
    let t = d.text(n);
    if !t.is_empty() {
        hit(hits, Fault::Value, format!("{name}/text"), d, n, || (format!("<{name}> has its value as text (\"{}\"); the game wants value=\"...\".", show(&t)), "The setting is not read.", format!("Write <{name} value=\"{}\" />.", show(&t))));
    }
}

/// (inner span, line end, indentation of the element).
fn layout(d: &Doc, n: NodeId) -> ((u32, u32), &'static str, String) {
    let s = d.inner_span(n);
    let nl = if d.src.contains("\r\n") { "\r\n" } else { "\n" };
    let at = d.at(n) as usize;
    let line = d.src[..at].rfind('\n').map_or(0, |i| i + 1);
    let pad: String = d.src[line..at].chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
    ((s.start, s.end), nl, pad)
}

fn array_edit(d: &Doc, n: NodeId, t: &str) -> Vec<Edit> {
    if !t.split_whitespace().all(|w| w.parse::<u32>().is_ok()) {
        return Vec::new();
    }
    let (span, nl, pad) = layout(d, n);
    let body: String = t.split_whitespace().map(|w| format!("{nl}{pad}  {w}")).collect();
    // after the element name in the start tag
    let name_end = d.at(n) + 1 + d.name(n).len() as u32;
    let mut e = vec![Edit { start: name_end, end: name_end, new: " content=\"char_array\"".into() }];
    // already one number per line: only the attribute is missing
    if t.lines().any(|l| l.split_whitespace().count() > 1) {
        e.push(Edit { start: span.0, end: span.1, new: format!("{body}{nl}{pad}") });
    }
    e
}

// ------------------------------------------------------------------------------ per file --

fn vehicles(c: &mut Ctx, f: usize) {
    struct Out(&'static str, u32, String, String, &'static str, String, Option<Severity>);
    let d = c.doc(f);
    let mut out: Vec<Out> = Vec::new();
    for n in d.list("InitDatas") {
        let model = d.child_text(n, "modelName").unwrap_or_default().to_string();
        let on_game = game::MODELS.contains(model.to_lowercase().as_str());
        if let Some(fl) = d.child(n, "flags") {
            let known = game::words("flags");
            for w in d.text(fl).split([' ', '\t', '\r', '\n', ',', ';']).filter(|w| !w.is_empty()) {
                if known.contains(w) {
                    if game::GAME_SLIPS.contains(&w) {
                        out.push(Out("meta.flag", d.at(fl), model.clone(), format!("\"{w}\" is not a real flag; some of the game's own cars have the same slip."), "The game ignores it.", "Remove it.".into(), Some(Severity::Info)));
                    }
                    continue;
                }
                let hint = match game::closest(w, known.iter().copied()) {
                    Some(k) => format!("Did you mean {k}?"),
                    None => "Remove it.".into(),
                };
                out.push(Out("meta.flag", d.at(fl), model.clone(), format!("The flag \"{}\" does not exist in the game.", show(w)), "The game ignores it: what it should switch on stays off.", hint, None));
            }
        }
        for k in ["type", "plateType", "dashboardType", "vehicleClass", "wheelType", "swankness"] {
            let Some(e) = d.child(n, k) else { continue };
            let t = d.text(e);
            let known = game::words(k);
            if !t.is_empty() && !known.contains(&*t) {
                let hint = match game::closest(&t, known.iter().copied()) {
                    Some(w) => format!("Did you mean {w}?"),
                    None => {
                        let mut all: Vec<_> = known.iter().copied().collect();
                        all.sort_unstable();
                        format!("Use one of: {}.", all.join(", "))
                    }
                };
                out.push(Out("meta.enum", d.at(e), model.clone(), format!("<{k}> is \"{}\", a word no car of the game uses.", show(&t)), "The game cannot match it and most likely takes its default.", hint, None));
            }
        }
        if let Some(e) = d.child(n, "lodDistances") {
            let t = d.text(e);
            let v: Vec<Option<f64>> = t.split_whitespace().map(|w| w.parse().ok()).collect();
            let ok = v.len() == 6 && v.iter().all(Option::is_some) && v.windows(2).all(|w| w[0] <= w[1]);
            if !ok && !t.is_empty() {
                let why = if v.len() == 6 { "they do not rise".to_string() } else { format!("there are {}", v.len()) };
                out.push(Out("meta.lod", d.at(e), model.clone(), format!("lodDistances should be six rising numbers, but {why}."), "Detail levels can switch at the wrong distance, or the car vanishes too early.", "Copy the six numbers from a similar car of the game.".into(), None));
            }
        }
        if let Some(e) = d.child(n, "gameName") {
            let t = d.text(e);
            if t.chars().count() > 11 {
                out.push(Out("meta.gamename", d.at(e), model.clone(), format!("gameName \"{}\" has {} characters; the game keeps 11.", show(&t), t.chars().count()), "The name is cut, so menus can show NULL instead of the car's name.", "Use a gameName of 11 characters or less, and the same one in the text entry.".into(), None));
            }
        }
        let audio = d.child(n, "audioNameHash");
        if !on_game && !model.is_empty() && audio.is_none_or(|a| d.text(a).is_empty()) {
            out.push(Out("meta.audio", audio.map_or(d.at(n), |a| d.at(a)), model.clone(), format!("audioNameHash is empty, and \"{}\" is not a car of the game.", show(&model)), "The car has no engine sound.", "Write the name of a game car whose sound fits, for example police.".into(), None));
        }
    }
    for Out(check, at, model, m, e, h, s) in out {
        if let Some(x) = c.add(check, f, at, m, e, h) {
            x.about(&model);
            if let Some(s) = s {
                x.level(s);
            }
        }
    }
}

fn carcols(c: &mut Ctx, f: usize) {
    let d = c.doc(f);
    let mut out: Vec<(&'static str, u32, String, String, &'static str, String, bool)> = Vec::new();
    for n in d.list("Kits") {
        let kit = d.child_text(n, "kitName").unwrap_or_default().to_string();
        let mut word = |e: Option<NodeId>, field: &str, what: &str, effect: &'static str, info: bool| {
            let Some(e) = e else { return };
            let t = d.text(e);
            let known = game::words(field);
            let hit = if field == "bone" { known.contains(t.to_lowercase().as_str()) } else { known.contains(&*t) };
            if t.is_empty() || hit {
                return;
            }
            let hint = match game::closest(&t, known.iter().copied()) {
                Some(w) => format!("Did you mean {w}?"),
                None => "Compare with a mod kit of the game.".into(),
            };
            out.push(("kit.enum", d.at(e), kit.clone(), format!("\"{}\" is not a {what} that the game's own kits use.", show(&t)), effect, hint, info));
        };
        word(d.child(n, "kitType"), "kitType", "kit type", "It is read as the first type in the game's list.", false);
        for (list, field) in [("visibleMods", "visibleMod"), ("statMods", "statMod")] {
            let Some(l) = d.child(n, list) else { continue };
            for m in d.items(l) {
                word(d.child(m, "type"), field, "mod type", "It is read as the first type in the game's list: the part lands in the spoiler slot.", false);
                if list == "visibleMods" {
                    word(d.child(m, "cameraPos"), "cameraPos", "camera position", "It is read as the default position.", false);
                    // the game knows more bones than its kits use, so this is only a note
                    word(d.child(m, "bone"), "bone", "bone", "If the game does not know it either, the part is attached to the chassis.", true);
                }
            }
        }
    }
    for n in d.list("Sirens") {
        let name = d.child_text(n, "name").unwrap_or_default().to_string();
        let rows = d.child(n, "sirens").map_or(0, |s| d.items(s).count());
        if let Some(l) = c.siren_limit.filter(|l| l.adjuster()) {
            if rows > l.rows() as usize {
                out.push(("siren.rows", d.at(n), name.clone(), format!("The siren setting \"{}\" has {rows} lights; the limit adjuster allows {l}.", show(&name)), "What happens with the lights above that is not known.", format!("Keep to {l} lights."), false));
            }
        } else if rows > crate::SirenLimit::GAME.rows() as usize {
            out.push(("siren.rows", d.at(n), name.clone(), format!("The siren setting \"{}\" has {rows} lights; the game drives 20.", show(&name)), "Lights 21 and up stay dark unless a siren limit adjuster is installed.", "Keep to 20 lights, or tell users to install SirenSetting Limit Adjuster.".into(), false));
        }
    }
    for (check, at, who, m, e, h, info) in out {
        if let Some(x) = c.add(check, f, at, m, e, h) {
            x.about(&who);
            if info {
                x.level(Severity::Info);
            }
        }
    }
}

fn carvariations(c: &mut Ctx, f: usize) {
    let d = c.doc(f);
    let mut out = Vec::new();
    for n in d.list("variationData") {
        let model = d.child_text(n, "modelName").unwrap_or_default().to_lowercase();
        let Some(k) = d.child(n, "kits") else { continue };
        if d.items(k).next().is_none() && !game::MODELS.contains(model.as_str()) {
            let (span, nl, pad) = layout(d, k);
            let item = format!("{nl}{pad}  <Item>0_default_modkit</Item>{nl}{pad}");
            let edit = if d.is_self_closing(k) {
                let o = d.open_span(k);
                Edit { start: o.start, end: o.end, new: format!("<kits>{item}</kits>") }
            } else {
                Edit { start: span.0, end: span.1, new: item }
            };
            out.push((d.at(k), model, edit));
        }
    }
    for (at, model, edit) in out {
        if let Some(x) = c.add("kit.empty_list", f, at, "The mod kit list is empty.", "One guide says the game crashes when a trainer fits other wheels to such a car. 64 entries of the game have an empty list too.", "Add <Item>0_default_modkit</Item>.") {
            x.about(&model).fix(Action::Edits(f, vec![edit]));
        }
    }
}

fn dlclist(c: &mut Ctx, f: usize) {
    let d = c.doc(f);
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    let mut out = Vec::new();
    for n in d.list("Paths") {
        let t = d.text(n).to_string();
        if t.is_empty() {
            continue;
        }
        let key = t.replace('\\', "/").trim_end_matches('/').to_lowercase();
        if let Some(first) = seen.get(&key) {
            // the whole line goes, its indentation included
            let s = d.outer_span(n);
            let from = d.src[..s.start as usize].trim_end_matches([' ', '\t']).len() as u32;
            let tail = &d.src[s.end as usize..];
            let nl = if tail.starts_with("\r\n") { 2 } else { tail.starts_with('\n') as u32 };
            out.push((d.at(n), format!("{} is listed twice (first in line {}).", show(&t), d.pos(*first).0), "One guide reports a crash; we could not confirm it.", "Delete the second line.", Edit { start: from, end: s.end + nl, new: String::new() }));
            continue;
        }
        seen.insert(key, d.at(n));
        if !t.ends_with(['/', '\\']) {
            let end = d.src[d.inner_span(n).range()].trim_end().len() as u32 + d.inner_span(n).start;
            out.push((d.at(n), format!("The line {} has no slash at the end.", show(&t)), "The game ignores the line: the pack is not loaded.", "Add the slash.", Edit { start: end, end, new: if t.contains('\\') { "\\" } else { "/" }.into() }));
        }
    }
    for (at, m, e, h, edit) in out {
        if let Some(x) = c.add("dlclist.line", f, at, m, e, h) {
            x.fix(Action::Edits(f, vec![edit]));
        }
    }
}

// --------------------------------------------------------------------------- id ranges --

fn ids(c: &mut Ctx) {
    let mut out = Vec::new();
    for s in &c.ix.kits {
        let Some(id) = s.id else { continue };
        let p = c.pack_of(s.at.file).platform;
        let at = c.doc(s.at.file).at(s.at.node);
        if id > 65535 {
            out.push(("id.kit.range_fivem", s.at, at, s.name.clone(), id, format!("Mod kit id {id} is above 65535."), "The id overflows: the car gets another kit or none.", false));
        }
        if id >= game::SP_KIT_LIMIT && p != Platform::Fivem {
            out.push(("id.kit.range_sp", s.at, at, s.name.clone(), id, format!("Mod kit id {id} is above 1023, the last one single player has room for."), "In single player without a limit adjuster the id overflows: wrong or no tuning parts.", p == Platform::Both));
        }
    }
    let kits = out.len();
    let mut unsure = false;
    let limit = c.siren_limit.unwrap_or_default();
    for s in &c.ix.sirens {
        if let Some(id) = s.id.filter(|i| *i > limit.max_id()) {
            let at = c.doc(s.at.file).at(s.at.node);
            if limit.adjuster() {
                out.push(("id.siren.byte", s.at, at, s.name.clone(), id, format!("Siren id {id} is above {}, the highest one the siren limit adjuster can use.", limit.max_id()), "The car shows other lights or none.", false));
                continue;
            }
            unsure |= c.may_be_adjuster_id(id);
            out.push(("id.siren.byte", s.at, at, s.name.clone(), id, format!("Siren id {id} is above 255. The game keeps one byte, so it becomes {}.", id % 256), "Without a siren limit adjuster the car shows the lights of that other id.", false));
        }
    }
    for (i, (check, a, at, name, id, m, e, soften)) in out.into_iter().enumerate() {
        let hint = if check == "id.kit.range_sp" { "Pick a free id from 1000 to 1023." } else { "Pick a free id; every file that uses it must change too." };
        // right with the adjuster, wrong without: not ours to change until somebody says which
        let keep = i >= kits && c.may_be_adjuster_id(id);
        let hint = if keep { "Nothing to do if every player has the SirenSetting Limit Adjuster. Otherwise pick a free id from 128 to 254, in every file that uses it." } else { hint };
        if let Some(x) = c.add(check, a.file, at, m, e, hint) {
            x.about(&name);
            if !keep {
                x.fix(if i < kits { Action::Kit(Renumber { at: a, id }) } else { Action::Siren(Renumber { at: a, id }) });
            }
            if soften {
                // nothing says whether the pack is for single player
                x.level(Severity::Info);
            }
        }
    }
    if unsure && c.on("id.siren.byte") {
        c.unsure_about_the_adjuster();
    }
}

/// `0.-050000` was meant as -0.05; anything else: the readable front part.
fn meant(v: &str, front: f64) -> String {
    match v.trim().replacen(".-", ".", 1).parse::<f64>() {
        Ok(x) if v.contains(".-") => format!("Most likely meant: {}.", -x),
        _ => format!("Write {front}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(number(" 1.50 "), Num::Ok(1.5));
        assert_eq!(number("0x10"), Num::Ok(16.0));
        assert_eq!(number("0.0.201800"), Num::Front(0.0));
        assert_eq!(number("-30.0f"), Num::Front(-30.0));
        assert_eq!(number("3   .000000"), Num::Front(3.0));
        assert_eq!(number("=0.030000"), Num::Inside(0.03));
        assert_eq!(number("abc"), Num::Bad);
        assert_eq!(meant("0.-050000", 0.0), "Most likely meant: -0.05.");
        assert_eq!(meant("30.0f", 30.0), "Write 30.");
        assert_eq!(number("nan"), Num::Bad);
        assert_eq!(number(""), Num::Bad);
        assert_eq!(number("é"), Num::Bad);
    }
}
