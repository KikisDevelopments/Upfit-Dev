//! Tests on buffers built here; nothing is copied from a real file.
use std::io::Write;

use super::*;
use crate::foreign::add_page;

const SIZE: usize = 0x1_4000;
const DRAWABLE: usize = 0x200;
const MODELS: usize = 0x400;
const MODEL_PTRS: usize = 0x420;
const MODEL: usize = 0x440;
const GEOM_PTRS: usize = 0x480;
const GEOMS: [usize; 2] = [0x500, 0x600];
const VB: usize = 0x700;
const IB: usize = 0x800;
/// Above 64 KiB, so that all three offset words count.
const BLOCK: usize = 0x1_210A;

struct Synth(Vec<u8>);

impl Synth {
    /// A fragment with one drawable, one model and two geometries of 2 triangles / 4 vertices.
    fn new() -> Self {
        let mut s = Synth(vec![0; SIZE]);
        s.ptr(0x30, DRAWABLE);
        s.ptr(DRAWABLE + 0x50, MODELS);
        s.ptr(MODELS, MODEL_PTRS);
        s.put(MODELS + 8, &1u16.to_le_bytes());
        s.ptr(MODEL_PTRS, MODEL);
        s.ptr(MODEL + 8, GEOM_PTRS);
        s.put(MODEL + 0x10, &2u16.to_le_bytes());
        for (i, g) in GEOMS.into_iter().enumerate() {
            s.ptr(GEOM_PTRS + 8 * i, g);
            s.ptr(g + 0x18, VB);
            s.ptr(g + 0x38, IB);
            s.put(g + 0x58, &6u32.to_le_bytes());
            s.counts(g, 2, 4);
        }
        s.put(VB + 0x18, &4u32.to_le_bytes());
        s.put(IB + 8, &6u32.to_le_bytes());
        s
    }
    fn put(&mut self, at: usize, b: &[u8]) {
        self.0[at..at + b.len()].copy_from_slice(b);
    }
    fn ptr(&mut self, at: usize, to: usize) {
        self.put(at, &(ROOT + to as u64).to_le_bytes());
    }
    fn counts(&mut self, g: usize, triangles: u32, vertices: u16) {
        self.put(g + 0x5C, &triangles.to_le_bytes());
        self.put(g + 0x60, &vertices.to_le_bytes());
    }
    fn hide_counts(mut self) -> Self {
        for g in GEOMS {
            self.counts(g, 0, 0);
        }
        self
    }
    /// Add the hidden block with the given flag byte.
    fn block(mut self, flag: u8, a: u8, b: u8, tag: u8) -> Self {
        let mut plain = vec![1, 2, 3, tag, 0, flag];
        plain.extend((0..300u32).map(|i| (i * 7) as u8));
        plain.push(0);
        let key = (a ^ 0xA0) ^ (b ^ 0x37) ^ tag;
        let mut payload: Vec<u8> = plain.iter().map(|x| x ^ key).collect();
        *payload.last_mut().unwrap() = b ^ 0xEE;
        let n = payload.len();
        self.put(BLOCK, &[a, b, a ^ 0xA0, b ^ 0x37, n as u8, (n >> 8) as u8, 0, tag]);
        self.put(BLOCK + 8, &payload);
        self.put(0x134, &((BLOCK & 0xFF) as u16).to_le_bytes());
        self.put(0x138, &((BLOCK >> 8 & 0xFF) as u16).to_le_bytes());
        self.put(0x13C, &((BLOCK >> 16) as u16).to_le_bytes());
        self
    }
    fn state(&self) -> LockState {
        detect_segments(&self.0, &[])
    }
    fn file(&self) -> Vec<u8> {
        let mut out = Vec::new();
        // ten pages of 16 * 0x200 bytes
        for w in [RSC7, FRAGMENT_VERSION, 10 << 17, 0] {
            out.extend(w.to_le_bytes());
        }
        let mut e = flate2::write::DeflateEncoder::new(out, flate2::Compression::fast());
        e.write_all(&self.0).unwrap();
        e.finish().unwrap()
    }
}

fn is_unknown(s: LockState) -> bool {
    !s.may_edit() && matches!(s, LockState::Unknown(_))
}

#[test]
fn plain_file_is_not_locked() {
    assert_eq!(Synth::new().state(), LockState::NotLocked);
    assert!(Synth::new().state().may_edit());
}

