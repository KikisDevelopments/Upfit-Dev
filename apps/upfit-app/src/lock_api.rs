//! Author locks on `.yft` files, as the app sees them. The ONLY place in the app that
//! calls the lock check / lock option of the core, plus the plain words every route
//! shows (Open, Import, drag-and-drop, Add file, batch).
//!
//! A lock is a deterrent, not protection: the texts say what it does and nothing more.

use std::path::{Path, PathBuf};

/// Project setting (scene property): lock the exported .yft files. Absent = off.
pub const PROP_LOCK: &str = "upfit.meta.lock";

/// Help text of the export checkbox (Export tab and Batch window).
pub const HELP: &str = "Other editors that respect author locks (ZModeler, Upfit) will refuse to open the exported .yft. It loads in game as normal. This deters casual copying; it is not encryption. Your own project is never locked.";

/// Author lock state of a `.yft`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockState {
    /// No lock: it may be opened.
    None,
    /// Locked by its author (name when the record has one).
    /// `detail` = the sentence of the check that refused it (built in or from an add-on).
    Locked { author: Option<String>, detail: String },
    /// It carries a lock record Upfit does not recognise: treated as locked.
    Unrecognised { detail: String },
    /// Not a readable .yft, so there is no lock to read (the importer says what is wrong).
    Invalid,
}

impl LockState {
    /// The file must not be opened for editing.
    pub fn refused(&self) -> bool {
        matches!(self, LockState::Locked { .. } | LockState::Unrecognised { .. })
    }

    /// Value of the "Author lock:" line.
    pub fn label(&self) -> String {
        match self {
            LockState::None => "none".into(),
            LockState::Locked { author: Some(a), .. } => format!("locked by {a}"),
            LockState::Locked { author: None, .. } => "locked".into(),
            LockState::Unrecognised { .. } => "unrecognised (treated as locked)".into(),
            LockState::Invalid => "not checked (not a valid .yft)".into(),
        }
    }

    /// The refusal sentence (None = not refused because of a lock).
    pub fn message(&self) -> Option<String> {
        match self {
            LockState::Locked { author: Some(a), .. } => Some(format!("This model was locked by its author ({a}) and cannot be opened for editing.")),
            LockState::Locked { author: None, .. } => Some("This model was locked by its author and cannot be opened for editing.".into()),
            LockState::Unrecognised { .. } => Some("This model carries a lock record Upfit does not recognise, so it is treated as locked and cannot be opened for editing.".into()),
            LockState::None | LockState::Invalid => None,
        }
    }

    /// What the user can do about it (second line of the refusal).
    pub fn advice(&self) -> String {
        match self {
            LockState::Locked { detail, .. } => format!("The file is not damaged and still works in game. {detail}"),
            LockState::Unrecognised { detail } => format!("It may have been locked with a newer editor. To edit this model, ask its author for an unlocked copy. (Details: {detail}.)"),
            LockState::None | LockState::Invalid => "Encrypted or packed game files must be exported from the archive (e.g. with OpenIV) first; a damaged file needs a fresh copy.".into(),
        }
    }
}

/// By content first (a .yft renamed to .obj is still a .yft), then by extension.
pub fn is_yft(p: &Path) -> bool {
    upfit_import::detect(p) == upfit_import::FormatKind::Yft
}

/// Hand the import checks of the switched-on add-ons to the importer and take back those of
/// add-ons switched off since (called before every check; the built-in checks always run).
pub fn sync_addon_checks(root: Option<&Path>) {
    static ON: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let root = root.map(Path::to_path_buf).unwrap_or_else(upfit_addons::AddonManager::default_root);
    let checks = match upfit_addons::AddonManager::open_read(&root) {
        Ok(m) => m.permission_checks(),
        Err(e) => {
            // the add-ons window shows the same error; keep the checks registered so far
            println!("author locks: add-ons not readable: {e}");
            return;
        }
    };
    let mut on = ON.lock().unwrap();
    for id in on.drain(..) {
        upfit_import::unregister_permission_check(&id);
    }
    for c in checks {
        on.push(c.id().to_string());
        upfit_import::register_permission_check(c);
    }
}

