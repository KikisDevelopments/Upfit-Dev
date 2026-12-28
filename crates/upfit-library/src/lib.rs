//! Upfit Asset Library: one library folder with three sections — **Base models**
//! (clean cars, read-only), **Vehicle-specific parts** (grouped by the base they fit) and
//! **Universal parts** (lightbars, antennas, spotlights, radios, consoles, plates…) — plus the
//! credits model that ends up in the package's `CREDITS.txt` / `README.md` / forum block.
//!
//! # On disk
//!
//! ```text
//! <library>/library.json                 {"format": 1, "name": ..., "created": ...}
//! <library>/bases/<id>/                  one folder per asset (id = folder name)
//! <library>/vehicle-parts/<id>/
//! <library>/universal-parts/<id>/
//!     asset.json                         AssetMeta (format 1, pretty JSON, human-editable)
//!     thumb.png                          optional, set via Library::set_thumbnail
//!     scene.upfit/                       a normal Upfit project folder (project.json,
//!                                        scene.json, meshes/<hash>.bin, textures/<hash>.dds)
//! <library>/presets/<kind>/<id>/preset.json  templates/presets (see [`presets`])
//! <library>/parked/                      assets moved aside by park_asset (never deleted)
//! ```
//!
//! Assets are written atomically: built in a `.<id>.tmp-*` sibling folder, verified (scene
//! reloads with every blob hash checked), then renamed into place. Base folders are never
//! written by any project operation.
//!
//! # API map (what the app calls)
//!
//! | UI action | call |
//! |---|---|
//! | settings (library path, update check) | [`LibrarySettings::load`] / [`LibrarySettings::save`] (`%LOCALAPPDATA%/upfit/library_settings.json`) |
//! | open / init | [`Library::open`], [`Library::create`], [`Library::open_or_create`] |
//! | browse / search / filter | [`Library::list`], [`Library::scan`], [`Library::search`] ([`Query`]), [`Library::find`], [`Library::get`] |
//! | thumbnail slot | [`AssetEntry::thumbnail`], [`Library::set_thumbnail`] (PNG bytes) |
//! | Save selection as part | [`Library::save_part_from_project`] / [`Library::save_part`] ([`AssetDraft`]) |
//! | Save as base | [`Library::save_base`] |
//! | edit credits / tags | [`Library::update_meta`] |
//! | New project from base | [`Library::new_project_from_base`] |
//! | Insert / drag to viewport | [`Library::insert_asset`] ([`InsertOptions`] -> [`InsertResult`], ONE undo step) |
//! | newer version notice | [`Library::check_updates`] |
//! | share | [`Library::export_zip`], [`Library::import_zip`] |
//! | credits | [`credits_for`] -> [`CreditsReport`]; [`render_credits_txt`], [`render_readme_md`], [`render_forum_block`] |
//!
//! After `insert_asset` / `new_project_from_base` the app must refresh its document from
//! `project.scene()` (the insert is one journaled `Op::Batch`; undo/redo via `Project::undo/redo`).
//!
//! ```no_run
//! use upfit_library::*;
//! let lib = Library::open_or_create("D:/Upfit Library")?;
//! let hits = lib.search(&Query { text: "lightbar".into(), section: Some(Section::Universal), ..Default::default() });
//! let mut project = upfit_project::Project::open("Car.upfit")?;
//! let res = lib.insert_asset(&mut project, &hits[0].meta.id, &InsertOptions::default())?;
//! println!("under {:?} (None = top level), sirens {:?}", res.attached_to, res.siren_map);
//! let credits = credits_for(&project);
//! let block = render_forum_block(&credits, &CreditsHeader::default());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]

pub mod addon_data;
pub mod asset;
pub mod attach;
pub mod credits;
mod credits_render;
pub mod error;
mod insert;
mod insert_edit;
mod library;
pub mod presets;
pub mod safe_path;
mod save;
pub mod sirens;
pub mod siren_numbering;
mod store;
pub mod subset;
mod zipio;

pub use addon_data::{AddonFragment, AddonFragments, PartMap, ADDON_DATA_FILE};
pub use asset::{AssetDraft, AssetId, AssetMeta, AssetStats, Attach, PartBounds, Credits, LicenseTerm, Provenance, Section, ASSET_FORMAT, CATEGORIES};
pub use credits::{credits_for, credits_from_props, render_credits_txt, render_forum_block, render_readme_md, AuthorCredit, CreditsHeader, CreditsReport, ForumBlock, UsedAsset, PROP_BASE, PROP_PARTS};
pub use error::{Error, Result};
pub use insert_edit::{InsertAt, InsertEdit};
pub use save::scene_bounds;
pub use library::{default_library_dir, AssetEntry, InsertOptions, InsertResult, Library, LibraryManifest, LibrarySettings, Query, UpdateInfo};
