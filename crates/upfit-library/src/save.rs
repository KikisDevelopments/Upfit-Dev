//! Writing assets: save part / base, metadata edits, thumbnails, parking.

use crate::asset::*;
use crate::credits::{PROP_BASE, PROP_PARTS};
use crate::error::{Error, Result};
use crate::library::*;
use crate::sirens;
use crate::store::{self, ASSET_FILE, SCENE_DIR, THUMB_FILE};
use glam::Mat4;
use std::fs;
use std::path::{Path, PathBuf};
use upfit_project::Project;
use upfit_scene::Scene;

/// Props a stored asset never carries (project-specific provenance).
const STRIP_PROPS: &[&str] = &[PROP_BASE, PROP_PARTS];

fn stats(scene: &Scene) -> AssetStats {
    let s = scene.stats();
    AssetStats { nodes: s.nodes, meshes: s.meshes, triangles: s.triangles, materials: s.materials, textures: s.textures, sirens: sirens::used_sirens(scene), bounds: scene_bounds(scene) }
}

/// World-space AABB of every mesh node (stored in `AssetStats::bounds`).
pub fn scene_bounds(scene: &Scene) -> Option<PartBounds> {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for (i, n) in scene.nodes.iter().enumerate() {
        let Some(m) = n.mesh.and_then(|m| scene.meshes.get(m)) else { continue };
        let w = scene.world_transform(i);
        for p in &m.positions {
            let q = w.transform_point3(glam::Vec3::from(*p));
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
    }
    (lo[0].is_finite() && hi[0].is_finite()).then_some(PartBounds { min: lo, max: hi })
}

fn find_node(scene: &Scene, name: &str) -> Option<usize> {
    scene.nodes.iter().position(|n| n.name == name).or_else(|| scene.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name)))
}

pub(crate) fn save_part(lib: &Library, scene: &Scene, nodes: &[usize], mut d: AssetDraft, addons: Option<&crate::AddonFragments>) -> Result<AssetMeta> {
    if d.section == Section::Base {
        d.section = Section::Universal;
    }
    let tops = crate::subset::top_nodes(scene, nodes);
    if tops.is_empty() {
        return Err(Error::Other("save part: nothing selected".into()));
    }
    // store bone-relative when the attach bone exists in the source car
    let rel = d.attach.as_ref().filter(|a| !a.bone.is_empty()).and_then(|a| find_node(scene, &a.bone)).map(|b| scene.world_transform(b)).unwrap_or(Mat4::IDENTITY);
    let name = if d.name.trim().is_empty() { scene.nodes[tops[0]].name.clone() } else { d.name.trim().to_string() };
    let mut part = crate::subset::extract(scene, &tops, rel, &name);
    // siren rows for the part's sirens travel with it
    let nums = sirens::used_sirens(&part);
    if !nums.is_empty() {
        let rows = sirens::carried_rows(scene, &nums);
        if !rows.is_empty() {
            part.props.push((sirens::PROP_SIREN_ROWS.into(), sirens::rows_json(&rows)));
        }
    }
    d.name = name;
    write_asset(lib, part, d, addons)
}

pub(crate) fn save_base(lib: &Library, scene: &Scene, mut d: AssetDraft) -> Result<AssetMeta> {
    d.section = Section::Base;
    let mut s = scene.clone();
    s.props.retain(|(k, _)| !STRIP_PROPS.contains(&k.as_str()));
    if d.name.trim().is_empty() {
        d.name = if s.name.is_empty() { "base".into() } else { s.name.clone() };
    }
    d.name = d.name.trim().to_string();
    write_asset(lib, s, d, None)
}

