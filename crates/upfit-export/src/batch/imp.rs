//! Batch implementation (see the parent module docs for the contract).

use super::*;
use crate::contrib::{check, Checked, Part, ScriptUse};
use crate::package::{build_package, ContributedFile, PackageLayout, PackageOptions};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use upfit_library::safe_path::{contained_join, safe_file_name, write_new};
use upfit_meta::xml::{Document, Element, Node};
use upfit_project::store as pstore;
use upfit_project::BlobHash;
use upfit_scene::Scene;

fn is_project_dir(p: &Path) -> bool {
    p.is_dir() && p.join(pstore::SCENE_FILE).is_file()
}

fn skip_dir_name(n: &str) -> bool {
    n.starts_with('.') || n.eq_ignore_ascii_case("parked") || n.eq_ignore_ascii_case("target") || n.eq_ignore_ascii_case("history")
}

pub(super) fn collect_inputs(paths: &[PathBuf]) -> Result<Vec<BatchInput>, String> {
    fn walk(p: &Path, out: &mut Vec<BatchInput>, top: bool) -> Result<(), String> {
        if is_project_dir(p) {
            out.push(BatchInput { path: p.to_path_buf(), kind: BatchInputKind::Project, name: None });
        } else if p.is_dir() {
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if !top && skip_dir_name(&name) {
                return Ok(());
            }
            let mut ents: Vec<PathBuf> = std::fs::read_dir(p).map_err(|e| format!("{}: {e}", p.display()))?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            ents.sort();
            for e in ents {
                walk(&e, out, false)?;
            }
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("z3d")) {
            out.push(BatchInput { path: p.to_path_buf(), kind: BatchInputKind::Z3d, name: None });
        }
        Ok(())
    }
    let mut out = vec![];
    for p in paths {
        if !p.exists() {
            return Err(format!("{}: no such file or directory", p.display()));
        }
        walk(p, &mut out, true)?;
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    Ok(out)
}

/// `Foo Bar.upfit` -> `foobar`; only `[a-z0-9_]`, never empty.
pub(super) fn sanitize(stem: &str) -> String {
    let s: String = stem.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if s.is_empty() {
        "vehicle".into()
    } else {
        s
    }
}

fn stem(p: &Path) -> String {
    let f = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let f = f.strip_suffix(".upfit").or_else(|| f.strip_suffix(".UPFIT")).map(str::to_string).unwrap_or_else(|| p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
    sanitize(&f)
}

/// Committed scene.json of a project, read only: (doc text without `state`, props).
fn project_doc(p: &Path) -> Result<(Vec<u8>, upfit_project::doc::SceneDoc), String> {
    let path = p.join(pstore::SCENE_FILE);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: not a valid scene.json ({e})", path.display()))?;
    if let Some(o) = v.as_object_mut() {
        o.remove("state");
    }
    let canon = serde_json::to_vec(&v).map_err(|e| e.to_string())?;
    let doc = pstore::read_doc(&path).map_err(|e| e.to_string())?;
    Ok((canon, doc))
}

/// Name an input will build under (without loading meshes). It becomes a folder and file names, so
/// an unsafe one is an error here, before anything is joined.
pub(super) fn resolve_name(input: &BatchInput) -> Result<String, String> {
    use crate::package::check_name;
    if let Some(n) = input.name.as_ref().filter(|n| !n.trim().is_empty()) {
        check_name("model name", n.trim())?;
        return Ok(n.trim().to_string());
    }
    let from_file = || {
        let n = stem(&input.path);
        check_name("model name from the file name", &n).map(|_| n)
    };
    match input.kind {
        BatchInputKind::Z3d => from_file(),
        BatchInputKind::Project => {
            let (_, doc) = project_doc(&input.path)?;
            match upfit_meta::template::model_name(&upfit_meta::template::from_props(&doc.props)) {
                Some(n) => check_name("vehicles.meta modelName", &n).map(|_| n),
                None => from_file(),
            }
        }
    }
}

/// `lock` = the lock this item is built with: the run-wide one or the project's own.
fn options_key(opts: &BatchOptions, lock: bool) -> String {
    // only named when set, so stamps of earlier unlocked builds stay valid
    format!("author={:?};version={:?}{}", opts.author, opts.version, if lock { ";lock" } else { "" })
}

struct Loaded {
    scene: Scene,
    hash: String,
    /// `BatchOptions::lock`, or the project's own `upfit.meta.lock`.
    lock: bool,
    /// The project wants a lock and this build cannot make one.
    not_locked: bool,
}

fn load(input: &BatchInput, name: &str, opts: &BatchOptions) -> Result<Loaded, String> {
    let head = |lock: bool| format!("{EXPORTER_VERSION}\n{}\nname={name}\n", options_key(opts, lock)).into_bytes();
    let mut lock = opts.lock;
    let mut not_locked = false;
    let mut h;
    let scene = match input.kind {
        BatchInputKind::Project => {
            let (canon, doc) = project_doc(&input.path)?;
            let own = doc.props.iter().any(|(k, v)| k == upfit_meta::template::PROP_LOCK && v.trim() == "1");
            lock |= own && crate::lock::AVAILABLE;
            not_locked = own && !crate::lock::AVAILABLE;
            h = head(lock);
            h.extend_from_slice(&canon);
            let loaded = pstore::load_scene(&input.path, &doc, true);
            if !loaded.problems.is_empty() {
                return Err(format!("project blobs damaged: {}", loaded.problems.iter().take(3).map(|p| format!("{p:?}")).collect::<Vec<_>>().join("; ")));
            }
            loaded.scene
        }
        BatchInputKind::Z3d => {
            let bytes = std::fs::read(&input.path).map_err(|e| format!("{}: {e}", input.path.display()))?;
            h = head(lock);
            h.extend_from_slice(&bytes);
            let z = upfit_z3d::Z3dFile::from_bytes(&bytes, &input.path.to_string_lossy()).map_err(|e| format!("reading {}: {e}", input.path.display()))?;
            let p = upfit_z3d::Project::load(&z);
            upfit_z3d::project_to_scene(&z, &p)
        }
    };
    Ok(Loaded { scene, hash: BlobHash::of(&h).hex(), lock, not_locked })
}

fn read_stamp(dir: &Path) -> Option<Stamp> {
    serde_json::from_slice(&std::fs::read(dir.join(STAMP_FILE)).ok()?).ok()
}

fn failed(input: &BatchInput, name: &str, out_dir: PathBuf, reason: String, t: Instant) -> BatchItemResult {
    BatchItemResult {
        input: input.path.clone(),
        kind: input.kind,
        name: name.to_string(),
        status: BatchStatus::Failed,
        reason: Some(reason),
        warnings: vec![],
        notes: vec![],
        preflight: [0; 3],
        validator_errors: 0,
        out_dir,
        files: vec![],
        total_bytes: 0,
        duration_ms: t.elapsed().as_millis() as u64,
        hash: String::new(),
    }
}

pub(super) fn build_one(input: &BatchInput, opts: &BatchOptions) -> BatchItemResult {
    let t = Instant::now();
    let name = match resolve_name(input) {
        Ok(n) => n,
        Err(e) => return failed(input, "", opts.out_root.clone(), e, t),
    };
    // a panic in the exporter must not take the batch down
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_named(input, &name, opts, t))) {
        Ok(r) => r,
        Err(p) => {
            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "unknown panic".into());
            failed(input, &name, opts.out_root.join(&name), format!("exporter panicked: {msg}"), t)
        }
    }
}

