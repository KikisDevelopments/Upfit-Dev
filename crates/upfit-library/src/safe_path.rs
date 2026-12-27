//! The one check for names that become files or folders.
//!
//! Text from a project, a kit, an add-on or a zip goes through here BEFORE any join, move or
//! write. Comparing first and writing later is not enough on Windows: it drops trailing dots and
//! spaces, opens devices (`NUL`), alternate streams (`a:b`) and 8.3 short names (`FXMANI~1.LUA`),
//! so a name with a second spelling is refused instead of cleaned up.
//!
//! Every error is one plain sentence with the name in it; the caller puts the field in front.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Longest single file or folder name, in characters (Windows stops at 255 with the extension).
pub const MAX_FILE_NAME: usize = 128;
/// Longest vehicle / kit part / mod model name. The game's own limit is unknown: this is the limit
/// the mod kit editor always had (`upfit_kits::naming`); the longest vanilla name has 27.
pub const MAX_MODEL_NAME: usize = 63;

/// The name for a message: escaped and cut.
fn shown(name: &str) -> String {
    let mut s: String = name.chars().take(80).flat_map(char::escape_debug).collect();
    if name.chars().nth(80).is_some() {
        s.push_str("...");
    }
    s
}

fn refuse<T>(name: &str, why: &str) -> Result<T, String> {
    Err(format!("`{}` is not allowed: {why}", shown(name)))
}

/// Characters that are invisible or turn the reading direction (`gpj.exe` shown as `exe.jpg`).
fn invisible(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// A Windows device (`CON`, `nul.txt`, `COM1 .log`)? The extension does not matter.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") {
        return true;
    }
    let Some(n) = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")) else { return false };
    let mut c = n.chars();
    matches!((c.next(), c.next()), (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None))
}

/// `Ok(name)` when `name` is one plain file or folder name with a single spelling.
pub fn safe_file_name(name: &str) -> Result<&str, String> {
    if name.is_empty() {
        return Err("the name is empty".into());
    }
    if name.chars().count() > MAX_FILE_NAME {
        return refuse(name, &format!("it is longer than {MAX_FILE_NAME} characters"));
    }
    if name == "." || name == ".." {
        return refuse(name, "it points to another folder");
    }
    if name.contains(['/', '\\']) {
        return refuse(name, "a name cannot contain / or \\");
    }
    if name.contains(':') {
        return refuse(name, "a name cannot contain : (a drive or a hidden data stream)");
    }
    if name.chars().any(|c| c.is_control() || invisible(c)) {
        return refuse(name, "it contains control or invisible characters");
    }
    if name.contains(['<', '>', '"', '|', '?', '*']) {
        return refuse(name, "a name cannot contain < > \" | ? *");
    }
    if name.ends_with(['.', ' ']) {
        return refuse(name, "it ends in a dot or a space, which Windows drops");
    }
    if is_device(name) {
        return refuse(name, "Windows reserves this name for a device");
    }
    if name.as_bytes().windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit()) {
        return refuse(name, "~ with a digit is the short form of another file's name");
    }
    Ok(name)
}

/// `Ok(name)` for a vehicle, mod part or FiveM pack name: `a-z`, `0-9` and `_`, at most
/// [`MAX_MODEL_NAME`], and a [`safe_file_name`].
pub fn safe_model_name(name: &str) -> Result<&str, String> {
    if name.is_empty() {
        return Err("the name is empty".into());
    }
    if !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        // the fix, when the name is near enough to a good one
        let fixed: String = name.trim().chars().map(|c| if matches!(c, '-' | ' ') { '_' } else { c.to_ascii_lowercase() }).collect();
        let hint = if fixed != name && safe_model_name(&fixed).is_ok() { format!(". Rename it, for example to `{fixed}`") } else { String::new() };
        return refuse(name, &format!("use only lowercase letters a-z, digits and _ (it becomes the file name){hint}"));
    }
    if name.len() > MAX_MODEL_NAME {
        return refuse(name, &format!("it is longer than {MAX_MODEL_NAME} characters"));
    }
    safe_file_name(name)
}

