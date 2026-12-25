//! Project image store: content-addressed files under `images/<hash>.img` for data
//! that belongs to the project but never to the vehicle package: background reference images
//! (`upfit_scene::refimg`) and baked images (`upfit-bake`: ambient-occlusion / render-to-texture
//! results, PNG bytes). The scene document refers to them by hash from a document property, so
//! adding / removing them is a normal journaled `SetSceneProp` step.
//!
//! Files are written once and never rewritten (same bytes = same name). Garbage collection
//! (`Project::gc`) does not touch this folder yet: an image dropped from the list stays on disk
//! until the project folder is cleaned by hand (small: one file per distinct picture).

use crate::error::{Error, Result};
use crate::hash::BlobHash;
use crate::project::Project;
use std::path::PathBuf;

/// Folder (inside the project) of the image store.
pub const IMAGE_DIR: &str = "images";

impl Project {
    fn image_path(&self, h: BlobHash) -> PathBuf {
        self.root().join(IMAGE_DIR).join(format!("{}.img", h.hex()))
    }

    /// Store `bytes` (any image file: PNG / JPEG / DDS) and return its hash (32 hex digits),
    /// the value `ReferenceImage::blob` expects. Not journaled by itself (the file is inert
    /// until a document property refers to it); crash-safe atomic write.
    pub fn put_image_blob(&mut self, bytes: &[u8]) -> Result<String> {
        let h = BlobHash::of(bytes);
        let path = self.image_path(h);
        if !path.is_file() || std::fs::metadata(&path).map(|m| m.len() != bytes.len() as u64).unwrap_or(true) {
            crate::atomic::ensure_dir(&self.root().join(IMAGE_DIR), &self.fault)?;
            crate::atomic::atomic_write(&path, bytes, &self.fault)?;
        }
        Ok(h.hex())
    }

    /// Bytes of a stored image (checked against its hash).
    pub fn image_blob(&self, hash: &str) -> Result<Vec<u8>> {
        let h: BlobHash = hash.parse().map_err(Error::Other)?;
        let path = self.image_path(h);
        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
        if BlobHash::of(&bytes) != h {
            return Err(Error::Other(format!("image blob {} is corrupt", path.display())));
        }
        Ok(bytes)
    }

    /// True when the image store holds `hash`.
    pub fn has_image_blob(&self, hash: &str) -> bool {
        hash.parse::<BlobHash>().map(|h| self.image_path(h).is_file()).unwrap_or(false)
    }
}