fn build_named(input: &BatchInput, name: &str, opts: &BatchOptions, t: Instant) -> BatchItemResult {
    // second layer after resolve_name: the folder stays below the output folder
    let out_dir = match contained_join(&opts.out_root, name) {
        Ok(d) => d,
        Err(e) => return failed(input, name, opts.out_root.clone(), format!("output folder {e}"), t),
    };
    let mut loaded = match load(input, name, opts) {
        Ok(l) => l,
        Err(e) => return failed(input, name, out_dir, e, t),
    };
    let mut contributors = vec![];
    if let Some(a) = &opts.addons {
        contributors = a.0.car(name, &loaded.scene);
        let f = a.0.fingerprint(name);
        if !f.is_empty() {
            loaded.hash = BlobHash::of(format!("{}\naddons={f}", loaded.hash).as_bytes()).hex();
        }
    }
    if !opts.force {
        if let Some(st) = read_stamp(&out_dir) {
            let lml = out_dir.join("lml").join(name);
            if st.hash == loaded.hash && st.exporter_version == EXPORTER_VERSION && !st.files.is_empty() && st.files.iter().all(|f| lml.join(f).is_file()) {
                let files: Vec<(String, u64)> = st.files.iter().map(|f| (f.clone(), std::fs::metadata(lml.join(f)).map(|m| m.len()).unwrap_or(0))).collect();
                return BatchItemResult {
                    input: input.path.clone(),
                    kind: input.kind,
                    name: name.to_string(),
                    status: BatchStatus::Skipped,
                    reason: Some("unchanged since the last build (use --force to rebuild)".into()),
                    warnings: vec![],
                    notes: vec![],
                    preflight: [0; 3],
                    validator_errors: 0,
                    total_bytes: files.iter().map(|f| f.1).sum(),
                    files,
                    out_dir,
                    duration_ms: t.elapsed().as_millis() as u64,
                    hash: loaded.hash,
                };
            }
        }
    }
    let mut notes = vec![];
    if loaded.not_locked {
        notes.push(crate::lock::NOT_LOCKED.to_string());
    }
    // ---- export (same as `upfit-cli package`: per-shader grouping, geometry collision)
    let lock_author = opts.author.clone().or_else(|| loaded.scene.prop(upfit_meta::template::PROP_AUTHOR).filter(|a| !a.trim().is_empty()).map(str::to_string));
    let eo = crate::ExportOptions { name: name.to_string(), grouping: crate::mesh::Grouping::PerShader, box_collision: false, lock: loaded.lock, lock_author };
    let x = match crate::export_vehicle(&loaded.scene, &eo) {
        Ok(x) => x,
        Err(e) => return failed(input, name, out_dir, format!("export failed: {e}"), t),
    };
    notes.extend(x.report.warnings.iter().map(|w| format!("export: {w}")));
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        return failed(input, name, out_dir.clone(), format!("{}: {e}", out_dir.display()), t);
    }
    for (n, b) in &x.files {
        if let Err(e) = std::fs::write(out_dir.join(n), b) {
            return failed(input, name, out_dir.clone(), format!("writing {n}: {e}"), t);
        }
    }
    // ---- package
    let mut o = PackageOptions::new(&out_dir, name);
    o.out_dir = out_dir.clone();
    notes.extend(o.apply_scene_props(&loaded.scene.props));
    if let Some(a) = &opts.author {
        o.author = a.clone();
    }
    o.lock = loaded.lock;
    o.contributors = crate::package::Contributors(contributors);
    if let Some(v) = &opts.version {
        o.version = v.clone();
    }
    let rep = match build_package(&o) {
        Ok(r) => r,
        Err(e) => return failed(input, name, out_dir, format!("package failed: {e}"), t),
    };
    let mut warnings = rep.warnings.clone();
    notes.extend(rep.scripts.iter().map(|s| s.to_string()));
    notes.extend(rep.notes.iter().cloned());
    warnings.extend(rep.preflight_lines.iter().map(|l| format!("preflight: {l}")));
    let status = if rep.preflight.0 > 0 {
        BatchStatus::Failed
    } else if rep.preflight.1 > 0 || !rep.warnings.is_empty() {
        BatchStatus::Warnings
    } else {
        BatchStatus::Ok
    };
    let reason = (status == BatchStatus::Failed).then(|| format!("{} preflight error(s)", rep.preflight.0));
    if status != BatchStatus::Failed {
        let st = Stamp { hash: loaded.hash.clone(), exporter_version: EXPORTER_VERSION.into(), input: input.path.clone(), files: rep.files.iter().map(|f| f.0.clone()).collect() };
        if let Err(e) = std::fs::write(out_dir.join(STAMP_FILE), serde_json::to_vec_pretty(&st).unwrap_or_default()) {
            warnings.push(format!("could not write the skip stamp: {e}"));
        }
    } else {
        // a failed build must never be skipped next time
        let _ = crate::package::park(&out_dir.join(STAMP_FILE), &out_dir.join("parked"), "stamp");
    }
    BatchItemResult {
        input: input.path.clone(),
        kind: input.kind,
        name: name.to_string(),
        status,
        reason,
        warnings,
        notes,
        preflight: [rep.preflight.0, rep.preflight.1, rep.preflight.2],
        validator_errors: rep.preflight.0,
        out_dir,
        total_bytes: rep.total_bytes(),
        files: rep.files.clone(),
        duration_ms: t.elapsed().as_millis() as u64,
        hash: loaded.hash,
    }
}