/// `Ok(rel)` for a relative path with `/` between [`safe_file_name`]s.
pub fn safe_relative_path(rel: &str) -> Result<&str, String> {
    if rel.is_empty() {
        return Err("the path is empty".into());
    }
    if rel.contains('\\') {
        return refuse(rel, "use / between folders");
    }
    if rel.starts_with('/') {
        return refuse(rel, "it must be relative");
    }
    for part in rel.split('/') {
        if part.is_empty() {
            return refuse(rel, "it has an empty folder name");
        }
        safe_file_name(part).map_err(|e| if part == rel { e } else { format!("`{}`: {e}", shown(rel)) })?;
    }
    Ok(rel)
}

/// Two paths with the same key are the same file on Windows: case, trailing dots and spaces are
/// ignored. For comparing only, never for writing. Short names have no key: refuse those first.
pub fn same_file_key(rel: &str) -> String {
    rel.split(['/', '\\']).map(|p| p.trim_end_matches(['.', ' ']).to_lowercase()).collect::<Vec<_>>().join("/")
}

/// `root` + `relative` (see [`safe_relative_path`]), proven to stay inside `root`: a junction or
/// link on the way that leads out of `root` is refused, and so is one that cannot be followed.
/// `root` itself is trusted and need not exist. Nothing is created.
pub fn contained_join(root: &Path, relative: &str) -> Result<PathBuf, String> {
    safe_relative_path(relative)?;
    let mut at = root.to_path_buf();
    for part in relative.split('/') {
        at.push(part);
        let Ok(m) = std::fs::symlink_metadata(&at) else { continue }; // not there yet
        // true for symlinks and for junctions
        if m.file_type().is_symlink() {
            let inside = matches!((std::fs::canonicalize(root), std::fs::canonicalize(&at)), (Ok(r), Ok(t)) if t.starts_with(&r));
            if !inside {
                return refuse(relative, &format!("{} is a link to a place outside {}", at.display(), root.display()));
            }
        }
    }
    if !at.starts_with(root) {
        return refuse(relative, "it leaves the output folder");
    }
    Ok(at)
}

