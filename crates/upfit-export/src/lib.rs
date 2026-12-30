//! # upfit-export
//!
//! Scene -> GTA V vehicle: `<name>.yft` (L1..L4 in High/Med/Low/VLow), `<name>_hi.yft` (L0 in
//! High) and `<name>.ytd`, built on the clean-room `upfit-rage` writer.

pub mod batch;
pub mod bisect;
pub mod bone_budget;
pub mod build;
pub mod checks;
pub mod collision;
pub mod collision_edit;
pub mod contrib;
pub mod dlc;
#[cfg(windows)]
pub mod game;
/// Without an installed game: only what the package builder and the settings need.
#[cfg(not(windows))]
pub mod game {
    pub use crate::user_dir::*;
}
pub mod glass;
pub mod gxt2;
pub mod health;
pub mod kits;
pub mod liveries;
pub mod lock;
pub mod material;
mod material_names;
pub mod mesh;
mod model_nodes;
pub mod names;
pub mod own_metas;
pub mod package;
pub mod paint;
pub mod rig;
pub mod rig_check;
pub mod templates;
mod user_dir;
pub mod yft;
pub mod ytd;

pub use build::*;
/// A path for people: one kind of separator. A path typed with `/` and joined by Windows has both.
pub fn shown_path(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    if s.contains('/') { s.replace('\\', "/") } else { s }
}
/// The one check for names that become files.
pub use upfit_library::safe_path;
/// Siren numbers, extras and sub-scenes, for merging one car file into another.
pub use upfit_library::{addon_data::shift_extras, sirens, subset};
