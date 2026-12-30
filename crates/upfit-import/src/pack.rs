//! Cars in an `.rpf` archive (`dlc.rpf`, `vehicles.rpf`).
//!
//! [`Pack::open`] lists the cars, [`import_from_pack`] reads one of them. The bytes go through the same functions as those of
//! a loose `.yft` ([`crate::yft`]), and the author's lock is checked there: an archive is no way around it.
//!
//! A file in a pack is named by a path that starts with the pack's own: `D:/dlc.rpf/x64/vehicles.rpf/car.yft`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use upfit_rpf::{Encryption, Error as PackError, KeySource, Problem};
use upfit_rpf::{Archive, Entry, Kind};

use crate::{yft, ImportError, ImportOptions, ImportReport, Progress, Result};
use upfit_scene::Scene;

/// Larger files are not vehicle metas somebody wrote.
const MAX_META: u64 = 32 << 20;
/// All metas of a pack together. A small archive can name the same data many times.
const MAX_METAS: u64 = 256 << 20;

/// One car of a pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackCar {
    /// Model name, as the file is written.
    pub name: String,
    pub files: yft::VehicleFiles,
    /// What the list of cars and the import report say about it.
    pub notes: Vec<String>,
}

impl PackCar {
    /// The model first, then what goes with it.
    pub fn paths(&self) -> Vec<PathBuf> {
        let f = &self.files;
        std::iter::once(&f.yft).chain([&f.hi, &f.ytd, &f.ytd_hi].into_iter().flatten()).cloned().collect()
    }
}

/// An opened archive and the cars in it.
#[derive(Debug)]
pub struct Pack {
    path: PathBuf,
    archive: Archive,
    cars: Vec<PackCar>,
    /// Every `.meta` that could be read, by path.
    metas: Vec<(PathBuf, Vec<u8>)>,
}

/// Is this an archive? By its first bytes; a file that is only called `.rpf` counts too, so that it gets a clear answer.
pub fn is_pack(path: &Path) -> bool {
    path.is_file() && crate::detect(path) == crate::FormatKind::Rpf
}

/// What to tell the user when an archive cannot be opened.
pub fn explain(path: &Path, e: &PackError) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match e {
        PackError::Encrypted(Encryption::Ng) => format!("{name} is encrypted the way the game's own archives are (NG). Upfit cannot open the game's own archives."),
        PackError::Encrypted(Encryption::Aes) => format!("{name} is encrypted (AES). Upfit can only open it with the key from your own copy of the game."),
        PackError::WrongKey => format!("{name} did not open with the key from your GTA5.exe. It was encrypted with another key, or it is damaged."),
        PackError::KeyNotFound => "Upfit did not find the key in this GTA5.exe. It may be a newer or changed version of the game. Encrypted packs cannot be opened with it.".into(),
        PackError::NotRpf7(_) => format!("{name} is not a GTA V archive."),
        PackError::Damaged(why) => format!("{name} is damaged or was not downloaded completely: {why}."),
        PackError::Io(e) => format!("{name} could not be read: {e}"),
        other => format!("{name} was not opened: {other}."),
    }
}

