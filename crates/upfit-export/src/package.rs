//! Package builder: exported `.yft/_hi.yft/.ytd/+hi.ytd` + the project's
//! metadata -> an LML package (`lml/<name>/install.xml, stream/, data/*.meta`) and a FiveM
//! resource (`fivem/<name>/fxmanifest.lua, stream/, data/`), both with a `CREDITS.txt` and a
//! `README.md`. With Asset Library provenance in the project (`upfit.library.base|parts`)
//! both carry the aggregated credits (base first, then parts, grouped by author)
//! and the build warns on missing credit info / unobtained permissions / no-FiveM assets.
//!
//! Replaces the template logic of `tools/make_install_layouts.py` (which keeps working):
//! with no project metadata the data files are the same vanilla-police templates, byte
//! for byte (test `package_matches_python`). Previous builds are never deleted: they are
//! moved to `<park_dir>/<kind>_<name>_<n>`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use upfit_meta::carvariations::{check_meta_arrays, CarVariationsMeta};
use upfit_meta::handling::HandlingMeta;
use upfit_meta::siren_limit::{newer_note, reserved_siren_text, SirenLimit, PROP_SIREN_LIMIT};
use upfit_meta::template::{self, CARCOLS, CARVARIATIONS, DATA_FILES, HANDLING, VEHICLES};
use upfit_library::safe_path::{contained_join, safe_model_name, safe_relative_path, same_file_key, write_new};
use upfit_meta::vehicles::VehiclesMeta;

use crate::contrib::{self, Part, ScriptUse};

#[derive(Debug, Clone)]
pub struct PackageOptions {
    /// Directory holding `<name>.yft` etc. (an `upfit-cli export-vehicle` output).
    pub export_dir: PathBuf,
    pub name: String,
    /// `lml/<name>` and `fivem/<name>` are written below this directory.
    pub out_dir: PathBuf,
    /// Shown as `<name> (<title>)` in install.xml, fxmanifest.lua and the text files. Empty = the
    /// model name alone.
    pub title: String,
    /// install.xml `<Author>` and the CREDITS author line. Empty = nobody is named.
    pub author: String,
    pub version: String,
    /// Extra CREDITS.txt lines (asset credits; the Asset Library extends this later).
    pub credits: Vec<String>,
    /// Ship whatever stream files exist (bisect builds) instead of requiring the core three.
    pub any_stream: bool,
    /// Project metadata (`vehicles.meta`, `carvariations.meta`, `handling.meta`,
    /// `carcols.meta`); a missing file falls back to the vanilla police template.
    pub metadata: BTreeMap<String, String>,
    /// Siren id for the template fallbacks (carvariations + carcols); a project's
    /// carvariations `sirenSettings` wins for the carcols fallback.
    pub siren_id: u32,
    /// Where earlier builds of the same package are moved (default `<out_dir>/parked`).
    pub park_dir: Option<PathBuf>,
    /// Asset Library credits (from `upfit.library.*` scene props via [`PackageOptions::apply_scene_props`]).
    /// None = the plain CREDITS.txt.
    pub library_credits: Option<upfit_library::CreditsReport>,
    /// Add-on contributions: extra files / fxmanifest lines / warnings. Empty =
    /// the package is byte-identical to a build without add-ons.
    pub contributors: Contributors,
    /// Mod kits (scene prop `upfit.kits` via [`PackageOptions::apply_scene_props`]).
    /// None / empty = the package is byte-identical to a build without kits. With kits: every
    /// `<model>.yft` goes into `stream/`, the kits are merged into `carcols.meta` and linked in
    /// `carvariations.meta`.
    pub kits: Option<upfit_meta::kits::KitsData>,
    /// Ship locked models: a `.yft` of the export folder that carries no lock record
    /// yet gets one (author = `author`) in the package; the export folder is not changed.
    pub lock: bool,
    /// Display name / make text (scene props via [`PackageOptions::apply_scene_props`]).
    /// None = the package is byte-identical to a build without names.
    pub names: Option<crate::names::DisplayNames>,
    /// The project's siren limit (via [`PackageOptions::apply_scene_props`]): which ids a message
    /// about a siren id offers instead. Nothing in the package depends on it directly.
    pub siren_limit: SirenLimit,
}

/// Package layout a contributed file goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageLayout {
    Lml,
    Fivem,
}

/// A file contributed by a [`PackageContributor`]: `path` is relative to the layout root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributedFile {
    pub layout: PackageLayout,
    pub path: String,
    pub contents: Vec<u8>,
}

/// What one contributor adds to a package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contribution {
    pub files: Vec<ContributedFile>,
    /// Lines appended to the FiveM `fxmanifest.lua`.
    pub fxmanifest_lines: Vec<String>,
    /// Shown in the package warnings (validator findings).
    pub warnings: Vec<String>,
    /// The user lets THIS add-on ship files and manifest lines that run as code
    /// ([`crate::contrib`]). False = they are left out and named in the build result.
    pub scripts_allowed: bool,
}

/// Package hook: implemented by `upfit-addons` so enabled add-ons contribute
/// files; `upfit-export` itself never loads add-ons. An `Err` becomes a package warning,
/// it never aborts the core package. What it returns is held to the rules of [`crate::contrib`]:
/// an unsafe file name, a file something else writes too and a script without permission are left out.
pub trait PackageContributor: Send + Sync {
    /// Short label used in warnings (`ulc`).
    fn label(&self) -> String;
    fn contribute(&self, opts: &PackageOptions) -> Result<Contribution, String>;
}

/// Contributors list (Clone/Debug wrapper around trait objects).
#[derive(Clone, Default)]
pub struct Contributors(pub Vec<std::sync::Arc<dyn PackageContributor>>);

impl std::fmt::Debug for Contributors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter().map(|c| c.label())).finish()
    }
}

/// Files the core writes; contributors may not replace them. Compares the spelling-free form of
/// the name ([`same_file_key`]).
pub(crate) fn reserved_path(p: &str) -> bool {
    let l = same_file_key(p);
    l == "stream" || l.starts_with("stream/") || l == "data" || l == "install.xml" || l == "fxmanifest.lua" || l == "credits.txt" || l == "readme.md" || l == crate::game::MARKER || DATA_FILES.iter().any(|(f, _)| l == format!("data/{f}"))
}

