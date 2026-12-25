//! Level 4: emergency add-on configs (DLS, ELS, LSPDFR, Ultimate Backup, Policing Redefined,
//! ULC). The rules come from what each plugin's own code or shipped files
//! show. Written from that description; no plugin code is copied.

use std::collections::{HashMap, HashSet};

use super::files::{broken, describe};
use super::links::{flush, Out};
use super::{show, Ctx, WHOLE};
use crate::game;
use crate::lua::{assigned, returned, Field, Val};
use crate::reader::{Class, Doc, NodeId, ProblemKind};
use crate::{FileKind, Platform, Severity};

pub(super) fn run(c: &mut Ctx) {
    let mut out = Vec::new();
    dls(c, &mut out);
    els(c, &mut out);
    lspdfr(c, &mut out);
    backup_plugins(c, &mut out);
    ulc(c, &mut out);
    lvc(c, &mut out);
    flush(c, out);
}

/// One finding before it is reported.
fn say(check: &'static str, file: usize, at: u32, m: impl Into<String>, e: &str, h: impl Into<String>) -> Out {
    Out { check, file, at, about: String::new(), message: m.into(), effect: e.into(), hint: h.into(), level: None, action: None }
}

impl Out {
    fn of(mut self, s: &str) -> Out {
        self.about = show(s);
        self
    }
    fn at_level(mut self, l: Severity) -> Out {
        self.level = Some(l);
        self
    }
}

fn dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// Names each file mentions, so a name used 30 times is reported once per file.
struct Names<'a> {
    c: &'a Ctx<'a>,
    told: HashSet<(usize, String)>,
    /// Without any vehicles.meta in the scan, "not a game car" may just be another mod.
    cars_seen: bool,
    /// A dlclist.xml in the scan: this looks like the whole installation.
    whole: bool,
}

impl<'a> Names<'a> {
    fn new(c: &'a Ctx<'a>) -> Self {
        Names { c, told: HashSet::new(), cars_seen: !c.ix.cars.is_empty(), whole: c.ix.kinds.contains(&FileKind::DlcList) && !c.incomplete }
    }
    fn first(&mut self, f: usize, name: &str) -> bool {
        self.told.insert((f, name.to_lowercase()))
    }
    /// A car an add-on file names. `worst` = the severity when everything installed was scanned.
    fn car(&mut self, out: &mut Vec<Out>, check: &'static str, f: usize, at: u32, name: &str, effect: &str, worst: Severity) {
        let k = name.trim().to_lowercase();
        let ix = &self.c.ix;
        if k.is_empty() || game::MODELS.contains(k.as_str()) || ix.models.contains_key(&k) || ix.yft.contains(&k) || !self.first(f, &k) {
            return;
        }
        let level = match () {
            _ if !self.cars_seen || self.c.incomplete => Severity::Info,
            _ if self.whole => worst,
            _ => worst.min(Severity::Warning),
        };
        let near = game::closest(&k, game::MODELS.iter().copied().chain(ix.models.keys().map(String::as_str)));
        let hint = match near {
            Some(n) => format!("Did you mean {n}? Otherwise install the car, or remove the name."),
            None => "Fine if it is an add-on car you have installed. Otherwise install the car, or correct the name.".into(),
        };
        let m = if self.cars_seen { format!("The car {} is not defined {}.", show(name.trim()), self.c.scope()) } else { format!("The car {} is not in the base game, and no car files were scanned with this one.", show(name.trim())) };
        out.push(say(check, f, at, m, effect, hint).of(name).at_level(level));
    }
    /// Peds: add-on peds are not read by this tool, so this is never more than a note.
    fn ped(&mut self, out: &mut Vec<Out>, f: usize, at: u32, name: &str, effect: &str) {
        let k = name.trim().to_lowercase();
        if k.is_empty() || game::PEDS.contains(k.as_str()) || !self.first(f, &k) {
            return;
        }
        let hint = match game::closest(&k, game::PEDS.iter().copied()) {
            Some(n) => format!("Did you mean {n}?"),
            None => "Fine if it is an add-on ped you have installed.".into(),
        };
        out.push(say("lspdfr.model", f, at, format!("The ped {} is not in the base game.", show(name.trim())), effect, hint).of(name).at_level(Severity::Info));
    }
}

/// Weapon that looks like a weapon name but is not one of the game's.
fn unknown_weapon(name: &str) -> Option<String> {
    let w = name.trim().to_uppercase();
    (w.starts_with("WEAPON_") && !game::WEAPONS.contains(w.as_str())).then(|| match game::closest(&w, game::WEAPONS.iter().copied()) {
        Some(k) => format!("Did you mean {k}?"),
        None => "Fine if it is an add-on weapon you have installed. Otherwise correct the name.".into(),
    })
}

/// First thing a strict .NET reader stops at. Text after the main element is not looked at.
fn dotnet_fault(d: &Doc) -> Option<(u32, String)> {
    broken(d, Class::Tree).or_else(|| d.problems.iter().find(|p| p.kind.class() == Class::Loose && !matches!(p.kind, ProblemKind::AfterRoot(_))).map(|p| (p.at, describe(d, p))))
}

// ---------------------------------------------------------------- DLS

/// How DLS 2 reads a value.
#[derive(Clone, Copy)]
enum Ty {
    Bool,
    Int,
    Byte,
    Uint,
    Float,
}

impl Ty {
    /// .NET's XML number rules: `true false 1 0`, no `f` suffix, decimal point.
    fn fits(self, v: &str) -> bool {
        let v = v.trim();
        match self {
            Ty::Bool => matches!(v, "true" | "false" | "1" | "0"),
            Ty::Int => v.parse::<i32>().is_ok(),
            Ty::Byte => v.parse::<u8>().is_ok(),
            Ty::Uint => v.parse::<u32>().is_ok(),
            Ty::Float => v.parse::<f32>().is_ok() || matches!(v, "INF" | "-INF" | "NaN"),
        }
    }
    fn words(self) -> &'static str {
        match self {
            Ty::Bool => "true or false in small letters",
            Ty::Int => "a whole number",
            Ty::Byte => "a whole number from 0 to 255",
            Ty::Uint => "a whole number from 0 up",
            Ty::Float => "a number with a decimal point",
        }
    }
}

