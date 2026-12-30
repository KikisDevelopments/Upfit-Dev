//! Runs the checks: read the files (in parallel), index what they define, then one module per
//! level. A check never opens a file; it sees [`Ctx`] only.

mod addons;
mod files;
mod links;
mod packs;
mod room;
mod values;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

use upfit_meta::siren_limit::RESERVED_SIREN_IDS;

use crate::control::{Control, Stage};
use crate::fix::Action;
use crate::game;
use crate::kinds::{detect, lua_kind};
use crate::reader::{parse, Doc, NodeId, MAX_BYTES};
use crate::text::{decode, looks_binary, Text};
use crate::{Body, Counts, FileInfo, FileKind, Finding, NotRead, Options, Pack, PackKind, Platform, Report, Scan, Severity, SirenLimit, PROMISE};

pub(crate) struct Loaded {
    pub path: String,
    pub pack: usize,
    pub kind: FileKind,
    /// XML content.
    pub doc: Option<Doc>,
    /// Lua content.
    pub lua: Option<String>,
    /// Encoding (its `text` has been moved out).
    pub enc: Text,
    pub entry: usize,
}

impl Loaded {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
    pub fn stem(&self) -> &str {
        let n = self.name();
        n.rsplit_once('.').map(|(s, _)| s).unwrap_or(n)
    }
}

/// Where something is defined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct At {
    pub file: usize,
    pub node: NodeId,
}

pub(crate) struct Car {
    pub at: At,
    pub model: String,
}

/// A kit, siren setting or light setting.
pub(crate) struct Setting {
    pub at: At,
    pub id: Option<u32>,
    pub name: String,
    /// Content without the id: equal = the same setting shipped twice.
    pub sig: u64,
}

pub(crate) struct Variation {
    pub at: At,
    pub model: String,
    pub siren: Option<u32>,
    pub light: Option<u32>,
}

/// What the scanned files define.
#[derive(Default)]
pub(crate) struct Index {
    pub cars: Vec<Car>,
    pub models: HashMap<String, Vec<At>>,
    pub handling: HashMap<String, Vec<At>>,
    pub layouts: HashSet<String>,
    pub kits: Vec<Setting>,
    pub kit_hashes: HashSet<u32>,
    pub sirens: Vec<Setting>,
    pub lights: Vec<Setting>,
    pub variations: Vec<Variation>,
    pub varied: HashSet<String>,
    /// Model / texture file names (no extension, lower case).
    pub yft: HashSet<String>,
    pub ytd: HashSet<String>,
    pub kinds: HashSet<FileKind>,
}

pub(crate) struct Ctx<'a> {
    pub scan: &'a Scan,
    pub packs: Vec<Pack>,
    /// Pack of every scan entry.
    pub entry_pack: Vec<usize>,
    pub files: Vec<Loaded>,
    pub ix: Index,
    pub out: Vec<Finding>,
    pub notes: BTreeSet<String>,
    /// Something that may hold definitions was not read (.rpf, .ymt, broken folders).
    pub incomplete: bool,
    /// [`Options::siren_limit`].
    pub siren_limit: Option<SirenLimit>,
    enabled: HashSet<&'static str>,
}

/// Start of the file.
pub(crate) const WHOLE: u32 = u32::MAX;

