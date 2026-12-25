//! Crash-safe file writes: temp file in the same directory -> fsync ->
//! atomic rename over the target (-> fsync the directory on Unix).
//!
//! A reader therefore sees either the complete old file or the complete new
//! file, never a mix. Leftover temp files from a crash are named
//! `.<target>.tmp-<pid>-<n>` and are removed by [`clean_temp_files`].
//!
//! Every step passes through a [`FaultInjector`] so tests can "kill the
//! process" at any point of a save and prove the project still opens.

use crate::error::{Error, Result};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Injectable fault point for crash simulation.
///
/// Each crash-relevant step of a save calls [`FaultInjector::check`]. When
/// the step counter reaches `fail_at` the check returns
/// [`Error::InjectedFault`] and the injector goes "dead": every later check
/// fails too (a killed process does nothing more), and the save path skips
/// all cleanup, leaving exactly the on-disk state a real crash would.
/// `write:` steps fire after *half* of the bytes are written, leaving a torn
/// temp file.
#[derive(Clone, Default)]
pub struct FaultInjector {
    inner: Option<Arc<FaultInner>>,
}

struct FaultInner {
    fail_at: usize,
    counter: AtomicUsize,
    dead: AtomicBool,
    log: Mutex<Vec<String>>,
}

impl FaultInjector {
    /// No faults (production).
    pub fn none() -> Self {
        FaultInjector { inner: None }
    }
    /// Fail at the `index`-th step (0-based).
    pub fn fail_at(index: usize) -> Self {
        FaultInjector {
            inner: Some(Arc::new(FaultInner {
                fail_at: index,
                counter: AtomicUsize::new(0),
                dead: AtomicBool::new(false),
                log: Mutex::new(Vec::new()),
            })),
        }
    }
    /// Never fails, but records every step (to count them).
    pub fn recorder() -> Self {
        Self::fail_at(usize::MAX)
    }
    pub fn is_active(&self) -> bool {
        self.inner.is_some()
    }
    /// True once the fault fired.
    pub fn fired(&self) -> bool {
        self.inner.as_ref().is_some_and(|i| i.dead.load(Ordering::SeqCst))
    }
    /// Steps seen so far (in order).
    pub fn steps(&self) -> Vec<String> {
        self.inner.as_ref().map(|i| i.log.lock().unwrap().clone()).unwrap_or_default()
    }
    pub fn check(&self, step: impl FnOnce() -> String) -> Result<()> {
        let Some(i) = &self.inner else { return Ok(()) };
        let name = step();
        if i.dead.load(Ordering::SeqCst) {
            return Err(Error::InjectedFault { index: usize::MAX, step: format!("{name} (after crash)") });
        }
        let n = i.counter.fetch_add(1, Ordering::SeqCst);
        i.log.lock().unwrap().push(name.clone());
        if n == i.fail_at {
            i.dead.store(true, Ordering::SeqCst);
            return Err(Error::InjectedFault { index: n, step: name });
        }
        Ok(())
    }
}

static TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_path(target: &Path) -> PathBuf {
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    target.with_file_name(format!(".{name}.tmp-{}-{n}", std::process::id()))
}

/// True for names produced by [`temp_path`].
pub fn is_temp_name(name: &str) -> bool {
    name.starts_with('.') && name.contains(".tmp-")
}

/// Write `bytes` to `target` atomically (see module docs).
pub fn atomic_write(target: &Path, bytes: &[u8], fault: &FaultInjector) -> Result<()> {
    let tmp = temp_path(target);
    let label = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let res = (|| -> Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| Error::io(&tmp, e))?;
        let half = bytes.len() / 2;
        f.write_all(&bytes[..half]).map_err(|e| Error::io(&tmp, e))?;
        fault.check(|| format!("write:{label}"))?;
        f.write_all(&bytes[half..]).map_err(|e| Error::io(&tmp, e))?;
        fault.check(|| format!("fsync:{label}"))?;
        f.sync_all().map_err(|e| Error::io(&tmp, e))?;
        drop(f);
        fault.check(|| format!("rename:{label}"))?;
        rename_replace(&tmp, target)?;
        sync_dir(target.parent().unwrap_or(Path::new(".")));
        Ok(())
    })();
    if let Err(e) = &res {
        // A simulated crash must leave the debris a real crash would.
        if !matches!(e, Error::InjectedFault { .. }) {
            let _ = fs::remove_file(&tmp);
        }
    }
    res
}

/// Rename with replace. On Windows `MoveFileExW(REPLACE_EXISTING)` can fail
/// transiently while an indexer/antivirus holds the target open; retry briefly.
fn rename_replace(from: &Path, to: &Path) -> Result<()> {
    let mut last = None;
    for attempt in 0..20 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let transient = matches!(e.kind(), std::io::ErrorKind::PermissionDenied) || e.raw_os_error() == Some(32); // ERROR_SHARING_VIOLATION
                if !transient {
                    return Err(Error::io(to, e));
                }
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(5 * (attempt + 1)));
            }
        }
    }
    Err(Error::io(to, last.unwrap()))
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {
    // NTFS: the rename is journaled by the file system; directory handles
    // cannot be flushed with FlushFileBuffers from std.
}

/// Remove crash leftovers (`.*.tmp-*`) in `dir`. Returns how many.
pub fn clean_temp_files(dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_temp_name(&name) && e.file_type().map(|t| t.is_file()).unwrap_or(false) && fs::remove_file(e.path()).is_ok() {
            n += 1;
        }
    }
    n
}

/// Create a directory (and parents), as a fault-checked step.
pub fn ensure_dir(dir: &Path, fault: &FaultInjector) -> Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    fault.check(|| format!("mkdir:{}", dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))?;
    fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))
}
