//! Zip read (install) / write (share, tests) of add-on text files. Zip-slip safe.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;

use crate::error::{AddonError, Result};
use crate::runtime::{MAX_FILES, MAX_FILES_TOTAL};
use upfit_library::safe_path::safe_relative_path;

/// Most entries of an add-on zip (pictures and other files that are skipped count too).
const MAX_ENTRIES: usize = 5000;

/// Text files of an add-on zip. A single top-level folder is stripped (`ulc/addon.toml` ->
/// `addon.toml`); unsafe names are rejected. The real unpacked bytes are counted: the size a zip
/// declares is only a claim.
pub fn read_zip(path: &Path) -> Result<BTreeMap<String, String>> {
    read_zip_with(path).map(|r| r.0)
}

/// [`read_zip`], and the names of the files that are no part of an add-on.
pub fn read_zip_with(path: &Path) -> Result<(BTreeMap<String, String>, Vec<String>)> {
    let f = std::fs::File::open(path)?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| AddonError::Install(format!("not a zip: {e}")))?;
    if z.len() > MAX_ENTRIES {
        return Err(AddonError::Install(format!("{} files in the zip, more than {MAX_ENTRIES}", z.len())));
    }
    let mut raw: Vec<(String, String)> = vec![];
    let mut skipped = vec![];
    let mut left = MAX_FILES_TOTAL as u64;
    for i in 0..z.len() {
        let e = z.by_index(i).map_err(|e| AddonError::Install(e.to_string()))?;
        if e.is_dir() {
            continue;
        }
        let name = e.name().map_err(|e| AddonError::Install(format!("a file name in the zip cannot be read: {e}")))?.replace('\\', "/");
        safe_relative_path(&name).map_err(|e| AddonError::Install(format!("unsafe path in zip: {e}")))?;
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if !["toml", "json", "lua", "md", "txt"].contains(&ext.as_str()) || name.contains("/parked/") || name.starts_with("parked/") {
            skipped.push(name);
            continue;
        }
        if raw.len() >= MAX_FILES {
            return Err(AddonError::Install(format!("more than {MAX_FILES} files")));
        }
        let mut b = vec![];
        e.take(left + 1).read_to_end(&mut b).map_err(|e| AddonError::Install(format!("{name}: {e}")))?;
        left = left.checked_sub(b.len() as u64).ok_or_else(|| AddonError::Install("add-on text files exceed 4 MiB".into()))?;
        let s = String::from_utf8(b).map_err(|_| AddonError::Install(format!("{name} is not UTF-8 text")))?;
        raw.push((name, s));
    }
    let has_root = raw.iter().any(|(n, _)| n == "addon.toml" || n == "addon.json");
    let prefix = if has_root {
        String::new()
    } else {
        let tops: std::collections::BTreeSet<&str> = raw.iter().filter_map(|(n, _)| n.split_once('/').map(|x| x.0)).collect();
        match tops.into_iter().collect::<Vec<_>>()[..] {
            [one] => format!("{one}/"),
            _ => return Err(AddonError::Install("zip has no addon.toml at its root or in a single top folder".into())),
        }
    };
    skipped.extend(raw.iter().filter(|(n, _)| !n.starts_with(&prefix)).map(|(n, _)| n.clone()));
    Ok((raw.into_iter().filter_map(|(n, s)| n.strip_prefix(&prefix).map(|r| (r.to_string(), s))).collect(), skipped))
}

/// Write `files` as a zip below folder `top/` (empty = root).
pub fn write_zip(path: &Path, top: &str, files: &BTreeMap<String, String>) -> Result<()> {
    let f = std::fs::File::create(path)?;
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, s) in files {
        let name = if top.is_empty() { n.clone() } else { format!("{top}/{n}") };
        z.start_file(name, opt).map_err(|e| AddonError::Io(e.to_string()))?;
        z.write_all(s.as_bytes())?;
    }
    z.finish().map_err(|e| AddonError::Io(e.to_string()))?;
    Ok(())
}