/// (element, attribute, type) of a DLS 2 file.
const DLS2_ATTRS: &[(&str, &str, Ty)] = &[
    ("Mode", "apply_default_siren_settings", Ty::Bool),
    ("Yield", "enabled", Ty::Bool),
    ("Extra", "id", Ty::Int),
    ("Extra", "enabled", Ty::Bool),
    ("Kit", "index", Ty::Int),
    ("Paint", "slot", Ty::Int),
    ("Paint", "color", Ty::Int),
    ("Animation", "blend", Ty::Float),
    ("Animation", "speed", Ty::Float),
    ("Animation", "start_at", Ty::Float),
    ("Animation", "loop", Ty::Bool),
    ("Animation", "stay_in_last_frame", Ty::Bool),
    ("Animation", "flags", Ty::Int),
    ("ControlGroup", "exclusive", Ty::Bool),
    ("AudioControlGroup", "exclusive", Ty::Bool),
];

/// `value=` types inside `<SirenSettings>`.
const DLS2_VALUES: &[(&str, Ty)] = &[
    ("timeMultiplier", Ty::Float),
    ("lightFalloffMax", Ty::Float),
    ("lightFalloffExponent", Ty::Float),
    ("lightInnerConeAngle", Ty::Float),
    ("lightOuterConeAngle", Ty::Float),
    ("lightOffset", Ty::Float),
    ("sequencerBpm", Ty::Uint),
    ("leftHeadLightMultiples", Ty::Byte),
    ("rightHeadLightMultiples", Ty::Byte),
    ("leftTailLightMultiples", Ty::Byte),
    ("rightTailLightMultiples", Ty::Byte),
    ("useRealLights", Ty::Bool),
    ("delta", Ty::Float),
    ("start", Ty::Float),
    ("speed", Ty::Float),
    ("sequencer", Ty::Uint),
    ("multiples", Ty::Byte),
    ("direction", Ty::Bool),
    ("syncToBpm", Ty::Bool),
    ("intensity", Ty::Float),
    ("size", Ty::Float),
    ("pull", Ty::Float),
    ("faceCamera", Ty::Bool),
    ("lightGroup", Ty::Byte),
    ("rotate", Ty::Bool),
    ("scale", Ty::Bool),
    ("scaleFactor", Ty::Byte),
    ("flash", Ty::Bool),
    ("light", Ty::Bool),
    ("spotLight", Ty::Bool),
    ("castShadows", Ty::Bool),
];

/// Siren numbers of an `id=` list; `Err` = the part that is no number.
fn siren_ids(v: &str) -> Result<(), String> {
    v.split(',').find(|p| p.trim().parse::<i32>().is_err()).map_or(Ok(()), |p| Err(p.trim().to_string()))
}

const SKIPPED: &str = "DLS skips this file (it says so in the log): the car has no DLS lights and sirens. The game keeps running.";

fn dls(c: &Ctx, out: &mut Vec<Out>) {
    let mut names = Names::new(c);
    let (one, two) = (c.of_kind(FileKind::Dls1), c.of_kind(FileKind::Dls2));
    let dirs2: HashSet<&str> = two.iter().map(|f| dir(&c.files[*f].path)).collect();
    for f in one {
        let l = &c.files[f];
        let d = c.doc(f);
        if let Some((at, m)) = dotnet_fault(d) {
            out.push(say("dls.file", f, at, m, SKIPPED, "Repair this line."));
        }
        if dirs2.contains(dir(&l.path)) {
            out.push(say("dls.version", f, WHOLE, "This is a DLS 1 file, but DLS 2 files are in the same folder.", "DLS 2 skips it: the car has no DLS lights and sirens.", "Make a DLS 2 file for this car, or go back to DLS 1 for all of them."));
        } else {
            out.push(say("dls.version", f, WHOLE, "This is a DLS 1 file.", "It works with DLS 1 only. DLS 2 skips it.", "Nothing to do if you use DLS 1.").at_level(Severity::Info));
        }
        names.car(out, "dls.links", f, WHOLE, l.stem(), "DLS 1 finds the car by the file name, so this file is not used.", Severity::Warning);
        // traffic advisor group = a file in the folder "Traffic Advisory"
        let folder = format!("{}/traffic advisory/", dir(&l.path).to_lowercase());
        let groups: HashSet<String> = c.scan.entries.iter().filter_map(|e| e.path.to_lowercase().strip_prefix(&folder).and_then(|r| r.strip_suffix(".xml")).map(String::from)).collect();
        if let (Some(n), false) = (d.root().and_then(|r| d.child(r, "TrafficAdvisory")).and_then(|t| d.child(t, "TAgroup")), groups.is_empty()) {
            let t = d.text(n);
            if !t.is_empty() && !groups.contains(&t.to_lowercase()) {
                out.push(say("dls.links", f, d.at(n), format!("There is no file {}.xml in the folder Traffic Advisory.", show(&t)), "The traffic advisor of this car does not work.", "Correct TAgroup, or add the file."));
            }
        }
    }
    let mut owner: HashMap<(String, String), usize> = HashMap::new();
    for f in two {
        dls2(c, f, &mut names, &mut owner, out);
    }
}