impl Ctx<'_> {
    pub fn on(&self, check: &str) -> bool {
        self.enabled.contains(check)
    }
    pub fn doc(&self, f: usize) -> &Doc {
        self.files[f].doc.as_ref().expect("indexed files are XML")
    }
    pub fn of_kind(&self, k: FileKind) -> Vec<usize> {
        (0..self.files.len()).filter(|f| self.files[*f].kind == k).collect()
    }
    pub fn pack_of(&self, f: usize) -> &Pack {
        &self.packs[self.files[f].pack]
    }
    /// Report something. `at` = byte offset in the file, or [`WHOLE`].
    pub fn add(&mut self, check: &'static str, file: usize, at: u32, message: impl Into<String>, effect: impl Into<String>, hint: impl Into<String>) -> Option<&mut Finding> {
        let info = crate::info(check).expect("registered check");
        let platform = self.pack_of(file).platform;
        if !self.on(check) || (info.platform != Platform::Both && platform != Platform::Both && platform != info.platform) {
            return None;
        }
        let f = &self.files[file];
        let (line, column) = match (&f.doc, &f.lua) {
            (_, _) if at == WHOLE => (0, 0),
            (Some(d), _) => d.pos(at),
            (_, Some(l)) => {
                let before = &l.as_bytes()[..(at as usize).min(l.len())];
                let nl = before.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
                (before.iter().filter(|c| **c == b'\n').count() as u32 + 1, String::from_utf8_lossy(&before[nl..]).chars().count() as u32 + 1)
            }
            _ => (0, 0),
        };
        self.out.push(Finding {
            check,
            severity: info.severity,
            file: f.path.clone(),
            line,
            column,
            pack: self.packs[f.pack].name.clone(),
            subject: None,
            message: message.into(),
            effect: effect.into(),
            hint: hint.into(),
            evidence: info.evidence,
            source: info.source,
            fixable: false,
            action: None,
        });
        self.out.last_mut()
    }
    /// An id that is right with the limit adjuster and wrong without it, while nobody said which.
    pub fn may_be_adjuster_id(&self, id: u32) -> bool {
        self.siren_limit.is_none() && id > SirenLimit::GAME.max_id() && id <= SirenLimit::LARGEST.max_id() && !RESERVED_SIREN_IDS.contains(&id)
    }
    pub fn unsure_about_the_adjuster(&mut self) {
        self.notes.insert("Siren ids above 255 are not changed: they are right for players with the SirenSetting Limit Adjuster. Nobody said whether it is used here (command line: --siren-limit 20 without it, 32 with it).".into());
    }
    /// "in this pack or the base game" / "in the scanned packs or the base game".
    pub fn scope(&self) -> &'static str {
        if self.packs.len() > 1 {
            "in the files that were scanned or in the base game"
        } else {
            "in this pack or in the base game"
        }
    }
    /// Can a link to a file of this kind be judged at all?
    pub fn can_link(&mut self, k: FileKind) -> bool {
        if self.scan.files_only && !self.ix.kinds.contains(&k) {
            self.notes.insert(format!("Only single files were given, so links to {} were not checked. Give the whole pack folder to check them.", k.label()));
            return false;
        }
        true
    }
}

impl Finding {
    pub(crate) fn about(&mut self, s: &str) -> &mut Self {
        self.subject = Some(s.to_string());
        self
    }
    pub(crate) fn level(&mut self, s: Severity) -> &mut Self {
        self.severity = s;
        self
    }
    pub(crate) fn fix(&mut self, a: Action) -> &mut Self {
        self.fixable = true;
        self.action = Some(a);
        self
    }
}

/// Text as shown in a message: one line, bounded.
pub(crate) fn show(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(80).collect();
    if s.chars().count() > 80 {
        format!("{t}...")
    } else {
        t
    }
}

pub(crate) fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

