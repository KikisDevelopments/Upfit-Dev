//! Upfit's own project format and save system.
//!
//! A project is a folder `<name>.upfit/`:
//!
//! ```text
//! project.json              manifest: format version, name, dates, settings
//! scene.json                hierarchy, transforms, materials, params; refers
//!                           to blobs by content hash (written LAST = commit)
//! meshes/<hash>.bin         geometry blobs (versioned header, lz4/zstd)
//! textures/<hash>.dds       DDS files as-is, deduplicated by content
//! history/journal.log       append-only undo journal (checksummed lines)
//! history/<stamp>-auto/     rolling autosave snapshots (scene.json only)
//! history/<stamp>-save/     copies of explicit saves
//! ```
//!
//! ```no_run
//! # use upfit_project::*; use std::time::Duration;
//! # let scene = upfit_scene::Scene::default();
//! let mut p = Project::create("Car.upfit", scene)?;      // writes everything
//! let id = p.node_id(0).unwrap();
//! p.rename(id, "chassis")?;                                       // journaled, undoable
//! p.undo()?;
//! p.autosave(Duration::from_secs(120));                           // call every frame
//! p.save()?;                                                      // crash-safe
//! let (p, report) = Project::open_with("Car.upfit", OpenOptions::default())?;
//! # Ok::<(), Error>(())
//! ```
#![forbid(unsafe_code)]

pub mod atomic;
pub mod blob;
pub mod compare;
pub mod doc;
mod edit;
pub mod error;
pub mod hash;
mod import;
pub mod images;
mod instance;
mod collision;
pub mod lod;
pub mod journal;
pub mod meta;
pub mod notes;
pub mod ops;
mod project;
pub mod props;
mod rig;
pub mod store;
pub mod time;
mod util;

pub use atomic::FaultInjector;
pub use blob::MeshCodec;
pub use doc::{Manifest, NodeId, Settings, SnapshotKind};
pub use error::{BlobKind, BlobProblem, BlobProblemKind, Error, IntegrityReport, Result};
pub use hash::BlobHash;
pub use import::{ImportOptions, ImportReport, Renamed};
pub use ops::{ImportFragment, Op, Subtree};
pub use project::{AutosaveStatus, GcStats, OpenOptions, OpenReport, Project, SaveStats, SnapshotInfo};
pub use upfit_scene;
