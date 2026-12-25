//! Folder layout, scanning, reading assets, atomic JSON writes.

use crate::asset::*;
use crate::error::{Error, Result};
use crate::library::*;
use crate::safe_path::safe_file_name;
use std::fs;
use std::path::{Path, PathBuf};
use upfit_project::atomic::{atomic_write, FaultInjector};
use upfit_project::store as pstore;
use upfit_scene::Scene;

pub const LIBRARY_FILE: &str = "library.json";
pub const ASSET_FILE: &str = "asset.json";
pub const THUMB_FILE: &str = "thumb.png";
/// The asset's scene: a normal Upfit project folder inside the asset folder.
pub const SCENE_DIR: &str = "scene.upfit";
pub const PRESETS_DIR: &str = "presets";
pub const PARKED_DIR: &str = "parked";

pub(crate) fn to_json_pretty<T: serde::Serialize>(v: &T) -> Result<Vec<u8>> {
    let mut b = serde_json::to_vec_pretty(v).map_err(|e| Error::Other(e.to_string()))?;
    b.push(b'\n');
    Ok(b)
}

/// temp -> verify (upfit_project::atomic) -> rename.
pub(crate) fn write_json_atomic<T: serde::Serialize>(path: &Path, v: &T) -> Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d).map_err(|e| Error::io(d, e))?;
    }
    atomic_write(path, &to_json_pretty(v)?, &FaultInjector::none())?;
    Ok(())
}

pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write(path, bytes, &FaultInjector::none())?;
    Ok(())
}

pub(crate) fn open(root: &Path) -> Result<Library> {
    let p = root.join(LIBRARY_FILE);
    let text = fs::read_to_string(&p).map_err(|e| Error::io(&p, format!("not an Upfit library ({e})")))?;
    let m: LibraryManifest = serde_json::from_str(&text).map_err(|e| Error::Format { path: p.clone(), msg: e.to_string() })?;
    if m.format > ASSET_FORMAT {
        return Err(Error::Format { path: p, msg: format!("library format {} is newer than this Upfit ({ASSET_FORMAT})", m.format) });
    }
    Ok(Library::from_parts(root.to_path_buf(), m))
}

pub(crate) fn create(root: &Path, name: &str) -> Result<Library> {
    if root.join(LIBRARY_FILE).is_file() {
        return open(root);
    }
    fs::create_dir_all(root).map_err(|e| Error::io(root, e))?;
    for s in Section::ALL {
        let d = root.join(s.dir_name());
        fs::create_dir_all(&d).map_err(|e| Error::io(&d, e))?;
    }
    let d = root.join(PRESETS_DIR);
    fs::create_dir_all(&d).map_err(|e| Error::io(&d, e))?;
    let m = LibraryManifest { format: ASSET_FORMAT, name: if name.trim().is_empty() { "Upfit Library".into() } else { name.trim().into() }, created: upfit_project::time::now_rfc3339() };
    write_json_atomic(&root.join(LIBRARY_FILE), &m)?;
    Ok(Library::from_parts(root.to_path_buf(), m))
}

pub(crate) fn read_meta(dir: &Path) -> Result<AssetMeta> {
    let p = dir.join(ASSET_FILE);
    let text = fs::read_to_string(&p).map_err(|e| Error::io(&p, e))?;
    let m: AssetMeta = serde_json::from_str(&text).map_err(|e| Error::Format { path: p.clone(), msg: e.to_string() })?;
    if m.format > ASSET_FORMAT {
        return Err(Error::Format { path: p, msg: format!("asset format {} is newer than this Upfit ({ASSET_FORMAT})", m.format) });
    }
    Ok(m)
}

pub(crate) fn entry(dir: &Path) -> Result<AssetEntry> {
    let meta = read_meta(dir)?;
    let t = dir.join(THUMB_FILE);
    Ok(AssetEntry { meta, dir: dir.to_path_buf(), thumbnail: t.is_file().then_some(t) })
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || upfit_project::atomic::is_temp_name(name)
}