/// A path an add-on may use: [`safe_relative_path`], and not a file Upfit writes itself.
pub fn contributed_path_ok(p: &str) -> bool {
    safe_relative_path(p).is_ok() && !reserved_path(p)
}

/// Run every contributor. A contributor that fails becomes a warning.
fn collect_contributions(opts: &PackageOptions) -> (Vec<Part>, Vec<String>) {
    let mut parts = vec![];
    let mut warnings = vec![];
    for c in &opts.contributors.0 {
        let addon = c.label();
        match c.contribute(opts) {
            Ok(x) => {
                warnings.extend(x.warnings.into_iter().map(|w| format!("add-on {addon}: {w}")));
                parts.push(Part { addon, scripts_allowed: x.scripts_allowed, files: x.files, lines: x.fxmanifest_lines });
            }
            Err(e) => warnings.push(format!("add-on {addon} failed: {e}")),
        }
    }
    (parts, warnings)
}

/// The scripts a build with these contributors would leave out for want of a permission.
/// Asks the add-ons, writes nothing: the question to the user comes before the build.
pub fn scripts_left_out(contributors: &Contributors, name: &str) -> Vec<ScriptUse> {
    let opts = PackageOptions { contributors: contributors.clone(), ..PackageOptions::new("", name) };
    let core = [(PackageLayout::Fivem, crate::names::SCRIPT.to_string())];
    contrib::check(&collect_contributions(&opts).0, &core).left_out
}

impl PackageOptions {
    pub fn new(export_dir: impl Into<PathBuf>, name: &str) -> Self {
        let export_dir = export_dir.into();
        PackageOptions {
            out_dir: export_dir.clone(),
            export_dir,
            name: name.to_string(),
            title: String::new(),
            author: String::new(),
            version: "0.1.0".into(),
            credits: vec![],
            any_stream: false,
            metadata: BTreeMap::new(),
            siren_id: template::DEFAULT_SIREN_ID,
            park_dir: None,
            library_credits: None,
            contributors: Contributors::default(),
            kits: None,
            lock: false,
            names: None,
            siren_limit: SirenLimit::GAME,
        }
    }

    /// Take the project's metadata and settings from its document properties
    /// (`Scene::props`): `upfit.meta.*` files, author/title/credits, and the lighting
    /// editor's siren / light setting (`upfit.carcols.sirens` / `.lights` JSON) written as
    /// `carcols.meta` under `carcols::effective_ids` with carvariations pointing at them.
    /// Without a lighting setting the car's own carcols.meta
    /// ([`crate::own_metas`]) or the carcols fallback stays. A one-car set with another model name
    /// is renamed to the package's. Returns notes for the UI.
    pub fn apply_scene_props(&mut self, props: &[(String, String)]) -> Vec<String> {
        use upfit_meta::carcols::{self, LightSetting, SirenSetting};
        let mut notes = vec![];
        let get = |k: &str| props.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
        self.metadata.extend(template::from_props(props));
        notes.extend(crate::own_metas::fit_model(&mut self.metadata, &self.name));
        self.names = crate::names::DisplayNames::from_props(props);
        if let Some(n) = &self.names {
            let text = self.metadata.get(VEHICLES).cloned().unwrap_or_else(|| upfit_meta::vehicles::police_template(&self.name));
            notes.extend(crate::names::plan(&text, &self.name, n).notes);
        }
        if let Some(a) = get(template::PROP_AUTHOR).filter(|a| !a.trim().is_empty()) {
            self.author = a.trim().to_string();
        }
        if let Some(t) = get(template::PROP_TITLE).filter(|a| !a.trim().is_empty()) {
            self.title = t.trim().to_string();
        }
        if let Some(c) = get(template::PROP_CREDITS) {
            self.credits.extend(c.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string));
        }
        let lc = upfit_library::credits_from_props(props);
        if !lc.is_empty() || !lc.warnings.is_empty() {
            notes.push(format!("credits: base {} + {} part(s) from the Asset Library, {} author(s)", if lc.base.is_some() { "model" } else { "none" }, lc.parts.len(), lc.authors.len()));
            self.library_credits = Some(lc);
        }
        match upfit_meta::kits::KitsData::from_prop(get(upfit_meta::kits::PROP_KITS)) {
            Ok(k) if !k.kits.is_empty() => {
                notes.push(format!("mod kits: {} kit(s), {} mod model(s)", k.kits.len(), k.model_names().len()));
                self.kits = Some(k);
            }
            Ok(_) => {}
            Err(e) => notes.push(format!("mod kits unreadable ({e}): no kits written")),
        }
        let limit = get(PROP_SIREN_LIMIT);
        self.siren_limit = SirenLimit::from_prop(limit);
        notes.extend(newer_note(limit));
        let siren: Option<SirenSetting> = get("upfit.carcols.sirens").and_then(|s| serde_json::from_str(s).map_err(|e| notes.push(format!("siren setting JSON unreadable ({e}); carcols fallback used"))).ok());
        let light: Option<LightSetting> = get("upfit.carcols.lights").and_then(|s| serde_json::from_str(s).map_err(|e| notes.push(format!("light setting JSON unreadable ({e})"))).ok());
        let mut base = get(crate::own_metas::PROP_CARCOLS).map(str::to_string);
        // the import handed the setting to the Lighting tab and it is gone from there: deleted
        let shown = get(crate::own_metas::PROP_CARCOLS_SHOWN).unwrap_or_default();
        let deleted = |what: &str, key: &str| shown.split_whitespace().any(|w| w == what) && get(key).is_none();
        let (no_siren, no_light) = (deleted("siren", "upfit.carcols.sirens"), deleted("light", "upfit.carcols.lights"));
        if let Some(mut f) = base.as_ref().filter(|_| no_siren || no_light).and_then(|t| carcols::CarcolsFile::parse(t).ok()) {
            let mut take = |gone: bool, list: &str| -> Vec<u32> {
                let ids = if gone { setting_ids(&f, list) } else { vec![] };
                ids.iter().for_each(|i| {
                    f.remove(list, *i);
                });
                ids
            };
            let (sirens, lights) = (take(no_siren, "Sirens"), take(no_light, "Lights"));
            base = Some(f.to_string());
            // the car must not point at what is not there any more
            if let Some(cv) = self.metadata.get_mut(CARVARIATIONS) {
                if let Some(v) = CarVariationsMeta::parse(cv).ok().and_then(|c| c.find(&self.name).and_then(|i| c.variation(i))) {
                    let keep = |id: u32, gone: &[u32]| if gone.contains(&id) { 0 } else { id };
                    let ids = carcols::PackageIds { siren: keep(v.siren_settings, &sirens), light: keep(v.light_settings, &lights) };
                    if let Ok(Some(t)) = carcols::set_carvariations_ids(cv, &self.name, ids) {
                        *cv = t;
                    }
                }
            }
        }
        let own_cv = self.metadata.contains_key(CARVARIATIONS);
        // the stock carvariations.meta has to be pointed at what the car's carcols.meta holds
        if siren.is_none() && light.is_none() && (base.is_none() || own_cv) {
            if let Some(t) = base {
                self.metadata.insert(CARCOLS.into(), t);
            }
            return notes;
        }
        let ssla = self.siren_limit.adjuster();
        // id contract: an id set in the Lighting tab wins, 0 = automatic package id
        let ids = carcols::effective_ids(siren.as_ref(), light.as_ref(), &self.name, ssla);
        // a reserved id is an error of the finished package ([`siren_id_errors`]), not a note as well
        let reserved = reserved_siren_text(ids.siren, self.siren_limit);
        notes.extend(carcols::check_ids(ids, ssla).into_iter().filter(|m| Some(m) != reserved.as_ref()));
        let base = base.and_then(|t| carcols::CarcolsFile::parse(&t).map_err(|e| notes.push(format!("the car's own carcols.meta is unreadable ({e}): only the lighting editor's settings are written"))).ok());
        let mut ids = ids;
        let first = |list: &str| base.as_ref().and_then(|f| setting_ids(f, list).first().copied());
        let own_siren = siren.is_none() && base.is_some() && (own_cv || no_siren || first("Sirens").is_some());
        // the lighting editor owns sirens; with only a light setting keep the vanilla 13 copy, or
        // what the car's own files say
        let siren = siren.or_else(|| carcols::vanilla_presets().0.into_iter().find(|s| s.id == 13 && !own_siren));
        if own_siren {
            let cv = self.metadata.get(CARVARIATIONS).and_then(|t| CarVariationsMeta::parse(t).ok());
            ids.siren = match cv {
                Some(c) => c.find(&self.name).and_then(|i| c.variation(i)).map_or(self.siren_id, |v| v.siren_settings),
                None => first("Sirens").unwrap_or(0),
            };
        }
        if light.is_none() {
            // keep the carvariations light id (vanilla 1 for the police template)
            let cv = self.metadata.get(CARVARIATIONS).cloned().unwrap_or_else(|| upfit_meta::carvariations::police_template(&self.name, self.siren_id));
            if let Some(v) = CarVariationsMeta::parse(&cv).ok().and_then(|c| c.find(&self.name).and_then(|i| c.variation(i))) {
                ids.light = first("Lights").filter(|_| !own_cv).unwrap_or(v.light_settings);
            }
        }
        let text = match base {
            Some(f) => own_carcols(f, siren.as_ref(), light.as_ref(), ids),
            None => carcols::package_carcols(siren.as_ref(), light.as_ref(), ids, None),
        };
        self.metadata.insert(CARCOLS.into(), text);
        let cv = self.metadata.get(CARVARIATIONS).cloned().unwrap_or_else(|| upfit_meta::carvariations::police_template(&self.name, self.siren_id));
        match carcols::set_carvariations_ids(&cv, &self.name, ids) {
            Ok(Some(t)) => {
                self.metadata.insert(CARVARIATIONS.into(), t);
            }
            Ok(None) => notes.push(format!("carvariations.meta has no {} entry: siren/light ids not set", self.name)),
            Err(e) => notes.push(format!("carvariations.meta: {e}")),
        }
        notes.push(format!("carcols.meta from the lighting editor: siren id {}, light id {}", ids.siren, ids.light));
        notes
    }
}