enum Read {
    File(Box<Loaded>),
    Unreadable(&'static str),
    Skip,
    /// An archive: its files have entries of their own.
    Opened,
}

const RPF: &str = "packed archives (.rpf): not read, unpack them first (OpenIV)";
const BINARY_META: &str = "binary game files (.ymt, .rel ...): not read";
const MODELS_SEEN: &str = "models and textures: only their names were used";
const OTHER: &str = "other files (scripts, sounds, pictures, text ...): not checked";
const UNKNOWN: &str = "unknown .meta / .xml files: not checked, no rules for them";
const BROKEN: &str = "files that could not be opened or decoded";
const TOO_MUCH: &str = "files left out because one run reads at most 1 GB of text: check the folders one by one";
const LISTED: &str = "files known by name only";

fn read_entry(scan: &Scan, i: usize, pack: usize) -> Read {
    let e = &scan.entries[i];
    match e.body {
        Body::Archive => return Read::Opened,
        Body::Closed(why) => return Read::Unreadable(why),
        _ => {}
    }
    let ext = e.ext();
    let lua = lua_kind(e.name(), &e.path);
    if lua.is_none() {
        match ext.as_str() {
            "xml" | "meta" => {}
            "rpf" => return Read::Unreadable(RPF),
            "ymt" | "rel" | "awc" | "ityp" | "ytyp" | "ymap" => return Read::Unreadable(BINARY_META),
            "yft" | "ytd" | "ydr" | "ybn" | "ydd" => return Read::Unreadable(MODELS_SEEN),
            _ => return Read::Unreadable(OTHER),
        }
    }
    if e.size as usize > MAX_BYTES {
        return Read::Unreadable(BROKEN);
    }
    let bytes = match &e.body {
        Body::Mem(b) => b.to_vec(),
        Body::Disk(p) => match std::fs::read(p) {
            Ok(b) => b,
            Err(_) => return Read::Unreadable(BROKEN),
        },
        Body::Packed(a, n) => match a.read(&a.entries()[*n]) {
            Ok(b) => b,
            Err(_) => return Read::Unreadable(BROKEN),
        },
        Body::Name | Body::Archive | Body::Closed(_) => return Read::Unreadable(LISTED),
    };
    if bytes.len() > MAX_BYTES || looks_binary(&bytes) {
        return Read::Unreadable(BROKEN);
    }
    let mut enc = decode(bytes);
    let src = std::mem::take(&mut enc.text);
    let mut l = Loaded { path: e.path.clone(), pack, kind: FileKind::Unknown, doc: None, lua: None, enc, entry: i };
    if let Some(k) = lua {
        l.kind = k;
        l.lua = Some(src);
        return Read::File(Box::new(l));
    }
    let doc = parse(src);
    l.kind = detect(&doc);
    // an empty or rootless file still counts as what its name promises
    if l.kind == FileKind::Unknown {
        match crate::kinds::by_name(e.name()) {
            Some(k) if doc.root().is_none() => l.kind = k,
            Some(_) => {}
            None => return Read::Skip,
        }
    }
    l.doc = Some(doc);
    Read::File(Box::new(l))
}

/// Text read in one run: every file stays in memory until the links between them are checked.
/// The whole game has 100 MB.
const MAX_TOTAL: u64 = 1 << 30;

/// Entries whose text would go over `max` bytes in total (in the order of the scan).
fn over_budget(scan: &Scan, max: u64) -> HashSet<usize> {
    let mut sum = 0u64;
    let text = |e: &crate::Entry| lua_kind(e.name(), &e.path).is_some() || matches!(e.ext().as_str(), "xml" | "meta");
    scan.entries
        .iter()
        .enumerate()
        .filter(|(_, e)| text(e) && e.size as usize <= MAX_BYTES)
        .filter(|(_, e)| {
            let over = sum + e.size > max;
            if !over {
                sum += e.size;
            }
            over
        })
        .map(|(i, _)| i)
        .collect()
}

/// Read every file; results keep the order of the scan. `None` = cancelled.
fn read_all(scan: &Scan, of: &[usize], ctl: &Control) -> Option<Vec<Read>> {
    let over = over_budget(scan, MAX_TOTAL);
    ctl.start(Stage::Reading, scan.entries.len());
    let n = scan.entries.len();
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16).min(n.max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut all: Vec<(usize, Read)> = std::thread::scope(|s| {
        let work: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut v = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= n || ctl.cancelled() {
                            return v;
                        }
                        v.push((i, if over.contains(&i) { Read::Unreadable(TOO_MUCH) } else { read_entry(scan, i, of[i]) }));
                        ctl.step();
                    }
                })
            })
            .collect();
        work.into_iter().flat_map(|w| w.join().expect("reader thread")).collect()
    });
    if ctl.cancelled() {
        return None;
    }
    all.sort_by_key(|(i, _)| *i);
    Some(all.into_iter().map(|(_, r)| r).collect())
}