fn counts(items: &[BatchItemResult]) -> BatchCounts {
    let mut c = BatchCounts::default();
    for i in items {
        match i.status {
            BatchStatus::Ok => c.ok += 1,
            BatchStatus::Warnings => c.warnings += 1,
            BatchStatus::Failed => c.failed += 1,
            BatchStatus::Skipped => c.skipped += 1,
        }
    }
    c
}

/// Show the add-ons that write files for a whole fleet every car they have data in. One car is in
/// memory at a time; a car that does not load is reported when it is built.
fn fleet_pass(inputs: &[BatchInput], names: &[Result<String, String>], addons: &dyn BatchAddons, opts: &BatchOptions) {
    let mut any = false;
    for (i, name) in inputs.iter().zip(names) {
        if opts.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return;
        }
        let (BatchInputKind::Project, Ok(name)) = (i.kind, name) else { continue };
        let Ok((_, doc)) = project_doc(&i.path) else { continue };
        if addons.wants_fleet(&doc.props) {
            addons.fleet_car(name, &pstore::load_scene(&i.path, &doc, false).scene);
            any = true;
        }
    }
    if any {
        addons.fleet_ready(&names.iter().flatten().cloned().collect::<Vec<_>>());
    }
}

/// The name of every input. Two inputs building the same name would overwrite each other: only the
/// first one keeps it.
fn unique_names(inputs: &[BatchInput]) -> Vec<Result<String, String>> {
    let mut names: Vec<Result<String, String>> = inputs.iter().map(resolve_name).collect();
    let mut seen: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (i, n) in names.iter_mut().enumerate() {
        if let Ok(name) = n {
            let key = name.to_ascii_lowercase();
            if let Some(first) = seen.get(&key) {
                *n = Err(format!("name {name} is already built from {} (set a distinct model name)", first.display()));
            } else {
                seen.insert(key, inputs[i].path.clone());
            }
        }
    }
    names
}

