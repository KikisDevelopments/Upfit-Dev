//! `upfit-cli rpf`: list, unpack and build `.rpf` archives, and the car of a pack for `import yft`.
//!
//!   upfit-cli rpf list    <dlc.rpf>
//!   upfit-cli rpf extract <dlc.rpf> --out <new folder>    archives inside become folders called `..._name.rpf`
//!   upfit-cli rpf build   <folder> --out <dlc.rpf>        the other way round
//!
//! `--gta <game folder>`: an archive with AES encryption is opened with the key in that `GTA5.exe`. The key is read into
//! memory and is neither printed nor saved.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use serde_json::json;
use upfit_import::pack::{explain, Encryption, KeySource, Pack, PackError};
use upfit_import::Progress;
use upfit_library::safe_path::{contained_join, safe_file_name, same_file_key, write_new};
use upfit_rpf::{Archive, ArchiveWriter, Content, Existing, Kind, Store};

use crate::out;

/// All files of one `rpf extract` together. A small archive can name the same data many times.
const MAX_OUT: u64 = 32 << 30;
const NOT_TRIED: &str = "opening encrypted packs has not been tried on a real one yet";

#[derive(Subcommand, Clone)]
pub enum RpfCmd {
    /// What is in an archive, archives inside it included, and which cars; writes nothing
    List {
        /// the .rpf archive
        pack: PathBuf,
        /// folder of your GTA V, only for an archive with AES encryption: the key is read from its GTA5.exe and not saved
        #[arg(long)]
        gta: Option<PathBuf>,
    },
    /// Unpack an archive into a new folder. An archive inside it becomes a folder with its name. Models
    /// and textures come out as the .yft and .ytd files other tools know. Scripts and encrypted files are left out
    Extract {
        /// the .rpf archive; it is only read
        pack: PathBuf,
        /// folder to write to; it must be new or empty
        #[arg(long)]
        out: PathBuf,
        /// folder of your GTA V, only for an archive with AES encryption: the key is read from its GTA5.exe and not saved
        #[arg(long)]
        gta: Option<PathBuf>,
    },
    /// Build a new archive from a folder. A folder in it whose name ends in .rpf becomes an archive inside.
    /// The result is read back and compared before it gets its name. One PC loaded packs built this way in story mode; nothing else was tried.
    Build {
        /// folder with the contents, for example one that `rpf extract` made
        dir: PathBuf,
        /// the .rpf to write
        #[arg(long)]
        out: PathBuf,
        /// replace the file if it is there already
        #[arg(long)]
        replace: bool,
    },
}

pub fn run(cmd: RpfCmd) -> Result<i32> {
    match cmd {
        RpfCmd::List { pack, gta } => list(&pack, gta.as_deref()),
        RpfCmd::Extract { pack, out, gta } => extract(&pack, &out, gta.as_deref()),
        RpfCmd::Build { dir, out, replace } => build(&dir, &out, replace),
    }
}

/// The key for encrypted archives, from the `GTA5.exe` of `--gta`.
pub fn game_key(gta: &Path) -> Result<KeySource> {
    let exe = if gta.is_file() { gta.to_path_buf() } else { gta.join("GTA5.exe") };
    if !exe.is_file() {
        bail!("--gta {}: there is no GTA5.exe", gta.display());
    }
    crate::say!("note: {NOT_TRIED}");
    KeySource::from_game_exe(&exe).map_err(|e| anyhow!("{}", explain(&exe, &e)))
}

/// Open with `f`; when only AES is in the way and there is a game folder, once more with its key.
fn with_key<T>(path: &Path, gta: Option<&Path>, f: impl Fn(Option<&KeySource>) -> std::result::Result<T, PackError>, closed: impl Fn(&T) -> bool) -> Result<T> {
    if !path.is_file() {
        bail!("{}: file not found", path.display());
    }
    let first = f(None);
    let aes = match &first {
        Ok(t) => closed(t),
        Err(e) => matches!(e, PackError::Encrypted(Encryption::Aes)),
    };
    let said = |e: PackError| anyhow!("{}", explain(path, &e));
    match gta {
        Some(gta) if aes => {
            f(Some(&game_key(gta)?)).map_err(said)
        }
        None if first.is_err() && aes => Err(first.err().map(said).unwrap_or_else(|| anyhow!("encrypted")).context("add --gta <folder of your game>")),
        _ => first.map_err(said),
    }
}