/// Write a file that must not exist yet, so no caller can replace another one's file whatever
/// the spelling of its name.
pub fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names() {
        for ok in ["a", "vehicles.meta", "My File (2).txt", ".upfit_package.json", "console.txt", "com10", "comx", "a~b", "naïve.xml", "nullable.lua"] {
            assert_eq!(safe_file_name(ok), Ok(ok));
        }
        for (bad, why) in [
            ("", "empty"),
            (".", "another folder"),
            ("..", "another folder"),
            ("a/b", "/ or"),
            ("..\\b", "/ or"),
            ("C:", ":"),
            ("C:x", ":"),
            ("file.txt:stream", ":"),
            ("a\nb", "control"),
            ("a\0b", "control"),
            ("a\u{202e}txt.exe", "invisible"),
            ("a*", "< >"),
            ("fxmanifest.lua.", "dot or a space"),
            ("fxmanifest.lua ", "dot or a space"),
            ("...", "dot or a space"),
            ("CON", "device"),
            ("nul", "device"),
            ("Aux.txt", "device"),
            ("prn.tar.gz", "device"),
            ("com1", "device"),
            ("LPT9.meta", "device"),
            ("nul .txt", "device"),
            ("COM\u{b9}", "device"),
            ("FXMANI~1.LUA", "short form"),
            ("ab~12", "short form"),
        ] {
            let e = safe_file_name(bad).expect_err(bad);
            assert!(e.contains(why), "{bad:?}: {e}");
            assert!(!e.contains(['\n', '\0']), "{e:?}");
        }
        assert!(safe_file_name(&"a".repeat(MAX_FILE_NAME)).is_ok());
        assert!(safe_file_name(&"a".repeat(MAX_FILE_NAME + 1)).is_err());
    }

    #[test]
    fn model_names() {
        for ok in ["police", "20crsr", "car_lbar1", "x"] {
            assert_eq!(safe_model_name(ok), Ok(ok));
        }
        for bad in ["", "Police", "my-car", "my car", "..", "../x", "C:/x", "\\\\host\\share", "a:b", "x.", "nul", "con", "com1", "é"] {
            assert!(safe_model_name(bad).is_err(), "{bad:?}");
        }
        assert!(safe_model_name("My-Car").unwrap_err().ends_with("Rename it, for example to `my_car`"));
        assert!(!safe_model_name("../x").unwrap_err().contains("Rename"));
        assert!(safe_model_name(&"a".repeat(MAX_MODEL_NAME)).is_ok());
        assert!(safe_model_name(&"a".repeat(MAX_MODEL_NAME + 1)).is_err());
    }

    #[test]
    fn relative_paths_and_keys() {
        for ok in ["a.txt", "data/ulc.lua", "gamefiles/plugins/DLS/x.xml"] {
            assert_eq!(safe_relative_path(ok), Ok(ok));
        }
        for bad in ["", "/x", "a//b", "a/", "../x", "a/../b", "a/.. /b", "a/.../b", "./x", "C:/x", "\\\\x", "data./x", "stream /x", "data/NUL"] {
            assert!(safe_relative_path(bad).is_err(), "{bad:?}");
        }
        assert_eq!(same_file_key("Data./FXmanifest.lua. "), "data/fxmanifest.lua");
    }

    fn scratch(tag: &str) -> PathBuf {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("upfit_safe_path_{tag}_{}_{t}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn join_stays_inside() {
        let root = scratch("join");
        assert_eq!(contained_join(&root, "a/b.txt").unwrap(), root.join("a").join("b.txt"));
        assert!(contained_join(&root.join("not_there_yet"), "a").is_ok());
        for bad in ["..", "../x", "C:/Windows", "//host/share/x", "a/../../x"] {
            assert!(contained_join(&root, bad).is_err(), "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn junctions_out_are_refused() {
        let base = scratch("junction");
        let (root, out) = (base.join("root"), base.join("outside"));
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let link = |at: &Path, to: &Path| {
            let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        };
        link(&root.join("leaves"), &out);
        link(&root.join("stays"), &root.join("real"));
        for bad in ["leaves", "leaves/x.txt", "leaves/new/x.txt"] {
            assert!(contained_join(&root, bad).unwrap_err().contains("outside"), "{bad}");
        }
        assert!(contained_join(&root, "stays/x.txt").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_are_refused() {
        use std::os::unix::fs::symlink;
        let base = scratch("symlink");
        let (root, out) = (base.join("root"), base.join("outside"));
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("secret.txt"), b"1").unwrap();
        symlink(&out, root.join("leaves")).unwrap();
        symlink("../outside", root.join("relative")).unwrap();
        symlink("../../outside", root.join("real/deeper")).unwrap();
        symlink(out.join("secret.txt"), root.join("file.txt")).unwrap();
        // neither can be followed: writing through the first would create a file outside
        symlink(out.join("not_there"), root.join("dangling")).unwrap();
        symlink("loop", root.join("loop")).unwrap();
        for bad in ["leaves", "leaves/x.txt", "leaves/new/x.txt", "relative/x.txt", "real/deeper/x.txt", "file.txt", "dangling", "loop/x.txt"] {
            assert!(contained_join(&root, bad).unwrap_err().contains("is a link to a place outside"), "{bad}");
        }
        symlink("real", root.join("stays")).unwrap();
        assert_eq!(contained_join(&root, "stays/x.txt").unwrap(), root.join("stays/x.txt"));
        // the folder itself is trusted, also when it is reached through a link
        symlink(&root, base.join("root_link")).unwrap();
        assert!(contained_join(&base.join("root_link"), "stays/x.txt").is_ok());
        assert!(contained_join(&base.join("root_link"), "leaves/x.txt").is_err());
    }

    #[test]
    fn never_replaces() {
        let f = scratch("new").join("a.txt");
        write_new(&f, b"1").unwrap();
        assert_eq!(write_new(&f, b"2").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&f).unwrap(), b"1");
    }
}