pub(crate) fn scan(lib: &Library) -> (Vec<AssetEntry>, Vec<(PathBuf, String)>) {
    let mut out = vec![];
    let mut problems = vec![];
    for s in Section::ALL {
        let d = lib.root().join(s.dir_name());
        let Ok(rd) = fs::read_dir(&d) else { continue };
        let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).filter(|e| e.path().is_dir() && !is_hidden(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            match entry(&dir) {
                Ok(e) if e.meta.section != s => problems.push((dir, format!("asset.json says section {:?} but the folder is in {}", e.meta.section, s.dir_name()))),
                Ok(e) if dir.file_name().map(|n| n.to_string_lossy() != e.meta.id.0).unwrap_or(true) => {
                    problems.push((dir, format!("asset.json id {} does not match the folder name", e.meta.id)))
                }
                Ok(e) => out.push(e),
                Err(e) => problems.push((dir, e.to_string())),
            }
        }
    }
    (out, problems)
}

fn ci_contains(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(&needle.to_lowercase())
}

/// Does `m` match the query (see [`Query`])?
pub fn matches(m: &AssetMeta, q: &Query) -> bool {
    if let Some(s) = q.section {
        if m.section != s {
            return false;
        }
    }
    if let Some(c) = q.category.as_deref().filter(|c| !c.trim().is_empty()) {
        if !m.category.eq_ignore_ascii_case(c.trim()) {
            return false;
        }
    }
    for t in q.tags.iter().filter(|t| !t.trim().is_empty()) {
        if !m.tags.iter().any(|x| x.eq_ignore_ascii_case(t.trim())) {
            return false;
        }
    }
    if let Some(f) = q.fits_base.as_deref().filter(|f| !f.trim().is_empty()) {
        if !m.fits_base.as_deref().map(|x| x.eq_ignore_ascii_case(f.trim())).unwrap_or(false) {
            return false;
        }
    }
    if let Some(a) = q.author.as_deref().filter(|a| !a.trim().is_empty()) {
        if !ci_contains(&m.credits.author, a.trim()) {
            return false;
        }
    }
    let t = q.text.trim();
    if !t.is_empty() {
        // every word must hit one of the searchable fields
        let fields = [m.name.as_str(), m.category.as_str(), m.credits.author.as_str(), m.description.as_str(), m.id.as_str(), m.fits_base.as_deref().unwrap_or("")];
        for w in t.split_whitespace() {
            if !(fields.iter().any(|f| ci_contains(f, w)) || m.tags.iter().any(|x| ci_contains(x, w))) {
                return false;
            }
        }
    }
    true
}

pub(crate) fn search(lib: &Library, q: &Query) -> Vec<AssetEntry> {
    let mut v: Vec<AssetEntry> = scan(lib).0.into_iter().filter(|e| matches(&e.meta, q)).collect();
    v.sort_by(|a, b| (a.meta.section, a.meta.name.to_lowercase(), &a.meta.id).cmp(&(b.meta.section, b.meta.name.to_lowercase(), &b.meta.id)));
    v
}

/// Asset and preset ids are folder names; hidden ones are temp folders.
pub(crate) fn valid_id(id: &str) -> bool {
    safe_file_name(id).is_ok() && !id.starts_with('.')
}