/// The ids in one list (`Sirens`, `Lights`) of a carcols.meta.
pub fn setting_ids(f: &upfit_meta::carcols::CarcolsFile, list: &str) -> Vec<u32> {
    let id = |e: &upfit_meta::xml::Element| e.child("id").and_then(|i| i.value()).and_then(upfit_meta::carcols::parse_u32);
    f.doc.root().child(list).map(|l| l.children_named("Item").filter_map(id).collect()).unwrap_or_default()
}

/// The siren setting the car points at when neither its carcols.meta nor the game has it: the
/// emergency lights would stay dark.
pub fn undefined_siren(name: &str, texts: &[(String, String, bool)]) -> Option<u32> {
    let get = |f: &str| texts.iter().find(|t| t.0 == f).map(|t| t.1.as_str());
    let c = CarVariationsMeta::parse(get(CARVARIATIONS)?).ok()?;
    let id = c.variation(c.find(name)?)?.siren_settings;
    let have = setting_ids(&upfit_meta::carcols::CarcolsFile::parse(get(CARCOLS)?).ok()?, "Sirens");
    (!upfit_meta::carcols::VANILLA_SIREN_IDS.contains(&id) && !have.contains(&id)).then_some(id)
}

/// What [`undefined_siren`] means, for people.
pub fn undefined_siren_text(id: u32) -> String {
    format!("carvariations.meta points the car at siren setting {id}, but its carcols.meta has no such setting and neither has the game: the emergency lights stay dark")
}

/// The reserved siren setting id (255, 65535) the car points at or its carcols.meta defines.
pub fn reserved_siren(name: &str, texts: &[(String, String, bool)]) -> Option<u32> {
    let get = |f: &str| texts.iter().find(|t| t.0 == f).map(|t| t.1.as_str());
    let car = get(CARVARIATIONS).and_then(|t| CarVariationsMeta::parse(t).ok()).and_then(|c| c.variation(c.find(name)?)).map(|v| v.siren_settings);
    let own = get(CARCOLS).and_then(|t| upfit_meta::carcols::CarcolsFile::parse(t).ok()).map(|f| setting_ids(&f, "Sirens")).unwrap_or_default();
    car.into_iter().chain(own).find(|id| reserved_siren_text(*id, SirenLimit::GAME).is_some())
}

