//! upfit-meta: GTA V vehicle metadata files, parsed losslessly.
//!
//! Every file is held as a [`xml::Document`] (a byte-exact DOM: whitespace, comments,
//! attribute quoting and entity spelling survive an unmodified round trip) with typed
//! views on top:
//! - [`vehicles`]      `vehicles.meta`      (CVehicleModelInfo__InitDataList)
//! - [`carvariations`] `carvariations.meta` (CVehicleModelInfoVariation, char_array dialect)
//! - [`handling`]      `handling.meta`      (CHandlingDataMgr / CHandlingData + SubHandlingData passthrough)
//! - `carcols`         `carcols.meta`       (sirens + lights; owned by the lighting editor)
//!
//! Edits through the typed setters touch only the targeted nodes, so an edited file
//! diffs against its source exactly where the user changed something.
//!
//! [`template`] builds a project's initial set from the vanilla `police` entries (same
//! text as `tools/make_install_layouts.py`), [`vanilla`] holds the colour palette, the
//! vanilla model list and the on-disk vanilla handling library.

pub mod xml;
pub mod field;
pub mod vehicles;
pub mod carvariations;
pub mod handling;
pub mod carcols;
pub mod kits;
pub mod siren_limit;
pub mod stock_cars;
pub mod template;
pub mod vanilla;

pub use siren_limit::SirenLimit;
pub use xml::{Document, Element, Node, XmlError};

/// CRLF -> LF (data files may be checked out with CRLF under `core.autocrlf`).
pub fn lf(s: &str) -> String {
    s.replace("\r\n", "\n")
}
