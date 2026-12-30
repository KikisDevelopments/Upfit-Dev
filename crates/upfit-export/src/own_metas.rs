//! A car's own `.meta` files: found beside its model (or named by the user), cut down to this car's
//! entries and carried through the project into the package.
//!
//! * [`read`] looks for `vehicles.meta`, `handling.meta`, `carvariations.meta` and `carcols.meta`. A
//!   file is recognised by its root element, so other file names work too.
//! * [`Carried::props`] are scene properties: the three files a project owns (`upfit.meta.*`), the
//!   siren and light setting the car uses (`upfit.carcols.*`, what the Lighting tab edits), its mod
//!   kits (`upfit.kits`), and the rest of the carcols file as it was ([`PROP_CARCOLS`]).
//! * [`fit_model`] renames the entries when the package has another model name.
//!
//! Nothing that was supplied is replaced in silence: what cannot be carried is in
//! [`Carried::warnings`], what comes from the stock car is in [`Carried::notes`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use upfit_meta::carcols::CarcolsFile;
use upfit_meta::carvariations::CarVariationsMeta;
use upfit_meta::handling::HandlingMeta;
use upfit_meta::kits::{KitsData, PROP_KITS};
use upfit_meta::siren_limit::{SirenLimit, PROP_SIREN_LIMIT};
use upfit_meta::template::{self, CARCOLS, CARVARIATIONS, DATA_FILES, HANDLING, VEHICLES};
use upfit_meta::vehicles::VehiclesMeta;
use upfit_meta::xml::{Document, Element, Node};

/// Scene property: the car's own carcols.meta with only this car's settings in it. The package
/// starts from this text, so what the Lighting tab does not show or change stays as it was.
pub const PROP_CARCOLS: &str = "upfit.meta.carcols_source";
/// Which settings of [`PROP_CARCOLS`] the import handed to the Lighting tab: `siren`, `light`, both
/// or neither. One that is named here and has no property any more was deleted. Without this record
/// (older projects, settings the import could not read) an absent property means nothing.
pub const PROP_CARCOLS_SHOWN: &str = "upfit.meta.carcols_shown";
/// Every line of [`Carried::notes`] / [`Carried::warnings`] starts with this.
pub const TAG: &str = "meta files: ";
/// The note when the search is switched off.
pub const NOT_READ: &str = "meta files: not looked for, as asked, so a package uses the values of the game's stock police car";
/// Larger files are not vehicle metas somebody wrote (the game's own vehicles.meta is 1 MB).
const MAX_BYTES: u64 = 32 << 20;

/// Result of [`read`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Carried {
    /// Scene properties to store in the project.
    pub props: Vec<(String, String)>,
    /// Files something was taken from.
    pub files: Vec<PathBuf>,
    /// Names ([`DATA_FILES`]) whose values are the car's own.
    pub own: Vec<&'static str>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

/// One readable file.
struct File {
    path: PathBuf,
    kind: &'static str,
    text: String,
}

fn kind_of(root: &str) -> Option<&'static str> {
    Some(match root {
        "CVehicleModelInfo__InitDataList" => VEHICLES,
        "CHandlingDataMgr" => HANDLING,
        "CVehicleModelInfoVariation" => CARVARIATIONS,
        "CVehicleModelInfoVarGlobal" => CARCOLS,
        _ => return None,
    })
}

/// Folders searched for a model: its own, `data` in it, and for a model below a `stream` folder the
/// package around it (`data`, `data/<model>`, `meta`), as LML packages and FiveM resources have it.
pub fn folders(yft: &Path, model: &str) -> Vec<PathBuf> {
    let dir = match yft.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let mut roots = vec![dir.clone()];
    // `stream/car.yft`, `stream/car/car.yft`: relative paths may end at the working folder
    let full = std::path::absolute(&dir).unwrap_or_else(|_| dir.clone());
    let up = full.ancestors().take(3).position(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("stream")));
    if let Some(k) = up {
        roots.push((0..=k).fold(dir, |d, _| if d.file_name().is_some() { d.parent().map(Path::to_path_buf).unwrap_or_default() } else { d.join("..") }));
    }
    let mut out: Vec<PathBuf> = vec![];
    for r in roots {
        for d in [r.clone(), r.join("data"), r.join("data").join(model), r.join("meta")] {
            if (d.as_os_str().is_empty() || d.is_dir()) && !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

fn metas_in(dir: &Path) -> Vec<PathBuf> {
    let d = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    let mut v: Vec<PathBuf> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| dir.join(e.file_name()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("meta")))
        .collect();
    v.sort();
    v
}

fn decode(b: Vec<u8>) -> Result<String, String> {
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        return Err("it is UTF-16 text; save it as UTF-8".into());
    }
    // an old editor's comment with an umlaut: every byte is one character
    Ok(String::from_utf8(b).unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect()))
}

