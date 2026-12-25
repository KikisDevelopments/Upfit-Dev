//! "Scan my server / mods folder": kit ids and siren setting ids used by
//! every carcols file under a folder, and picking a free kit id.
//!
//! Files read: any `*.meta` / `*.xml` whose root element is `<CVehicleModelInfoVarGlobal>`
//! (FiveM resources and dlc folders name them `carcols.meta`, `carcols_*.meta`, ...).
//! Archives (`.rpf`) are not opened.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use upfit_meta::carcols::CarcolsFile;
use upfit_meta::kits::{KIT_ID_MAX, KIT_ID_MAX_SINGLE_PLAYER, NEW_KIT_IDS};

/// One id found in a file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct UsedId {
    pub id: u32,
    /// kitName (kits) or empty (sirens).
    pub name: String,
    pub file: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct IdScan {
    /// carcols files read.
    pub files: Vec<PathBuf>,
    pub kits: Vec<UsedId>,
    pub sirens: Vec<UsedId>,
    /// Files that looked like carcols but could not be parsed (path, reason).
    pub errors: Vec<(PathBuf, String)>,
}

impl IdScan {
    pub fn kit_ids(&self) -> BTreeSet<u32> {
        self.kits.iter().map(|u| u.id).collect()
    }
    pub fn siren_ids(&self) -> BTreeSet<u32> {
        self.sirens.iter().map(|u| u.id).collect()
    }
    /// Kit ids used by more than one file / kit in the scan (an existing clash on the server).
    pub fn kit_clashes(&self) -> Vec<(u32, Vec<&UsedId>)> {
        let mut out: Vec<(u32, Vec<&UsedId>)> = vec![];
        for id in self.kit_ids() {
            let users: Vec<&UsedId> = self.kits.iter().filter(|u| u.id == id).collect();
            if users.len() > 1 {
                out.push((id, users));
            }
        }
        out
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 24 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut ents: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    ents.sort();
    for p in ents {
        if p.is_dir() {
            walk(&p, out, depth + 1);
        } else if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("meta") || e.eq_ignore_ascii_case("xml")).unwrap_or(false) {
            out.push(p);
        }
    }
}

/// The text of a file: UTF-16 when it starts with that byte order mark (some editors save it that
/// way), else UTF-8.
fn decode(b: &[u8]) -> std::borrow::Cow<'_, str> {
    let units = |f: fn([u8; 2]) -> u16| b[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<u16>>();
    match b {
        [0xFF, 0xFE, ..] => String::from_utf16_lossy(&units(u16::from_le_bytes)).into(),
        [0xFE, 0xFF, ..] => String::from_utf16_lossy(&units(u16::from_be_bytes)).into(),
        _ => String::from_utf8_lossy(b),
    }
}

/// Read every carcols file under `folder` (recursively) and list the kit / siren ids in use.
pub fn scan_ids(folder: &Path) -> std::io::Result<IdScan> {
    if !folder.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is not a folder", folder.display())));
    }
    let mut files = vec![];
    walk(folder, &mut files, 0);
    let mut s = IdScan::default();
    for p in files {
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let text = decode(&bytes);
        if !text.contains("CVehicleModelInfoVarGlobal") {
            continue;
        }
        match CarcolsFile::parse(&text) {
            Ok(f) => {
                for (id, name) in f.kit_ids() {
                    s.kits.push(UsedId { id, name, file: p.clone() });
                }
                for id in f.siren_ids() {
                    s.sirens.push(UsedId { id, name: String::new(), file: p.clone() });
                }
                s.files.push(p);
            }
            Err(e) => s.errors.push((p, e.to_string())),
        }
    }
    Ok(s)
}

/// Range a new kit id is picked from: 1000..=1023, above every game kit and inside the table single
/// player has. FiveM takes these too.
pub fn default_range() -> RangeInclusive<u32> {
    NEW_KIT_IDS
}

/// Ids only FiveM takes, or single player with a kit limit adjuster. Never picked by itself: the
/// user asks for one.
pub fn high_range() -> RangeInclusive<u32> {
    KIT_ID_MAX_SINGLE_PLAYER + 1..=KIT_ID_MAX
}

/// The id a new kit gets: one that single player has room for, or with `high` one from
/// [`high_range`]. The app's two buttons and the CLI's `--high-id` ask here.
pub fn new_id(used: &std::collections::BTreeSet<u32>, high: bool, seed: &str) -> Option<u32> {
    if high {
        free_id(used, high_range(), seed)
    } else {
        free_kit_id_single_player(used, seed)
    }
}

pub use upfit_meta::kits::{free_kit_id as free_id, free_kit_id_single_player};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_ids() {
        let used: BTreeSet<u32> = [1000, 1001, 1003].into_iter().collect();
        assert_eq!(free_id(&used, 1000..=1003, ""), Some(1002));
        let full: BTreeSet<u32> = (1000..=1003).collect();
        assert_eq!(free_id(&full, 1000..=1003, "x"), None);
        let a = free_id(&BTreeSet::new(), default_range(), "mycar").unwrap();
        assert!(default_range().contains(&a));
        assert_eq!(a, free_id(&BTreeSet::new(), default_range(), "MYCAR").unwrap());
    }

    /// Single player has 1024 kit slots, and no picked id belongs to a game car.
    #[test]
    fn new_ids_fit_single_player() {
        use upfit_meta::kits::{free_kit_id_single_player, is_game_kit_id};
        let mut used = BTreeSet::new();
        while let Some(id) = free_kit_id_single_player(&used, "car") {
            assert!((1..=1023).contains(&id) && !is_game_kit_id(id), "{id}");
            assert_eq!(id >= 1000, used.len() < 24, "1000-1023 go first: {id}");
            used.insert(id);
        }
        assert_eq!(used.len(), 409, "as many as tools/measure_game_ids.py finds free");
        assert_eq!(free_id(&BTreeSet::new(), 990..=1000, "").unwrap(), 990);
        assert_eq!(free_id(&(990..=998).collect(), 990..=1000, "").unwrap(), 1000, "999 is the game's");
        assert!(high_range().contains(&free_id(&BTreeSet::new(), high_range(), "car").unwrap()));
    }

    /// A UTF-16 carcols file used to be skipped without a word.
    #[test]
    fn utf16_files_are_read() {
        let d = std::env::temp_dir().join(format!("upfit_scan107_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let xml = "<CVehicleModelInfoVarGlobal><Kits><Item><kitName>1001_\u{e9}_modkit</kitName><id value=\"1001\" /></Item></Kits><Sirens><Item><id value=\"150\" /></Item></Sirens></CVehicleModelInfoVarGlobal>";
        let units: Vec<u16> = xml.encode_utf16().collect();
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(units.iter().flat_map(|u| u.to_le_bytes())).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(units.iter().flat_map(|u| u.to_be_bytes())).collect();
        std::fs::write(d.join("le.meta"), le).unwrap();
        std::fs::write(d.join("be.meta"), be).unwrap();
        std::fs::write(d.join("utf8.meta"), format!("\u{feff}{xml}")).unwrap();
        // cut in the middle of a character: reported, no panic
        std::fs::write(d.join("cut.meta"), [0xFF, 0xFE, b'<']).unwrap();
        let s = scan_ids(&d).unwrap();
        assert_eq!((s.files.len(), s.errors.len()), (3, 0), "{:?}", s.errors);
        assert!(s.kits.iter().all(|k| k.id == 1001 && k.name == "1001_\u{e9}_modkit") && s.sirens.len() == 3);
    }
}
