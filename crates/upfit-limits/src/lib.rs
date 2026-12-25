//! Resource limits shared by every Upfit file parser.
//!
//! A number read from a file is a claim, not a fact. Before a parser allocates by such a
//! number it asks a [`Budget`], which checks it against
//!
//! * the bytes that are really left in the input (a list of `n` records needs `n * size` bytes;
//!   a deflate stream cannot grow more than [`DEFLATE_MAX_RATIO`] times),
//! * the largest single allocation ([`Limits::single_alloc`]),
//! * the total this one input may decode to ([`Limits::total`], or [`Limits::ratio`] times the
//!   input size with [`Limits::floor`] as the minimum for small files).
//!
//! Every refusal is a [`LimitError`] whose text names the limit, never a panic or an abort.
//! The numbers are meant to be several times the largest legitimate values measured on real
//! files.
#![forbid(unsafe_code)]

use std::fmt;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MIB: u64 = 1 << 20;

/// Deflate cannot expand its input by more than this (RFC 1951: 258 bytes per 2 bits).
pub const DEFLATE_MAX_RATIO: u64 = 1032;
/// An lz4 block cannot expand its input by more than this.
pub const LZ4_MAX_RATIO: u64 = 255;

/// Deepest record nesting of an FBX file.
pub const MAX_FBX_DEPTH: usize = 64;
/// Deepest node hierarchy an importer builds (z3d, FBX, glTF). Vehicles use about 10 levels.
pub const MAX_SCENE_DEPTH: usize = 256;
/// Deepest node hierarchy of a project that is opened. Four times [`MAX_SCENE_DEPTH`], so that a
/// project made of deep imports still opens; far below the depth that runs out of stack.
pub const MAX_PROJECT_DEPTH: usize = 1024;
/// Deepest nesting of composite collision bounds in a game resource.
pub const MAX_BOUND_DEPTH: usize = 16;
/// Largest image side in pixels.
pub const MAX_IMAGE_SIDE: u32 = 16_384;
/// Most pixels of one image (8192 x 8192, or 16384 x 4096).
pub const MAX_IMAGE_PIXELS: u64 = 8192 * 8192;
/// Largest image file that is read (an uncompressed 8192 x 8192 image with mips is 341 MiB).
pub const MAX_IMAGE_FILE: u64 = 512 * MIB;
/// Most bytes all images of one imported model may decode to.
pub const MAX_MODEL_IMAGES: u64 = 4096 * MIB;
/// Most corner tests one polygon may cost before the rest of it is cut as a plain fan.
pub const MAX_POLYGON_WORK: usize = 50_000_000;
/// Most values a run-length list (`count:value,...`) in a node property may expand to.
pub const MAX_RUN_VALUES: usize = 16 << 20;

/// Size limits of one parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest single allocation sized by the file.
    pub single_alloc: u64,
    /// Most bytes one input may decode to, however large it is.
    pub total: u64,
    /// Most decoded bytes per input byte ...
    pub ratio: u64,
    /// ... except that an input may always decode to this many bytes.
    pub floor: u64,
}

impl Limits {
    /// Game resources (`.yft` / `.ydr` / `.ytd` / `.ybn`): the inflated segments.
    pub const RESOURCE: Limits = Limits { single_alloc: 512 * MIB, total: 512 * MIB, ratio: DEFLATE_MAX_RATIO, floor: MIB };
    /// `.z3d`: all inflated streams of the file together.
    pub const Z3D: Limits = Limits { single_alloc: 1024 * MIB, total: 1024 * MIB, ratio: DEFLATE_MAX_RATIO, floor: MIB };
    /// One mesh blob of a project.
    pub const BLOB: Limits = Limits { single_alloc: 512 * MIB, total: 512 * MIB, ratio: DEFLATE_MAX_RATIO, floor: MIB };
    /// OBJ / FBX / glTF: arrays, buffers and the geometry built from them.
    pub const MODEL: Limits = Limits { single_alloc: 1024 * MIB, total: 4096 * MIB, ratio: 64, floor: 512 * MIB };
}

