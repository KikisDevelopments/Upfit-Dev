//! Test support, included with `#[path]` by the `hostile.rs` / `mutations.rs` tests of the parser
//! crates: an allocator that records peaks, and deterministic file mutations.
//! Not part of any library.
#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub struct Peak;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(n: usize) {
    PEAK.fetch_max(NOW.fetch_add(n, Relaxed) + n, Relaxed);
}

// SAFETY: every call is passed on to `System` unchanged; the counters do not touch the memory.
unsafe impl GlobalAlloc for Peak {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        NOW.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            add(n);
            NOW.fetch_sub(l.size(), Relaxed);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Peak = Peak;

static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `f` and return its result with the peak memory it added, in bytes. Measured calls of one
/// test binary run one after the other; tests that do not use this must not allocate much.
pub fn peak<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let start = NOW.load(Relaxed);
    PEAK.store(start, Relaxed);
    let r = f();
    (r, PEAK.load(Relaxed).saturating_sub(start))
}

/// xorshift64*: the same seed gives the same files on every machine.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() >> 16) as usize % n.max(1)
    }
}

const EDGE: [u32; 10] = [0, 1, 0x7F, 0xFF, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0x0100_0000, 0x5000_0000];

/// One mutated copy of `src`: truncation, bit flips, bytes / words set to edge values, a word
/// copied over another, a span removed, repeated or zeroed; one to four of them.
pub fn mutate(src: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut b = src.to_vec();
    for _ in 0..1 + rng.below(4) {
        if b.len() < 8 {
            break;
        }
        // half of the edits hit the first kilobyte, where headers and counts are
        let span = if rng.below(2) == 0 { b.len().min(1024) } else { b.len() };
        let at = rng.below(span - 7);
        match rng.below(10) {
            0 => b.truncate(at),
            1 | 2 => b[at] ^= 1 << rng.below(8),
            3 => b[at] = rng.next() as u8,
            4 | 5 => {
                let v = EDGE[rng.below(EDGE.len())];
                b[at & !3..(at & !3) + 4].copy_from_slice(&v.to_le_bytes());
            }
            6 => {
                let v = EDGE[rng.below(EDGE.len())] as u16;
                b[at & !1..(at & !1) + 2].copy_from_slice(&v.to_le_bytes());
            }
            7 => {
                let from = rng.below(b.len() - 7) & !7;
                let w: [u8; 8] = b[from..from + 8].try_into().unwrap();
                b[at & !7..(at & !7) + 8].copy_from_slice(&w);
            }
            8 => {
                let end = (at + 1 + rng.below(64)).min(b.len());
                if rng.below(2) == 0 {
                    b.drain(at..end);
                } else {
                    let s = b[at..end].to_vec();
                    b.splice(at..at, s);
                }
            }
            _ => {
                let end = (at + 1 + rng.below(32)).min(b.len());
                b[at..end].fill(0);
            }
        }
    }
    b
}

/// Mutations per seed file: `quick`, or `UPFIT_MUTATIONS` when set.
pub fn rounds(quick: usize) -> usize {
    std::env::var("UPFIT_MUTATIONS").ok().and_then(|v| v.parse().ok()).unwrap_or(quick)
}

/// Longest time one mutated file may take. The files are small; a release build needs
/// milliseconds. The bound is wide so that a busy machine does not fail the test.
pub const TIME_BOUND: Duration = Duration::from_secs(5);
/// Most memory one mutated file may use.
pub const MEMORY_BOUND: usize = 600 << 20;

/// Feed `rounds` mutations of every seed to `parse` and fail on a panic, a slow input or a large
/// peak. `wrap` turns a mutated seed into the file given to the parser (for example recompresses
/// it). Prints what to reproduce.
pub fn smoke(name: &str, seeds: &[(String, Vec<u8>)], rounds: usize, wrap: impl Fn(Vec<u8>) -> Vec<u8>, parse: impl Fn(&[u8])) {
    assert!(!seeds.is_empty(), "{name}: no seed files");
    let mut bad = Vec::new();
    let (mut slowest, mut largest) = (Duration::ZERO, 0usize);
    for (si, (seed, src)) in seeds.iter().enumerate() {
        for k in 0..rounds {
            let mut rng = Rng::new(((si as u64) << 32) | (k as u64 + 1));
            let file = wrap(mutate(src, &mut rng));
            let t = Instant::now();
            let (r, mem) = peak(|| catch_unwind(AssertUnwindSafe(|| parse(&file))));
            let dt = t.elapsed();
            slowest = slowest.max(dt);
            largest = largest.max(mem);
            if r.is_err() {
                // the panic message and location are on stderr, above this summary
                eprintln!("^ {name}: {seed} #{k}");
                bad.push(format!("{seed} #{k}: panic"));
            }
            if dt > TIME_BOUND {
                bad.push(format!("{seed} #{k}: took {dt:?}"));
            }
            if mem > MEMORY_BOUND {
                bad.push(format!("{seed} #{k}: used {} MiB", mem >> 20));
            }
        }
    }
    println!("{name}: {} seeds x {rounds}, slowest {slowest:?}, largest {} KiB, {} problem(s)", seeds.len(), largest >> 10, bad.len());
    bad.truncate(25);
    assert!(bad.is_empty(), "{name}:\n{}", bad.join("\n"));
}