/// Blob files are named by their content hash (32 hex digits), never by a text from a file.
pub(crate) fn is_blob_name(h: &str) -> bool {
    h.len() == 32 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn get(lib: &Library, id: &AssetId) -> Result<AssetEntry> {
    if !valid_id(&id.0) {
        return Err(Error::NotFound(id.0.clone()));
    }
    for s in Section::ALL {
        let d = lib.asset_dir(s, id);
        if d.join(ASSET_FILE).is_file() {
            return entry(&d);
        }
    }
    Err(Error::NotFound(id.0.clone()))
}

pub(crate) fn find(lib: &Library, s: &str) -> Result<AssetEntry> {
    if let Ok(e) = get(lib, &AssetId(s.trim().to_string())) {
        return Ok(e);
    }
    let all = scan(lib).0;
    let hits: Vec<AssetEntry> = all.into_iter().filter(|e| e.meta.name.eq_ignore_ascii_case(s.trim())).collect();
    match hits.len() {
        1 => Ok(hits.into_iter().next().unwrap()),
        0 => Err(Error::NotFound(s.to_string())),
        n => Err(Error::Other(format!("{n} assets are named {s:?}; use the id ({})", hits.iter().map(|e| e.meta.id.0.as_str()).collect::<Vec<_>>().join(", ")))),
    }
}

/// Read-only scene load of an asset folder: every blob is hash-verified, nothing is written.
pub(crate) fn load_scene_dir(asset_dir: &Path) -> Result<Scene> {
    let root = asset_dir.join(SCENE_DIR);
    let doc = pstore::read_doc(&root.join(pstore::SCENE_FILE))?;
    let loaded = pstore::load_scene(&root, &doc, true);
    if !loaded.problems.is_empty() {
        return Err(Error::Project(upfit_project::Error::Integrity(upfit_project::IntegrityReport { problems: loaded.problems })));
    }
    Ok(loaded.scene)
}

pub(crate) fn load_scene(lib: &Library, id: &AssetId) -> Result<Scene> {
    load_scene_dir(&get(lib, id)?.dir)
}

/// Content hash of a stored asset scene: XXH3-128 of `scene.json` without its journal
/// `state` (deterministic for the same nodes/materials/blobs/props).
pub(crate) fn content_hash_dir(asset_dir: &Path) -> Result<String> {
    let p = asset_dir.join(SCENE_DIR).join(pstore::SCENE_FILE);
    let text = fs::read(&p).map_err(|e| Error::io(&p, e))?;
    let mut v: serde_json::Value = serde_json::from_slice(&text).map_err(|e| Error::Format { path: p.clone(), msg: e.to_string() })?;
    if let Some(o) = v.as_object_mut() {
        o.remove("state");
    }
    let canon = serde_json::to_vec(&v).map_err(|e| Error::Other(e.to_string()))?;
    Ok(upfit_project::BlobHash::of(&canon).hex())
}

/// Fresh asset id: slug of the name + 8 hex digits.
pub(crate) fn new_id(name: &str) -> AssetId {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.chars().take(40).collect();
    let mut slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() {
        slug = "asset".into();
    }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let seed = format!("{name}-{t}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    AssetId(format!("{slug}-{:08x}", xxhash_rust::xxh3::xxh3_64(seed.as_bytes()) as u32))
}

/// Unique temp folder next to `final_dir` (hidden from scans: leading dot).
pub(crate) fn temp_dir_for(final_dir: &Path) -> PathBuf {
    let parent = final_dir.parent().unwrap_or(Path::new("."));
    let base = final_dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut k = 0u32;
    loop {
        let d = parent.join(format!(".{base}.tmp-{}-{k}", std::process::id()));
        if !d.exists() {
            return d;
        }
        k += 1;
    }
}

/// Move a folder to `<root>/parked/<name>_<n>` (never delete).
pub(crate) fn park_dir(root: &Path, dir: &Path) -> Result<PathBuf> {
    let parked = root.join(PARKED_DIR);
    fs::create_dir_all(&parked).map_err(|e| Error::io(&parked, e))?;
    let base = dir.file_name().map(|s| s.to_string_lossy().trim_start_matches('.').to_string()).unwrap_or_default();
    let mut k = 0;
    let dst = loop {
        let d = parked.join(format!("{base}_{k}"));
        if !d.exists() {
            break d;
        }
        k += 1;
    };
    fs::rename(dir, &dst).map_err(|e| Error::io(dir, e))?;
    Ok(dst)
}
