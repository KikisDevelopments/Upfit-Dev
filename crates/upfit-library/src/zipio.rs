//! Asset <-> single `.zip` (share an asset). Layout inside the zip: `<id>/asset.json`,
//! `<id>/thumb.png`, `<id>/scene.upfit/{project.json,scene.json,meshes/*,textures/*}`.
//! The scene's `history/` (journal, snapshots) is not shared.
//!
//! Reading: only the files above are taken ([`asset_file_limit`]), the real unpacked
//! bytes are counted (the size a zip declares is only a claim), and everything is checked before
//! the first file is written.

use crate::asset::*;
use crate::error::{Error, Result};
use crate::library::*;
use crate::safe_path::{contained_join, safe_relative_path, same_file_key};
use crate::store::{self, ASSET_FILE, SCENE_DIR};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use upfit_project::store as pstore;

const MB: u64 = 1 << 20;
/// Most entries of an asset or preset zip.
const MAX_ENTRIES: usize = 20_000;
/// Most bytes an asset zip may unpack to. The largest sample car unpacks to a few hundred MB.
const MAX_TOTAL: u64 = 4096 * MB;
/// One mesh or texture blob; the largest texture of the sample cars has 175 MB.
pub(crate) const MAX_BLOB: u64 = 512 * MB;

/// Is `rel` (inside the asset folder) a file an asset can have? Its size limit, else None.
fn asset_file_limit(rel: &str) -> Option<u64> {
    if rel == ASSET_FILE || rel == crate::ADDON_DATA_FILE {
        return Some(crate::addon_data::MAX_BYTES);
    }
    if rel == store::THUMB_FILE {
        return Some(16 * MB);
    }
    let r = rel.strip_prefix(SCENE_DIR)?.strip_prefix('/')?;
    if r == pstore::MANIFEST_FILE {
        return Some(4 * MB);
    }
    if r == pstore::SCENE_FILE {
        return Some(256 * MB);
    }
    let (dir, file) = r.split_once('/')?;
    let hash = match dir {
        pstore::MESH_DIR => file.strip_suffix(".bin")?,
        pstore::TEX_DIR => file.strip_suffix(".dds")?,
        _ => return None,
    };
    store::is_blob_name(hash).then_some(MAX_BLOB)
}

/// Open a zip and check the number of entries.
pub(crate) fn open(zip_path: &Path) -> Result<zip::ZipArchive<fs::File>> {
    let f = fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let za = zip::ZipArchive::new(f).map_err(|e| Error::Format { path: zip_path.into(), msg: e.to_string() })?;
    if za.len() > MAX_ENTRIES {
        return Err(Error::Format { path: zip_path.into(), msg: format!("{} files in the zip, more than {MAX_ENTRIES}", za.len()) });
    }
    Ok(za)
}

/// Name of an entry with `/` between folders; an unsafe one refuses the zip.
pub(crate) fn entry_name<R: Read>(z: &zip::read::ZipFile<'_, R>) -> std::result::Result<String, String> {
    let n = z.name().map_err(|e| format!("a file name in the zip cannot be read: {e}"))?.into_owned();
    let n = n.replace('\\', "/");
    safe_relative_path(n.strip_suffix('/').unwrap_or(&n)).map_err(|e| format!("unsafe path in the zip: {e}"))?;
    Ok(n)
}

/// Copy at most `max` real bytes; more is an error.
pub(crate) fn copy_limited(from: &mut dyn Read, to: &mut dyn Write, name: &str, max: u64) -> std::result::Result<u64, String> {
    let n = std::io::copy(&mut from.take(max + 1), to).map_err(|e| format!("{name}: {e}"))?;
    if n > max {
        return Err(format!("{name} is larger than allowed for this kind of file"));
    }
    Ok(n)
}

/// [`copy_limited`] into memory. The buffer grows with what is really there.
pub(crate) fn read_limited(from: &mut dyn Read, name: &str, max: u64) -> std::result::Result<Vec<u8>, String> {
    let mut b = vec![];
    copy_limited(from, &mut b, name, max).map(|_| b)
}