/// A file asked for more than a limit allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitError {
    /// More data declared than the input has left.
    Input { what: &'static str, need: u64, have: u64 },
    /// One allocation over [`Limits::single_alloc`].
    Single { what: &'static str, need: u64, limit: u64 },
    /// All allocations of this input over its total.
    Total { what: &'static str, need: u64, limit: u64 },
    /// Nesting deeper than a `MAX_*_DEPTH`.
    Depth { what: &'static str, limit: usize },
    /// More items than a `MAX_*` count.
    Count { what: &'static str, need: u64, limit: u64 },
    /// Image dimensions over [`MAX_IMAGE_SIDE`] / [`MAX_IMAGE_PIXELS`].
    Image { width: u64, height: u64 },
    /// The system has no memory left for an allocation inside the limits.
    OutOfMemory { what: &'static str, need: u64 },
}

/// Bytes for people.
struct B(u64);
impl fmt::Display for B {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 >= 10 * MIB {
            write!(f, "{} MiB", self.0 / MIB)
        } else {
            write!(f, "{} bytes", self.0)
        }
    }
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LimitError::Input { what, need, have } => write!(f, "{what}: the file declares {} but only {} can follow", B(*need), B(*have)),
            LimitError::Single { what, need, limit } => write!(f, "{what}: {} is over the size limit of {}", B(*need), B(*limit)),
            LimitError::Total { what, need, limit } => write!(f, "{what}: the file expands to {} or more, over its limit of {}", B(*need), B(*limit)),
            LimitError::Depth { what, limit } => write!(f, "{what} nested deeper than the limit of {limit} levels"),
            LimitError::Count { what, need, limit } => write!(f, "{what}: {need} is over the limit of {limit}"),
            LimitError::Image { width, height } => {
                write!(f, "image of {width} x {height} pixels is over the limit of {MAX_IMAGE_SIDE} pixels per side and {MAX_IMAGE_PIXELS} pixels in all")
            }
            LimitError::OutOfMemory { what, need } => write!(f, "{what}: not enough memory for {}", B(*need)),
        }
    }
}

impl std::error::Error for LimitError {}

impl From<LimitError> for String {
    fn from(e: LimitError) -> String {
        e.to_string()
    }
}

type R<T> = Result<T, LimitError>;

/// Running account of what one input has made the parser allocate. Shared by reference, also
/// between threads.
#[derive(Debug)]
pub struct Budget {
    single: u64,
    total: u64,
    used: AtomicU64,
}

impl Budget {
    /// Budget for an input of `input_len` bytes.
    pub fn new(l: Limits, input_len: usize) -> Budget {
        let total = (input_len as u64).saturating_mul(l.ratio).max(l.floor).min(l.total);
        Budget { single: l.single_alloc, total, used: AtomicU64::new(0) }
    }

    /// Charge `bytes`; call this before allocating them.
    pub fn charge(&self, what: &'static str, bytes: u64) -> R<()> {
        if bytes > self.single {
            return Err(LimitError::Single { what, need: bytes, limit: self.single });
        }
        let before = self.used.fetch_add(bytes, Ordering::Relaxed);
        let need = before.saturating_add(bytes);
        if need > self.total {
            self.used.fetch_sub(bytes, Ordering::Relaxed);
            return Err(LimitError::Total { what, need, limit: self.total });
        }
        Ok(())
    }

    /// Charge `count` items of `size` bytes in memory.
    pub fn charge_items(&self, what: &'static str, count: u64, size: usize) -> R<()> {
        self.charge(what, count.saturating_mul(size as u64))
    }

    /// Check a declared inflated size against the compressed bytes present (`max_ratio` of the
    /// codec) and charge it. Returns it as `usize`.
    pub fn inflated(&self, what: &'static str, declared: u64, compressed: usize, max_ratio: u64) -> R<usize> {
        let have = (compressed as u64).saturating_mul(max_ratio);
        if declared > have {
            return Err(LimitError::Input { what, need: declared, have });
        }
        self.charge(what, declared)?;
        usize::try_from(declared).map_err(|_| LimitError::OutOfMemory { what, need: declared })
    }

    pub fn used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }
}

/// `Vec::with_capacity` that reports a failed allocation instead of aborting the process.
pub fn vec_with_capacity<T>(what: &'static str, n: usize) -> R<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| LimitError::OutOfMemory { what, need: (n as u64).saturating_mul(std::mem::size_of::<T>() as u64) })?;
    Ok(v)
}

/// Read up to `size` bytes (a size that already passed a [`Budget`]) into a new buffer.
pub fn read_up_to(what: &'static str, r: impl Read, size: usize) -> R<std::io::Result<Vec<u8>>> {
    let mut v = vec_with_capacity(what, size)?;
    Ok(r.take(size as u64).read_to_end(&mut v).map(|_| v))
}

/// `Err` when `depth` (0 = top level) is over `limit`.
pub fn check_depth(what: &'static str, depth: usize, limit: usize) -> R<()> {
    if depth > limit {
        return Err(LimitError::Depth { what, limit });
    }
    Ok(())
}

/// `Err` when `count` is over `limit`.
pub fn check_count(what: &'static str, count: usize, limit: usize) -> R<()> {
    if count > limit {
        return Err(LimitError::Count { what, need: count as u64, limit: limit as u64 });
    }
    Ok(())
}

/// Check image dimensions; returns the pixel count.
pub fn check_image(width: u64, height: u64) -> R<usize> {
    let side = MAX_IMAGE_SIDE as u64;
    if width > side || height > side || width * height > MAX_IMAGE_PIXELS {
        return Err(LimitError::Image { width, height });
    }
    Ok((width * height) as usize)
}

/// [`check_image`] plus: `compressed` deflated bytes can really hold `bytes_per_row * height`
/// bytes (PNG).
pub fn check_deflated_image(width: u64, height: u64, bytes_per_row: u64, compressed: usize) -> R<usize> {
    let px = check_image(width, height)?;
    let (need, have) = (bytes_per_row.saturating_mul(height), (compressed as u64).saturating_mul(DEFLATE_MAX_RATIO));
    if need > have {
        return Err(LimitError::Input { what: "image", need, have });
    }
    Ok(px)
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Limits = Limits { single_alloc: 100, total: 1000, ratio: 10, floor: 50 };

    #[test]
    fn total_follows_the_input_size() {
        for (len, total) in [(0, 50), (5, 50), (20, 200), (500, 1000)] {
            assert_eq!(Budget::new(L, len).total, total);
        }
    }

    #[test]
    fn charges_add_up_and_a_refusal_is_not_charged() {
        let b = Budget::new(L, 20);
        b.charge("a", 100).unwrap();
        assert_eq!(b.charge("a", 101), Err(LimitError::Single { what: "a", need: 101, limit: 100 }));
        assert_eq!(b.charge("a", 100), Ok(()));
        assert_eq!(b.charge("a", 1), Err(LimitError::Total { what: "a", need: 201, limit: 200 }));
        assert_eq!(b.used(), 200);
        assert!(b.charge_items("a", u64::MAX, 16).is_err(), "no overflow");
    }

    #[test]
    fn inflated_checks_the_input() {
        let b = Budget::new(Limits::RESOURCE, 1000);
        assert!(matches!(b.inflated("x", 1_032_001, 1000, DEFLATE_MAX_RATIO), Err(LimitError::Input { .. })));
        assert_eq!(b.inflated("x", 1_032_000, 1000, DEFLATE_MAX_RATIO), Ok(1_032_000));
        let big = Budget::new(Limits::RESOURCE, 1 << 30);
        assert!(matches!(big.inflated("x", 513 * MIB, 1 << 30, DEFLATE_MAX_RATIO), Err(LimitError::Single { .. })));
    }

    #[test]
    fn images_and_depth() {
        assert_eq!(check_image(8192, 8192), Ok(1 << 26));
        assert!(check_image(16_384, 4096).is_ok());
        for (w, h) in [(16_385, 1), (30_000, 30_000), (16_384, 8192), (u32::MAX as u64, u32::MAX as u64)] {
            assert!(check_image(w, h).is_err(), "{w} x {h}");
        }
        assert!(check_deflated_image(8000, 8000, 32_000, 900).is_err());
        assert!(check_depth("x", 64, 64).is_ok());
        assert!(check_depth("x", 65, 64).unwrap_err().to_string().contains("limit of 64"));
    }

    #[test]
    fn impossible_allocation_is_an_error() {
        assert!(matches!(vec_with_capacity::<u64>("x", usize::MAX / 8), Err(LimitError::OutOfMemory { .. })));
        assert_eq!(read_up_to("x", &[1u8, 2, 3][..], 2).unwrap().unwrap(), [1, 2]);
    }
}
