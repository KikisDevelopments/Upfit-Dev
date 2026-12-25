//! Vanilla reference data: the vehicle colour palette (carcols `<Colors>`, index ->
//! ARGB/name), the vanilla model list (audio hash dropdown, class/type), and the vanilla
//! handling library read from the extracted corpus on disk (`docs/dev/reports/raw/vanilla/raw`,
//! gitignored game data; never extracted by Upfit itself).

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Deserialize)]
pub struct VanillaColor {
    pub index: u32,
    /// `0xAARRGGBB` as stored by Rockstar.
    pub argb: String,
    pub metallic: String,
    pub name: String,
}

impl VanillaColor {
    /// (r, g, b)
    pub fn rgb(&self) -> [u8; 3] {
        let v = u32::from_str_radix(self.argb.trim_start_matches("0x"), 16).unwrap_or(0);
        [(v >> 16) as u8, (v >> 8) as u8, v as u8]
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct VanillaVehicle {
    pub model: String,
    pub handling: String,
    pub class: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub make: String,
}

#[derive(Deserialize)]
struct ColorsFile {
    colors: Vec<VanillaColor>,
}
#[derive(Deserialize)]
struct VehiclesFile {
    vehicles: Vec<VanillaVehicle>,
}

/// The 161 vanilla vehicle colours (index = carvariations colour index).
pub fn colors() -> &'static [VanillaColor] {
    static C: OnceLock<Vec<VanillaColor>> = OnceLock::new();
    C.get_or_init(|| serde_json::from_str::<ColorsFile>(include_str!("../data/vanilla_colors.json")).expect("colour table").colors)
}

pub fn color(index: u8) -> Option<&'static VanillaColor> {
    colors().get(index as usize)
}

/// Vanilla models (base + update vehicles.meta): candidates for `audioNameHash` and the
/// handling "copy from" picker.
pub fn vehicles() -> &'static [VanillaVehicle] {
    static V: OnceLock<Vec<VanillaVehicle>> = OnceLock::new();
    V.get_or_init(|| serde_json::from_str::<VehiclesFile>(include_str!("../data/vanilla_vehicles.json")).expect("vehicle table").vehicles)
}

/// Common audio choices for police builds (shown first in the dropdown).
pub const POLICE_AUDIO: &[&str] = &["police", "police2", "police3", "police4", "fbi", "fbi2", "sheriff", "sheriff2", "policet", "pranger", "riot"];

/// The extracted vanilla corpus (`<repo>/docs/dev/reports/raw/vanilla`): `$UPFIT_VANILLA_DIR`, else
/// the first ancestor of the current dir / executable that has it.
pub fn vanilla_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("UPFIT_VANILLA_DIR").map(PathBuf::from) {
        if d.is_dir() {
            return Some(d);
        }
    }
    let mut starts: Vec<PathBuf> = vec![];
    if let Ok(c) = std::env::current_dir() {
        starts.push(c);
    }
    if let Ok(e) = std::env::current_exe() {
        starts.push(e);
    }
    for s in starts {
        for a in s.ancestors() {
            let d = a.join("docs").join("dev").join("reports").join("raw").join("vanilla");
            if d.join("raw").is_dir() {
                return Some(d);
            }
        }
    }
    None
}

/// Vanilla handling.meta files found on disk (update first: it overrides the base game).
pub fn handling_files(dir: &Path) -> Vec<PathBuf> {
    ["update_update_common_data_handling.meta", "common_data_handling.meta"].iter().map(|f| dir.join("raw").join(f)).filter(|p| p.is_file()).collect()
}

/// Vanilla handling library: every CHandlingData entry by name (update wins), loaded once.
pub fn handling_library() -> Option<&'static crate::handling::HandlingMeta> {
    static H: OnceLock<Option<crate::handling::HandlingMeta>> = OnceLock::new();
    H.get_or_init(|| {
        let dir = vanilla_dir()?;
        let f = handling_files(&dir).into_iter().next()?;
        let t = std::fs::read_to_string(f).ok()?;
        crate::handling::HandlingMeta::parse(t.trim_start_matches('\u{feff}')).ok()
    })
    .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette() {
        assert_eq!(colors().len(), 161);
        assert_eq!(color(134).unwrap().name, "Pure White");
        assert_eq!(color(134).unwrap().rgb(), [255, 255, 255]);
        assert_eq!(color(0).unwrap().rgb(), [8, 8, 8]);
        assert!(vehicles().iter().any(|v| v.model == "police" && v.class == "VC_EMERGENCY"));
    }
}