/// What became of each file that was looked at.
type Loaded = Vec<(PathBuf, Result<Option<File>, String>)>;

fn load(p: &Path) -> Result<Option<File>, String> {
    let len = std::fs::metadata(p).map_err(|e| e.to_string())?.len();
    if len > MAX_BYTES {
        return Err(format!("it has {} MB", len >> 20));
    }
    parse(p, std::fs::read(p).map_err(|e| e.to_string())?)
}

fn parse(p: &Path, bytes: Vec<u8>) -> Result<Option<File>, String> {
    let text = decode(bytes)?;
    let doc = Document::parse(&text).map_err(|e| e.to_string())?;
    Ok(kind_of(&doc.root().name).map(|kind| File { path: p.to_path_buf(), kind, text }))
}

fn is_item(n: &Node) -> bool {
    matches!(n, Node::Element(e) if e.name == "Item")
}

/// Keep the `Item`s of `list` that `keep` accepts, with the white space in front of them. Returns how
/// many went.
fn retain_items(root: &mut Element, list: &str, mut keep: impl FnMut(&Element) -> bool) -> usize {
    let Some(l) = root.child_mut(list) else { return 0 };
    let mut out: Vec<Node> = Vec::with_capacity(l.children.len());
    let mut gone = 0;
    for n in std::mem::take(&mut l.children) {
        match &n {
            Node::Element(e) if is_item(&n) && !keep(e) => {
                gone += 1;
                if matches!(out.last(), Some(Node::Text(t)) if t.trim().is_empty()) {
                    out.pop();
                }
            }
            _ => out.push(n),
        }
    }
    l.children = out;
    gone
}

fn text_of(e: &Element, name: &str) -> String {
    e.child(name).map(|c| c.text_trim()).unwrap_or_default()
}

fn id_of(e: &Element) -> Option<u32> {
    e.child("id").and_then(|i| i.value()).and_then(upfit_meta::carcols::parse_u32)
}

fn shorten(v: &[String]) -> String {
    let mut s = v.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    if v.len() > 6 {
        s.push_str(&format!(" and {} more", v.len() - 6));
    }
    s
}

/// Read the own meta files of the car `model` whose model file is `yft`. `given` = files or folders the
/// user named: only those count then, they must be readable, and a file with a single car is taken
/// for this car whatever its name, which is said ([`Carried::warnings`]). A file found by itself
/// that names another car is never used.
pub fn read(yft: &Path, model: &str, given: &[PathBuf]) -> Result<Carried, String> {
    let mut paths = vec![];
    if given.is_empty() {
        folders(yft, model).iter().for_each(|d| paths.extend(metas_in(d)));
    }
    for g in given {
        if g.is_dir() {
            let before = paths.len();
            [g.clone(), g.join("data")].iter().for_each(|d| paths.extend(metas_in(d)));
            if paths.len() == before {
                return Err(format!("{}: no .meta file in this folder", g.display()));
            }
        } else if g.is_file() {
            paths.push(g.clone());
        } else {
            return Err(format!("{}: file not found", g.display()));
        }
    }
    carry(model, given, paths.into_iter().map(|p| (p.clone(), load(&p))).collect())
}

/// [`read`] with the `.meta` files of an archive: a name for messages, and the bytes.
pub fn read_loaded(model: &str, metas: &[(PathBuf, Vec<u8>)]) -> Carried {
    let loaded = metas.iter().map(|(p, b)| (p.clone(), parse(p, b.clone()))).collect();
    // an error comes only from files the user named
    carry(model, &[], loaded).unwrap_or_default()
}