fn dls2(c: &Ctx, f: usize, names: &mut Names, owner: &mut HashMap<(String, String), usize>, out: &mut Vec<Out>) {
    let d = c.doc(f);
    let Some(root) = d.root() else { return };
    if let Some((at, m)) = dotnet_fault(d) {
        out.push(say("dls.file", f, at, m, SKIPPED, "Repair this line."));
    }
    match d.attr(root, "vehicles") {
        None => out.push(say("dls.file", f, d.at(root), "The main element <Model> has no vehicles=\"...\".", SKIPPED, "Write the car names there: <Model vehicles=\"police,police2\">.")),
        Some(v) => {
            for car in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                names.car(out, "dls.links", f, d.at(root), car, "DLS finds the car by this name, so nothing happens on your car.", Severity::Warning);
                match owner.entry((dir(&c.files[f].path).to_string(), car.to_lowercase())) {
                    std::collections::hash_map::Entry::Occupied(o) if *o.get() != f => out.push(say("dls.links", f, d.at(root), format!("The car {} is also in {}.", show(car), c.files[*o.get()].name()), "DLS uses only one of the two files for it.", "Remove the car from one of them.").of(car)),
                    std::collections::hash_map::Entry::Occupied(_) => {}
                    std::collections::hash_map::Entry::Vacant(v) => {
                        v.insert(f);
                    }
                }
            }
        }
    }
    let mut bad = |n: NodeId, what: &str, v: &str, want: &str| out.push(say("dls.file", f, d.at(n), format!("{what} is \"{}\", but DLS wants {want}.", show(v)), SKIPPED, "Correct the value."));
    let mut in_sirens = u32::MAX;
    for n in d.all() {
        let name = d.name(n);
        if name == "SirenSettings" {
            in_sirens = d.outer_span(n).end;
        }
        let sirens = in_sirens != u32::MAX && d.at(n) < in_sirens;
        for (_, a, ty) in DLS2_ATTRS.iter().filter(|(e, ..)| *e == name) {
            if let Some(v) = d.attr(n, a).filter(|v| !ty.fits(v)) {
                bad(n, &format!("{a}= of <{name}>"), &v, ty.words());
            }
        }
        if name == "Kit" {
            let known = game::words("visibleMod").iter().chain(game::words("statMod")).any(|w| Some(*w) == d.attr(n, "type").as_deref());
            if let Some(v) = d.attr(n, "type").filter(|v| !known && !v.starts_with("VMT_") && v.as_ref() != "NONE") {
                bad(n, "type= of <Kit>", &v, "a mod type such as VMT_ROOF");
            }
        }
        if name == "SpeedDrift" && !Ty::Float.fits(&d.text(n)) {
            bad(n, "<SpeedDrift>", &d.text(n), Ty::Float.words());
        }
        if !sirens {
            if name == "Item" {
                if let Some(v) = d.attr(n, "sequence").filter(|v| v.len() > 32 || !v.bytes().all(|b| matches!(b, b'0' | b'1'))) {
                    bad(n, "sequence=", &v, "at most 32 characters, only 0 and 1");
                }
            }
            continue;
        }
        if let Some((_, ty)) = DLS2_VALUES.iter().find(|(e, _)| *e == name) {
            if let Some(v) = d.attr(n, "value").filter(|v| !ty.fits(v)) {
                bad(n, &format!("<{name}>"), &v, ty.words());
            }
        }
        if name == "color" {
            let hex = |v: &str| u32::from_str_radix(v.trim_start_matches("0x").trim_start_matches("0X"), 16).is_ok();
            if let Some(v) = d.attr(n, "value").filter(|v| !hex(v)) {
                bad(n, "<color>", &v, "a colour such as 0xFFFF0000");
            }
        }
        if name == "Item" {
            if let Some(v) = d.attr(n, "id").filter(|v| v.as_ref() != "all" && siren_ids(v).is_err()) {
                bad(n, "id= of a siren <Item>", &v, "siren numbers with commas, or all");
            }
        }
    }
    links2(d, root, f, out);
}

/// Names inside a DLS 2 file.
fn links2(d: &Doc, root: NodeId, f: usize, out: &mut Vec<Out>) {
    let kids = |n: Option<NodeId>, list: &str| -> Vec<NodeId> { n.and_then(|n| d.child(n, list)).map(|l| d.children(l).collect()).unwrap_or_default() };
    let audio = d.child(root, "Audio");
    for (home, defs, item, groups) in [(Some(root), "Modes", "Mode", "ControlGroups"), (audio, "AudioModes", "AudioMode", "AudioControlGroups")] {
        let have: HashSet<String> = kids(home, defs).iter().filter_map(|n| d.attr(*n, "name")).map(|s| s.into_owned()).collect();
        for sel in kids(home, groups).into_iter().flat_map(|g| kids(Some(g), defs)).filter(|n| d.name(*n) == item) {
            for m in d.text(sel).split(',').map(str::trim).filter(|m| !m.is_empty() && !have.contains(*m)) {
                let hint = game::closest(m, have.iter().map(String::as_str)).map_or("Add the mode, or correct the name. Capital letters count.".into(), |k| format!("Did you mean {k}? Capital letters count."));
                out.push(say("dls.links", f, d.at(sel), format!("The control group names the mode {}, which this file does not define.", show(m)), "This step of the control does nothing.", hint).of(m));
            }
        }
        if item == "Mode" {
            if let Some(n) = d.child(root, "DefaultMode") {
                let t = d.text(n);
                if !t.is_empty() && !have.contains(t.as_ref()) {
                    out.push(say("dls.links", f, d.at(n), format!("DefaultMode names {}, which this file does not define.", show(&t)), "DLS makes a plain default mode instead.", "Use the name of one of the modes."));
                }
            }
        }
    }
    for n in d.all() {
        if d.name(n) == "Item" && d.parent(n).is_some_and(|p| d.name(p) == "Sequences") {
            let v = d.attr(n, "id").unwrap_or_default();
            if let Some(p) = v.split(',').find(|p| !matches!(*p, "leftHeadLight" | "rightHeadLight" | "leftTailLight" | "rightTailLight") && p.trim().parse::<i32>().is_err()) {
                out.push(say("dls.links", f, d.at(n), format!("\"{}\" is no siren number and no head or tail light name.", show(p.trim())), "DLS skips this light.", "Write siren numbers with commas, or leftHeadLight, rightHeadLight, leftTailLight, rightTailLight."));
            }
        }
        // <Extra ID= Enabled=> as in the comment of the template: read as nothing
        for (_, a, _) in DLS2_ATTRS.iter().filter(|(e, ..)| *e == d.name(n)) {
            if d.attr_span(n, a).is_none() {
                if let Some((w, _, _)) = d.attrs(n).find(|(w, ..)| w.eq_ignore_ascii_case(a)) {
                    out.push(say("dls.links", f, d.at(n), format!("<{}> says {w}=, but DLS reads {a}=.", d.name(n)), "DLS ignores the setting.", format!("Write {a}= in small letters.")));
                }
            }
        }
    }
}

