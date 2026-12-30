//! `upfit-cli library ...`: the Asset Library from the command line, through the
//! same `upfit_library` calls the app's Library tab uses.
//!
//!   upfit-cli library init "D:/Upfit Library"
//!   upfit-cli library --lib "D:/Upfit Library" add-base samples/car.z3d --name "Cruiser" --author "X" --credit "Cruiser by X" --url https://... --license free
//!   upfit-cli library add-part samples/basevertex.z3d --section universal --category lightbar --tags led,slicktop --attach-bone chassis --offset 0,-0.2,1.45 --author Y --credit "Bar by Y"
//!   upfit-cli library list [--section universal] [--tag led] [--search bar] [--json]
//!   upfit-cli library insert out/Car.upfit <asset>                       # top level, where the asset says
//!   upfit-cli library new-project <base id|name> out/Car.upfit
//!   upfit-cli library insert out/Car.upfit <asset> [--attach-bone door_dside_f] [--keep-materials]   # under a bone: moves with it
//!   upfit-cli library add-part out/Car.upfit --node lightbar --with-addon-data   # ULC / ELS / DLS settings travel along
//!   upfit-cli library addon-data <asset>                                        # what a part carries
//!   upfit-cli library insert out/Car.upfit <asset> [--no-addon-data | --leave-out dls]
//!   upfit-cli library credits out/Car.upfit --format txt|md|bbcode|plain|json
//!   upfit-cli library export-zip <asset> bar.zip ; upfit-cli library import-zip bar.zip
//!
//! Without `--lib` the library folder from `%LOCALAPPDATA%/upfit/library_settings.json` is used
//! (default `%USERPROFILE%/Documents/Upfit Library`); `init` stores its folder there unless
//! `--no-remember` is given.

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand, ValueEnum};
use std::path::{Path, PathBuf};
use upfit_library::*;

#[derive(Args)]
pub struct LibraryArgs {
    /// library folder (default: the one in library_settings.json)
    #[arg(long, global = true)]
    pub lib: Option<PathBuf>,
    #[command(subcommand)]
    pub cmd: LibCmd,
}

#[derive(Args, Default, Clone)]
pub struct CreditArgs {
    #[arg(long, default_value = "")]
    pub author: String,
    /// credit line, verbatim
    #[arg(long, default_value = "")]
    pub credit: String,
    #[arg(long, default_value = "")]
    pub url: String,
    /// free | permission-required | no-reupload | no-fivem | donation (repeatable or comma list)
    #[arg(long = "license")]
    pub license: Vec<String>,
    /// free-text licence / permission terms
    #[arg(long, default_value = "")]
    pub terms_text: String,
    #[arg(long, default_value = "")]
    pub donation: String,
    /// date permission was obtained (YYYY-MM-DD)
    #[arg(long, default_value = "")]
    pub permission_date: String,
    #[arg(long, default_value = "")]
    pub permission_note: String,
}