pub(super) fn scripts_left_out(inputs: &[BatchInput], opts: &BatchOptions) -> Vec<ScriptUse> {
    let Some(addons) = opts.addons.as_ref().map(|a| &*a.0) else { return vec![] };
    let names = unique_names(inputs);
    if names.iter().flatten().count() > 1 {
        fleet_pass(inputs, &names, addons, opts);
    }
    let mut out: Vec<ScriptUse> = vec![];
    let mut cars = vec![];
    for (i, name) in inputs.iter().zip(&names) {
        if opts.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return vec![];
        }
        // a project that does not load is reported when it is built; a .z3d has no add-on data
        let (BatchInputKind::Project, Ok(name)) = (i.kind, name) else { continue };
        let Ok((_, doc)) = project_doc(&i.path) else { continue };
        let c = addons.car(name, &pstore::load_scene(&i.path, &doc, false).scene);
        if !c.is_empty() {
            out.extend(crate::package::scripts_left_out(&crate::package::Contributors(c), name));
        }
        cars.push(name.clone());
    }
    if let Some(pack) = opts.fivem_pack.as_ref().filter(|n| !n.trim().is_empty() && !cars.is_empty()) {
        out.extend(check(&pack_parts(addons.pack(pack.trim(), &cars)), &[]).left_out);
    }
    let mut seen = BTreeSet::new();
    out.retain(|u| seen.insert((u.addon.clone(), u.layout as u8, u.what.clone())));
    out
}

/// A pack's add-on files by owner, as [`check`] takes them.
fn pack_parts(x: PackContribution) -> Vec<Part> {
    let part = |addon: String, scripts_allowed, files: Vec<(String, Vec<u8>)>, lines| Part {
        addon,
        scripts_allowed,
        files: files.into_iter().map(|(path, contents)| ContributedFile { layout: PackageLayout::Fivem, path, contents }).collect(),
        lines,
    };
    let mut parts = vec![];
    if !x.files.is_empty() || !x.fxmanifest_lines.is_empty() {
        parts.push(part("(not named)".into(), false, x.files, x.fxmanifest_lines));
    }
    parts.extend(x.parts.into_iter().map(|p| part(p.addon, p.scripts_allowed, p.files, p.fxmanifest_lines)));
    parts
}