/// What makes the sirens of a finished package wrong whatever the players have installed: (check id,
/// text for people). `check` and [`build_package`] both ask here.
pub fn siren_id_errors(name: &str, texts: &[(String, String, bool)], limit: SirenLimit) -> Vec<(&'static str, String)> {
    let reserved = reserved_siren(name, texts).and_then(|id| reserved_siren_text(id, limit)).map(|t| ("siren.id.reserved", t));
    let undefined = undefined_siren(name, texts).map(|id| ("siren.id.undefined", undefined_siren_text(id)));
    reserved.into_iter().chain(undefined).collect()
}

/// The car's own carcols.meta with the lighting editor's settings in place of its own. A setting
/// nobody changed keeps its text.
fn own_carcols(mut f: upfit_meta::carcols::CarcolsFile, siren: Option<&upfit_meta::carcols::SirenSetting>, light: Option<&upfit_meta::carcols::LightSetting>, ids: upfit_meta::carcols::PackageIds) -> String {
    if let Some(l) = light {
        setting_ids(&f, "Lights").into_iter().filter(|i| *i != ids.light).for_each(|i| {
            f.remove("Lights", i);
        });
        f.upsert_light(&upfit_meta::carcols::LightSetting { id: ids.light, ..l.clone() });
    }
    if let Some(s) = siren {
        setting_ids(&f, "Sirens").into_iter().filter(|i| *i != ids.siren).for_each(|i| {
            f.remove("Sirens", i);
        });
        f.upsert_siren(&upfit_meta::carcols::SirenSetting { id: ids.siren, ..s.clone() });
    }
    f.to_string()
}

/// [`safe_model_name`] with the name of the field in the message.
pub(crate) fn check_name(field: &str, name: &str) -> Result<(), String> {
    safe_model_name(name).map(|_| ()).map_err(|e| format!("{field}: {e}"))
}

/// Text for one line of a generated file: line breaks and other control characters become spaces
/// (they are not valid in XML and would start a new line in the text files).
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// `<name> (<title>)`, or the name alone without a title.
fn full_title(opts: &PackageOptions) -> String {
    let t = opts.title.trim();
    if t.is_empty() || t.eq_ignore_ascii_case(&opts.name) { opts.name.clone() } else { format!("{} ({t})", opts.name) }
}

/// `.yft` bytes with the lock records, or None when the file already has a lock of its own,
/// which is then left exactly as it is (`note` says so unless it is an Upfit lock).
fn lock_yft(file: &str, bytes: &[u8], info: &upfit_rage::lock::LockInfo, notes: &mut Vec<String>) -> Result<Option<Vec<u8>>, String> {
    use crate::lock::Existing;
    let err = |e: upfit_rage::Error| format!("{file}: cannot be locked: {e}");
    let res = upfit_rage::Resource::from_bytes(bytes).map_err(err)?;
    match crate::lock::existing(&res) {
        Existing::Upfit => return Ok(None),
        Existing::Unreadable => {
            notes.push(format!("{file} carries lock information Upfit cannot read: shipped unchanged, no lock added"));
            return Ok(None);
        }
        Existing::ZModeler => {
            notes.push(format!("{file} was already locked in ZModeler: shipped unchanged"));
            return Ok(None);
        }
        Existing::None => {}
    }
    upfit_rage::Yft::from_resource(res).and_then(|y| crate::lock::seal(&y, info)).map(Some).map_err(err)
}

#[derive(Debug, Clone, Default)]
pub struct PackageReport {
    pub lml_dir: PathBuf,
    pub fivem_dir: PathBuf,
    /// (relative path in the LML package, bytes)
    pub files: Vec<(String, u64)>,
    /// Where a template replaced missing project metadata.
    pub template_files: Vec<String>,
    pub warnings: Vec<String>,
    /// Worth knowing, never a reason for another verdict.
    pub notes: Vec<String>,
    /// Earlier builds moved aside.
    pub parked: Vec<PathBuf>,
    /// Preflight (errors, warnings, infos) over the stream files.
    pub preflight: (usize, usize, usize),
    pub preflight_lines: Vec<String>,
    /// Every script and script-loading manifest line in the package, with its add-on.
    pub scripts: Vec<ScriptUse>,
    /// Left out because the add-on may not ship scripts (each also has a line in `warnings`).
    pub left_out: Vec<ScriptUse>,
}

/// The note when [`PackageOptions::author`] is empty.
pub const NO_AUTHOR: &str = "The package names no author. To set one: --author \"Your name\" on the command line, or the Author field in the app's Export panel.";

impl PackageReport {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.1).sum()
    }
    pub fn verdict(&self) -> &'static str {
        match self.preflight {
            (e, _, _) if e > 0 => "ERRORS",
            (_, w, _) if w > 0 || !self.warnings.is_empty() => "WARNINGS",
            _ => "OK",
        }
    }
}

/// Stream files shipped for `name` (same rule as make_install_layouts.py).
pub fn stream_files(export_dir: &Path, name: &str, any_stream: bool) -> Result<Vec<String>, String> {
    check_name("model name", name)?;
    let all = [format!("{name}.yft"), format!("{name}_hi.yft"), format!("{name}.ytd"), format!("{name}+hi.ytd")];
    let mut out: Vec<String> = if any_stream {
        all.iter().filter(|f| export_dir.join(f).is_file()).cloned().collect()
    } else {
        // a car may live off the game's shared textures: then it has no .ytd ([`missing_textures`])
        let mut v = all[..2].to_vec();
        v.extend(all[2..].iter().filter(|f| export_dir.join(f).is_file()).cloned());
        v
    };
    if any_stream && !out.contains(&all[0]) {
        return Err(format!("missing {name}.yft in {}", export_dir.display()));
    }
    for f in &out {
        if !export_dir.join(f).is_file() {
            return Err(format!("{f} is not in {}. A package needs a folder with an exported car, an Upfit project (.upfit) or the car's .yft", export_dir.display()));
        }
    }
    out.dedup();
    Ok(out)
}