/// Content of an element without layout, comments and `id`: equal hash = same setting.
pub(crate) fn signature(d: &Doc, n: NodeId, skip: &[&str]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |s: &str| {
        for b in s.bytes().chain([0]) {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    };
    let end = d.outer_span(n).end;
    let mut i = n.0 + 1;
    let top = n.0;
    // elements are stored in document order, so the subtree is one run
    while (i as usize) < d.len() && d.at(NodeId(i)) < end {
        let c = NodeId(i);
        if d.parent(c) != Some(NodeId(top)) || !skip.contains(&d.name(c)) {
            eat(d.name(c));
            eat(&d.text(c));
            for (a, v, _) in d.attrs(c) {
                eat(a);
                match v.trim().parse::<f64>() {
                    Ok(f) => eat(&f.to_string()),
                    Err(_) => eat(v.trim()),
                }
            }
        }
        i += 1;
    }
    h
}

fn index(files: &[Loaded], scan: &Scan) -> Index {
    let mut ix = Index::default();
    for (f, l) in files.iter().enumerate() {
        ix.kinds.insert(l.kind);
        let Some(d) = &l.doc else { continue };
        let at = |node| At { file: f, node };
        let lower = |n: NodeId, k: &str| d.child_text(n, k).unwrap_or_default().to_lowercase();
        let num = |n: NodeId, k: &str| d.child_value(n, k).and_then(|v| v.trim().parse::<u32>().ok());
        match l.kind {
            FileKind::Vehicles => {
                for n in d.list("InitDatas") {
                    let model = lower(n, "modelName");
                    ix.models.entry(model.clone()).or_default().push(at(n));
                    ix.cars.push(Car { at: at(n), model });
                }
            }
            FileKind::Handling => d.list("HandlingData").into_iter().for_each(|n| ix.handling.entry(lower(n, "handlingName")).or_default().push(at(n))),
            FileKind::Layouts => ix.layouts.extend(d.list("VehicleLayoutInfos").into_iter().filter_map(|n| d.child_text(n, "Name")).map(|s| s.to_uppercase())),
            FileKind::Carcols => {
                for (list, key) in [("Kits", "kitName"), ("Sirens", "name"), ("Lights", "name")] {
                    for n in d.list(list) {
                        let name = d.child_text(n, key).unwrap_or_default().to_string();
                        let s = Setting { at: at(n), id: num(n, "id"), sig: if list == "Kits" { 0 } else { signature(d, n, &["id", "name"]) }, name };
                        match list {
                            "Kits" => {
                                ix.kit_hashes.insert(game::name_hash(&s.name));
                                ix.kits.push(s);
                            }
                            "Sirens" => ix.sirens.push(s),
                            _ => ix.lights.push(s),
                        }
                    }
                }
            }
            FileKind::Carvariations => {
                for n in d.list("variationData") {
                    let model = lower(n, "modelName");
                    ix.varied.insert(model.clone());
                    ix.variations.push(Variation { at: at(n), model, siren: num(n, "sirenSettings"), light: num(n, "lightSettings") });
                }
            }
            _ => {}
        }
    }
    for e in &scan.entries {
        let name = e.name().to_lowercase();
        if let Some(s) = name.strip_suffix(".yft") {
            ix.yft.insert(s.to_string());
        } else if let Some(s) = name.strip_suffix(".ytd") {
            ix.ytd.insert(s.to_string());
        }
    }
    ix
}

pub(crate) fn run<'a>(scan: &'a Scan, opts: &'a Options, ctl: &Control) -> Option<(Report, Ctx<'a>)> {
    let t = Instant::now();
    let (mut packs, of) = scan.packs();
    if let Some(p) = opts.platform {
        packs.iter_mut().for_each(|k| k.platform = p);
    }
    let reads = read_all(scan, &of, ctl)?;
    let mut files = Vec::new();
    let mut not: BTreeMap<&'static str, NotRead> = BTreeMap::new();
    let mut miss = |reason: &'static str, path: &str| {
        let n = not.entry(reason).or_insert(NotRead { reason, count: 0, examples: Vec::new() });
        n.count += 1;
        if n.examples.len() < 5 {
            n.examples.push(path.to_string());
        }
    };
    let mut unreadable = Vec::new();
    let mut left_out = false;
    for (i, r) in reads.into_iter().enumerate() {
        match r {
            Read::File(l) => files.push(*l),
            Read::Skip => miss(UNKNOWN, &scan.entries[i].path),
            Read::Opened => {}
            Read::Unreadable(why) => {
                miss(why, &scan.entries[i].path);
                if why == BROKEN {
                    unreadable.push(i);
                }
                left_out |= why == TOO_MUCH;
            }
        }
    }
    scan.unreadable.iter().for_each(|d| miss("folders that could not be opened", d));
    scan.parked.iter().for_each(|d| miss("folders with earlier builds that Upfit moved aside", d));
    let rpf = not.contains_key(RPF) || scan.entries.iter().any(|e| matches!(e.body, Body::Closed(_)));
    let mut notes = BTreeSet::new();
    if scan.truncated {
        notes.insert(format!("Only the first {} files were looked at.", crate::scan::MAX_FILES));
    }
    if scan.entries.iter().any(|e| e.name().eq_ignore_ascii_case(".fxap")) {
        notes.insert("A resource is escrowed (.fxap): its encrypted files cannot be checked.".into());
    }
    let ix = index(&files, scan);
    // a carcols.ymt or a layouts file inside an archive may define what looks missing
    let incomplete = rpf || left_out || scan.truncated || !scan.unreadable.is_empty() || !unreadable.is_empty();
    if rpf {
        notes.insert("Some packed .rpf archives were not read: names reported as missing may be inside them.".into());
    }
    let enabled = crate::registry().iter().map(|c| c.id).filter(|i| opts.wants(i)).collect();
    let mut c = Ctx { scan, packs, entry_pack: of, files, ix, out: Vec::new(), notes, incomplete, siren_limit: opts.siren_limit, enabled };
    let parts: [fn(&mut Ctx); 6] = [files::run, values::run, links::run, packs::run, room::run, addons::run];
    ctl.start(Stage::Checking, parts.len());
    for part in parts {
        part(&mut c);
        if !ctl.step() {
            return None;
        }
    }
    for i in unreadable {
        unreadable_finding(&mut c, i);
    }
    no_repair_in_archives(&mut c);
    if let Some(m) = opts.min_severity {
        c.out.retain(|f| f.severity >= m);
    }
    c.out.sort_by(|a, b| (&a.file, a.line, a.column, a.check).cmp(&(&b.file, b.line, b.column, b.check)));
    let count = |s| c.out.iter().filter(|f| f.severity == s).count();
    let r = Report {
        counts: Counts { errors: count(Severity::Error), warnings: count(Severity::Warning), infos: count(Severity::Info) },
        findings: c.out.clone(),
        packs: c.packs.clone(),
        checked: c.files.iter().filter(|f| f.kind != FileKind::Unknown).map(|f| FileInfo { file: f.path.clone(), pack: c.packs[f.pack].name.clone(), kind: f.kind }).collect(),
        not_read: not.into_values().collect(),
        notes: c.notes.iter().cloned().collect(),
        promise: PROMISE,
        elapsed_ms: t.elapsed().as_millis() as u64,
    };
    Some((r, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_run_reads_a_bounded_amount_of_text() {
        let mut s = Scan::default();
        for (p, n) in [("a/x.meta", 60), ("a/big.yft", 5000), ("a/y.meta", 60), ("a/z.meta", 40)] {
            s.add(p, vec![b' '; n]);
        }
        // y does not fit after x, z does; the model's size does not count: it is not read
        assert_eq!(over_budget(&s, 100), HashSet::from([2]));
        assert!(over_budget(&s, 160).is_empty());
    }
}

/// Upfit never writes into an archive.
fn no_repair_in_archives(c: &mut Ctx) {
    let packed: HashSet<&str> = c.scan.entries.iter().filter(|e| matches!(e.body, Body::Packed(..))).map(|e| e.path.as_str()).collect();
    let mut any = false;
    for f in c.out.iter_mut().filter(|f| f.fixable && packed.contains(f.file.as_str())) {
        (f.fixable, f.action, any) = (false, None, true);
    }
    if any {
        c.notes.insert("Upfit does not repair files inside a packed archive. Unpack it (upfit-cli rpf extract), repair the folder and build the archive again (upfit-cli rpf build).".into());
    }
}

fn unreadable_finding(c: &mut Ctx, entry: usize) {
    let info = crate::info("file.unreadable").expect("registered");
    if !c.on(info.id) {
        return;
    }
    let e = &c.scan.entries[entry];
    let why = if e.size as usize > MAX_BYTES { "larger than 64 MB" } else { "locked, encrypted, binary or not readable" };
    c.out.push(Finding {
        check: info.id,
        severity: info.severity,
        file: e.path.clone(),
        line: 0,
        column: 0,
        pack: c.packs[c.entry_pack[entry]].name.clone(),
        subject: None,
        message: format!("This file was not checked: it is {why}."),
        effect: "Unknown: mistakes in it would not show up here.".into(),
        hint: "Unpack or decrypt it if you made it yourself.".into(),
        evidence: info.evidence,
        source: info.source,
        fixable: false,
        action: None,
    });
}

/// One of the game's own dlc packs. Their left-overs (files no change set names, change sets
/// that do not exist) are true but harmless, so they are notes there and warnings elsewhere.
pub(crate) fn rockstar(c: &Ctx, f: usize) -> bool {
    let p = c.pack_of(f);
    p.kind == PackKind::DlcPack && game::DLCPACKS.contains(p.name.to_lowercase().as_str())
}

/// Packs of the same name are versions of one pack (a dlc pack and its patch), not two.
pub(crate) fn same_pack(c: &Ctx, a: usize, b: usize) -> bool {
    let (a, b) = (c.files[a].pack, c.files[b].pack);
    let dlc = |p: usize| c.packs[p].kind == PackKind::DlcPack;
    // `package` writes one car twice: lml/<car> for single player, fivem/<car> for a server
    let split = |p: usize| {
        let mut it = c.packs[p].path.rsplitn(3, '/');
        let (car, kind) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        (car, kind, it.next().unwrap_or(""))
    };
    let twins = |a: usize, b: usize| {
        let ((ca, ka, ra), (cb, kb, rb)) = (split(a), split(b));
        ca == cb && ra == rb && ka.eq_ignore_ascii_case("lml") && kb.eq_ignore_ascii_case("fivem")
    };
    a == b || twins(a, b) || twins(b, a) || ((dlc(a) || dlc(b)) && c.packs[a].name.eq_ignore_ascii_case(&c.packs[b].name))
}