fn files_of(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out = vec![];
    fn rec(base: &Path, d: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
        let mut ents: Vec<_> = fs::read_dir(d)?.filter_map(|e| e.ok()).collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if upfit_project::atomic::is_temp_name(&name) {
                continue;
            }
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                if rel == format!("{SCENE_DIR}/history") {
                    continue;
                }
                rec(base, &p, out)?;
            } else {
                out.push((rel, p));
            }
        }
        Ok(())
    }
    rec(dir, dir, &mut out).map_err(|e| Error::io(dir, e))?;
    Ok(out)
}

pub(crate) fn export_zip(lib: &Library, id: &AssetId, zip_path: &Path) -> Result<PathBuf> {
    let e = lib.get(id)?;
    let files = files_of(&e.dir)?;
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        for (rel, p) in &files {
            let bytes = fs::read(p).map_err(|e| Error::io(p, e))?;
            // blobs are already compressed (lz4/zstd meshes, DDS): store them
            let stored = rel.ends_with(".bin") || rel.ends_with(".dds") || rel.ends_with(".png");
            let o = zip::write::SimpleFileOptions::default()
                .compression_method(if stored { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated })
                .last_modified_time(zip::DateTime::default())
                .unix_permissions(0o644);
            zw.start_file(format!("{}/{rel}", id.0), o).map_err(|e| Error::Other(e.to_string()))?;
            zw.write_all(&bytes).map_err(|e| Error::io(p, e))?;
        }
        zw.finish().map_err(|e| Error::Other(e.to_string()))?;
    }
    if let Some(d) = zip_path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(d).map_err(|e| Error::io(d, e))?;
    }
    store::write_bytes_atomic(zip_path, &buf.into_inner())?;
    Ok(zip_path.to_path_buf())
}