fn open(path: &Path, gta: Option<&Path>) -> Result<Archive> {
    let closed = |a: &Archive| a.problems().iter().any(|p| matches!(p.error, PackError::Encrypted(Encryption::Aes)));
    with_key(path, gta, |k| k.map_or_else(|| Archive::open(path), |k| Archive::open_with(path, k)), closed)
}

/// The pack and the name of its car, for `import yft`.
pub fn pack_and_car(path: &Path, gta: Option<&Path>, car: Option<&str>) -> Result<(Pack, String)> {
    let closed = |p: &Option<Pack>| p.as_ref().is_some_and(|p| p.closed_inside(Encryption::Aes));
    let pack = with_key(path, gta, |k| Pack::open(path, k, &Progress::none()), closed)?.context("cancelled")?;
    let names = || pack.cars().iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
    let name = match (pack.cars(), car) {
        ([], _) => bail!("{}", pack.no_car()),
        (_, Some(n)) => pack.car(n).with_context(|| format!("--car {n}: {} has no car of this name. It has: {}", pack.file_name(), names()))?.name.clone(),
        ([one], None) => one.name.clone(),
        (many, None) => bail!("{} holds {} cars. Choose one with --car: {}", pack.file_name(), many.len(), names()),
    };
    Ok((pack, name))
}

fn kind(k: &Kind) -> &'static str {
    match k {
        Kind::Folder => "folder",
        Kind::Archive => "archive",
        Kind::Binary { .. } => "file",
        Kind::Resource { .. } => "resource",
    }
}

fn list(path: &Path, gta: Option<&Path>) -> Result<i32> {
    let a = open(path, gta)?;
    let files: Vec<_> = a.entries().iter().filter(|e| e.is_file()).collect();
    for e in &files {
        crate::say!("{:>12}  {:<8}  {}", e.size, kind(&e.kind), e.path);
    }
    let found = a.find_vehicles();
    let cars: Vec<_> = found.vehicles.iter().map(|v| json!({"name": v.name, "model": v.yft.path, "hi": v.hi.map(|e| &e.path), "textures": v.ytd.map(|e| &e.path), "hi_textures": v.hi_ytd.map(|e| &e.path)})).collect();
    crate::say!("{}: {} files", path.display(), files.iter().filter(|e| e.kind != Kind::Archive).count());
    if !cars.is_empty() {
        crate::say!("models: {}", found.vehicles.iter().map(|v| v.name).collect::<Vec<_>>().join(", "));
    }
    let problems: Vec<String> = a.problems().iter().map(|p| if p.path.is_empty() { p.error.to_string() } else { format!("{}: {}", p.path, p.error) }).collect();
    for p in &problems {
        crate::say!("warning: {p}");
    }
    let entries: Vec<_> = files.iter().map(|e| json!({"path": e.path, "kind": kind(&e.kind), "size": e.size, "stored": e.stored_size, "readable": e.blocked.is_none()})).collect();
    out::json(&json!({"pack": path, "entries": entries, "models": cars, "warnings": problems}));
    Ok(out::findings_code(problems.len()))
}

fn check_total(sizes: impl Iterator<Item = u64>) -> Result<()> {
    if sizes.fold(0u64, u64::saturating_add) > MAX_OUT {
        bail!("the files in this archive would take more than {} GB; nothing was written", MAX_OUT >> 30);
    }
    Ok(())
}