fn carry(model: &str, given: &[PathBuf], loaded: Loaded) -> Result<Carried, String> {
    let mut out = Carried::default();
    let say = |v: &mut Vec<String>, s: String| v.push(format!("{TAG}{s}"));
    let mut files = vec![];
    let mut others = vec![];
    for (p, r) in loaded {
        match r {
            Ok(Some(f)) => files.push(f),
            Ok(None) => others.push(p),
            Err(e) if given.is_empty() => {
                let what = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                let used = DATA_FILES.iter().any(|(f, _)| *f == what);
                say(&mut out.warnings, format!("{} cannot be read ({e}){}", p.display(), if used { ": its values are NOT in the project. Repair it (`upfit-cli verify` shows the place) and open the car again" } else { "" }));
            }
            Err(e) => return Err(format!("{}: {e}", p.display())),
        }
    }
    let mut doubles = vec![];
    // the first file of a kind that knows the car
    let mut pick = |kind: &str, has: &dyn Fn(&File) -> bool| -> Option<usize> {
        let mut hits = files.iter().enumerate().filter(|(_, f)| f.kind == kind && has(f)).map(|(i, _)| i);
        let first = hits.next();
        doubles.extend(hits.filter(|&i| first.is_some_and(|a| files[a].text != files[i].text)));
        first
    };
    let single = |n: usize| !given.is_empty() && n == 1;

    // ---- vehicles.meta
    let car = |f: &File| -> Option<usize> {
        let v = VehiclesMeta::parse(&f.text).ok()?;
        let names = v.model_names();
        names.iter().position(|m| m.eq_ignore_ascii_case(model)).or(single(names.len()).then_some(0))
    };
    let vehicles = pick(VEHICLES, &|f| car(f).is_some());
    // names the other files may know the car by
    let mut names = vec![model.to_string()];
    let mut handling_id = model.to_string();
    let mut set: BTreeMap<&'static str, String> = BTreeMap::new();
    if let Some(f) = vehicles.map(|i| &files[i]) {
        let i = car(f).unwrap_or(0);
        let mut v = VehiclesMeta::parse(&f.text).map_err(|e| e.to_string())?;
        let name = v.model_names()[i].clone();
        if !name.eq_ignore_ascii_case(model) {
            say(&mut out.warnings, written_for(&f.path, &name, model));
        }
        handling_id = v.get(i, "handlingId").filter(|h| !h.is_empty()).unwrap_or(name.clone());
        let mut chain: BTreeSet<String> = [Some(name.clone()), v.get(i, "txdName")].into_iter().flatten().map(|s| s.to_ascii_lowercase()).collect();
        let pairs = v.txd_relationships();
        while let Some((p, _)) = pairs.iter().find(|(p, c)| chain.contains(&c.to_ascii_lowercase()) && !chain.contains(&p.to_ascii_lowercase())) {
            chain.insert(p.to_ascii_lowercase());
        }
        names.push(name);
        let mut k = 0;
        retain_items(v.doc.root_mut(), "InitDatas", |_| {
            k += 1;
            k - 1 == i
        });
        retain_items(v.doc.root_mut(), "txdRelationships", |e| chain.contains(&text_of(e, "child").to_ascii_lowercase()));
        set.insert(VEHICLES, v.to_string());
    }
    let ours = |n: &str| names.iter().any(|m| m.eq_ignore_ascii_case(n));

    // ---- handling.meta
    let grip = |f: &File| -> Option<usize> {
        let h = HandlingMeta::parse(&f.text).ok()?;
        h.find(&handling_id).or_else(|| if vehicles.is_none() { single(h.names().len()).then_some(0) } else { None })
    };
    let handling = pick(HANDLING, &|f| grip(f).is_some());
    if let Some(f) = handling.map(|i| &files[i]) {
        let i = grip(f).unwrap_or(0);
        let mut h = HandlingMeta::parse(&f.text).map_err(|e| e.to_string())?;
        let name = h.names().get(i).cloned().unwrap_or_default();
        if !name.eq_ignore_ascii_case(&handling_id) {
            say(&mut out.warnings, written_for(&f.path, &name, model));
        }
        let mut k = 0;
        retain_items(h.doc.root_mut(), "HandlingData", |_| {
            k += 1;
            k - 1 == i
        });
        set.insert(HANDLING, h.to_string());
    }

    // ---- carvariations.meta
    let varied = |f: &File| -> Option<usize> {
        let c = CarVariationsMeta::parse(&f.text).ok()?;
        let n = c.items().len();
        c.items().iter().position(|i| ours(&text_of(i, "modelName"))).or(single(n).then_some(0))
    };
    let variations = pick(CARVARIATIONS, &|f| varied(f).is_some());
    let mut ids = None;
    let mut kit_names = vec![];
    if let Some(f) = variations.map(|i| &files[i]) {
        let i = varied(f).unwrap_or(0);
        let mut c = CarVariationsMeta::parse(&f.text).map_err(|e| e.to_string())?;
        if let Some(v) = c.variation(i) {
            if !ours(&v.model_name) {
                say(&mut out.warnings, written_for(&f.path, &v.model_name, model));
            }
            ids = Some((v.siren_settings, v.light_settings));
            kit_names = v.kits;
        }
        let mut k = 0;
        retain_items(c.doc.root_mut(), "variationData", |_| {
            k += 1;
            k - 1 == i
        });
        set.insert(CARVARIATIONS, c.to_string());
    }

    // ---- carcols.meta: only what this car refers to
    let lists = |f: &File| -> Option<(Vec<u32>, Vec<u32>, Vec<String>)> {
        let c = CarcolsFile::parse(&f.text).ok()?;
        let of = |l: &str| c.doc.root().child(l).map(|l| l.children_named("Item").cloned().collect::<Vec<_>>()).unwrap_or_default();
        Some((of("Sirens").iter().filter_map(id_of).collect(), of("Lights").iter().filter_map(id_of).collect(), of("Kits").iter().map(|k| text_of(k, "kitName")).collect()))
    };
    // a carcols.meta names no car. Without this car's carvariations.meta it is taken only when the
    // files around it do not belong to another car
    let has = |k: &str| files.iter().any(|f| f.kind == k);
    let of_another = given.is_empty() && ids.is_none() && (has(CARVARIATIONS) || vehicles.is_none() && (has(VEHICLES) || handling.is_none() && has(HANDLING)));
    let wanted = |f: &File| {
        lists(f).is_some_and(|(s, l, k)| match ids {
            Some((si, li)) => s.contains(&si) || l.contains(&li) || k.iter().any(|n| kit_names.iter().any(|x| x.eq_ignore_ascii_case(n))),
            // no carvariations of its own: clear only when there is one setting
            None => !of_another && (s.len() == 1 || (s.is_empty() && l.len() == 1)),
        })
    };
    let carcols = pick(CARCOLS, &wanted);
    if let Some(f) = carcols.map(|i| &files[i]) {
        let (s, l, _) = lists(f).unwrap_or_default();
        let (si, li) = ids.unwrap_or((s.first().copied().unwrap_or(0), if l.len() == 1 { l[0] } else { 0 }));
        let mut c = CarcolsFile::parse(&f.text).map_err(|e| e.to_string())?;
        let gone = retain_items(c.doc.root_mut(), "Sirens", |e| id_of(e) == Some(si)) + retain_items(c.doc.root_mut(), "Lights", |e| id_of(e) == Some(li));
        let more = retain_items(c.doc.root_mut(), "Kits", |e| kit_names.iter().any(|n| n.eq_ignore_ascii_case(&text_of(e, "kitName"))));
        if gone + more > 0 {
            say(&mut out.notes, format!("{} settings and mod kits of other cars in {} were left out", gone + more, f.path.display()));
        }
        // id 0 = no siren setting: nothing to edit
        let typed = |list: &str, id: u32| c.doc.root().child(list).and_then(|l| l.children_named("Item").find(|e| id != 0 && id_of(e) == Some(id)).cloned());
        let siren = typed("Sirens", si).map(|e| upfit_meta::carcols::SirenSetting::from_element(&e));
        let rows = siren.as_ref().and_then(|s| s.as_ref().ok()).map_or(0, |s| s.sirens.len());
        let limit = SirenLimit::at_least(rows);
        if limit.is_none() {
            say(&mut out.warnings, format!("siren setting {si} of {} has {rows} lights; Upfit handles {}. All of them are kept", f.path.display(), SirenLimit::LARGEST));
        }
        let limit = limit.unwrap_or(SirenLimit::LARGEST);
        if limit.adjuster() {
            // more lights than the game reads by itself: this car was made for the limit adjuster
            out.props.push((PROP_SIREN_LIMIT.into(), limit.to_string()));
        }
        let siren = siren.map(|r| r.map(|s| serde_json::to_string(&s).unwrap_or_default()));
        let light = typed("Lights", li).map(|e| upfit_meta::carcols::LightSetting::from_element(&e).map(|s| serde_json::to_string(&s).unwrap_or_default()));
        let mut shown = vec![];
        for (what, id, r, key) in [("siren", si, siren, "upfit.carcols.sirens"), ("light", li, light, "upfit.carcols.lights")] {
            match r {
                Some(Ok(j)) => {
                    out.props.push((key.into(), j));
                    shown.push(what);
                }
                Some(Err(e)) => say(&mut out.warnings, format!("{what} setting {id} of {} is kept as it is, but the Lighting tab cannot show it ({e})", f.path.display())),
                None => {}
            }
        }
        if shown.contains(&"siren") {
            // an adjusted value is in use: say so, the file on the disk still has the other one
            for n in c.siren_notes() {
                say(&mut out.warnings, format!("carcols.meta, {n}. Your file is not changed; a package gets the value Upfit uses"));
            }
        }
        match c.kits() {
            Ok(k) if !k.is_empty() => {
                let data = KitsData { format: 1, kits: k };
                let models: BTreeSet<String> = data.model_names().into_iter().map(|(_, m)| m).collect();
                say(&mut out.warnings, format!("the car has {} mod kit(s) with {} part model(s) ({}): Upfit keeps the kit entries, but those .yft files are not imported. Copy them into the stream folders of the package", data.kits.len(), models.len(), shorten(&models.into_iter().collect::<Vec<_>>())));
                data.kits.iter().for_each(|k| {
                    c.remove_kit(k.id);
                });
                out.props.push((PROP_KITS.into(), data.to_prop()));
            }
            Ok(_) => {}
            Err(e) => say(&mut out.warnings, format!("the mod kits of {} are kept as they are, but the Mod kits panel cannot show them ({e})", f.path.display())),
        }
        out.props.push((PROP_CARCOLS.into(), c.to_string()));
        out.props.push((PROP_CARCOLS_SHOWN.into(), shown.join(" ")));
        set.insert(CARCOLS, String::new());
    }

    // ---- what became of it
    let mut seen_kinds: BTreeSet<&str> = BTreeSet::new();
    for (kind, used) in [(VEHICLES, vehicles), (HANDLING, handling), (CARVARIATIONS, variations), (CARCOLS, carcols)] {
        match used {
            Some(i) => out.files.push(files[i].path.clone()),
            None => {
                for f in files.iter().filter(|f| f.kind == kind && seen_kinds.insert(f.kind)) {
                    let have = match kind {
                        VEHICLES => VehiclesMeta::parse(&f.text).map(|v| v.model_names()).unwrap_or_default(),
                        HANDLING => HandlingMeta::parse(&f.text).map(|h| h.names()).unwrap_or_default(),
                        CARVARIATIONS => CarVariationsMeta::parse(&f.text).map(|c| c.items().iter().map(|i| text_of(i, "modelName")).collect()).unwrap_or_default(),
                        _ => lists(f).map(|(s, l, _)| s.iter().map(|i| format!("siren {i}")).chain(l.iter().map(|i| format!("light {i}"))).collect()).unwrap_or_default(),
                    };
                    let want = if kind == HANDLING { &handling_id } else { model };
                    let msg = match (kind, ids) {
                        (CARCOLS, None) if of_another => format!("{} does not say which car it is for, and the files around it are for another car, so nothing was taken from it", f.path.display()),
                        (CARCOLS, Some((s, l))) => format!("{} has nothing this car uses (it uses siren setting {s} and light setting {l}; the file has: {})", f.path.display(), shorten(&have)),
                        (CARCOLS, None) => format!("{} has several settings and no carvariations.meta says which one is the car's, so none was taken", f.path.display()),
                        _ => {
                            let named = if given.is_empty() && have.len() == 1 { ". If it belongs to this car all the same, name it (command line: --meta)" } else { "" };
                            format!("{} has no entry for {want}, so nothing was taken from it (it has: {}){named}", f.path.display(), shorten(&have))
                        }
                    };
                    // an empty carcols, or one the car does not need, is no loss
                    if have.is_empty() {
                        continue;
                    }
                    if !given.is_empty() {
                        return Err(msg);
                    }
                    say(&mut out.warnings, msg);
                }
            }
        }
    }
    if let (Some((s, l)), None) = (ids, carcols) {
        let mut gone = vec![];
        if !upfit_meta::carcols::VANILLA_SIREN_IDS.contains(&s) {
            gone.push(format!("siren setting {s}"));
        }
        if l != 0 && !upfit_meta::carcols::is_game_light_id(l) {
            gone.push(format!("light setting {l}"));
        }
        if !gone.is_empty() {
            say(&mut out.warnings, format!("the car uses {}, but no carcols.meta with it was found: add that file, or a package has a stock siren setting under this id", gone.join(" and ")));
        }
    }
    for i in doubles {
        say(&mut out.warnings, format!("{} also has an entry for this car and was not used", files[i].path.display()));
    }
    if !others.is_empty() && !set.is_empty() {
        let list: Vec<String> = others.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).collect();
        say(&mut out.warnings, format!("not carried into the package: {}. If the car needs them, copy them into the package and add them to install.xml and fxmanifest.lua", shorten(&list)));
    }
    if let (Some(_), None) = (vehicles, handling) {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&handling_id)) {
            say(&mut out.notes, format!("the car drives with the handling {handling_id}, which is in none of its files: the game's own, if there is one"));
        }
    }
    out.own = DATA_FILES.iter().map(|(f, _)| *f).filter(|f| set.contains_key(f)).collect();
    for (f, key) in template::PROP_FILES {
        if let Some(t) = set.remove(f) {
            out.props.push((key.to_string(), t));
        }
    }
    let stock: Vec<&str> = DATA_FILES.iter().map(|(f, _)| *f).filter(|f| !out.own.contains(f)).collect();
    let line = if out.own.is_empty() {
        format!("the car has no own {}, so a package uses the values of the game's stock police car", stock.join(", "))
    } else if stock.is_empty() {
        format!("the car's own values are kept, from {}", places(&out.files))
    } else {
        format!("the car's own values are kept, from {}; for {} a package uses the game's stock police car", places(&out.files), stock.join(", "))
    };
    out.notes.insert(0, format!("{TAG}{line}"));
    Ok(out)
}

