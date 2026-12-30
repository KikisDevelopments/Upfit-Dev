//! Format probe: magic bytes first, extension second.

use crate::FormatKind;
use std::io::Read;
use std::path::Path;

/// Kind from the first bytes of a file (None when the bytes say nothing).
pub fn from_magic(head: &[u8]) -> Option<FormatKind> {
    if head.len() >= 8 && &head[0..4] == b"RSC7" {
        let v = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        return Some(match v {
            upfit_rage::versions::YFT => FormatKind::Yft,
            upfit_rage::versions::YTD => FormatKind::Ytd,
            upfit_rage::versions::YDR => FormatKind::Ydr,
            _ => FormatKind::Unknown,
        });
    }
    if head.starts_with(b"7FPR") {
        return Some(FormatKind::Rpf);
    }
    if head.len() >= 4 && &head[0..4] == b"glTF" {
        return Some(FormatKind::Glb);
    }
    if head.len() >= 4 && &head[0..4] == b"ZM3S" {
        return Some(FormatKind::Z3d);
    }
    if head.starts_with(b"Kaydara FBX Binary") || head.starts_with(b"; FBX 7") {
        return Some(FormatKind::Fbx);
    }
    None
}

/// Kind from the extension alone.
pub fn from_extension(path: &Path) -> FormatKind {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "yft" => FormatKind::Yft,
        "ytd" => FormatKind::Ytd,
        "ydr" => FormatKind::Ydr,
        "rpf" => FormatKind::Rpf,
        "obj" => FormatKind::Obj,
        "gltf" => FormatKind::Gltf,
        "glb" => FormatKind::Glb,
        "fbx" => FormatKind::Fbx,
        "z3d" => FormatKind::Z3d,
        _ => FormatKind::Unknown,
    }
}

pub fn detect(path: &Path) -> FormatKind {
    if path.join(upfit_project::store::SCENE_FILE).is_file() {
        return FormatKind::Project;
    }
    let mut head = [0u8; 32];
    let n = match std::fs::File::open(path) {
        Ok(mut f) => {
            let mut n = 0;
            while n < head.len() {
                match f.read(&mut head[n..]) {
                    Ok(0) => break,
                    Ok(k) => n += k,
                    Err(_) => return FormatKind::Unknown,
                }
            }
            n
        }
        Err(_) => return FormatKind::Unknown,
    };
    let head = &head[..n];
    if let Some(k) = from_magic(head) {
        return k;
    }
    let ext = from_extension(path);
    match ext {
        // binary game resources must carry their magic: a renamed text file is not a yft
        FormatKind::Yft | FormatKind::Ytd | FormatKind::Ydr | FormatKind::Glb | FormatKind::Z3d => {
            // encrypted (RPF-locked) or foreign data under a game extension: still report the
            // extension so the importer can refuse it with a clear reason
            ext
        }
        _ => ext,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic() {
        let mut y = b"RSC7".to_vec();
        y.extend_from_slice(&162u32.to_le_bytes());
        assert_eq!(from_magic(&y), Some(FormatKind::Yft));
        let mut t = b"RSC7".to_vec();
        t.extend_from_slice(&13u32.to_le_bytes());
        assert_eq!(from_magic(&t), Some(FormatKind::Ytd));
        assert_eq!(from_magic(b"glTF\x02\0\0\0"), Some(FormatKind::Glb));
        assert_eq!(from_magic(b"Kaydara FBX Binary  \0"), Some(FormatKind::Fbx));
        assert_eq!(from_magic(b"7FPR\x01\0\0\0"), Some(FormatKind::Rpf));
        assert_eq!(from_magic(b"v 1 2 3"), None);
        assert_eq!(from_extension(Path::new("a/B.OBJ")), FormatKind::Obj);
    }
}
