//! Locking an exported model. [`seal`] is the only place that turns a built `.yft` into a locked one; the exporter and
//! the packager both call it. A locked file carries two marks: Upfit's own record (`upfit_rage::lock`), which names the
//! author, and the lock ZModeler looks for (`upfit_lockmark::mark_foreign`). A file gets both or none. Without the cargo
//! feature `export-lock` nothing can be locked, and asking for it is an error, never a file that is silently open.

use upfit_rage::lock::LockInfo;
use upfit_rage::Yft;

/// Can this build lock exports?
pub const AVAILABLE: bool = cfg!(feature = "export-lock");

/// Note for a project that wants locked exports in a build that cannot make them.
pub const NOT_LOCKED: &str = "this project asks for locked models, but this build of Upfit cannot lock them: the files are NOT locked";

/// The finished, locked file. An error means that there is no file at all: nothing half locked is handed out.
#[cfg(feature = "export-lock")]
pub fn seal(y: &Yft, info: &LockInfo) -> upfit_rage::Result<Vec<u8>> {
    use upfit_rage::graph::{write_fresh_with, Extra};
    let g = y.block_graph()?;
    let mut extra = Extra { tail: upfit_rage::lock::upfit_record(info), ..Default::default() };
    let record = extra.tail.len();
    let mut first = None;
    // The lock needs one more page, and about one in fifteen of the game's cars is packed so that none can follow. Zeros
    // behind the record then lead to another packing. The first try has none, so the other files stay as small as they are.
    for zeros in std::iter::once(0).chain((12..=21).map(|n| 1usize << n)) {
        extra.tail.resize(record + zeros, 0);
        let open = match write_fresh_with(&y.resource, &g, y.header.version, &extra) {
            Ok((open, _)) => open,
            Err(e) if zeros == 0 => return Err(e),
            Err(_) => break,
        };
        match mark(&open.to_bytes(), info) {
            Ok(locked) => return Ok(locked),
            Err(why) => first = first.or(Some(why)),
        }
    }
    let why = first.unwrap_or_default();
    let name = y.fragment.name.as_deref().unwrap_or("this model").trim_start_matches("pack:/");
    Err(upfit_rage::Error::Unsupported(format!("{name} could not be locked ({why}). No locked file was written. Without the lock it can be exported as an open file")))
}

/// Adds the lock ZModeler looks for to a file with Upfit's record, then reads both back.
#[cfg(feature = "export-lock")]
fn mark(open: &[u8], info: &LockInfo) -> Result<Vec<u8>, String> {
    use upfit_rage::lock::{find_upfit, upfit_record, Found};
    let locked = upfit_lockmark::mark_foreign(open)?;
    let res = upfit_rage::Resource::from_bytes(&locked).map_err(|e| e.to_string())?;
    let record = upfit_record(info);
    let kept = matches!(find_upfit(&res.system), Found::Record(r) if r.locked && res.system[r.offset..].starts_with(&record));
    if !kept || !matches!(upfit_lockmark::detect(&locked), upfit_lockmark::LockState::Locked { .. }) {
        return Err("the lock cannot be read back".into());
    }
    Ok(locked)
}

#[cfg(not(feature = "export-lock"))]
pub fn seal(_: &Yft, _: &LockInfo) -> upfit_rage::Result<Vec<u8>> {
    Err(upfit_rage::Error::Unsupported("this build of Upfit cannot lock models (cargo feature export-lock)".into()))
}

/// Does the bytes' author already lock it, or may a lock be added?
pub(crate) enum Existing {
    None,
    /// Locked with Upfit.
    Upfit,
    ZModeler,
    Unreadable,
}

pub(crate) fn existing(res: &upfit_rage::Resource) -> Existing {
    use upfit_lockmark::LockState;
    use upfit_rage::lock::{find_upfit, Found};
    match find_upfit(&res.decompressed()) {
        Found::Record(r) if r.locked => return Existing::Upfit,
        Found::Unrecognised(_) => return Existing::Unreadable,
        _ => {}
    }
    match upfit_lockmark::detect_segments(&res.system, &res.graphics) {
        LockState::NotLocked => Existing::None,
        LockState::Locked { .. } => Existing::ZModeler,
        LockState::Unknown(_) => Existing::Unreadable,
    }
}
