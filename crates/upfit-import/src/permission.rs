//! Import permission: every `.yft` is put before the registered checks before any
//! editable geometry is built from it. [`check_import_permission`] is the whole question in one
//! call; the importer ([`crate::import_to_scene`], [`crate::probe`]) uses the same code.
//!
//! Two checks are built in and always run: the Upfit lock record and ZModeler's lock
//! mark (`upfit_lockmark`). Add-ons add theirs with [`register_permission_check`].

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, RwLock};

use upfit_lockmark::LockState;
use upfit_rage::lock::{find_upfit, Found};
use upfit_rage::{Resource, Rsc7Header};
pub use upfit_sdk::permission::{PermissionCheck, PermissionFile, PermissionVerdict};

use crate::ImportError;

/// The combined answer for one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportPermission {
    /// No check objects.
    Allowed,
    /// The author restricted the file; `message` is a complete sentence for the user.
    Protected { message: String, author: Option<String> },
    /// A check found something it cannot read, so the file is not opened (policy).
    Unverified { reason: String },
    /// Not a readable game resource: empty, cut short, damaged, encrypted or something else.
    Malformed { reason: String },
}

impl ImportPermission {
    pub fn is_allowed(&self) -> bool {
        *self == ImportPermission::Allowed
    }
    /// `Err` with the matching [`ImportError`] unless allowed.
    pub fn into_result(self, path: &Path) -> crate::Result<()> {
        let path = path.to_path_buf();
        match self {
            ImportPermission::Allowed => Ok(()),
            ImportPermission::Protected { message, author } => Err(ImportError::Protected { path, message, author }),
            ImportPermission::Unverified { reason } => Err(ImportError::Unverified { path, reason }),
            ImportPermission::Malformed { reason } => Err(ImportError::Malformed { path, format: "yft", reason }),
        }
    }
}

static REGISTERED: RwLock<Vec<Arc<dyn PermissionCheck>>> = RwLock::new(Vec::new());

/// Add a check for all later imports of this process; one with the same id is replaced.
pub fn register_permission_check(check: Arc<dyn PermissionCheck>) {
    let mut r = REGISTERED.write().unwrap_or_else(|e| e.into_inner());
    r.retain(|c| c.id() != check.id());
    r.push(check);
}

/// Remove a registered check; false when there is none with that id. The built-in checks are
/// not in this list and cannot be removed.
pub fn unregister_permission_check(id: &str) -> bool {
    let mut r = REGISTERED.write().unwrap_or_else(|e| e.into_inner());
    let n = r.len();
    r.retain(|c| c.id() != id);
    r.len() != n
}

struct UpfitLock;
struct ZModelerLock;

fn yft<'a>(f: &PermissionFile<'a>) -> Option<&'a [u8]> {
    (f.resource_type == upfit_rage::versions::YFT).then_some(f.inflated)
}

impl PermissionCheck for UpfitLock {
    fn id(&self) -> &str {
        "upfit-lock"
    }
    fn check(&self, f: &PermissionFile<'_>) -> PermissionVerdict {
        let Some(d) = yft(f) else { return PermissionVerdict::NoOpinion };
        match find_upfit(d) {
            Found::None => PermissionVerdict::NoOpinion,
            Found::Record(r) if r.locked => PermissionVerdict::RestrictedByAuthor {
                message: match &r.author {
                    Some(a) => format!("The author of this model ({a}) locked it against importing. Ask them for an unlocked copy."),
                    None => "The author of this model locked it against importing. Ask them for an unlocked copy.".into(),
                },
                author: r.author,
            },
            Found::Record(_) => PermissionVerdict::Allowed,
            Found::Unrecognised(e) => PermissionVerdict::Unknown {
                reason: format!("it carries Upfit lock information that this version of Upfit cannot read ({e}), so Upfit cannot tell whether the author allows opening it"),
            },
        }
    }
}

impl PermissionCheck for ZModelerLock {
    fn id(&self) -> &str {
        "zmodeler-lock"
    }
    fn check(&self, f: &PermissionFile<'_>) -> PermissionVerdict {
        let Some(d) = yft(f) else { return PermissionVerdict::NoOpinion };
        let system = Rsc7Header::parse(f.bytes).map_or(d.len(), |h| (h.system_flags.size() as usize).min(d.len()));
        let (system, graphics) = d.split_at(system);
        match upfit_lockmark::detect_segments(system, graphics) {
            LockState::NotLocked => PermissionVerdict::NoOpinion,
            LockState::Locked { .. } => {
                PermissionVerdict::RestrictedByAuthor { message: "The author of this model locked it in ZModeler against importing. Ask them for an unlocked copy.".into(), author: None }
            }
            LockState::Unknown(e) => PermissionVerdict::Unknown { reason: format!("Upfit cannot tell whether its author locked it in ZModeler ({e})") },
        }
    }
}

fn run(file: &PermissionFile<'_>) -> ImportPermission {
    let registered = REGISTERED.read().unwrap_or_else(|e| e.into_inner()).clone();
    let builtin: [&dyn PermissionCheck; 2] = [&UpfitLock, &ZModelerLock];
    let mut unverified = None;
    for c in builtin.into_iter().chain(registered.iter().map(|c| c.as_ref())) {
        let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c.check(file)))
            .unwrap_or_else(|_| PermissionVerdict::Unknown { reason: format!("the permission check '{}' failed", c.id()) });
        match v {
            PermissionVerdict::RestrictedByAuthor { message, author } => return ImportPermission::Protected { message, author },
            PermissionVerdict::Unknown { reason } => {
                unverified.get_or_insert(reason);
            }
            PermissionVerdict::Allowed | PermissionVerdict::NoOpinion => {}
        }
    }
    match unverified {
        Some(reason) => ImportPermission::Unverified { reason },
        None => ImportPermission::Allowed,
    }
}

/// Put an already decompressed resource before every check. `bytes` is the file it came from.
pub(crate) fn check_resource(bytes: &[u8], res: &Resource) -> ImportPermission {
    let inflated: Cow<[u8]> = if res.graphics.is_empty() { Cow::Borrowed(&res.system) } else { Cow::Owned(res.decompressed()) };
    match run(&PermissionFile { bytes, resource_type: res.header.version, inflated: &inflated }) {
        // a damaged model has no readable lock either: say what is really wrong with it
        ImportPermission::Unverified { reason } if res.header.version == upfit_rage::versions::YFT => match upfit_rage::Yft::from_resource(res.clone()) {
            Ok(_) => ImportPermission::Unverified { reason },
            Err(e) => ImportPermission::Malformed { reason: e.to_string() },
        },
        p => p,
    }
}

/// May this `.yft` (complete bytes, as on disk) be imported? Runs the built-in and the
/// registered checks. Anything that is not a readable RSC7 resource is `Malformed`, never
/// `Allowed`, so only ask this about game files (not about an `.obj` or `.gltf`).
pub fn check_import_permission(bytes: &[u8]) -> ImportPermission {
    match Resource::from_bytes(bytes) {
        Ok(res) => check_resource(bytes, &res),
        Err(e) => ImportPermission::Malformed { reason: e.to_string() },
    }
}