pub(super) fn run_batch(inputs: &[BatchInput], opts: &BatchOptions, progress: &(dyn Fn(&BatchProgress) + Sync)) -> BatchReport {
    let t = Instant::now();
    let started = upfit_project::time::now_rfc3339();
    let total = inputs.len();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let threads = if opts.threads == 0 { cores.min(4) } else { opts.threads.min(8) }.max(1).min(total.max(1));
    let names = unique_names(inputs);
    let _ = std::fs::create_dir_all(&opts.out_root);
    if let Some(a) = opts.addons.as_ref().filter(|_| names.iter().flatten().count() > 1) {
        fleet_pass(inputs, &names, &*a.0, opts);
    }
    let slots: Mutex<Vec<Option<BatchItemResult>>> = Mutex::new(vec![None; total]);
    let next = AtomicUsize::new(0);
    let cancelled = || opts.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= total {
                    break;
                }
                let input = &inputs[i];
                let t0 = Instant::now();
                let r = match &names[i] {
                    _ if cancelled() => {
                        let mut r = failed(input, names[i].as_deref().unwrap_or(""), opts.out_root.clone(), "cancelled".into(), t0);
                        r.status = BatchStatus::Skipped;
                        r
                    }
                    Err(e) => failed(input, "", opts.out_root.clone(), e.clone(), t0),
                    Ok(name) => {
                        progress(&BatchProgress::Started { index: i, total, name: name.clone() });
                        let mut inp = input.clone();
                        inp.name = Some(name.clone());
                        build_one(&inp, opts)
                    }
                };
                progress(&BatchProgress::Finished { index: i, total, result: r.clone() });
                slots.lock().unwrap()[i] = Some(r);
            });
        }
    });
    let items: Vec<BatchItemResult> = slots.into_inner().unwrap().into_iter().map(|r| r.expect("every slot filled")).collect();
    let fivem_pack = opts.fivem_pack.as_ref().filter(|n| !n.trim().is_empty()).map(|n| {
        progress(&BatchProgress::Pack { name: n.clone() });
        build_fivem_pack(&items, &opts.out_root, n.trim(), opts.addons.as_ref().map(|a| &*a.0))
    });
    let c = counts(&items);
    let rep = BatchReport {
        format: BATCH_REPORT_FORMAT,
        exporter_version: EXPORTER_VERSION.into(),
        started,
        duration_ms: t.elapsed().as_millis() as u64,
        out_root: opts.out_root.clone(),
        threads,
        counts: c,
        items,
        fivem_pack,
    };
    if opts.write_report {
        let _ = std::fs::write(opts.out_root.join(REPORT_FILE), rep.to_json());
    }
    progress(&BatchProgress::Done { counts: c });
    rep
}

// ------------------------------------------------------------------ FiveM pack --

/// Root-level containers whose `<Item>` children are merged, per data file.
fn item_lists(e: &Element) -> Vec<String> {
    e.elements().filter(|c| c.elements().any(|x| x.name == "Item") || c.children.is_empty() || c.self_closing).map(|c| c.name.clone()).collect()
}

fn items_of<'a>(root: &'a Element, list: &str) -> Vec<&'a Element> {
    root.child(list).map(|l| l.elements().filter(|x| x.name == "Item").collect()).unwrap_or_default()
}

fn value_of(item: &Element, field: &str) -> Option<String> {
    let c = item.child(field)?;
    c.attr("value").map(str::to_string).or_else(|| Some(c.text_trim()))
}

/// Key that must be unique per list (None = no uniqueness rule).
fn item_key(file: &str, list: &str, item: &Element) -> Option<String> {
    let k = match (file, list) {
        ("vehicles.meta", "InitDatas") => value_of(item, "modelName"),
        ("vehicles.meta", "txdRelationships") => value_of(item, "child"),
        ("handling.meta", "HandlingData") => value_of(item, "handlingName"),
        ("carvariations.meta", "variationData") => value_of(item, "modelName"),
        ("carcols.meta", "Sirens") | ("carcols.meta", "Lights") | ("carcols.meta", "Kits") => value_of(item, "id").or_else(|| value_of(item, "kitName")),
        _ => None,
    }?;
    Some(k.to_ascii_lowercase())
}