fn written_for(path: &Path, theirs: &str, model: &str) -> String {
    format!("{} is written for {theirs}, not for {model}. Its values are used for {model} because you named the file", path.display())
}

/// `folder: a.meta, b.meta; other folder: c.meta`
fn places(files: &[PathBuf]) -> String {
    let mut by: Vec<(String, Vec<String>)> = vec![];
    for f in files {
        let dir = f.parent().map(crate::shown_path).filter(|d| !d.is_empty()).unwrap_or_else(|| "this folder".into());
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match by.iter_mut().find(|(d, _)| *d == dir) {
            Some((_, v)) => v.push(name),
            None => by.push((dir, vec![name])),
        }
    }
    by.into_iter().map(|(d, v)| format!("{d}: {}", v.join(", "))).collect::<Vec<_>>().join("; ")
}

/// Make the entries of a one-car set fit the model name `name`: model, texture dictionary, handling and
/// variation entries follow, a car with the game's own sound keeps it. None = they fit already, or
/// the files hold several cars. Returns the line to show.
pub fn fit_model(set: &mut BTreeMap<String, String>, name: &str) -> Option<String> {
    let vehicles = set.get(VEHICLES).and_then(|t| VehiclesMeta::parse(t).ok());
    let names = vehicles.as_ref().map(|v| v.model_names()).unwrap_or_default();
    let variation = set.get(CARVARIATIONS).and_then(|t| CarVariationsMeta::parse(t).ok()).filter(|c| c.items().len() == 1 && c.find(name).is_none());
    let old = match names.as_slice() {
        [one] => one.clone(),
        [] => match &variation {
            Some(c) => c.variation(0)?.model_name,
            None => set.get(HANDLING).and_then(|t| HandlingMeta::parse(t).ok()).filter(|h| h.names().len() == 1 && set.len() == 1)?.names().remove(0),
        },
        _ => return None,
    };
    if old.eq_ignore_ascii_case(name) {
        return None;
    }
    let mut next = template::rename(set, name);
    if let Some(mut c) = variation {
        let mut v = c.variation(0)?;
        v.model_name = name.to_string();
        c.set_variation(0, &v);
        next.insert(CARVARIATIONS.into(), c.to_string());
    }
    let mut sound = String::new();
    if let Some(mut v) = next.get(VEHICLES).and_then(|t| VehiclesMeta::parse(t).ok()) {
        // a game car finds its engine sound by its own name; a renamed copy has to say it
        let game = upfit_meta::vanilla::vehicles().iter().any(|g| g.model.eq_ignore_ascii_case(&old));
        if game && v.get(0, "audioNameHash").unwrap_or_default().trim().is_empty() && v.set(0, "audioNameHash", &old) {
            sound = format!(", engine sound of {old} kept");
            next.insert(VEHICLES.into(), v.to_string());
        }
    } else if let Some(mut h) = next.get(HANDLING).and_then(|t| HandlingMeta::parse(t).ok()).filter(|h| h.names().len() == 1) {
        // the stock vehicles.meta points at the upper-case model name
        h.set(0, "handlingName", &name.to_uppercase());
        next.insert(HANDLING.into(), h.to_string());
    }
    *set = next;
    Some(format!("the entries of {old} in the meta files were renamed to {name}{sound}"))
}