// ---------------------------------------------------------------- ELS

const ELS_STOP: &str = "ELS-FiveM stops here: this car and every car after it in vcf.lua get no ELS lights (read from its code, not tried).";

fn els(c: &Ctx, out: &mut Vec<Out>) {
    let mut names = Names::new(c);
    // vcf.lua lists files in the folder vcf/ next to it
    let mut listed: HashMap<String, HashSet<String>> = HashMap::new();
    for f in c.of_kind(FileKind::ElsVcfList) {
        let l = &c.files[f];
        let folder = format!("{}/vcf/", dir(&l.path)).to_lowercase();
        let have: HashSet<String> = c.scan.entries.iter().filter_map(|e| e.path.to_lowercase().strip_prefix(&folder).map(String::from)).collect();
        let v = match assigned(l.lua.as_deref().unwrap_or(""), "vcf_files") {
            Err(e) => {
                out.push(say("els.file", f, e.at, format!("Lua error: {}.", e.what), "ELS-FiveM does not start: no car has ELS lights.", "Repair this line."));
                continue;
            }
            Ok(None) => {
                out.push(say("els.file", f, WHOLE, "There is no list called vcf_files.", "ELS-FiveM does not start: no car has ELS lights.", "Write vcf_files = { \"POLICE.xml\" } with your files."));
                continue;
            }
            Ok(Some(v)) => v,
        };
        let mut set = HashSet::new();
        for e in v.list() {
            let Some(name) = e.val.str() else { continue };
            if !name.ends_with(".xml") {
                out.push(say("els.name", f, e.at, format!("The entry \"{}\" does not end in .xml.", show(name)), "ELS-FiveM skips it.", "Write the full file name with .xml."));
            } else if !have.is_empty() && !have.contains(&name.to_lowercase()) {
                out.push(say("els.name", f, e.at, format!("There is no file vcf/{}.", show(name)), "ELS-FiveM skips it without a message.", "Add the file, or delete the line."));
            }
            set.insert(name.to_lowercase());
        }
        if !v.is_dynamic() {
            listed.insert(folder, set);
        }
    }
    for f in c.of_kind(FileKind::ElsVcf) {
        let l = &c.files[f];
        let d = c.doc(f);
        let fivem = c.pack_of(f).platform != Platform::Sp;
        if let Some((at, m)) = broken(d, Class::Tree) {
            if fivem {
                out.push(say("els.file", f, at, m, ELS_STOP, "Repair the tag at this line."));
            } else {
                out.push(say("file.tree_loose", f, at, m, "ELS most likely cannot read the file (its code is closed, so this is not verified).", "Repair the tag at this line."));
            }
        }
        names.car(out, "els.name", f, WHOLE, l.stem(), "ELS finds the car by the file name, so this file is not used.", Severity::Warning);
        if let Some(set) = listed.get(&format!("{}/", dir(&l.path)).to_lowercase()) {
            if !set.contains(&l.name().to_lowercase()) {
                out.push(say("els.name", f, WHOLE, "vcf.lua does not list this file.", "ELS-FiveM does not load it: the car has no ELS lights.", format!("Add \"{}\" to vcf_files in vcf.lua.", l.name())));
            }
        }
        let Some(root) = d.root() else { continue };
        for part in d.children(root) {
            let name = d.name(part);
            if name == "EOVERRIDE" {
                for x in d.children(part) {
                    extra(d, f, x, fivem, out);
                }
            }
            if fivem && matches!(name, "WRNL" | "PRML" | "SECL") {
                let must: &[&str] = if name == "PRML" { &["LightingFormat", "ExtrasActiveAtLstg2"] } else { &["LightingFormat"] };
                for a in must.iter().filter(|a| d.attr_span(part, a).is_none()) {
                    out.push(say("els.file", f, d.at(part), format!("<{name}> has no {a}=\"...\"."), ELS_STOP, format!("Add {a}= to <{name}>, as in the file that came with ELS.")));
                }
            }
        }
    }
}