/// Merge one data file across cars. Returns (text, clashes, notes).
pub(super) fn merge_meta(file: &str, cars: &[(String, String)]) -> (Option<String>, Vec<String>, Vec<String>) {
    let mut clashes = vec![];
    let mut notes = vec![];
    let mut base: Option<Document> = None;
    // (list, key) -> (car, item xml)
    let mut seen: BTreeMap<(String, String), (String, String)> = BTreeMap::new();
    for (car, text) in cars {
        let doc = match Document::parse(text) {
            Ok(d) => d,
            Err(e) => {
                clashes.push(format!("{car}: {file} does not parse ({e}); not merged"));
                continue;
            }
        };
        let lists = item_lists(doc.root());
        let mut keep: BTreeMap<String, Vec<Element>> = BTreeMap::new();
        for l in &lists {
            for it in items_of(doc.root(), l) {
                if let Some(k) = item_key(file, l, it) {
                    let xml = it.to_xml();
                    match seen.get(&(l.clone(), k.clone())) {
                        Some((other, x)) if *x == xml => {
                            notes.push(format!("{file} {l} {k}: identical in {other} and {car}, kept once"));
                            continue;
                        }
                        Some((other, _)) => {
                            let what = if file == "carcols.meta" { format!("{} id {k}", if l == "Sirens" { "siren setting" } else { "light setting" }) } else { format!("{l} {k}") };
                            clashes.push(format!("{file}: {what} is defined by both {other} and {car} with different content"));
                            continue;
                        }
                        None => {
                            seen.insert((l.clone(), k), (car.clone(), xml));
                        }
                    }
                }
                keep.entry(l.clone()).or_default().push(it.clone());
            }
        }
        match &mut base {
            None => {
                let mut d = doc.clone();
                // first car: keep only its non-clashing items (all of them)
                set_lists(&mut d, &keep);
                base = Some(d);
            }
            Some(b) => {
                let nl = b.newline();
                let root = b.root_mut();
                for (l, items) in keep {
                    let ind = root.child(&l).and_then(|x| x.child_indent()).unwrap_or_else(|| "    ".into());
                    if root.child(&l).is_none() {
                        root.insert_element_after(None, Element::new(l.clone()), nl);
                    }
                    let list = root.child_mut(&l).unwrap();
                    let own = list.closing_indent().unwrap_or_else(|| "  ".into());
                    let mut all: Vec<Element> = list.elements().cloned().collect();
                    all.extend(items);
                    list.set_element_children(all, &own, &ind, nl);
                }
            }
        }
    }
    let text = base.map(|d| {
        let mut s = String::new();
        if d.bom {
            s.push('\u{feff}');
        }
        for n in &d.nodes {
            match n {
                Node::Element(e) => e.write(&mut s),
                Node::Text(t) | Node::Comment(t) | Node::Raw(t) => s.push_str(t),
            }
        }
        s
    });
    (text, clashes, notes)
}

fn set_lists(d: &mut Document, keep: &BTreeMap<String, Vec<Element>>) {
    let nl = d.newline();
    let root = d.root_mut();
    for (l, items) in keep {
        if let Some(list) = root.child_mut(l) {
            let ind = list.child_indent().unwrap_or_else(|| "    ".into());
            let own = list.closing_indent().unwrap_or_else(|| "  ".into());
            list.set_element_children(items.clone(), &own, &ind, nl);
        }
    }
}

/// Cars with one gameName: the game shows them under one name, and scripts that go by it (LVC)
/// cannot tell them apart.
fn shared_game_names(vehicles: &Path) -> Vec<String> {
    let Some(m) = std::fs::read_to_string(vehicles).ok().and_then(|t| upfit_meta::vehicles::VehiclesMeta::parse(&t).ok()) else { return vec![] };
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (i, model) in m.model_names().into_iter().enumerate() {
        let g = m.get(i, "gameName").unwrap_or_default().trim().to_string();
        if !g.is_empty() {
            by.entry(g).or_default().push(model);
        }
    }
    by.into_iter().filter(|(_, c)| c.len() > 1).map(|(g, c)| format!("vehicles.meta: {} share the gameName {g}", c.join(", "))).collect()
}