#[test]
fn flag_decides_for_any_nonce_and_tag() {
    for (a, b, tag) in [(0, 0, 0x24), (0x12, 0xFE, 0x02), (0xFF, 0x80, 0x00), (0xA0, 0x37, 0x7F)] {
        assert_eq!(Synth::new().block(0, a, b, tag).state(), LockState::NotLocked);
        let flag = Evidence::Flag { block_offset: BLOCK };
        assert_eq!(Synth::new().block(1, a, b, tag).state(), LockState::Locked { evidence: vec![flag.clone()] });
        let both = vec![flag, Evidence::ZeroedCounts { geometries: 2 }];
        assert_eq!(Synth::new().hide_counts().block(1, a, b, tag).state(), LockState::Locked { evidence: both });
        assert!(is_unknown(Synth::new().block(2, a, b, tag).state()));
    }
}

#[test]
fn hidden_counts_without_the_flag_are_unknown() {
    assert!(is_unknown(Synth::new().hide_counts().state()));
    assert!(is_unknown(Synth::new().hide_counts().block(0, 1, 2, 0x24).state()));
    for (t, v) in [(0, 4), (2, 0), (0, 0)] {
        let mut s = Synth::new();
        s.counts(GEOMS[1], t, v);
        assert!(is_unknown(s.state()), "{t} triangles, {v} vertices");
    }
}

#[test]
fn an_empty_geometry_hides_nothing() {
    let mut s = Synth::new().hide_counts();
    s.put(VB + 0x18, &[0; 4]);
    s.put(IB + 8, &[0; 4]);
    for g in GEOMS {
        s.put(g + 0x58, &[0; 4]);
    }
    assert_eq!(s.state(), LockState::NotLocked);
}

#[test]
fn damaged_block_is_unknown() {
    let len = 307;
    for at in [4, 7, 8 + 3, 8 + 4, 8 + len - 1] {
        let mut s = Synth::new().block(1, 0x55, 0x66, 0x24);
        s.0[BLOCK + at] ^= 0x10;
        assert!(is_unknown(s.state()), "byte {at}");
    }
    let mut s = Synth::new().block(1, 0x55, 0x66, 0x24);
    s.0[BLOCK + 6] = 0xFF;
    assert!(is_unknown(s.state()), "longer than the file");
}

#[test]
fn a_set_flag_wins_over_an_unreadable_geometry_list() {
    let mut s = Synth::new().block(1, 9, 9, 0x24);
    s.put(0x30, &[0xFF; 8]);
    assert!(matches!(s.state(), LockState::Locked { .. }));
    let mut s = Synth::new().block(0, 9, 9, 0x24);
    s.put(0x30, &[0xFF; 8]);
    assert!(is_unknown(s.state()));
}

#[test]
fn nothing_to_judge_by_is_unknown() {
    assert!(is_unknown(detect_segments(&[], &[])));
    assert!(is_unknown(detect_segments(&vec![0; SIZE], &[])));
}

#[test]
fn container() {
    let f = Synth::new().hide_counts().block(1, 3, 4, 0x24).file();
    assert!(matches!(detect(&f), LockState::Locked { evidence } if evidence.len() == 2));
    assert_eq!(detect(&Synth::new().file()), LockState::NotLocked);
    for n in 0..f.len() - 1 {
        assert!(!detect(&f[..n]).may_edit(), "cut to {n} bytes");
    }
    let mut other = f.clone();
    other[4] = 165;
    assert!(is_unknown(detect(&other)));
    // 512 MiB and more declared by a file of a few hundred bytes
    let mut huge = f.clone();
    huge[8..12].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    assert!(is_unknown(detect(&huge)));
}

#[test]
fn adler32_matches_the_published_example() {
    assert_eq!(adler32(&[b"Wiki", b"pedia"]), 0x11E6_0398);
}

#[test]
fn mark_changes_the_flag_and_the_counts_only() {
    for (a, b, tag) in [(0, 0, 0x24), (0x12, 0xFE, 0x02), (0xFF, 0x80, 0x08)] {
        let before = Synth::new().block(0, a, b, tag);
        let file = mark(&before.file()).unwrap();
        let both = vec![Evidence::Flag { block_offset: BLOCK }, Evidence::ZeroedCounts { geometries: 2 }];
        assert_eq!(detect(&file), LockState::Locked { evidence: both });
        let (after, _) = inflate(&file).unwrap();
        assert_eq!(after, Synth::new().hide_counts().block(1, a, b, tag).0);
        assert_eq!(file[file.len() - 4..], adler32(&[&after]).to_be_bytes());
        assert_eq!(file[..16], before.file()[..16]);
    }
}