pub(crate) fn import_zip(lib: &Library, zip_path: &Path, replace: bool) -> Result<(AssetMeta, Vec<String>)> {
    let bad = |msg: String| Error::Format { path: zip_path.into(), msg };
    let mut za = open(zip_path)?;
    // find <prefix>/asset.json
    let mut prefix = None;
    for i in 0..za.len() {
        let z = za.by_index(i).map_err(|e| bad(e.to_string()))?;
        let n = entry_name(&z).map_err(bad)?;
        if prefix.is_none() && (n == ASSET_FILE || n.ends_with(&format!("/{ASSET_FILE}")) && n.matches('/').count() == 1) {
            prefix = Some(n[..n.len() - ASSET_FILE.len()].to_string());
        }
    }
    let prefix = prefix.ok_or_else(|| bad("no asset.json in the zip".into()))?;
    // first pass, nothing written: which files, and how large they really are
    let mut skipped = vec![];
    let mut take: Vec<(usize, String, u64)> = vec![];
    let mut seen = std::collections::BTreeSet::new();
    let mut total = 0u64;
    let mut meta = None;
    for i in 0..za.len() {
        let mut z = za.by_index(i).map_err(|e| bad(e.to_string()))?;
        if z.is_dir() {
            continue;
        }
        let name = entry_name(&z).map_err(bad)?;
        let Some((rel, max)) = name.strip_prefix(&prefix).and_then(|r| asset_file_limit(r).map(|m| (r.to_string(), m))) else {
            skipped.push(format!("{name} was not imported: it is no file of a library asset"));
            continue;
        };
        if !seen.insert(same_file_key(&rel)) {
            return Err(bad(format!("{name} is in the zip twice")));
        }
        if rel == ASSET_FILE {
            let b = read_limited(&mut z, &name, max).map_err(bad)?;
            meta = Some(serde_json::from_slice::<AssetMeta>(&b).map_err(|e| bad(format!("asset.json: {e}")))?);
            continue;
        }
        let head = &mut [0u8; 8];
        let mut got = 0;
        while got < head.len() {
            match z.read(&mut head[got..]).map_err(|e| bad(format!("{name}: {e}")))? {
                0 => break,
                n => got += n,
            }
        }
        if rel == store::THUMB_FILE && *head != *b"\x89PNG\r\n\x1a\n" {
            skipped.push(format!("{name} was not imported: it is no PNG picture"));
            continue;
        }
        total += got as u64 + copy_limited(&mut z, &mut std::io::sink(), &name, max - got as u64).map_err(bad)?;
        if total > MAX_TOTAL {
            return Err(bad(format!("the zip unpacks to more than {} MB", MAX_TOTAL >> 20)));
        }
        take.push((i, rel, max));
    }
    let mut meta: AssetMeta = meta.ok_or_else(|| bad("no asset.json in the zip".into()))?;
    if meta.format > ASSET_FORMAT {
        return Err(bad(format!("asset format {} is newer than this Upfit", meta.format)));
    }
    if !store::valid_id(&meta.id.0) {
        meta.id = store::new_id(&meta.name);
    }
    // existing asset with this id?
    let existing = lib.get(&meta.id).ok();
    let mut replace_dir = None;
    if let Some(ex) = &existing {
        if ex.meta.content_hash == meta.content_hash {
            return Ok((ex.meta.clone(), skipped));
        }
        if replace && ex.meta.section == meta.section {
            replace_dir = Some(ex.dir.clone());
        } else {
            meta.id = store::new_id(&meta.name);
        }
    }
    let final_dir = lib.asset_dir(meta.section, &meta.id);
    let sect = lib.root().join(meta.section.dir_name());
    fs::create_dir_all(&sect).map_err(|e| Error::io(&sect, e))?;
    let tmp = store::temp_dir_for(&final_dir);
    fs::create_dir_all(&tmp).map_err(|e| Error::io(&tmp, e))?;
    let mut nodes_hint = None;
    for (i, rel, max) in take {
        let mut z = za.by_index(i).map_err(|e| bad(e.to_string()))?;
        let dst = contained_join(&tmp, &rel).map_err(bad)?;
        if let Some(d) = dst.parent() {
            fs::create_dir_all(d).map_err(|e| Error::io(d, e))?;
        }
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&dst).map_err(|e| Error::io(&dst, e))?;
        copy_limited(&mut z, &mut f, &rel, max).map_err(bad)?;
        drop(f);
        if rel == format!("{SCENE_DIR}/scene.json") {
            let bytes = fs::read(&dst).map_err(|e| Error::io(&dst, e))?;
            nodes_hint = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v| v.get("nodes").and_then(|n| n.as_array()).map(|a| a.len()));
        }
    }
    // add-on data that cannot be read would break the asset later
    if let Err(e) = crate::addon_data::read(&tmp) {
        let p = store::park_dir(lib.root(), &tmp)?;
        return Err(bad(format!("{e} (extracted copy parked at {})", p.display())));
    }
    store::write_json_atomic(&tmp.join(ASSET_FILE), &meta)?;
    // verify: blobs hash-checked, content hash as declared
    let hash = store::content_hash_dir(&tmp)?;
    if hash != meta.content_hash {
        let p = store::park_dir(lib.root(), &tmp)?;
        return Err(Error::Format { path: zip_path.into(), msg: format!("content hash mismatch (zip says {}, scene is {hash}); extracted copy parked at {}", meta.content_hash, p.display()) });
    }
    if let Err(e) = crate::save::verify_asset_dir(&tmp, &meta, nodes_hint.unwrap_or(0)) {
        let p = store::park_dir(lib.root(), &tmp)?;
        return Err(Error::Other(format!("{e} (extracted copy parked at {})", p.display())));
    }
    if let Some(d) = replace_dir {
        store::park_dir(lib.root(), &d)?;
    }
    fs::rename(&tmp, &final_dir).map_err(|e| Error::io(&tmp, e))?;
    Ok((meta, skipped))
}