fn extra(d: &Doc, f: usize, x: NodeId, fivem: bool, out: &mut Vec<Out>) {
    let name = d.name(x);
    let Some(no) = name.get(..5).filter(|p| p.eq_ignore_ascii_case("extra")).map(|_| &name[5..]) else { return };
    let good = no.len() == 2 && no.parse::<u32>().is_ok_and(|n| (1..=12).contains(&n));
    if !good {
        out.push(say("els.file", f, d.at(x), format!("<{}> is no extra ELS knows.", show(name)), "ELS ignores the line.", "Write two digits: Extra01 to Extra12.").at_level(Severity::Warning));
    }
    if d.attr(x, "AllowEnvLight").as_deref() != Some("true") || !fivem {
        return;
    }
    match d.attr(x, "Color") {
        None => out.push(say("els.file", f, d.at(x), format!("<{name}> lights up its surroundings (AllowEnvLight) but has no Color."), ELS_STOP, "Add Color=\"RED\", BLUE, GREEN, AMBER or WHITE, or set AllowEnvLight=\"false\".")),
        Some(v) if !["RED", "BLUE", "GREEN", "AMBER", "WHITE"].iter().any(|k| v.eq_ignore_ascii_case(k)) => {
            out.push(say("els.file", f, d.at(x), format!("<{name}> has the colour \"{}\", which ELS does not know.", show(&v)), "The light on the surroundings has the wrong colour or none.", "Use RED, BLUE, GREEN, AMBER or WHITE.").at_level(Severity::Warning))
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- LSPDFR

/// Names LSPDFR 0.4.9 brings along; a mod's own files may use them without defining them.
const AGENCIES: &[&str] = &["lspd", "lssd", "sahp", "nysp", "lspd_swat", "lssd_swat", "noose", "lspd_asu", "noose_asu", "lsfd", "lsfd_fire", "fib", "iaa", "doa", "saspa", "sapr"];
/// `fire` is used by LSPDFR's own agency.xml but defined nowhere: not worth a finding.
const INVENTORIES: &[&str] = &["patrol", "patrol_stun", "biker", "default", "swat", "fire"];
/// `HIGHWAY` is used by the stock backup.xml without being in regions.xml.
const REGIONS: &[&str] = &["lossantoscity", "lossantoscounty", "blainecounty", "northyankton", "mountchiliad", "cayoperico", "highway"];
const AGENCY_FLAGS: &[&str] = &["RespondsAsBackup", "SpawnsAmbiently", "RespondsAsTransport", "SWAT"];

fn lspdfr(c: &Ctx, out: &mut Vec<Out>) {
    let own = |stock: &[&str], kind: FileKind, item: &str, key: &str| {
        let mut s: HashSet<String> = stock.iter().map(|s| s.to_string()).collect();
        for f in c.of_kind(kind) {
            let d = c.doc(f);
            s.extend(d.all().filter(|n| d.name(*n) == item).filter_map(|n| d.child_text(n, key)).map(|t| t.to_lowercase()));
        }
        s
    };
    let agencies = own(AGENCIES, FileKind::LspdfrAgency, "Agency", "ScriptName");
    let inventories = own(INVENTORIES, FileKind::LspdfrInventory, "Inventory", "ScriptName");
    let regions = own(REGIONS, FileKind::LspdfrRegions, "Region", "Name");
    // outfits are only judged when the stock list is part of the scan
    let stock_outfits = c.of_kind(FileKind::LspdfrOutfits).iter().any(|f| c.files[*f].name().eq_ignore_ascii_case("outfits.xml"));
    let mut outfits: HashMap<String, HashSet<String>> = HashMap::new();
    for f in c.of_kind(FileKind::LspdfrOutfits) {
        let d = c.doc(f);
        for n in d.all().filter(|n| d.name(*n) == "Outfit") {
            let v = outfits.entry(d.child_text(n, "ScriptName").unwrap_or_default().to_lowercase()).or_default();
            if let Some(l) = d.child(n, "Variations") {
                v.extend(d.children(l).filter_map(|x| d.child_text(x, "ScriptName")).map(|t| t.to_lowercase()));
            }
        }
    }
    let mut names = Names::new(c);
    let mut custom: HashMap<String, usize> = HashMap::new();
    for f in 0..c.files.len() {
        let k = c.files[f].kind;
        if !k.is_lspdfr() {
            continue;
        }
        let d = c.doc(f);
        let mut linked = Vec::new();
        let mut link = |n: NodeId, what: &str, v: &str, have: &HashSet<String>, effect: &str| {
            let t = v.trim().to_lowercase();
            if !t.is_empty() && !have.contains(&t) {
                let hint = game::closest(&t, have.iter().map(String::as_str)).map_or("Add it, or correct the name.".into(), |k| format!("Did you mean {k}?"));
                linked.push(say("lspdfr.links", f, d.at(n), format!("The {what} {} is not defined.", show(v.trim())), effect, hint).of(v));
            }
        };
        const NO_AGENCY: &str = "LSPDFR finds no agency for this entry, so it does nothing.";
        for n in d.all() {
            let up = d.parent(n).map_or("", |p| d.name(p));
            let t = d.text(n);
            match (k, d.name(n)) {
                (FileKind::LspdfrAgency, "Inventory") => link(n, "inventory", &t, &inventories, "The officers get other weapons than planned, or none."),
                (FileKind::LspdfrAgency, "Parent") => link(n, "agency", &t, &agencies, "Nothing is taken over from the parent agency."),
                (FileKind::LspdfrAgency, "Ped") => {
                    if let Some(v) = d.attr(n, "inventory") {
                        link(n, "inventory", &v, &inventories, "The officer gets other weapons than planned, or none.");
                    }
                }
                (FileKind::LspdfrBackup | FileKind::LspdfrDuty | FileKind::LspdfrPresets | FileKind::LspdfrStations, "Agency") => link(n, "agency", &t, &agencies, NO_AGENCY),
                (FileKind::LspdfrDuty, "Description") => {
                    if let Some(v) = d.attr(n, "agencyRef") {
                        link(n, "agency", &v, &agencies, NO_AGENCY);
                    }
                }
                _ => {}
            }
            if k == FileKind::LspdfrBackup && d.children(n).any(|x| d.name(x) == "Agency") {
                link(n, "region", d.name(n), &regions, "Nobody answers a backup call from there.");
            }
            let outfit = match (k, d.name(n)) {
                (FileKind::LspdfrAgency, "Ped") => d.attr(n, "outfit"),
                (FileKind::LspdfrPresets, "Outfit") => Some(t.clone()),
                _ => None,
            };
            if let Some(o) = outfit.filter(|o| stock_outfits && !o.trim().is_empty()) {
                let lower = o.trim().to_lowercase();
                let (name, var) = lower.split_once('.').map_or((lower.as_str(), None), |(a, b)| (a, Some(b)));
                if !outfits.get(name).is_some_and(|v| var.is_none_or(|x| v.contains(x))) {
                    out.push(say("lspdfr.links", f, d.at(n), format!("The outfit {} is not defined.", show(&o)), "The officer wears something else than planned.", "Add it to outfits.xml, or correct the name.").of(&o));
                }
            }
            match (k, d.name(n)) {
                (FileKind::LspdfrAgency, "Vehicle") | (FileKind::LspdfrDuty, "Description") => names.car(out, "lspdfr.model", f, d.at(n), &t, "LSPDFR logs \"Invalid vehicle model\". Users report that LSPDFR crashes when it tries to use the car.", Severity::Error),
                (FileKind::LspdfrAgency, "Ped") | (FileKind::LspdfrPresets, "Model") => names.ped(out, f, d.at(n), &t, "If it is not installed, LSPDFR logs an invalid ped model and is reported to crash when it uses it."),
                (FileKind::LspdfrAgency, "Flag") if !t.is_empty() && !AGENCY_FLAGS.contains(&t.as_ref()) => {
                    let hint = game::closest(&t, AGENCY_FLAGS.iter().copied()).map_or(format!("Known are {}.", AGENCY_FLAGS.join(", ")), |k| format!("Did you mean {k}?"));
                    out.push(say("lspdfr.links", f, d.at(n), format!("{} is not a flag LSPDFR's own files use.", show(&t)), "It most likely does nothing.", hint));
                }
                (FileKind::LspdfrInventory, "Weapon" | "StunWeapon" | "Model") => {
                    if let Some(h) = unknown_weapon(&t) {
                        out.push(say("lspdfr.links", f, d.at(n), format!("The weapon {} is not in the base game.", show(&t)), "The officer does not get this weapon.", h));
                    }
                }
                (FileKind::LspdfrAgency, "Agency") if up == "Agencies" && c.files[f].path.to_lowercase().contains("/custom/") => {
                    let s = d.child_text(n, "ScriptName").unwrap_or_default().to_lowercase();
                    if s.is_empty() {
                        continue;
                    }
                    let first = *custom.entry(s.clone()).or_insert(f);
                    if first != f {
                        out.push(say("lspdfr.links", f, d.at(n), format!("The agency {} is also changed by {}.", show(&s), c.files[first].name()), "Which of the two LSPDFR uses is not known; the cars of the other are missing.", "Merge the two files.").of(&s));
                    }
                }
                _ => {}
            }
        }
        out.append(&mut linked);
    }
}

// ---------------------------------------------------------------- Ultimate Backup, Policing Redefined

/// The same thing under the two plugins' names: (Ultimate Backup, Policing Redefined).
const UB_PR_ELEMENTS: &[(&str, &str)] = &[
    ("VehicleSet", "VehicleDivision"),
    ("FemaleLocalPatrol", "LocalFemalePatrol"),
    ("FemaleStatePatrol", "StateFemalePatrol"),
    ("K9LocalPatrol", "LocalK9Patrol"),
    ("K9StatePatrol", "StateK9Patrol"),
    ("FireTruck", "FireDepartment"),
];
const UB_PR_ATTRS: &[(&str, &str, &str)] = &[("SpecialUnit", "code2", "code_2"), ("SpecialUnit", "code3", "code_3"), ("CustomRegion", "label", "name")];

fn backup_plugins(c: &Ctx, out: &mut Vec<Out>) {
    let mut names = Names::new(c);
    for f in 0..c.files.len() {
        let (d, ub) = match c.files[f].kind {
            FileKind::UltimateBackup => (c.doc(f), true),
            FileKind::PolicingRedefined => (c.doc(f), false),
            FileKind::PrLoadouts => {
                loadouts(c.doc(f), f, out);
                continue;
            }
            _ => continue,
        };
        if ub {
            const STOP: &str = "Ultimate Backup stops working when you go on duty.";
            if let Some((at, m)) = broken(d, Class::Tree) {
                out.push(say("ub.file", f, at, m, STOP, "Repair the tag at this line."));
            } else if let Some((at, m)) = dotnet_fault(d) {
                out.push(say("ub.file", f, at, m, "A strict reader refuses this. Ultimate Backup most likely does too (not verified).", "Tidy up this line.").at_level(Severity::Warning));
            }
        }
        let plugin = if ub { "Ultimate Backup" } else { "Policing Redefined" };
        // zones per parent of the custom regions
        let mut zones: HashMap<(Option<NodeId>, String), u32> = HashMap::new();
        for n in d.all() {
            let name = d.name(n);
            let t = d.text(n);
            match name {
                "Vehicle" => names.car(out, "lspdfr.model", f, d.at(n), &t, "The unit with this car never arrives.", Severity::Warning),
                "Ped" => names.ped(out, f, d.at(n), &t, "If it is not installed, the unit never arrives."),
                "HandGun" | "LongGun" | "NonLethal" => {
                    if t.is_empty() && !ub {
                        out.push(say("pr.weapon", f, d.at(n), format!("<{name}> is empty."), "The game crashes when Policing Redefined arms this unit (its own FAQ says so).", "Write a weapon name, or delete the line."));
                    } else if let Some(h) = unknown_weapon(&t) {
                        let m = format!("The weapon {} is not in the base game.", show(&t));
                        out.push(if ub {
                            say("lspdfr.links", f, d.at(n), m, "The officers do not get this weapon.", h)
                        } else {
                            say("pr.weapon", f, d.at(n), m, "The game crashes when Policing Redefined uses a weapon that does not exist (its own FAQ says so).", h).at_level(Severity::Warning)
                        });
                    }
                }
                "Zone" if ub => {
                    let region = d.parent(n).and_then(|z| d.parent(z));
                    let key = (region.and_then(|r| d.parent(r)), t.to_uppercase());
                    if t.is_empty() {
                        continue;
                    }
                    if let Some(line) = zones.get(&key) {
                        out.push(say("ub.file", f, d.at(n), format!("The zone {} is used twice for the same kind of unit (first in line {line}).", show(&t)), "Ultimate Backup crashes (reported by users).", "Keep the zone in one region only.").of(&t));
                    } else {
                        zones.insert(key, d.pos(d.at(n)).0);
                    }
                }
                _ => {}
            }
            for (u, p) in UB_PR_ELEMENTS {
                let (mine, other) = if ub { (u, p) } else { (p, u) };
                if name == *other {
                    out.push(say("backup.attr", f, d.at(n), format!("<{name}> belongs to the other backup plugin."), &format!("{plugin} ignores this block."), format!("{plugin} calls it <{mine}>.")));
                }
            }
            for (_, u, p) in UB_PR_ATTRS.iter().filter(|(e, ..)| *e == name) {
                let (mine, other) = if ub { (u, p) } else { (p, u) };
                if d.attr_span(n, other).is_some() && d.attr_span(n, mine).is_none() {
                    out.push(say("backup.attr", f, d.at(n), format!("{other}= belongs to the other backup plugin."), &format!("{plugin} ignores it."), format!("{plugin} calls it {mine}=.")));
                }
            }
        }
    }
}

fn loadouts(d: &Doc, f: usize, out: &mut Vec<Out>) {
    for n in d.all().filter(|n| d.name(*n) == "LoadoutWeapon") {
        let w = d.attr(n, "WeaponHash").unwrap_or_default();
        if w.trim().is_empty() {
            out.push(say("pr.weapon", f, d.at(n), "This weapon has no name (WeaponHash).", "The game crashes when Policing Redefined hands it out (its own FAQ says so).", "Write a weapon name, or delete the entry."));
        } else if let Some(h) = unknown_weapon(&w) {
            out.push(say("pr.weapon", f, d.at(n), format!("The weapon {} is not in the base game.", show(&w)), "The game crashes when Policing Redefined uses a weapon that does not exist (its own FAQ says so).", h).at_level(Severity::Warning));
        }
    }
}

// ---------------------------------------------------------------- Luxart Vehicle Control

/// The name LVC looks a car up by: gameName, cut to 11 characters like the game does.
fn lvc_name(s: &str) -> String {
    s.trim().chars().take(11).collect::<String>().to_uppercase().replace('_', " ")
}

fn lvc(c: &Ctx, out: &mut Vec<Out>) {
    for f in c.of_kind(FileKind::Lvc) {
        let v = match assigned(c.files[f].lua.as_deref().unwrap_or(""), "SIREN_ASSIGNMENTS") {
            Err(e) => {
                out.push(say("lvc.key", f, e.at, format!("Lua error: {}.", e.what), "Luxart Vehicle Control does not start: no car has its sirens.", "Repair this line.").at_level(Severity::Error));
                continue;
            }
            Ok(Some(v @ Val::Table(_))) => v,
            Ok(_) => continue,
        };
        let Val::Table(rows) = &v else { continue };
        if v.get("DEFAULT").is_none() && !v.is_dynamic() {
            out.push(say("lvc.key", f, WHOLE, "SIREN_ASSIGNMENTS has no entry 'DEFAULT'.", "Cars without an entry of their own have no siren tones.", "Add ['DEFAULT'] = { 1, 2, 3, 4 }."));
        }
        for r in rows {
            let Some(key) = r.key.as_deref().filter(|k| !k.is_empty()) else { continue };
            let n = r.val.list().len();
            if matches!(r.val, Val::Table(_)) && n < 3 {
                out.push(say("lvc.key", f, r.at, format!("{} has {}; LVC wants at least 3.", show(key), super::plural(n, "tone", "tones")), "LVC shows the error \"too few tones\" for this car.", "List the horn and at least two siren tones.").of(key));
            }
            // the cars of the scan that this entry is for
            for car in &c.ix.cars {
                let d = c.doc(car.at.file);
                let name = d.child_text(car.at.node, "gameName").unwrap_or_default();
                let class = d.child_text(car.at.node, "vehicleClass").unwrap_or_default();
                if !name.is_empty() && !class.is_empty() && lvc_name(&name) == lvc_name(key) && class != "VC_EMERGENCY" {
                    out.push(say("lvc.key", f, r.at, format!("The car {} is of the class {}, not VC_EMERGENCY.", car.model, show(&class)), "LVC ignores the car: no sirens.", "Set vehicleClass to VC_EMERGENCY in its vehicles.meta.").of(&car.model));
                }
            }
        }
    }
}

// ---------------------------------------------------------------- ULC

const REFUSED: &str = "ULC refuses this config: the car has no ULC buttons and patterns.";

fn ulc(c: &Ctx, out: &mut Vec<Out>) {
    let mut names = Names::new(c);
    for f in c.of_kind(FileKind::Ulc) {
        let l = &c.files[f];
        if l.name().to_lowercase().ends_with(".txt") {
            out.push(say("ulc.config", f, WHOLE, "The file is called ulc.lua.txt.", "ULC does not load it.", "Rename it to ulc.lua. Windows hides the .txt unless you show file endings."));
            continue;
        }
        let configs = match returned(l.lua.as_deref().unwrap_or("")) {
            Err(e) => {
                out.push(say("ulc.config", f, e.at, format!("Lua error: {}.", e.what), REFUSED, "Look for a missing comma, bracket or quote here."));
                continue;
            }
            Ok(None) => {
                out.push(say("ulc.config", f, WHOLE, "The file does not return a config (there is no return { ... }).", REFUSED, "Start from the example that comes with ULC."));
                continue;
            }
            Ok(Some(v)) => v,
        };
        for v in &configs {
            config(f, v, &mut names, out);
            if v.val.is_dynamic() {
                out.push(say("ulc.config", f, v.at, "Parts of this config are worked out by Lua code, so they were not checked.", "Unknown.", "Nothing has to be done.").at_level(Severity::Info));
            }
        }
    }
}

/// Numbers in a list such as `sbExtras = { 1, 2 }`.
fn numbers(v: Option<&Val>) -> Vec<(i64, u32)> {
    v.map(|v| v.list().iter().filter_map(|f| f.val.num().map(|n| (n as i64, f.at))).collect()).unwrap_or_default()
}

fn config(f: usize, cfg: &Field, names: &mut Names, out: &mut Vec<Out>) {
    let v = &cfg.val;
    if !matches!(v, Val::Table(_)) {
        return;
    }
    let has = |k: &str| v.get(k).is_some_and(Val::truthy);
    let mut refuse = |at: u32, m: String, h: &str| out.push(say("ulc.config", f, at, m, REFUSED, h));
    match (v.field("name"), v.field("names")) {
        (Some(n), _) if n.val.truthy() => {
            if !matches!(n.val, Val::Str(_) | Val::Dynamic) {
                refuse(n.at, "name is not a text.".into(), "Write names = { \"yourcar\" }.");
            }
        }
        (_, Some(n)) if n.val.truthy() => {
            if !matches!(n.val, Val::Table(_) | Val::Dynamic) {
                refuse(n.at, "names is not a list.".into(), "Write names = { \"yourcar\" }, with the brackets.");
            }
        }
        _ => refuse(cfg.at, "The config names no car.".into(), "Add names = { \"yourcar\" }."),
    }
    let missing: Vec<&str> = ["parkConfig", "brakeConfig", "buttons", "hornConfig"].into_iter().filter(|k| !has(k)).collect();
    if !missing.is_empty() {
        refuse(cfg.at, format!("Missing: {}.", missing.join(", ")), "Copy these parts from the example that comes with ULC; they can stay empty.");
    }
    // extras ULC switches itself
    let mut managed: HashSet<i64> = HashSet::new();
    let buttons = v.get("buttons").map(Val::list).unwrap_or_default();
    for b in &buttons {
        managed.extend(b.val.get("extra").and_then(Val::num).map(|n| n as i64));
        for k in ["linkedExtras", "oppositeExtras", "offExtras"] {
            managed.extend(numbers(b.val.get(k)).iter().map(|n| n.0));
        }
    }
    for (part, keys) in [("steadyBurnConfig", &["sbExtras"][..]), ("parkConfig", &["pExtras", "dExtras"]), ("hornConfig", &["hornExtras", "disableExtras"]), ("brakeConfig", &["brakeExtras", "disableExtras"]), ("reverseConfig", &["reverseExtras", "disableExtras"])] {
        for k in keys {
            managed.extend(numbers(v.get(part).and_then(|p| p.get(k))).iter().map(|n| n.0));
        }
    }
    for part in ["signalConfig", "doorConfig", "luxartVehicleControlConfig"] {
        if let Some(Val::Table(sections)) = v.get(part) {
            for s in sections {
                managed.extend(["enable", "disable"].iter().flat_map(|k| numbers(s.val.get(k))).map(|n| n.0));
            }
        }
    }
    let (mut keys, mut extras) = (HashSet::new(), HashSet::new());
    let mut twice = Vec::new();
    for (i, b) in buttons.iter().enumerate() {
        if !matches!(b.val, Val::Table(_)) {
            continue;
        }
        let no = i + 1;
        match b.val.get("key") {
            Some(Val::Num(k)) if (1.0..=9.0).contains(k) => {
                if !keys.insert(*k as i64) {
                    twice.push((b.at, format!("Button {no} uses the key {k}, which another button has too.")));
                }
            }
            Some(Val::Dynamic) => {}
            Some(Val::Num(k)) => refuse(b.at, format!("Button {no} has the key {k}."), "Keys go from 1 to 9 (number pad)."),
            _ => refuse(b.at, format!("Button {no} has no key number."), "Add key = 1 (up to 9)."),
        }
        if b.val.get("label").and_then(Val::str) == Some("") {
            refuse(b.at, format!("Button {no} has an empty label."), "Write a short text such as TKD.");
        }
        if let Some(x) = b.val.get("extra").and_then(Val::num) {
            if !extras.insert(x as i64) {
                twice.push((b.at, format!("Button {no} switches extra {x}, which another button switches too.")));
            }
        }
        if let Some(r) = b.val.field("requiredExtras").filter(|r| r.val != Val::Nil) {
            if !matches!(r.val, Val::Table(_) | Val::Dynamic) {
                refuse(r.at, format!("requiredExtras of button {no} is not a list."), "Write requiredExtras = { 1, 2 }.");
            }
            for x in r.val.list() {
                match &x.val {
                    Val::Dynamic => {}
                    Val::Num(n) if *n >= 0.0 && n.fract() == 0.0 => {
                        if managed.contains(&(*n as i64)) {
                            refuse(x.at, format!("Button {no} requires extra {n}, but ULC switches that extra itself."), "Take it out of requiredExtras.");
                        }
                    }
                    _ => refuse(x.at, format!("requiredExtras of button {no} holds something that is no extra number."), "Write whole numbers only."),
                }
            }
        }
    }
    if !has("steadyBurnConfig") {
        out.push(say("ulc.config", f, cfg.at, "Missing: steadyBurnConfig.", "ULC stops with a script error, so configs after this one are not loaded either (read from its code, not tried).", "Copy this part from the example that comes with ULC; it can stay empty."));
    }
    let mut warn = |at: u32, m: String, e: &str, h: &str| out.push(say("ulc.config", f, at, m, e, h).at_level(Severity::Warning));
    // ULC has a test for these, but its list of used keys is never filled (server/s_main.lua)
    for (at, m) in twice {
        warn(at, m, "One key press switches both, or the two work against each other.", "Give every button its own key and extra.");
    }
    if let Some(n) = v.field("name").filter(|n| matches!(n.val, Val::Str(_))) {
        warn(n.at, "name = is the old way to name the car.".into(), "It still loads, with a message.", "Write names = { \"yourcar\" }.");
    }
    for b in &buttons {
        if let Some(col) = b.val.get("color").and_then(Val::str).filter(|c| !matches!(*c, "blue" | "green" | "amber" | "red")) {
            warn(b.at, format!("ULC does not know the colour \"{}\".", show(col)), "The button has no proper colour.", "Use blue, green, amber or red.");
        }
    }
    for (part, on, lists) in [("steadyBurnConfig", &["forceOn", "useTime"][..], &["sbExtras"][..]), ("parkConfig", &["usePark"], &["pExtras", "dExtras"]), ("brakeConfig", &["useBrakes"], &["brakeExtras"]), ("hornConfig", &["useHorn"], &["hornExtras"]), ("stages", &["useStages"], &["stageKeys"])] {
        let Some(p) = v.field(part) else { continue };
        let is_on = on.iter().any(|k| p.val.get(k) == Some(&Val::Bool(true)));
        let empty = lists.iter().all(|k| matches!(p.val.get(k), Some(Val::Table(l)) if l.is_empty()));
        if is_on && empty {
            warn(p.at, format!("{part} is switched on, but {} is empty.", lists.join(" and ")), "This feature does nothing.", "Fill the list, or switch it off.");
        }
    }
    for (k, at) in numbers(v.get("stages").and_then(|s| s.get("stageKeys"))) {
        if !keys.contains(&k) && !v.get("buttons").is_some_and(Val::is_dynamic) {
            warn(at, format!("stageKeys names the key {k}, but no button has it."), "This stage does nothing.", "Use the key of one of the buttons.");
        }
    }
    let list = v.field("names").map(|n| n.val.list()).unwrap_or_default();
    let old = v.field("name").into_iter();
    for n in list.into_iter().chain(old) {
        if let Some(s) = n.val.str() {
            names.car(out, "ulc.config", f, n.at, s, "ULC finds the car by this name, so nothing happens on your car.", Severity::Warning);
        }
    }
}