/// Lock state of a `.yft` on disk (reads the file, builds no geometry).
pub fn check(path: &Path) -> LockState {
    if !is_yft(path) {
        return LockState::Invalid;
    }
    match std::fs::read(path) {
        Ok(b) => check_bytes(&b),
        Err(_) => LockState::Invalid,
    }
}

/// [`check`] of a file's bytes: the core's permission checks (Upfit lock, ZModeler lock, add-ons).
pub fn check_bytes(bytes: &[u8]) -> LockState {
    use upfit_import::ImportPermission as P;
    match upfit_import::check_import_permission(bytes) {
        P::Allowed => LockState::None,
        P::Protected { message, author } => LockState::Locked { author, detail: message },
        P::Unverified { reason } => LockState::Unrecognised { detail: reason },
        P::Malformed { .. } => LockState::Invalid,
    }
}

/// The importer refused a file because of its lock: the same state as [`check`] gives.
pub fn from_import_error(e: &upfit_import::ImportError) -> Option<LockState> {
    match e {
        upfit_import::ImportError::Protected { message, author, .. } => Some(LockState::Locked { author: author.clone(), detail: message.clone() }),
        upfit_import::ImportError::Unverified { reason, .. } => Some(LockState::Unrecognised { detail: reason.clone() }),
        _ => None,
    }
}

/// Switch the author lock on in an export (an error in a build without it, see `upfit_export::lock`) (author = the project's Author setting).
pub fn lock_export(o: &mut upfit_export::ExportOptions, lock: bool) {
    o.lock = lock;
}

pub fn lock_package(o: &mut upfit_export::package::PackageOptions, lock: bool) {
    o.lock = lock;
}

pub fn lock_batch(o: &mut upfit_export::batch::BatchOptions, lock: bool) {
    o.lock = lock;
}

/// Lock state of every `.yft` in a folder (an exported package's stream folder), by name.
pub fn check_dir(dir: &Path) -> Vec<(String, LockState)> {
    let mut v: Vec<(String, LockState)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_yft(p))
        .map(|p| (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), check(&p)))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// First `.yft` among `paths` that must not be opened (a vehicle is several files: a locked
/// `_hi.yft` beside an unlocked model refuses the vehicle too).
pub fn first_refused<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Option<(PathBuf, LockState)> {
    paths.into_iter().filter(|p| is_yft(p) && p.is_file()).map(|p| (p.clone(), check(p))).find(|(_, s)| s.refused())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wording() {
        let l = LockState::Locked { author: Some("Jane".into()), detail: "d".into() };
        assert!(l.refused());
        assert_eq!(l.message().unwrap(), "This model was locked by its author (Jane) and cannot be opened for editing.");
        assert_eq!(l.label(), "locked by Jane");
        let u = LockState::Unrecognised { detail: "d".into() };
        assert!(u.refused() && u.message().unwrap().contains("carries a lock record Upfit does not recognise, so it is treated as locked"));
        assert!(LockState::None.message().is_none() && !LockState::None.refused());
        assert!(LockState::Invalid.message().is_none() && !LockState::Invalid.refused());
    }

    /// The 18 real ZModeler exports by their manifest label, the edited record, the 56 bytes.
    #[test]
    fn real_files() {
        let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        assert_eq!(check(&f.join("locked.yft")), LockState::Invalid, "56 bytes: malformed, not locked");
        let (Some(z), Some(odd)) = (crate::samples::repo_file("crates/upfit-rage/tests/fixtures/zmod_lock"), crate::samples::repo_file("apps/upfit-app/fixtures/unrecognised_lock.yft")) else { return };
        let mut n = (0, 0);
        for l in std::fs::read_to_string(z.join("manifest.csv")).unwrap().lines().skip(1) {
            let mut c = l.split(',');
            let (f, label) = (c.next().unwrap(), c.next().unwrap());
            let s = check(&z.join(f));
            if label == "locked" {
                assert!(matches!(s, LockState::Locked { .. }), "{f}: {s:?}");
                n.0 += 1;
            } else {
                assert_eq!(s, LockState::None, "{f}");
                n.1 += 1;
            }
        }
        assert_eq!(n, (9, 9));
        assert!(matches!(check(&odd), LockState::Unrecognised { .. }));
    }
}