#[test]
fn mark_refuses_what_it_cannot_lock() {
    let refused = |s: Synth| mark(&s.file()).unwrap_err();
    assert!(refused(Synth::new()).contains("no ZModeler block"));
    assert!(refused(Synth::new().block(1, 1, 2, 0x24)).contains("already"));
    refused(Synth::new().block(2, 1, 2, 0x24));
    refused(Synth::new().hide_counts().block(0, 1, 2, 0x24));
    assert!(mark(&[]).is_err());
    // a geometry whose counts lie on the block
    let mut s = Synth::new().block(0, 1, 2, 0x24);
    s.ptr(GEOM_PTRS, BLOCK + 8 - 0x5C);
    refused(s);
}

#[test]
fn endless_lists_end() {
    // the array of extra drawables claims 4 billion entries
    let mut s = Synth::new();
    s.ptr(0x38, 0x1000);
    s.put(0x48, &u32::MAX.to_le_bytes());
    assert!(is_unknown(s.state()));
    // every model list, model and geometry list leads back to one model 65535 times
    let mut s = Synth::new();
    s.0.resize(1 << 20, 0);
    s.put(MODELS + 8, &u16::MAX.to_le_bytes());
    s.put(MODEL + 0x10, &u16::MAX.to_le_bytes());
    s.ptr(MODELS, 0x2_0000);
    for i in 0..u16::MAX as usize {
        s.ptr(0x2_0000 + 8 * i, MODEL);
    }
    s.ptr(MODEL + 8, 0x2_0000);
    assert!(is_unknown(s.state()));
}

