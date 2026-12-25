//! Content hashes used to address blobs.
//!
//! XXH3-128 of the *logical* content (raw DDS bytes for textures, the
//! uncompressed geometry payload for meshes). Non-cryptographic on purpose:
//! it is an integrity check and dedupe key, not a security boundary, and at
//! ~20+ GB/s it lets `open()` verify every blob of a 200 MB project for free.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// 128-bit content hash, rendered as 32 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlobHash(pub u128);

impl BlobHash {
    pub fn of(bytes: &[u8]) -> Self {
        BlobHash(xxhash_rust::xxh3::xxh3_128(bytes))
    }
    pub fn hex(&self) -> String {
        format!("{:032x}", self.0)
    }
}

impl fmt::Display for BlobHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

impl fmt::Debug for BlobHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlobHash({:032x})", self.0)
    }
}

impl FromStr for BlobHash {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() != 32 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("bad blob hash {s:?} (want 32 hex digits)"));
        }
        u128::from_str_radix(s, 16).map(BlobHash).map_err(|e| e.to_string())
    }
}

impl Serialize for BlobHash {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for BlobHash {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// 64-bit checksum for journal lines.
pub fn line_checksum(bytes: &[u8]) -> u64 {
    xxhash_rust::xxh3::xxh3_64(bytes)
}