pub(super) fn build_fivem_pack(items: &[BatchItemResult], out_root: &Path, name: &str, addons: Option<&dyn BatchAddons>) -> FivemPackResult {
    let root = out_root.join("fivem-pack");
    let mut r = FivemPackResult { name: name.into(), dir: root.clone(), ..Default::default() };
    // the user types this one: any plain folder name, not only a model name
    let dir = match safe_file_name(name).and_then(|n| contained_join(&root, n)) {
        Ok(_) if name.eq_ignore_ascii_case("parked") => Err("`parked` is the folder for earlier packs".to_string()),
        d => d,
    };
    let dir = match dir {
        Ok(d) => d,
        Err(e) => {
            r.clashes.push(format!("pack name: {e}"));
            return r;
        }
    };
    r.dir = dir.clone();
    // a caller may hand in a report it read from disk
    let built: Vec<&BatchItemResult> = items.iter().filter(|i| i.status != BatchStatus::Failed && crate::package::check_name("", &i.name).is_ok() && i.out_dir.join("fivem").join(&i.name).is_dir()).collect();
    for i in items.iter().filter(|i| i.status == BatchStatus::Failed) {
        r.warnings.push(format!("{} failed: not in the pack", if i.name.is_empty() { i.input.display().to_string() } else { i.name.clone() }));
    }
    if built.is_empty() {
        r.clashes.push("no car built: nothing to pack".into());
        return r;
    }
    let io = |e: std::io::Error| e.to_string();
    let put = |p: PathBuf, b: &[u8]| write_new(&p, b).map_err(|e| format!("writing {}: {e}", p.display()));
    let run = || -> Result<FivemPackResult, String> {
        let mut r = r.clone();
        // display names: each car's names script under its own file name
        let mut scripts = vec![];
        for i in &built {
            let src = i.out_dir.join("fivem").join(&i.name).join(crate::names::SCRIPT);
            if let Some(t) = std::fs::read_to_string(src).ok().filter(|t| crate::names::is_ours(t)) {
                scripts.push((format!("vehicle_names_{}.lua", i.name), t));
            }
        }
        // add-ons: held to the rules before the earlier pack is moved or anything is written
        let mut extra = Checked::default();
        if let Some(a) = addons {
            let cars: Vec<String> = built.iter().map(|i| i.name.clone()).collect();
            let x = a.pack(name, &cars);
            r.clashes.extend(x.clashes);
            r.warnings.extend(x.warnings);
            let parts = pack_parts(PackContribution { warnings: vec![], clashes: vec![], ..x });
            let core: Vec<_> = scripts.iter().map(|s| (PackageLayout::Fivem, s.0.clone())).collect();
            extra = check(&parts, &core);
            r.warnings.append(&mut extra.warnings);
            r.scripts = std::mem::take(&mut extra.scripts);
            r.left_out = std::mem::take(&mut extra.left_out);
        }
        if let Some(p) = crate::package::park(&dir, &root.join("parked"), "fivem").map_err(io)? {
            r.warnings.push(format!("previous pack parked: {}", p.display()));
        }
        std::fs::create_dir_all(dir.join("stream")).map_err(io)?;
        std::fs::create_dir_all(dir.join("data")).map_err(io)?;
        let mut stream_seen: BTreeSet<String> = BTreeSet::new();
        let mut credits = String::new();
        for i in &built {
            let src = i.out_dir.join("fivem").join(&i.name);
            r.cars.push(i.name.clone());
            let mut files: Vec<PathBuf> = std::fs::read_dir(src.join("stream")).map_err(io)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            files.sort();
            for f in files {
                let n = f.file_name().unwrap().to_string_lossy().to_string();
                if !stream_seen.insert(n.to_ascii_lowercase()) {
                    r.clashes.push(format!("stream file {n} exists in two cars ({})", i.name));
                    continue;
                }
                std::fs::copy(&f, dir.join("stream").join(&n)).map_err(io)?;
            }
            if let Ok(c) = std::fs::read_to_string(src.join("CREDITS.txt")) {
                credits.push_str(&format!("==== {} ====\n{}\n", i.name, c.trim_end()));
            }
        }
        for (file, _) in upfit_meta::template::DATA_FILES {
            let cars: Vec<(String, String)> = built.iter().filter_map(|i| std::fs::read_to_string(i.out_dir.join("fivem").join(&i.name).join("data").join(file)).ok().map(|t| (i.name.clone(), t))).collect();
            let (text, clashes, notes) = merge_meta(file, &cars);
            r.clashes.extend(clashes);
            r.warnings.extend(notes);
            if let Some(t) = text {
                std::fs::write(dir.join("data").join(file), t).map_err(io)?;
            }
        }
        r.warnings.extend(shared_game_names(&dir.join("data").join(upfit_meta::template::VEHICLES)));
        // carcols id range rules for every siren / light id in the pack
        if let Ok(t) = std::fs::read_to_string(dir.join("data").join(upfit_meta::template::CARCOLS)) {
            if let Ok(d) = Document::parse(&t) {
                for (l, is_siren) in [("Sirens", true), ("Lights", false)] {
                    for it in items_of(d.root(), l) {
                        if let Some(id) = value_of(it, "id").and_then(|v| upfit_meta::carcols::parse_u32(&v)) {
                            let ids = if is_siren { upfit_meta::carcols::PackageIds { siren: id, light: 200 } } else { upfit_meta::carcols::PackageIds { siren: 200, light: id } };
                            r.warnings.extend(upfit_meta::carcols::check_ids(ids, false));
                        }
                    }
                }
            }
        }
        let mut o = PackageOptions::new(&dir, name);
        o.title = format!("{} cars: {}", r.cars.len(), r.cars.join(", "));
        let mut fx = crate::package::fxmanifest(&o);
        let mut lines = vec![];
        for (file, t) in scripts {
            put(dir.join(&file), t.as_bytes())?;
            lines.push(crate::names::manifest_line(&file));
        }
        if !lines.is_empty() {
            fx.push_str(&format!("\n{}\n", lines.join("\n")));
        }
        for f in extra.files {
            let dst = contained_join(&dir, &f.path)?;
            std::fs::create_dir_all(dst.parent().unwrap_or(&dir)).map_err(io)?;
            put(dst, &f.contents)?;
            r.addon_files.push(f.path);
        }
        if !extra.lines.is_empty() {
            fx.push_str(&format!("\n{}\n", extra.lines.join("\n")));
        }
        put(dir.join("fxmanifest.lua"), fx.as_bytes())?;
        put(dir.join("CREDITS.txt"), format!("{name}: combined FiveM resource built with Upfit\n\n{credits}").as_bytes())?;
        r.ok = r.clashes.is_empty();
        Ok(r)
    };
    match run() {
        Ok(x) => x,
        Err(e) => {
            r.clashes.push(format!("pack failed: {e}"));
            r
        }
    }
}

