//! Import permission checks.
//!
//! Before the host builds any editable geometry from a game file it asks every registered
//! [`PermissionCheck`] whether that file may be opened for editing. A check looks at the
//! file's bytes and answers with a [`PermissionVerdict`]. The host's rules:
//!
//! * any [`PermissionVerdict::RestrictedByAuthor`] refuses the import with the check's message;
//! * else any [`PermissionVerdict::Unknown`] refuses it too (the host cannot tell, so it does
//!   not open the file);
//! * else the import goes on. [`PermissionVerdict::NoOpinion`] is the answer for files the
//!   check knows nothing about.
//!
//! A check only ever narrows what can be imported: `Allowed` from one check never overrides a
//! refusal from another. Checks must be read-only, quick, and must not panic (a panic counts
//! as `Unknown`).

use serde::{Deserialize, Serialize};

/// Answer of one check for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum PermissionVerdict {
    /// The check recognises the file and it may be imported.
    Allowed,
    /// The author does not want this file opened for editing. `message` is shown to the user.
    RestrictedByAuthor {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        author: Option<String>,
    },
    /// The file carries something this check is responsible for but cannot read.
    Unknown { reason: String },
    /// Nothing in this file concerns the check.
    NoOpinion,
}

/// The file a check looks at: always a readable RSC7 resource (a damaged or foreign file is
/// refused before any check runs).
#[derive(Debug, Clone, Copy)]
pub struct PermissionFile<'a> {
    /// The bytes as they are on disk.
    pub bytes: &'a [u8],
    /// RSC7 resource type (162 = `.yft`).
    pub resource_type: u32,
    /// The decompressed content (system segment, then graphics segment).
    pub inflated: &'a [u8],
}

/// A permission check an add-on or the host registers
/// (`upfit_import::permission::register_permission_check`).
pub trait PermissionCheck: Send + Sync {
    /// Stable id, unique among registered checks (an add-on uses its add-on id).
    fn id(&self) -> &str;
    fn check(&self, file: &PermissionFile<'_>) -> PermissionVerdict;
}