fn extract(path: &Path, dir: &Path, gta: Option<&Path>) -> Result<i32> {
    let a = open(path, gta)?;
    if dir.exists() && std::fs::read_dir(dir).map(|mut d| d.next().is_some()).unwrap_or(true) {
        bail!("{}: already exists and is not an empty folder", dir.display());
    }
    // every name is checked before anything is written; the names come from the archive
    let mut plan = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut warnings = vec![];
    for e in a.entries().iter().skip(1) {
        let to = contained_join(dir, &e.path).map_err(|why| anyhow!("{why}; nothing was written"))?;
        if !seen.insert(same_file_key(&e.path)) {
            bail!("{}: the archive has two files with this name; nothing was written", e.path);
        }
        match e.blocked {
            Some(why) => warnings.push(format!("{}: left out: {why}", e.path)),
            None => plan.push((e, to)),
        }
    }
    for p in a.problems().iter().filter(|p| !matches!(p.error, PackError::Blocked { .. })) {
        warnings.push(format!("{}: {}", p.path, p.error));
    }
    let is_file = |k: &Kind| !matches!(k, Kind::Folder | Kind::Archive);
    check_total(plan.iter().filter(|(e, _)| is_file(&e.kind)).map(|(e, _)| e.size))?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let (mut files, mut bytes) = (0usize, 0u64);
    for (e, to) in &plan {
        if !is_file(&e.kind) {
            std::fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
            continue;
        }
        match a.read(e) {
            Ok(b) => {
                write_new(to, &b).with_context(|| format!("writing {}", to.display()))?;
                files += 1;
                bytes += b.len() as u64;
            }
            Err(err) => warnings.push(format!("left out: {err}")),
        }
    }
    crate::say!("{}: {files} files, {bytes} bytes", dir.display());
    for w in &warnings {
        crate::say!("warning: {w}");
    }
    out::json(&json!({"pack": path, "out": dir, "files": files, "bytes": bytes, "warnings": warnings}));
    Ok(out::findings_code(warnings.len()))
}

fn build(dir: &Path, target: &Path, replace: bool) -> Result<i32> {
    if !dir.is_dir() {
        bail!("{}: folder not found", dir.display());
    }
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if !parent.is_dir() {
        bail!("--out {}: the folder does not exist", target.display());
    }
    if parent.canonicalize()?.starts_with(dir.canonicalize()?) {
        bail!("--out {}: this is inside the folder to pack; choose another place", target.display());
    }
    let mut w = ArchiveWriter::new();
    add(&mut w, dir, "", 0)?;
    let done = w.write_to(target, if replace { Existing::Replace } else { Existing::Refuse }).map_err(|e| match e {
        upfit_rpf::WriteError::Exists(p) => anyhow!("{}: already exists (use --replace)", p.display()),
        e => anyhow!("{e}"),
    })?;
    crate::say!("{}: {} files, {} bytes. One PC loaded packs built this way in story mode; nothing else was tried.", target.display(), done.files, done.bytes);
    out::json(&json!({"out": target, "files": done.files, "bytes": done.bytes}));
    Ok(out::EXIT_OK)
}

fn add(w: &mut ArchiveWriter, dir: &Path, at: &str, depth: usize) -> Result<()> {
    if depth > 40 {
        bail!("{}: more than 40 folders deep", dir.display());
    }
    let read = || format!("reading {}", dir.display());
    let mut n = 0;
    for f in std::fs::read_dir(dir).with_context(read)? {
        let f = f.with_context(read)?;
        let name = f.file_name().into_string().map_err(|_| anyhow!("{}: a name that is not plain text", dir.display()))?;
        safe_file_name(&name).map_err(|e| anyhow!("{e}"))?;
        let path = if at.is_empty() { name } else { format!("{at}/{name}") };
        let kind = f.file_type().with_context(read)?;
        if kind.is_symlink() {
            bail!("{}: this is a link; Upfit packs only what is in the folder itself", f.path().display());
        } else if kind.is_dir() {
            add(w, &f.path(), &path, depth + 1)?;
        } else {
            w.add(&path, Content::File(f.path()), Store::Auto)?;
        }
        n += 1;
    }
    if n == 0 && !at.is_empty() {
        w.add_folder(at)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn there_is_a_limit_for_all_files_together() {
        assert!(super::check_total([super::MAX_OUT].into_iter()).is_ok());
        assert!(super::check_total([super::MAX_OUT, 1].into_iter()).is_err());
        assert!(super::check_total([u64::MAX, u64::MAX].into_iter()).is_err());
    }
}