#[test]
fn random_damage_never_panics() {
    let good = Synth::new().hide_counts().block(1, 0x21, 0x43, 0x24);
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as usize
    };
    for _ in 0..20_000 {
        let mut s = Synth(good.0.clone());
        for _ in 0..1 + next() % 8 {
            let at = if next() % 4 == 0 { BLOCK + next() % 320 } else { next() % 0x900 };
            s.0[at] = next() as u8;
        }
        if next() % 4 == 0 {
            s.0.truncate(1 + next() % SIZE);
        }
        let _ = s.state();
    }
    // the same for the writer; what it hands out must read as locked
    let good = Synth::new().block(0, 0x21, 0x43, 0x24);
    for _ in 0..300 {
        let mut s = Synth(good.0.clone());
        for _ in 0..1 + next() % 4 {
            let at = if next() % 4 == 0 { BLOCK + next() % 320 } else { next() % 0x900 };
            s.0[at] = next() as u8;
        }
        if let Ok(f) = mark(&s.file()) {
            assert!(matches!(detect(&f), LockState::Locked { .. }));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// mark_foreign
// ---------------------------------------------------------------------------------------------

const VERTICES: usize = 0x130;
const INDICES: usize = 0x930;
const INDICES_LEN: usize = 0xE10;
const TABLE: usize = 0x3000;

/// A file as another tool may pack it: 0x800 bytes of vertices right after the root, then indices,
/// both in the first page; the structures in the second page.
fn packed(vertices_at: usize) -> Synth {
    let mut s = Synth(vec![0; SIZE]);
    let at = |x: usize| 0x2000 + x;
    s.ptr(8, TABLE);
    s.put(TABLE + 8, &[10, 0]);
    s.ptr(0x30, at(DRAWABLE));
    s.ptr(at(DRAWABLE) + 0x18, 0x3800);
    s.put(0x3800 + 0x5E, &77u16.to_le_bytes());
    s.ptr(at(DRAWABLE) + 0x50, at(MODELS));
    s.ptr(at(MODELS), at(MODEL_PTRS));
    s.put(at(MODELS) + 8, &1u16.to_le_bytes());
    s.ptr(at(MODEL_PTRS), at(MODEL));
    s.ptr(at(MODEL) + 8, at(GEOM_PTRS));
    s.put(at(MODEL) + 0x10, &2u16.to_le_bytes());
    for (i, g) in GEOMS.into_iter().enumerate() {
        s.ptr(at(GEOM_PTRS) + 8 * i, at(g));
        s.ptr(at(g) + 0x18, at(VB));
        s.ptr(at(g) + 0x38, at(IB));
        s.ptr(at(g) + 0x78, vertices_at);
        s.put(at(g) + 0x58, &((INDICES_LEN / 2) as u32).to_le_bytes());
        s.counts(at(g), (INDICES_LEN / 6) as u32, 64);
    }
    s.put(at(VB) + 8, &32u16.to_le_bytes());
    s.put(at(VB) + 0x18, &64u32.to_le_bytes());
    s.ptr(at(VB) + 0x10, vertices_at);
    s.ptr(at(VB) + 0x20, vertices_at);
    s.put(at(IB) + 8, &((INDICES_LEN / 2) as u32).to_le_bytes());
    s.ptr(at(IB) + 0x10, INDICES);
    for i in 0..0x800 {
        s.0[vertices_at + i] = (i % 251) as u8 + 1;
    }
    for i in 0..INDICES_LEN {
        s.0[INDICES + i] = (i % 241) as u8 + 1;
    }
    s
}

const NOISE: Noise = Noise { clock: 0x0812_3456, head: 0xBEEF, words: [-46, 0, 77] };

/// What `mark_foreign` made of the file, inflated.
fn foreign(s: &Synth, p: &Params) -> (Vec<u8>, usize) {
    let file = mark_foreign_with(&s.file(), p).unwrap();
    let LockState::Locked { evidence } = detect(&file) else { panic!("not locked") };
    let Evidence::Flag { block_offset } = evidence[0] else { panic!("no flag") };
    assert_eq!(evidence.len(), if p.zero_counts { 2 } else { 1 });
    let (system, _) = inflate(&file).unwrap();
    assert_eq!(segment_size(u32_at(&file, 8).unwrap()) as usize, system.len());
    let trailer = adler32(&[&system]).to_be_bytes();
    assert_eq!(file.ends_with(&trailer), p.trailer);
    (system, block_offset)
}

#[test]
fn foreign_makes_room_and_moves_nothing_else() {
    let before = packed(VERTICES);
    let p = Params { noise: Some(NOISE), ..Params::default() };
    let (new, block) = foreign(&before, &p);
    // the vertices moved up by 16, the indices to the new page, the block took their place
    assert_eq!(block, INDICES + 0x10);
    let table_len = 0x70;
    let moved = SIZE + table_len;
    assert_eq!(new[0x140..0x940], before.0[0x130..0x930]);
    assert_eq!(new[moved..moved + INDICES_LEN], before.0[INDICES..INDICES + INDICES_LEN]);
    // everything else, field by field
    let mut want = before.0.clone();
    want.resize(new.len(), 0);
    want.copy_within(VERTICES..INDICES, VERTICES + 0x10);
    want[INDICES + 0x10..INDICES + INDICES_LEN].fill(0);
    want[TABLE + 8] = 0;
    want[SIZE + 8] = 11;
    let mut want = Synth(want);
    want.ptr(8, SIZE);
    want.put(moved, &before.0[INDICES..INDICES + INDICES_LEN]);
    for g in GEOMS {
        want.ptr(0x2000 + g + 0x78, VERTICES + 0x10);
        want.counts(0x2000 + g, 0, 0);
    }
    want.ptr(0x2000 + VB + 0x10, VERTICES + 0x10);
    want.ptr(0x2000 + VB + 0x20, VERTICES + 0x10);
    want.ptr(0x2000 + IB + 0x10, moved);
    want.put(0x130, &77u32.to_le_bytes());
    for (i, (k, part)) in [(-46.0f32, 0x40), (0.0, 0x09), (77.0, 0)].into_iter().enumerate() {
        want.put(0x134 + 4 * i, &((k / 32.0).to_bits() | part).to_le_bytes());
    }
    let len = 8 + 6 + p.thumbnail.len();
    let made = new[block..block + len].to_vec();
    want.put(block, &made);
    assert!(new == want.0);
    // the block, unscrambled by hand
    assert_eq!(made[..8], [0xEF, 0xBE, 0x4F, 0x89, (len - 8) as u8, ((len - 8) >> 8) as u8, 0, 8]);
    let key = 0x4F ^ 0x89 ^ 8;
    assert_eq!(made[8..11], [0x56 ^ 8, 0x34 ^ 8, 0x12 ^ 8 ^ 0x4F]);
    assert_eq!(made[11..17], [8, 0, 1, 0xFF, 0xD8, 0xFF].map(|x: u8| x ^ key));
    assert_eq!(made[len - 2..], [0xFF ^ 0x4F ^ 0x89, 0xD9 ^ 0x89]);
}

#[test]
fn foreign_uses_free_words_as_they_are() {
    // nothing at 0x130..0x140: nothing slides, the indices make room for the block
    let s = packed(0x1800);
    let (new, block) = foreign(&s, &Params::default());
    assert_eq!(block, INDICES);
    assert_eq!(new[0x140..INDICES], s.0[0x140..INDICES]);
    assert_eq!(new[0x1800..0x2000], s.0[0x1800..0x2000]);
    // no buffer is large enough: none moves, the block goes to the new page
    let big = Params { thumbnail: [&[0xFF, 0xD8, 0xFF][..], &[7; 0xE20], &[0xFF, 0xD9]].concat(), ..Params::default() };
    let (new, block) = foreign(&s, &big);
    assert_eq!(block, SIZE + 0x70);
    assert_eq!(new[0x140..0x2000], s.0[0x140..0x2000]);
}

#[test]
fn foreign_variants() {
    let s = packed(VERTICES);
    for n in 1..=4 {
        let p = Params::variant(n).unwrap();
        let (new, _) = foreign(&s, &p);
        assert_eq!(u32_at(&new, 0x130), Some(if n == 2 { 0 } else { 77 }));
        assert_eq!(u32_at(&new, 0x2000 + GEOMS[0] + 0x5C), Some(if n == 3 { (INDICES_LEN / 6) as u32 } else { 0 }));
    }
    assert!(Params::variant(0).is_none() && Params::variant(5).is_none());
    // fresh noise every time
    let f = s.file();
    assert_ne!(mark_foreign(&f).unwrap(), mark_foreign(&f).unwrap());
}

#[test]
fn foreign_refuses() {
    let refused = |s: &Synth| mark_foreign(&s.file()).unwrap_err();
    let good = packed(VERTICES);
    assert!(mark_foreign(&mark_foreign(&good.file()).unwrap()).unwrap_err().contains("already"));
    assert!(refused(&Synth::new().block(0, 1, 2, 0x24)).contains("use mark"));
    assert!(refused(&Synth::new().hide_counts()).contains("hide a count"));
    // a page table that contradicts the header
    let mut s = packed(VERTICES);
    s.0[TABLE + 8] = 9;
    assert!(refused(&s).contains("page table"));
    // something unknown inside the buffers that would have to move
    let mut s = packed(VERTICES);
    s.ptr(0x3F00, VERTICES + 0x20);
    s.ptr(0x3F08, INDICES + 0x20);
    assert!(refused(&s).contains("make room"));
    // buffers that overlap
    let mut s = packed(VERTICES);
    s.ptr(0x2000 + IB + 0x10, VERTICES + 0x100);
    assert!(refused(&s).contains("overlap"));
    let p = Params { thumbnail: vec![1, 2, 3], ..Params::default() };
    assert!(mark_foreign_with(&good.file(), &p).unwrap_err().contains("JPEG"));
}

#[test]
fn new_pages_come_last() {
    let s = |f: u32| segment_size(f);
    // one more of the smallest kind in use, or a smaller one
    let f = 10 << 17;
    assert_eq!(add_page(f, 0x100).map(|(n, size)| (s(n) - s(f), size)), Some((0x200, 0x200)));
    assert_eq!(add_page(f, 0x1001).map(|(n, _)| n), Some(11 << 17));
    assert_eq!(add_page(f, 0x2001), None);
    assert_eq!(add_page(127 << 17, 0x1001), None);
    assert_eq!(add_page(1 << 27, 1), None);
}

#[test]
fn foreign_survives_damage() {
    let good = packed(VERTICES);
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as usize
    };
    let mut made = 0;
    for _ in 0..2_000 {
        let mut s = Synth(good.0.clone());
        for _ in 0..1 + next() % 4 {
            let at = [next() % 0x130, 0x2200 + next() % 0x700, 0x3000 + next() % 0x10][next() % 3];
            s.0[at] = if next() % 2 == 0 { next() as u8 } else { [0, 1, 0x30, 0x50, 0xFF][next() % 5] };
        }
        if let Ok(f) = mark_foreign(&s.file()) {
            made += 1;
            assert!(matches!(detect(&f), LockState::Locked { .. }));
        }
    }
    println!("damaged files: {made} locked, {} refused", 2_000 - made);
    let f = good.file();
    for n in 0..f.len() - 1 {
        assert!(mark_foreign(&f[..n]).is_err());
    }
}