pub(super) fn table(r: &BatchReport) -> String {
    let mut s = format!("{:<20} {:<9} {:>4} {:>4} {:>10} {:>8}  {}\n", "name", "status", "E", "W", "MB", "ms", "detail");
    for i in &r.items {
        let st = match i.status {
            BatchStatus::Ok => "ok",
            BatchStatus::Warnings => "warnings",
            BatchStatus::Failed => "FAILED",
            BatchStatus::Skipped => "skipped",
        };
        let detail = i.reason.clone().or_else(|| i.warnings.first().cloned()).unwrap_or_default();
        let name = if i.name.is_empty() { i.input.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() } else { i.name.clone() };
        s.push_str(&format!("{:<20} {:<9} {:>4} {:>4} {:>10.1} {:>8}  {}\n", name, st, i.preflight[0], i.preflight[1], i.total_bytes as f64 / 1e6, i.duration_ms, detail));
    }
    let c = r.counts;
    s.push_str(&format!("{} item(s): {} ok, {} with warnings, {} failed, {} skipped | {} thread(s), {:.1} s | {}\n", r.items.len(), c.ok, c.warnings, c.failed, c.skipped, r.threads, r.duration_ms as f64 / 1e3, r.out_root.display()));
    if let Some(p) = &r.fivem_pack {
        s.push_str(&format!("FiveM pack {}: {} car(s) {} -> {}\n", p.name, p.cars.len(), if p.ok { "ok" } else { "WITH CLASHES" }, p.dir.display()));
        for c in &p.clashes {
            s.push_str(&format!("  clash: {c}\n"));
        }
    }
    s
}