impl CreditArgs {
    pub fn credits(&self) -> Result<Credits> {
        let mut terms = vec![];
        for t in self.license.iter().flat_map(|l| l.split(',')).map(str::trim).filter(|t| !t.is_empty()) {
            let Some(x) = LicenseTerm::parse(t) else { bail!("unknown --license {t:?} (free, permission-required, no-reupload, no-fivem, donation)") };
            if !terms.contains(&x) {
                terms.push(x);
            }
        }
        if !self.donation.is_empty() && !terms.contains(&LicenseTerm::Donation) {
            terms.push(LicenseTerm::Donation);
        }
        Ok(Credits {
            author: self.author.clone(),
            credit_line: self.credit.clone(),
            source_url: self.url.clone(),
            terms,
            terms_text: self.terms_text.clone(),
            donation_url: self.donation.clone(),
            permission_obtained: self.permission_date.clone(),
            permission_note: self.permission_note.clone(),
        })
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum CreditFormat {
    Txt,
    Md,
    Bbcode,
    Plain,
    Json,
}

#[derive(Subcommand)]
pub enum LibCmd {
    /// Create a library folder (bases/, vehicle-parts/, universal-parts/, presets/, library.json)
    Init {
        dir: PathBuf,
        #[arg(long, default_value = "Upfit Library")]
        name: String,
        /// do not store the folder in library_settings.json
        #[arg(long)]
        no_remember: bool,
    },
    /// List / search assets
    List {
        /// base | vehicle | universal
        #[arg(long)]
        section: Option<String>,
        #[arg(long)]
        tag: Vec<String>,
        #[arg(long, default_value = "")]
        search: String,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        fits: Option<String>,
        #[arg(long)]
        author: Option<String>,
    },
    /// Print an asset's asset.json
    Show { asset: String },
    /// Save a whole car (.z3d or project.upfit) as a base model
    AddBase {
        source: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long, default_value = "")]
        tags: String,
        #[command(flatten)]
        credits: CreditArgs,
        /// re-save over this asset id (version + 1)
        #[arg(long)]
        replace: Option<String>,
    },
    /// Save nodes (default: everything) of a .z3d / project as a part
    AddPart {
        source: PathBuf,
        /// node name to save with its subtree (repeatable; default: all top nodes)
        #[arg(long)]
        node: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        /// universal | vehicle
        #[arg(long, default_value = "universal")]
        section: String,
        #[arg(long, default_value = "")]
        category: String,
        /// comma list
        #[arg(long, default_value = "")]
        tags: String,
        /// base the part fits (vehicle-specific parts)
        #[arg(long)]
        fits: Option<String>,
        #[arg(long)]
        attach_bone: Option<String>,
        /// x,y,z metres
        #[arg(long)]
        offset: Option<String>,
        /// x,y,z degrees
        #[arg(long)]
        rot: Option<String>,
        #[arg(long, default_value = "")]
        description: String,
        #[command(flatten)]
        credits: CreditArgs,
        #[arg(long)]
        replace: Option<String>,
        /// also store what the project's add-ons (ULC, ELS, DLS ...) have set up for this part
        #[arg(long)]
        with_addon_data: bool,
        /// add-ons folder (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)
        #[arg(long)]
        addons_dir: Option<PathBuf>,
    },
    /// Print the add-on data a part carries
    AddonData { asset: String },
    /// New project from a base model (the base is copied, never modified)
    NewProject { base: String, out: PathBuf },
    /// Insert an asset into a project (one undo step) and save
    Insert {
        project: PathBuf,
        asset: String,
        #[arg(long)]
        attach_bone: Option<String>,
        #[arg(long)]
        offset: Option<String>,
        #[arg(long)]
        rot: Option<String>,
        /// reuse identical materials (default)
        #[arg(long)]
        merge_materials: bool,
        /// keep the part's materials separate
        #[arg(long, conflicts_with = "merge_materials")]
        keep_materials: bool,
        /// keep the part's siren numbers (no auto-shift)
        #[arg(long)]
        no_shift_sirens: bool,
        /// insert even if sirens exceed the project's limit
        #[arg(long)]
        allow_over_limit: bool,
        /// do not merge the add-on data the part carries
        #[arg(long)]
        no_addon_data: bool,
        /// add-ons whose data stays out (comma list or repeated)
        #[arg(long, value_delimiter = ',')]
        leave_out: Vec<String>,
        /// add-ons folder (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)
        #[arg(long)]
        addons_dir: Option<PathBuf>,
    },
    /// Credits of a project (CREDITS.txt / README.md / forum block)
    Credits {
        project: PathBuf,
        #[arg(long, value_enum, default_value_t = CreditFormat::Txt)]
        format: CreditFormat,
        #[arg(long, default_value = "")]
        name: String,
        #[arg(long, default_value = "")]
        title: String,
        #[arg(long, default_value = "0.1.0")]
        version: String,
    },
    /// Assets used by a project that have a newer version in the library
    Updates { project: PathBuf },
    /// Set an asset's thumb.png
    Thumb { asset: String, png: PathBuf },
    /// Export one asset as a .zip
    ExportZip { asset: String, out: PathBuf },
    /// Import an asset .zip
    ImportZip {
        zip: PathBuf,
        /// replace an asset with the same id (the old one moves to parked/)
        #[arg(long)]
        replace: bool,
    },
}