/// For a car without a `.ytd`: the textures its model names that are not in the game's shared
/// dictionaries, sorted. `Err` = the model cannot be read (the preflight says why).
fn missing_textures(yft: &Path) -> Result<Vec<String>, String> {
    use upfit_rage::drawable::ParamValue;
    let y = std::fs::read(yft).map_err(|e| e.to_string()).and_then(|b| upfit_rage::Yft::read(&b).map_err(|e| e.to_string()))?;
    let mut out = std::collections::BTreeSet::new();
    for s in y.fragment.drawable.iter().filter_map(|d| d.base.shader_group.as_ref()).flat_map(|g| &g.shaders) {
        for p in &s.params {
            let ParamValue::Texture(Some(t)) = &p.value else { continue };
            let Some(n) = t.name.as_ref().map(|n| n.to_ascii_lowercase()).filter(|n| !n.is_empty()) else { continue };
            if upfit_rage::validate::shaders::shared_dictionary(&n).is_none() && !n.starts_with("script_rt_") {
                out.insert(n);
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// The four data files with their text: project metadata or the vanilla template.
/// Returns (file, text, from_template).
pub fn data_texts(opts: &PackageOptions) -> Vec<(String, String, bool)> {
    let name = &opts.name;
    let mut out = vec![];
    let siren_for_carcols = opts
        .metadata
        .get(CARVARIATIONS)
        .and_then(|t| CarVariationsMeta::parse(t).ok())
        .and_then(|c| c.find(name).and_then(|i| c.variation(i)))
        .map(|v| v.siren_settings)
        .unwrap_or(opts.siren_id);
    for (file, _) in DATA_FILES {
        let (text, tmpl) = match opts.metadata.get(*file) {
            Some(t) => (t.clone(), false),
            // the car points at a siren setting of the game (or at none) and brought no carcols.meta:
            // a stock copy under that id would change the game's own setting
            None if *file == CARCOLS && opts.metadata.contains_key(CARVARIATIONS) && upfit_meta::carcols::VANILLA_SIREN_IDS.contains(&siren_for_carcols) => (upfit_meta::carcols::CarcolsFile::new_empty().to_string(), false),
            None => (
                match *file {
                    VEHICLES => upfit_meta::vehicles::police_template(name),
                    HANDLING => upfit_meta::handling::police_template(name),
                    CARVARIATIONS => upfit_meta::carvariations::police_template(name, opts.siren_id),
                    _ => template::carcols_fallback(name, siren_for_carcols),
                },
                true,
            ),
        };
        out.push((file.to_string(), text, tmpl));
    }
    // display names: empty gameName / vehicleMakeName keys filled
    if let Some(n) = &opts.names {
        for (_, text, _) in out.iter_mut().filter(|t| t.0 == VEHICLES) {
            *text = crate::names::plan(text, name, n).vehicles;
        }
    }
    // mod kits: <Kits> merged into carcols.meta, kit names linked in carvariations
    if let Some(k) = opts.kits.as_ref().filter(|k| !k.kits.is_empty()) {
        for (file, text, _) in out.iter_mut() {
            if file == CARCOLS {
                if let Ok(t) = upfit_meta::kits::merge_kits(text, k) {
                    *text = t;
                }
            } else if file == CARVARIATIONS {
                let names: Vec<String> = k.kits.iter().map(|x| x.kit_name.clone()).collect();
                if let Ok(Some(t)) = upfit_meta::kits::link_kits(text, name, &names) {
                    *text = t;
                }
            }
        }
    }
    out
}

/// Mod model files (`<model>.yft`) the package ships for its kits, and the models whose file
/// is missing in the export folder.
pub fn kit_stream_files(opts: &PackageOptions) -> (Vec<String>, Vec<String>) {
    let mut have = vec![];
    let mut missing = vec![];
    let Some(k) = &opts.kits else { return (have, missing) };
    let mut seen = std::collections::BTreeSet::new();
    for (_, m) in k.model_names() {
        if !seen.insert(m.to_ascii_lowercase()) {
            continue;
        }
        let f = format!("{m}.yft");
        if opts.export_dir.join(&f).is_file() {
            have.push(f);
        } else {
            missing.push(m);
        }
    }
    (have, missing)
}

/// Consistency checks across the data files (names, ids, dialect).
pub fn check_texts(name: &str, texts: &[(String, String, bool)]) -> (Vec<String>, Vec<String>) {
    let mut errors = vec![];
    let mut warns = vec![];
    let get = |f: &str| texts.iter().find(|t| t.0 == f).map(|t| t.1.as_str());
    for (f, t, _) in texts {
        if let Err(e) = check_meta_arrays(t) {
            errors.push(format!("{f}: {e}"));
        }
    }
    let mut handling_id = None;
    if let Some(t) = get(VEHICLES) {
        match VehiclesMeta::parse(t) {
            Ok(v) => {
                let names = v.model_names();
                match names.iter().position(|m| m.eq_ignore_ascii_case(name)) {
                    None => errors.push(format!("vehicles.meta has no model {name} (models: {})", names.join(", "))),
                    Some(i) => {
                        if v.get(i, "txdName").map(|t| t.eq_ignore_ascii_case(name)) != Some(true) {
                            warns.push(format!("vehicles.meta txdName {:?} != {name}: the model's own .ytd will not be used", v.get(i, "txdName").unwrap_or_default()));
                        }
                        if v.get(i, "audioNameHash").unwrap_or_default().is_empty() {
                            warns.push("vehicles.meta audioNameHash is empty: an add-on model has no engine audio of its own (set e.g. police)".into());
                        }
                        handling_id = v.get(i, "handlingId");
                    }
                }
            }
            Err(e) => errors.push(format!("vehicles.meta: {e}")),
        }
    }
    if let (Some(t), Some(hid)) = (get(HANDLING), handling_id.as_ref()) {
        match HandlingMeta::parse(t) {
            // a handling of the game needs no entry of its own
            Ok(h) if h.find(hid).is_none() && !upfit_meta::vanilla::vehicles().iter().any(|v| v.handling.eq_ignore_ascii_case(hid)) => warns.push(format!("handling.meta has no handlingName {hid} (vehicles.meta handlingId); the game falls back to a default")),
            Ok(_) => {}
            Err(e) => errors.push(format!("handling.meta: {e}")),
        }
    }
    let carcols = get(CARCOLS).and_then(|t| upfit_meta::carcols::CarcolsFile::parse(t).ok());
    let has = |list: &str, id: u32| carcols.as_ref().is_some_and(|c| setting_ids(c, list).contains(&id));
    let mut light = 0;
    if let Some(t) = get(CARVARIATIONS) {
        match CarVariationsMeta::parse(t) {
            Ok(c) => match c.find(name).and_then(|i| c.variation(i)) {
                None => errors.push(format!("carvariations.meta has no entry for {name}")),
                Some(v) => {
                    if v.colors.is_empty() {
                        warns.push("carvariations.meta: no colour combination (paint falls back to colour 0 = black)".into());
                    }
                    light = v.light_settings;
                    if v.siren_settings <= 13 && v.siren_settings != 0 && has("Sirens", v.siren_settings) {
                        warns.push(format!("sirenSettings {} is a vanilla id: carcols.meta would replace a vanilla siren setting", v.siren_settings));
                    }
                }
            },
            Err(e) => errors.push(format!("carvariations.meta: {e}")),
        }
    }
    // a siren setting that is missing is an error of the finished package: [`undefined_siren`]
    if carcols.is_some() && light != 0 && !upfit_meta::carcols::is_game_light_id(light) && !has("Lights", light) {
        warns.push(format!("carcols.meta defines no light setting {light} (carvariations lightSettings)"));
    }
    (errors, warns)
}

/// Livery numbers the shipped `.ytd` lacks ([`crate::liveries`]). A dictionary that cannot be read
/// is the preflight's business.
fn livery_warnings(opts: &PackageOptions, texts: &[(String, String, bool)]) -> Vec<String> {
    let file = opts.export_dir.join(format!("{}.ytd", opts.name));
    let Some(y) = std::fs::read(file).ok().and_then(|b| upfit_rage::Ytd::read(&b).ok()) else { return vec![] };
    let asked = texts
        .iter()
        .find(|t| t.0 == CARVARIATIONS)
        .and_then(|t| CarVariationsMeta::parse(&t.1).ok())
        .and_then(|c| c.find(&opts.name).and_then(|i| c.variation(i)))
        .map_or(0, |v| crate::liveries::asked(&v));
    let sets = crate::liveries::sets(y.dictionary.textures.iter().map(|t| t.name()));
    crate::liveries::missing(&sets, asked).into_iter().map(|(_, m)| m).collect()
}

/// Move `path` to `<park_root>/<kind>_<basename>_<n>` (never delete).
pub fn park(path: &Path, park_root: &Path, kind: &str) -> std::io::Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(park_root)?;
    let base = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut k = 0;
    let dst = loop {
        let d = park_root.join(format!("{kind}_{base}_{k}"));
        if !d.exists() {
            break d;
        }
        k += 1;
    };
    std::fs::rename(path, &dst)?;
    Ok(Some(dst))
}

pub fn install_xml(opts: &PackageOptions) -> String {
    install_xml_with(opts, false)
}

/// LML package folder whose files LML copies into the GTA V folder on install
/// (archived LML wiki "Install.xml", section *Resource Folder*: "probably most useful for ELS cars
/// to move the light settings to the right place"). Contributors put single-player plugin
/// configs below it (`gamefiles/plugins/DLS/<model>.xml`).
pub const LML_GAME_FOLDER: &str = "gamefiles";

/// True when a contributed LML file sits below [`LML_GAME_FOLDER`].
pub fn uses_game_folder(files: &[ContributedFile]) -> bool {
    files.iter().any(|f| f.layout == PackageLayout::Lml && f.path.to_ascii_lowercase().starts_with(&format!("{LML_GAME_FOLDER}/")))
}

/// install.xml; with `game_folder` a `<ResourceFolders><GameFolder>gamefiles</GameFolder>`
/// block follows `</Addons>` (only then: packages without such files are byte-identical).
pub fn install_xml_with(opts: &PackageOptions, game_folder: bool) -> String {
    let name = &opts.name;
    let lml: Vec<String> = DATA_FILES.iter().map(|(f, ty)| format!("      <DataFile type=\"{ty}\">data/{f}</DataFile>")).collect();
    let xml = |s: &str| upfit_meta::xml::escape_text(&one_line(s));
    let folders = if game_folder { format!("  <ResourceFolders>\n    <GameFolder>{LML_GAME_FOLDER}</GameFolder>\n  </ResourceFolders>\n") } else { String::new() };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<EasyInstall>\n  <Name>{}</Name>\n  <Author>{}</Author>\n  <Version>{}</Version>\n  <Link></Link>\n  <Metadata></Metadata>\n  <Addons>\n    <Addon name=\"{name}\">\n      <StreamingFiles>stream</StreamingFiles>\n{}\n    </Addon>\n  </Addons>\n{folders}</EasyInstall>\n",
        xml(&full_title(opts)),
        xml(&opts.author),
        xml(&opts.version),
        lml.join("\n"),
        name = upfit_meta::xml::escape_attr(&one_line(name)),
    )
}

pub fn fxmanifest(opts: &PackageOptions) -> String {
    let fx: Vec<String> = DATA_FILES.iter().map(|(f, ty)| format!("data_file '{ty}' 'data/{f}'")).collect();
    format!(
        "fx_version 'cerulean'\ngame 'gta5'\n\ndescription {}\n\nfiles {{\n  'data/*.meta',\n}}\n\n{}\n",
        crate::names::lua(&full_title(opts)),
        fx.join("\n")
    )
}

/// Header for the Asset Library credit renderers.
pub fn credits_header(opts: &PackageOptions) -> upfit_library::CreditsHeader {
    upfit_library::CreditsHeader { name: one_line(&opts.name), title: if full_title(opts) == opts.name { String::new() } else { one_line(&opts.title) }, version: one_line(&opts.version), author: one_line(&opts.author), extra: opts.credits.iter().map(|c| one_line(c)).collect() }
}

/// `README.md` of both layouts (install notes + credits).
pub fn readme_md(opts: &PackageOptions) -> String {
    upfit_library::render_readme_md(&opts.library_credits.clone().unwrap_or_default(), &credits_header(opts))
}

/// Copyable forum post block (BBCode + plain text) for the release thread.
pub fn forum_block(opts: &PackageOptions) -> upfit_library::ForumBlock {
    upfit_library::render_forum_block(&opts.library_credits.clone().unwrap_or_default(), &credits_header(opts))
}

/// Credit warnings: missing credit info / permission not obtained (+ no-FiveM assets when
/// `fivem` is set, as the FiveM resource is built too).
pub fn credit_warnings(opts: &PackageOptions, fivem: bool) -> Vec<String> {
    let Some(c) = &opts.library_credits else { return vec![] };
    let mut w = c.warnings.clone();
    if fivem {
        w.extend(c.fivem_warnings());
    }
    w
}

pub fn credits_txt(opts: &PackageOptions) -> String {
    if let Some(c) = opts.library_credits.as_ref().filter(|c| !c.is_empty()) {
        return upfit_library::render_credits_txt(c, &credits_header(opts));
    }
    let h = credits_header(opts);
    let mut s = format!("{}\nversion {}\n", one_line(&full_title(opts)), h.version);
    if !h.author.trim().is_empty() {
        s.push_str(&format!("\nAuthor: {}\n", h.author));
    }
    if !h.extra.is_empty() {
        s.push_str("\nCredits:\n");
        for c in &h.extra {
            s.push_str(&format!("  - {c}\n"));
        }
    }
    s.push_str("\nBuilt with Upfit (https://github.com/KikisDevelopments/Upfit-Dev).\n");
    s
}

/// Build both layouts. An unsafe model name and errors in the metadata (dialect, missing
/// model) abort before anything is moved or written.
pub fn build_package(opts: &PackageOptions) -> Result<PackageReport, String> {
    let name = &opts.name;
    let mut stream = stream_files(&opts.export_dir, name, opts.any_stream)?;
    let mut no_ytd = None;
    if !stream.contains(&format!("{name}.ytd")) {
        let gone = missing_textures(&opts.export_dir.join(format!("{name}.yft"))).unwrap_or_default();
        let list = gone.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        if !gone.is_empty() && !opts.any_stream {
            return Err(format!("the car has no textures of its own (there is no {name}.ytd), but its materials use {} that the game's shared dictionaries do not have: {list}{}. Put the car's .ytd beside its .yft and import it again, add the textures to the project, or build without them with --any-stream", gone.len(), if gone.len() > 8 { " ..." } else { "" }));
        }
        no_ytd = Some(if gone.is_empty() {
            format!("the car has no textures of its own: the package has no {name}.ytd and relies on the game's shared textures (not tried in the game)")
        } else {
            format!("the package has no {name}.ytd, and {} textures its materials use are nowhere: {list}{}", gone.len(), if gone.len() > 8 { " ..." } else { "" })
        });
    }
    if let Some(k) = &opts.kits {
        for (_, m) in k.model_names() {
            check_name("mod kit model name", &m)?;
        }
    }
    let (kit_files, kit_missing) = kit_stream_files(opts);
    if let Some(f) = kit_files.iter().find(|f| stream.contains(f)) {
        return Err(format!("the car and a mod kit part both write stream/{f}: rename the mod part"));
    }
    stream.extend(kit_files);
    let texts = data_texts(opts);
    let (errors, warnings) = check_texts(name, &texts);
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let mut warnings = warnings;
    warnings.extend(no_ytd);
    for m in kit_missing {
        warnings.push(format!("mod kit model {m}.yft is not in the export folder: the kit lists it but the package does not ship it"));
    }
    warnings.extend(livery_warnings(opts, &texts));
    // the FiveM layout is always built alongside LML
    warnings.extend(credit_warnings(opts, true));
    // add-on contributions: computed before anything is moved or written
    let (mut parts, notes) = collect_contributions(opts);
    warnings.extend(notes);
    // names script of the project (FiveM only); it wins over an add-on's own
    let vehicles = texts.iter().find(|t| t.0 == VEHICLES).map(|t| t.1.as_str()).unwrap_or_default();
    let names = opts.names.as_ref().map(|n| crate::names::plan(vehicles, name, n).entries).filter(|e| !e.is_empty());
    if names.is_some() {
        let own = |f: &ContributedFile| f.layout == PackageLayout::Fivem && same_file_key(&f.path) == crate::names::SCRIPT;
        if parts.iter().any(|p| p.files.iter().any(own)) {
            for p in &mut parts {
                p.files.retain(|f| !own(f));
                p.lines.retain(|l| !l.contains(crate::names::SCRIPT));
            }
            warnings.push(format!("an add-on's {} was left out: the project's display name is already written there", crate::names::SCRIPT));
        }
    }
    let core: Vec<_> = names.iter().map(|_| (PackageLayout::Fivem, crate::names::SCRIPT.to_string())).collect();
    let extra = contrib::check(&parts, &core);
    warnings.extend(extra.warnings.iter().cloned());
    // computed before anything is moved or written
    let mut locked: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    if opts.lock {
        let info = upfit_rage::lock::LockInfo::now(Some(opts.author.as_str()).filter(|a| !a.trim().is_empty()));
        for f in stream.iter().filter(|f| f.to_ascii_lowercase().ends_with(".yft")) {
            let b = std::fs::read(opts.export_dir.join(f)).map_err(|e| format!("{f}: {e}"))?;
            if let Some(l) = lock_yft(f, &b, &info, &mut warnings)? {
                locked.insert(f.clone(), l);
            }
        }
    }
    let mut rep = PackageReport {
        // second layer: whatever the name check lets through stays below the output folder
        lml_dir: contained_join(&opts.out_dir.join("lml"), name)?,
        fivem_dir: contained_join(&opts.out_dir.join("fivem"), name)?,
        warnings,
        template_files: texts.iter().filter(|t| t.2).map(|t| t.0.clone()).collect(),
        scripts: extra.scripts,
        left_out: extra.left_out,
        ..Default::default()
    };
    let park_root = opts.park_dir.clone().unwrap_or_else(|| opts.out_dir.join("parked"));
    let io = |e: std::io::Error| e.to_string();
    // every file is new: the folders of an earlier build were moved away
    let put = |p: PathBuf, b: &[u8]| write_new(&p, b).map_err(|e| format!("writing {}: {e}", p.display()));
    for (kind, base) in [("lml", &rep.lml_dir), ("fivem", &rep.fivem_dir)] {
        if let Some(p) = park(base, &park_root, kind).map_err(io)? {
            rep.parked.push(p);
        }
        std::fs::create_dir_all(base.join("stream")).map_err(io)?;
        std::fs::create_dir_all(base.join("data")).map_err(io)?;
        for f in &stream {
            let dst = base.join("stream").join(f);
            match locked.get(f) {
                Some(b) => put(dst, b)?,
                None => std::fs::copy(opts.export_dir.join(f), dst).map(|_| ()).map_err(io)?,
            }
        }
        for (f, t, _) in &texts {
            put(base.join("data").join(f), t.as_bytes())?;
        }
        put(base.join("CREDITS.txt"), credits_txt(opts).as_bytes())?;
        put(base.join("README.md"), readme_md(opts).as_bytes())?;
    }
    put(rep.lml_dir.join("install.xml"), install_xml_with(opts, uses_game_folder(&extra.files)).as_bytes())?;
    let mut fx = fxmanifest(opts);
    if let Some(entries) = &names {
        fx.push_str(&format!("\n{}\n", crate::names::manifest_line(crate::names::SCRIPT)));
        put(rep.fivem_dir.join(crate::names::SCRIPT), crate::names::script(entries).as_bytes())?;
    }
    if !extra.lines.is_empty() {
        fx.push('\n');
        for l in &extra.lines {
            fx.push_str(l);
            fx.push('\n');
        }
    }
    put(rep.fivem_dir.join("fxmanifest.lua"), fx.as_bytes())?;
    // marker: lets "Install to game" recognise (and park) Upfit test packages
    put(rep.lml_dir.join(crate::game::MARKER), format!("{{\"name\": \"{name}\", \"generator\": \"upfit\"}}\n").as_bytes())?;
    for f in &extra.files {
        let base = if f.layout == PackageLayout::Lml { &rep.lml_dir } else { &rep.fivem_dir };
        let dst = contained_join(base, &f.path)?;
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p).map_err(io)?;
        }
        put(dst, &f.contents)?;
    }
    let mut rels: Vec<String> = stream.iter().map(|f| format!("stream/{f}")).collect();
    rels.extend(texts.iter().map(|t| format!("data/{}", t.0)));
    rels.extend(["install.xml".to_string(), "CREDITS.txt".to_string(), "README.md".to_string()]);
    rels.extend(extra.files.iter().filter(|f| f.layout == PackageLayout::Lml).map(|f| f.path.clone()));
    for r in rels {
        let n = std::fs::metadata(rep.lml_dir.join(&r)).map(|m| m.len()).unwrap_or(0);
        rep.files.push((r, n));
    }
    // preflight over the shipped stream files
    let paths: Vec<PathBuf> = stream.iter().map(|f| rep.lml_dir.join("stream").join(f)).collect();
    let mod_files: std::collections::BTreeSet<String> = kit_stream_files(opts).0.into_iter().map(|f| f.to_ascii_lowercase()).collect();
    match upfit_rage::validate::validate_paths(&paths) {
        Ok(reports) => {
            for r in &reports {
                let fname = r.file.rsplit(['/', '\\']).next().unwrap_or(&r.file).to_string();
                if mod_files.contains(&fname.to_ascii_lowercase()) {
                    // mod part file: whole-vehicle rules vanilla mod parts also trip are Info
                    for f in &r.findings {
                        let sev = if crate::kits::mod_part_rule_expected(&f.rule) { upfit_rage::validate::Severity::Info } else { f.severity };
                        match sev {
                            upfit_rage::validate::Severity::Error => rep.preflight.0 += 1,
                            upfit_rage::validate::Severity::Warn => rep.preflight.1 += 1,
                            _ => rep.preflight.2 += 1,
                        }
                        if sev != upfit_rage::validate::Severity::Info {
                            rep.preflight_lines.push(format!("{fname} {:?} {}: {}", sev, f.rule, f.message));
                        }
                    }
                    continue;
                }
                let (e, w, i) = r.counts();
                rep.preflight.0 += e;
                rep.preflight.1 += w;
                rep.preflight.2 += i;
                for f in r.findings.iter().filter(|f| f.severity != upfit_rage::validate::Severity::Info) {
                    rep.preflight_lines.push(format!("{} {:?} {}: {}", r.file.rsplit(['/', '\\']).next().unwrap_or(&r.file), f.severity, f.rule, f.message));
                }
            }
        }
        Err(e) => rep.warnings.push(format!("preflight could not read the stream files: {e}")),
    }
    if opts.author.trim().is_empty() {
        rep.notes.push(NO_AUTHOR.into());
    }
    for (_, text) in siren_id_errors(name, &texts, opts.siren_limit) {
        rep.preflight.0 += 1;
        rep.preflight_lines.push(format!("Error: {text}"));
    }
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests() {
        let o = PackageOptions::new("x", "abc");
        let i = install_xml(&o);
        // nothing given: the model name, and nobody named as the author
        assert!(i.contains("<Name>abc</Name>\n  <Author></Author>"), "{i}");
        assert!(fxmanifest(&o).contains("description 'abc'"));
        assert!(credits_txt(&o).starts_with("abc\nversion 0.1.0\n\nBuilt with Upfit"), "{}", credits_txt(&o));
        assert!(readme_md(&o).starts_with("# abc\n\nVersion 0.1.0.\n\n## Installation"), "{}", readme_md(&o));
        assert!(!readme_md(&o).contains("Made by") && !readme_md(&o).contains("## Credits"));
        let t = PackageOptions { title: "My Car".into(), author: "Me".into(), ..o.clone() };
        assert!(install_xml(&t).contains("<Name>abc (My Car)</Name>\n  <Author>Me</Author>"));
        assert!(readme_md(&t).contains("Version 0.1.0 by Me.") && credits_txt(&t).contains("Author: Me"));
        assert!(i.contains("<DataFile type=\"CARCOLS_FILE\">data/carcols.meta</DataFile>"));
        assert!(!i.contains("ResourceFolders"));
        let g = install_xml_with(&o, true);
        assert_eq!(g.replace("  <ResourceFolders>\n    <GameFolder>gamefiles</GameFolder>\n  </ResourceFolders>\n", ""), i);
        assert!(fxmanifest(&o).contains("data_file 'VEHICLE_METADATA_FILE' 'data/vehicles.meta'"));
        let t = data_texts(&o);
        assert_eq!(t.len(), 4);
        let (e, w) = check_texts("abc", &t);
        assert!(e.is_empty() && w.is_empty(), "{e:?} {w:?}");
        let (e, _) = check_texts("other", &t);
        assert!(!e.is_empty());
    }
}