/// Build the asset in a hidden temp folder, verify, then rename into place
/// (replacing = the old folder is parked, never deleted).
fn write_asset(lib: &Library, scene: Scene, d: AssetDraft, addons: Option<&crate::AddonFragments>) -> Result<AssetMeta> {
    let old = match &d.replace {
        Some(id) => Some(store::get(lib, id)?),
        None => None,
    };
    if let Some(o) = &old {
        if (o.meta.section == Section::Base) != (d.section == Section::Base) {
            return Err(Error::Other(format!("{} is a {}; cannot replace it with a {}", o.meta.id, o.meta.section.label(), d.section.label())));
        }
    }
    let id = old.as_ref().map(|o| o.meta.id.clone()).unwrap_or_else(|| store::new_id(&d.name));
    let kept = match &old {
        Some(o) => crate::addon_data::read(&o.dir)?,
        None => Default::default(),
    };
    let addons = addons.unwrap_or(&kept);
    let final_dir = lib.asset_dir(d.section, &id);
    if old.is_none() && final_dir.exists() {
        return Err(Error::Other(format!("{} already exists", final_dir.display())));
    }
    let sect_dir = lib.root().join(d.section.dir_name());
    fs::create_dir_all(&sect_dir).map_err(|e| Error::io(&sect_dir, e))?;
    let tmp = store::temp_dir_for(&final_dir);
    let st = stats(&scene);
    let n_nodes = scene.nodes.len();
    {
        let p = Project::create(tmp.join(SCENE_DIR), scene)?;
        drop(p);
    }
    let content_hash = store::content_hash_dir(&tmp)?;
    let now = upfit_project::time::now_rfc3339();
    let (version, created) = match &old {
        Some(o) if o.meta.content_hash == content_hash && *addons == kept => (o.meta.version, o.meta.created.clone()),
        Some(o) => (o.meta.version + 1, o.meta.created.clone()),
        None => (1, now.clone()),
    };
    let mut prov = d.provenance.clone();
    if prov.added.is_empty() {
        prov.added = now.clone();
    }
    let meta = AssetMeta {
        format: ASSET_FORMAT,
        id: id.clone(),
        name: d.name.clone(),
        section: d.section,
        version,
        content_hash,
        category: d.category.trim().to_string(),
        tags: normalize_tags(&d.tags),
        fits_base: d.fits_base.clone().filter(|s| !s.trim().is_empty()),
        attach: d.attach.clone(),
        description: d.description.clone(),
        credits: d.credits.clone(),
        provenance: prov,
        created,
        modified: now,
        stats: st,
    };
    store::write_json_atomic(&tmp.join(ASSET_FILE), &meta)?;
    crate::addon_data::write(&tmp, addons)?;
    if let Some(o) = &old {
        if let Some(t) = &o.thumbnail {
            fs::copy(t, tmp.join(THUMB_FILE)).map_err(|e| Error::io(t, e))?;
        }
    }
    verify_asset_dir(&tmp, &meta, n_nodes)?;
    if old.is_some() {
        store::park_dir(lib.root(), &final_dir)?;
    }
    fs::rename(&tmp, &final_dir).map_err(|e| Error::io(&tmp, e))?;
    Ok(meta)
}

pub(crate) fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for t in tags.iter().flat_map(|t| t.split(',')).map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()) {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Re-read a written asset folder: asset.json parses, scene loads with every blob verified,
/// node count and content hash match.
pub(crate) fn verify_asset_dir(dir: &Path, meta: &AssetMeta, nodes: usize) -> Result<()> {
    let m = store::read_meta(dir)?;
    if &m != meta {
        return Err(Error::Other(format!("{}: asset.json did not read back equal", dir.display())));
    }
    let s = store::load_scene_dir(dir)?;
    if s.nodes.len() != nodes {
        return Err(Error::Other(format!("{}: scene reloads with {} nodes, wrote {nodes}", dir.display(), s.nodes.len())));
    }
    if store::content_hash_dir(dir)? != meta.content_hash {
        return Err(Error::Other(format!("{}: content hash changed on re-read", dir.display())));
    }
    Ok(())
}

pub(crate) fn update_meta(lib: &Library, m: &AssetMeta) -> Result<AssetMeta> {
    let cur = store::get(lib, &m.id)?;
    let mut n = cur.meta.clone();
    n.name = if m.name.trim().is_empty() { n.name } else { m.name.trim().to_string() };
    n.category = m.category.trim().to_string();
    n.tags = normalize_tags(&m.tags);
    n.fits_base = m.fits_base.clone().filter(|s| !s.trim().is_empty());
    n.attach = m.attach.clone();
    n.description = m.description.clone();
    n.credits = m.credits.clone();
    n.provenance = m.provenance.clone();
    n.modified = upfit_project::time::now_rfc3339();
    store::write_json_atomic(&cur.dir.join(ASSET_FILE), &n)?;
    Ok(n)
}

pub(crate) fn set_thumbnail(lib: &Library, id: &AssetId, png: &[u8]) -> Result<PathBuf> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !png.starts_with(SIG) {
        return Err(Error::Other("thumbnail is not a PNG (bad signature)".into()));
    }
    let e = store::get(lib, id)?;
    let p = e.dir.join(THUMB_FILE);
    store::write_bytes_atomic(&p, png)?;
    Ok(p)
}

pub(crate) fn park_asset(lib: &Library, id: &AssetId) -> Result<PathBuf> {
    let e = store::get(lib, id)?;
    store::park_dir(lib.root(), &e.dir)
}