fn parse3(s: &Option<String>) -> Result<Option<[f32; 3]>> {
    let Some(s) = s else { return Ok(None) };
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().with_context(|| format!("bad vector {s:?} (want x,y,z)"))?;
    if v.len() != 3 {
        bail!("bad vector {s:?} (want x,y,z)");
    }
    Ok(Some([v[0], v[1], v[2]]))
}

fn tags(s: &str) -> Vec<String> {
    s.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

/// Scene + provenance of a .z3d or a project folder.
fn load_source(src: &Path) -> Result<(upfit_scene::Scene, Provenance)> {
    let file = src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if src.is_dir() {
        let p = upfit_project::Project::open(src).with_context(|| format!("opening project {}", src.display()))?;
        let h = std::fs::read(src.join("scene.json")).map(|b| upfit_project::BlobHash::of(&b).hex()).unwrap_or_default();
        Ok((p.scene().clone(), Provenance { source_file: file, source_hash: h, ..Default::default() }))
    } else {
        let bytes = std::fs::read(src).with_context(|| format!("reading {}", src.display()))?;
        let z = upfit_z3d::Z3dFile::read(src).with_context(|| format!("reading {}", src.display()))?;
        let p = upfit_z3d::Project::load(&z);
        let s = upfit_z3d::project_to_scene(&z, &p);
        Ok((s, Provenance { source_file: file, source_hash: upfit_project::BlobHash::of(&bytes).hex(), ..Default::default() }))
    }
}

fn open_lib(lib: &Option<PathBuf>) -> Result<Library> {
    let dir = lib.clone().unwrap_or_else(|| upfit_export::game::load_library_settings().library_dir);
    Library::open(&dir).with_context(|| format!("no library at {} (run `upfit-cli library init <dir>` or pass --lib)", dir.display()))
}

fn open_addons(dir: &Option<PathBuf>) -> Result<upfit_addons::AddonManager> {
    let root = dir.clone().unwrap_or_else(upfit_export::game::addons_dir);
    upfit_addons::AddonManager::open(&root).with_context(|| format!("add-ons root {}", root.display()))
}

fn find(lib: &Library, s: &str) -> Result<AssetEntry> {
    Ok(lib.find(s)?)
}

fn print_meta(m: &AssetMeta) {
    if crate::out::get().json {
        crate::out::json(&serde_json::to_value(m).unwrap_or_default());
        return;
    }
    if crate::out::get().quiet {
        return;
    }
    let fits = m.fits_base.as_deref().map(|f| format!(" fits={f}")).unwrap_or_default();
    let attach = m.attach.as_ref().map(|a| format!(" attach={}", a.bone)).unwrap_or_default();
    println!(
        "{:<36} {:<10} v{:<3} {:<28} cat={} tags=[{}]{fits}{attach} by {} | {} nodes, {} tris, {} tex{}",
        m.id.0,
        format!("{:?}", m.section).to_lowercase(),
        m.version,
        m.name,
        m.category,
        m.tags.join(","),
        if m.credits.author.is_empty() { "?" } else { &m.credits.author },
        m.stats.nodes,
        m.stats.triangles,
        m.stats.textures,
        if m.stats.sirens.is_empty() { String::new() } else { format!(", sirens {:?}", m.stats.sirens) }
    );
}

/// Where an inserted part is now, for people.
fn target(r: &upfit_library::InsertResult) -> String {
    match (&r.attached_to, r.virtual_point.as_ref().or(r.placed_at.as_ref())) {
        (Some(b), _) => format!("under {b}"),
        (None, Some(p)) => format!("at the top level (fixed to the body), placed at {p}"),
        (None, None) => "at the top level (fixed to the body)".into(),
    }
}

pub fn run(a: LibraryArgs) -> Result<()> {
    match a.cmd {
        LibCmd::Init { dir, name, no_remember } => {
            let lib = Library::create(&dir, &name)?;
            crate::out::json(&serde_json::json!({"name": lib.manifest().name, "root": lib.root()}));
            crate::say!("library {:?} at {}", lib.manifest().name, lib.root().display());
            if !no_remember {
                let mut s = upfit_export::game::load_library_settings();
                s.library_dir = std::fs::canonicalize(&dir).unwrap_or(dir.clone());
                match upfit_export::game::save_library_settings(&s) {
                    Ok(()) => crate::say!("remembered in {}", upfit_export::game::library_settings_file().map(|p| p.display().to_string()).unwrap_or_default()),
                    Err(e) => eprintln!("warning: could not store the library folder: {e}"),
                }
            }
        }
        LibCmd::List { section, tag, search, category, fits, author } => {
            let json = crate::out::get().json;
            let lib = open_lib(&a.lib)?;
            let section = match section {
                Some(s) => Some(Section::parse(&s).with_context(|| format!("unknown section {s:?} (base, vehicle, universal)"))?),
                None => None,
            };
            let q = Query { text: search, section, category, tags: tag.iter().flat_map(|t| tags(t)).collect(), fits_base: fits, author };
            let hits = lib.search(&q);
            if json {
                let v: Vec<&AssetMeta> = hits.iter().map(|e| &e.meta).collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                for e in &hits {
                    print_meta(&e.meta);
                }
                let (_, problems) = lib.scan();
                for (d, p) in problems {
                    eprintln!("warning: {}: {p}", d.display());
                }
                println!("{} asset(s)", hits.len());
            }
        }
        LibCmd::Show { asset } => {
            let lib = open_lib(&a.lib)?;
            let e = find(&lib, &asset)?;
            if crate::out::get().json {
                crate::out::json(&serde_json::json!({"asset": e.meta, "dir": e.dir, "thumbnail": e.thumbnail}));
            } else {
                println!("{}", std::fs::read_to_string(e.dir.join("asset.json"))?);
                println!("folder: {}", e.dir.display());
            }
        }
        LibCmd::AddBase { source, name, description, tags: t, credits, replace } => {
            let lib = open_lib(&a.lib)?;
            let (scene, provenance) = load_source(&source)?;
            let name = name.unwrap_or_else(|| source.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
            let m = lib.save_base(&scene, AssetDraft { name, description, tags: tags(&t), credits: credits.credits()?, provenance, replace: replace.map(AssetId), ..Default::default() })?;
            print_meta(&m);
        }
        LibCmd::AddPart { source, node, name, section, category, tags: t, fits, attach_bone, offset, rot, description, credits, replace, with_addon_data, addons_dir } => {
            let lib = open_lib(&a.lib)?;
            let (scene, provenance) = load_source(&source)?;
            let section = Section::parse(&section).filter(|s| *s != Section::Base).with_context(|| format!("--section {section:?}: universal or vehicle"))?;
            let nodes: Vec<usize> = if node.is_empty() {
                scene.roots.clone()
            } else {
                node.iter()
                    .map(|n| scene.nodes.iter().position(|x| x.name == *n).or_else(|| scene.nodes.iter().position(|x| x.name.eq_ignore_ascii_case(n))).with_context(|| format!("no node {n:?} in {}", source.display())))
                    .collect::<Result<_>>()?
            };
            let attach = if attach_bone.is_some() || offset.is_some() || rot.is_some() {
                Some(Attach { bone: attach_bone.unwrap_or_default(), offset: parse3(&offset)?.unwrap_or_default(), rotation_deg: parse3(&rot)?.unwrap_or_default() })
            } else {
                None
            };
            let name = name.or_else(|| node.first().cloned()).unwrap_or_else(|| source.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
            // only projects that carry add-on data touch the add-ons root
            let has = scene.props.iter().any(|(k, _)| k.starts_with(upfit_sdk::DATA_PROP_PREFIX));
            let addons = if has { open_addons(&addons_dir)?.part_data(&scene, &nodes, &name) } else { Default::default() };
            let draft = AssetDraft { name, section, category, tags: tags(&t), fits_base: fits, attach, description, credits: credits.credits()?, provenance, replace: replace.map(AssetId) };
            let m = if with_addon_data { lib.save_part_with(&scene, &nodes, draft, &addons.fragments)? } else { lib.save_part(&scene, &nodes, draft)? };
            print_meta(&m);
            if with_addon_data {
                for (id, f) in &addons.fragments {
                    crate::say!("  add-on data {id} ({}): extras {:?}, sirens {:?}", f.name, f.extras, f.sirens);
                }
                for (id, n) in &addons.notes {
                    crate::say!("  {id}: {n}");
                }
                if addons.fragments.is_empty() {
                    crate::say!("  no add-on data belongs to this part");
                }
            } else if !addons.fragments.is_empty() {
                crate::say!("  not stored: add-on data of {} (use --with-addon-data)", addons.fragments.keys().cloned().collect::<Vec<_>>().join(", "));
            }
        }
        LibCmd::AddonData { asset } => {
            let lib = open_lib(&a.lib)?;
            let e = find(&lib, &asset)?;
            let d = lib.addon_data(&e.meta.id)?;
            crate::out::json(&serde_json::json!({"asset": e.meta.id, "addons": d}));
            for (id, f) in &d {
                crate::say!("{id} ({} {}): extras {:?}, sirens {:?}, nodes {:?}\n{}", f.name, f.version, f.extras, f.sirens, f.nodes, serde_json::to_string_pretty(&f.data)?);
            }
            crate::say!("{} add-on(s)", d.len());
        }
        LibCmd::NewProject { base, out } => {
            let lib = open_lib(&a.lib)?;
            let e = find(&lib, &base)?;
            let p = lib.new_project_from_base(&e.meta.id, &out)?;
            crate::out::json(&serde_json::json!({"project": p.root(), "base": e.meta.id, "nodes": p.scene().nodes.len()}));
            crate::say!("created {} from base {} ({} nodes)", p.root().display(), e.meta.id, p.scene().nodes.len());
        }
        LibCmd::Insert { project, asset, attach_bone, offset, rot, merge_materials: _, keep_materials, no_shift_sirens, allow_over_limit, no_addon_data, leave_out, addons_dir } => {
            let lib = open_lib(&a.lib)?;
            let e = find(&lib, &asset)?;
            let mut p = upfit_project::Project::open(&project).with_context(|| format!("opening project {}", project.display()))?;
            let opts = InsertOptions { attach_bone, top: None, offset: parse3(&offset)?, rotation_deg: parse3(&rot)?, merge_materials: !keep_materials, shift_sirens: !no_shift_sirens, allow_over_limit, shift_extras: false };
            // only parts that carry add-on data touch the add-ons root
            let (r, addons) = if no_addon_data || lib.addon_data(&e.meta.id)?.is_empty() {
                (lib.insert_asset(&mut p, &e.meta.id, &opts)?, vec![])
            } else {
                open_addons(&addons_dir)?.insert_part(&lib, &mut p, &e.meta.id, &opts, &leave_out)?
            };
            p.save()?;
            crate::out::json(&serde_json::json!({
                "asset": e.meta.id, "attached_to": r.attached_to, "placed_at": r.placed_at, "virtual_point": r.virtual_point, "siren_map": r.siren_map, "warnings": r.warnings,
                "label": r.label, "undo_depth_before": r.undo_depth_before, "undo_depth_after": r.undo_depth_after,
                "nodes_added": r.import.nodes_added, "materials_added": r.import.materials_added, "textures_added": r.import.textures_added, "addons": addons,
            }));
            crate::say!(
                "inserted {} {}: {} nodes, {} meshes, {} materials (+{} reused), {} textures (+{} reused), {} bytes of new blobs; undo: {:?}",
                e.meta.name,
                target(&r),
                r.import.nodes_added,
                r.import.meshes_added,
                r.import.materials_added,
                r.import.materials_reused,
                r.import.textures_added,
                r.import.textures_reused,
                r.import.blob_bytes_written,
                r.label
            );
            for (f, t) in &r.siren_map {
                crate::say!("  {f} -> {t}");
            }
            for w in &r.warnings {
                crate::say!("  warning: {w}");
            }
            for (from, to) in r.map.extras.iter().filter_map(|(a, b)| b.filter(|b| b != a).map(|b| (a, b))) {
                crate::say!("  extra {from} -> {to}");
            }
            for x in &addons {
                if let Some(e) = &x.error {
                    crate::say!("  {}: not used: {e}", x.name);
                }
                for (what, notes) in [("filled", &x.filled), ("skipped", &x.skipped), ("kept yours", &x.conflicts)] {
                    for n in notes {
                        crate::say!("  {}: {what}: {}", x.name, n.message);
                    }
                }
            }
        }
        LibCmd::Credits { project, format, name, title, version } => {
            let p = upfit_project::Project::open(&project).with_context(|| format!("opening project {}", project.display()))?;
            let c = credits_for(&p);
            let props = &p.scene().props;
            let get = |k: &str| props.iter().find(|(x, _)| x == k).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
            let h = CreditsHeader {
                name: if name.is_empty() { p.scene().name.clone() } else { name },
                title: if title.is_empty() { get(upfit_meta::template::PROP_TITLE).unwrap_or_default() } else { title },
                version,
                author: get(upfit_meta::template::PROP_AUTHOR).unwrap_or_default(),
                extra: get(upfit_meta::template::PROP_CREDITS).map(|c| c.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default(),
            };
            let format = if crate::out::get().json { CreditFormat::Json } else { format };
            match format {
                CreditFormat::Txt => print!("{}", render_credits_txt(&c, &h)),
                CreditFormat::Md => print!("{}", render_readme_md(&c, &h)),
                CreditFormat::Bbcode => print!("{}", render_forum_block(&c, &h).bbcode),
                CreditFormat::Plain => print!("{}", render_forum_block(&c, &h).plain),
                CreditFormat::Json => {
                    let v = serde_json::json!({"base": c.base, "parts": c.parts, "warnings": c.warnings, "no_fivem": c.no_fivem});
                    println!("{}", serde_json::to_string_pretty(&v)?);
                }
            }
            for w in c.warnings.iter().chain(c.fivem_warnings().iter()) {
                eprintln!("warning: {w}");
            }
        }
        LibCmd::Updates { project } => {
            let lib = open_lib(&a.lib)?;
            let p = upfit_project::Project::open(&project)?;
            let u = lib.check_updates(&p);
            crate::out::json(&serde_json::json!(u.iter().map(|x| serde_json::json!({"asset_id": x.asset_id, "name": x.name, "is_base": x.is_base, "project_version": x.project_version, "library_version": x.library_version})).collect::<Vec<_>>()));
            for x in &u {
                crate::say!("{} {:?}: project v{} -> library v{}{}", x.asset_id, x.name, x.project_version, x.library_version, if x.is_base { " (base)" } else { "" });
            }
            crate::say!("{} update(s)", u.len());
        }
        LibCmd::Thumb { asset, png } => {
            let lib = open_lib(&a.lib)?;
            let e = find(&lib, &asset)?;
            let p = lib.set_thumbnail(&e.meta.id, &std::fs::read(&png)?)?;
            crate::out::json(&serde_json::json!({"thumbnail": p}));
            crate::say!("{}", p.display());
        }
        LibCmd::ExportZip { asset, out } => {
            let lib = open_lib(&a.lib)?;
            let e = find(&lib, &asset)?;
            let z = lib.export_zip(&e.meta.id, &out)?;
            crate::out::json(&serde_json::json!({"zip": z, "bytes": std::fs::metadata(&z)?.len()}));
            crate::say!("{} ({} bytes)", z.display(), std::fs::metadata(&z)?.len());
        }
        LibCmd::ImportZip { zip, replace } => {
            let lib = open_lib(&a.lib)?;
            let (m, skipped) = lib.import_zip_with(&zip, replace)?;
            for s in &skipped {
                eprintln!("warning: {s}");
            }
            print_meta(&m);
        }
    }
    Ok(())
}