impl Pack {
    /// Read the lists of an archive and its metas, not the models. `None` = cancelled.
    pub fn open(path: &Path, key: Option<&KeySource>, progress: &Progress) -> std::result::Result<Option<Pack>, PackError> {
        if progress.step("Reading the pack", 0.1).is_err() {
            return Ok(None);
        }
        let archive = match key {
            Some(k) => Archive::open_with(path, k)?,
            None => Archive::open(path)?,
        };
        let mut pack = Pack { path: path.to_path_buf(), archive, cars: vec![], metas: vec![] };
        let found = pack.archive.find_vehicles();
        let label = |e: &Entry| path.join(&e.path);
        let mut left = MAX_METAS;
        let mut metas = vec![];
        for (i, m) in found.metas.iter().enumerate() {
            if progress.step("Reading the car's data files", 0.2 + 0.7 * i as f32 / found.metas.len() as f32).is_err() {
                return Ok(None);
            }
            if m.size > MAX_META || m.size > left {
                continue;
            }
            left -= m.size;
            if let Ok(b) = pack.archive.read(m) {
                metas.push((label(m), b));
            }
        }
        metas.sort_by(|a, b| a.0.cmp(&b.0));
        let textures = texture_names(&metas);
        let ytd = |name: &str| pack.archive.entries().iter().find(|e| e.is_file() && e.name().eq_ignore_ascii_case(name));
        let mut cars = vec![];
        for v in &found.vehicles {
            let mut car = PackCar {
                name: v.name.to_owned(),
                files: yft::VehicleFiles { yft: label(v.yft), hi: v.hi.map(label), ytd: v.ytd.map(label), ytd_hi: v.hi_ytd.map(label) },
                notes: vec![],
            };
            // vehicles.meta decides which texture file the game loads
            if let Some(t) = textures.get(&v.name.to_ascii_lowercase()).filter(|t| !t.eq_ignore_ascii_case(v.name)) {
                if let Some(e) = ytd(&format!("{t}.ytd")) {
                    car.files.ytd = Some(label(e));
                    car.files.ytd_hi = ytd(&format!("{t}+hi.ytd")).map(label);
                    car.notes.push(format!("textures: {t}.ytd, as the car's vehicles.meta says"));
                } else {
                    let used = if car.files.ytd.is_some() { format!("; {}.ytd is used instead", v.name) } else { String::new() };
                    car.notes.push(format!("textures: the car's vehicles.meta names {t}.ytd, which is not in the pack{used}"));
                }
            }
            cars.push(car);
        }
        cars.sort_by_key(|c| c.name.to_ascii_lowercase());
        drop(found);
        (pack.cars, pack.metas) = (cars, metas);
        Ok(Some(pack))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// By name.
    pub fn cars(&self) -> &[PackCar] {
        &self.cars
    }

    pub fn car(&self, name: &str) -> Option<&PackCar> {
        self.cars.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Files and archives inside that cannot be read.
    pub fn problems(&self) -> &[Problem] {
        self.archive.problems()
    }

    /// An archive inside is encrypted and was left closed.
    pub fn closed_inside(&self, how: Encryption) -> bool {
        self.problems().iter().any(|p| matches!(p.error, PackError::Encrypted(e) if e == how))
    }

    /// For a pack without a car: what it holds instead.
    pub fn no_car(&self) -> String {
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        let mut n = 0;
        for e in self.archive.entries().iter().filter(|e| e.is_file() && e.kind != Kind::Archive) {
            n += 1;
            *kinds.entry(e.name().rsplit_once('.').map_or("without an ending".into(), |(_, x)| format!(".{}", x.to_ascii_lowercase()))).or_default() += 1;
        }
        let name = self.file_name();
        let mut s = format!("There is no car in {name}. ");
        if n == 0 {
            s += "The pack is empty.";
        } else {
            let mut kinds: Vec<_> = kinds.into_iter().collect();
            kinds.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let more = kinds.len().saturating_sub(6);
            let list: Vec<String> = kinds.iter().take(6).map(|(k, n)| format!("{n} {k}")).collect();
            s += &format!("It holds {n} file{}: {}{}.", if n == 1 { "" } else { "s" }, list.join(", "), if more > 0 { " and others" } else { "" });
        }
        let closed: Vec<&str> = self.problems().iter().filter(|p| matches!(p.error, PackError::Encrypted(_))).map(|p| p.path.as_str()).take(3).collect();
        if !closed.is_empty() {
            s += &format!(" An archive inside is encrypted and was not opened: {}.", closed.join(", "));
        }
        s
    }

    /// The bytes of a file by its path; a path outside the pack is read from disk (a file the user added).
    pub fn read(&self, path: &Path) -> Result<Vec<u8>> {
        let Ok(rel) = path.strip_prefix(&self.path) else { return yft::read_file(path) };
        let io = |msg: String| ImportError::Io { path: path.to_path_buf(), msg };
        let e = self.archive.find(&rel.to_string_lossy()).ok_or_else(|| io("it is not in the pack".into()))?;
        self.archive.read(e).map_err(|e| io(e.to_string()))
    }

    /// Why this car will not be opened, if so: its author's lock (model or `_hi`), or damage. Nothing is built from it.
    pub fn refusal(&self, car: &PackCar) -> Option<ImportError> {
        let look = |p: &PathBuf| self.read(p).and_then(|b| yft::parse_yft_bytes(p, &b)).err();
        look(&car.files.yft).or_else(|| car.files.hi.as_ref().and_then(look).filter(|e| matches!(e, ImportError::Protected { .. } | ImportError::Unverified { .. })))
    }
}

/// Model name (lower case) -> `txdName`, from every `vehicles.meta`.
fn texture_names(metas: &[(PathBuf, Vec<u8>)]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (_, b) in metas {
        let Ok(v) = upfit_meta::vehicles::VehiclesMeta::parse(&String::from_utf8_lossy(b)) else { continue };
        for (i, model) in v.model_names().into_iter().enumerate() {
            if let Some(t) = v.get(i, "txdName").map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
                out.entry(model.to_ascii_lowercase()).or_insert(t);
            }
        }
    }
    out
}

/// Import a car of a pack. `paths` are the files to use, the model among them ([`PackCar::paths`], or fewer), and loose files
/// or `.meta` files the user adds; empty = all of the car's.
pub fn import_from_pack(pack: &Pack, car: &PackCar, paths: &[PathBuf], options: &ImportOptions, progress: &Progress) -> Result<(Scene, ImportReport)> {
    progress.step("reading", 0.0)?;
    let files = if paths.is_empty() { car.files.clone() } else { yft::sort_given(paths) };
    let (mut scene, mut rep) = yft::import_files(&files, &|p| pack.read(p), progress)?;
    let given = yft::metas_given(paths);
    if !given.is_empty() {
        let c = upfit_export::own_metas::read(&files.yft, &car.name, &given).map_err(ImportError::Other)?;
        yft::take_metas(&mut scene, &mut rep, c);
    } else if options.no_own_metas {
        rep.note(upfit_export::own_metas::NOT_READ);
    } else {
        yft::take_metas(&mut scene, &mut rep, upfit_export::own_metas::read_loaded(&car.name, &pack.metas));
    }
    for n in &car.notes {
        rep.note(n.clone());
    }
    for p in pack.problems() {
        rep.warn(format!("{}: {}", p.path, p.error));
    }
    crate::finish_import(scene, rep, crate::FormatKind::Yft, &files.yft, options, progress)
}
