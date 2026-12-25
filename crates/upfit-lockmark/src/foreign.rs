//! Locking a file that has no ZModeler block, such as one of Upfit's own exports.
//!
//! What a block looks like is known exactly: all 24 blocks in the samples can be rebuilt byte for
//! byte from the fields used here. What ZModeler checks when it reads one is
//! not known; the choices that rest on a guess are the options of [`Params`].
//!
//! Room is made without touching anything a vehicle needs:
//!
//! * one vertex or index buffer of the first page moves to a new page at the end, and the block
//!   takes its place. In all samples the block is in the first page.
//! * the four words after the root need 0x130..0x140. If something is stored there, everything in
//!   front of the moved buffer moves up by 16 bytes.
//! * the new page also gets the page table, which grows by one entry.
use std::collections::hash_map::RandomState;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;

/// Drawn for this crate: a grey padlock, 119 x 150 pixels, in the JPEG flavour of the samples.
const THUMBNAIL: &[u8] = include_bytes!("../assets/thumbnail.jpg");
const WORDS: usize = 0x130;
const WORDS_LEN: usize = 0x10;
/// Where a third offset word of 8 bits ends. No sample shows whether it has more.
const MAX_BLOCK: usize = 1 << 24;
/// More pages than any sample or game file seen (40).
const MAX_PAGES: u32 = 128;

/// The word at root + 0x130.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootWord {
    /// As in 22 of 24 samples, among them every locked one.
    BoneCount,
    /// As in the two sample-car files, which look like the work of another ZModeler version.
    Zero,
}

/// The bytes that differ in every export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Noise {
    /// Upper half: milliseconds since the PC started. Lower half: no meaning found.
    pub clock: u32,
    pub head: u16,
    /// Upper halves of the three offset words, which read as floats are these numbers / 32.
    pub words: [i16; 3],
}

impl Noise {
    fn fresh() -> Self {
        let random = || RandomState::new().build_hasher().finish();
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        // a PC that has been on for 5 hours to 30 days
        let clock = 0x0100_0000 + (ms % 2_500_000_000) as u32;
        let r = random();
        let word = |shift: u32| ((r >> shift) % 129) as i16 - 64;
        Noise { clock: clock & 0xFFFF_0000 | (random() & 0xFFFF) as u32, head: random() as u16, words: [word(0), word(16), word(32)] }
    }
}

/// Choices of [`mark_foreign_with`].
#[derive(Clone, Debug)]
pub struct Params {
    pub root_word: RootWord,
    /// Zero the triangle and vertex counts, as the locked samples with geometry do.
    pub zero_counts: bool,
    /// End the file with the Adler-32 of its data, as every ZModeler export does.
    pub trailer: bool,
    /// A complete JPEG file.
    pub thumbnail: Vec<u8>,
    /// `None`: fresh random values.
    pub noise: Option<Noise>,
}

impl Default for Params {
    fn default() -> Self {
        Params { root_word: RootWord::BoneCount, zero_counts: true, trailer: true, thumbnail: THUMBNAIL.to_vec(), noise: None }
    }
}

impl Params {
    /// Test variants: 1 = default, 2 = root word 0, 3 = counts left alone, 4 = no Adler-32.
    pub fn variant(n: u32) -> Option<Params> {
        let d = Params::default();
        Some(match n {
            1 => d,
            2 => Params { root_word: RootWord::Zero, ..d },
            3 => Params { zero_counts: false, ..d },
            4 => Params { trailer: false, ..d },
            _ => return None,
        })
    }
}

/// Lock a `.yft` that has no ZModeler block: adds one with the lock flag set and zeroes the triangle
/// and vertex count of every geometry.
///
/// Refuses files that [`detect`] does not call `NotLocked`, files that have a block (use [`mark`]),
/// and files in which no room can be made. Whether ZModeler honours the lock and whether the game
/// loads the file has to be tested there.
pub fn mark_foreign(file: &[u8]) -> Result<Vec<u8>, String> {
    mark_foreign_with(file, &Params::default())
}

/// [`mark_foreign`] with other choices, for tests in ZModeler and the game.
pub fn mark_foreign_with(file: &[u8], params: &Params) -> Result<Vec<u8>, String> {
    let (old, graphics) = inflate(file)?;
    match detect_segments(&old, &graphics) {
        LockState::NotLocked => {}
        LockState::Locked { .. } => return Err("the file is locked already".into()),
        LockState::Unknown(why) => return Err(why),
    }
    if read_block(&old) != Block::Absent {
        return Err("the file has a ZModeler block already: use mark".into());
    }
    let noise = params.noise.unwrap_or_else(Noise::fresh);
    let block = seal(&params.thumbnail, noise)?;
    let flags = u32_at(file, 8).ok_or("no header")?;
    let old_mem = Mem { system: &old, graphics: &graphics };
    let geometries = count_geometries(&old_mem)?.geometries;
    let buffers = buffers(&old_mem, &geometries)?;
    let refs = references(&old, &buffers);

    // the page table: 16 bytes with the page counts at +8 and +9, then 8 bytes per page
    let table = offset(old_mem.ptr(ROOT, 8)?).ok_or("no page table")?;
    let pages = page_count(flags);
    if old.get(table + 8..table + 10) != Some(&[pages as u8, page_count(u32_at(file, 12).unwrap_or(0)) as u8]) || pages >= MAX_PAGES {
        return Err("the page table does not fit the header, or there are too many pages".into());
    }
    let table_len = (16 + 8 * (pages as usize + 1 + usize::from(old[table + 9]))).next_multiple_of(16);

    // make room for the words
    let taken = |a: usize, b: usize| refs.iter().any(|r| (a..b).contains(&r.1)) || buffers.range(a..b).next().is_some();
    let free = old.get(WORDS..WORDS + WORDS_LEN).is_some_and(|w| w.iter().all(|&x| x == 0)) && !taken(WORDS, WORDS + WORDS_LEN);
    let slide = if free { 0 } else { WORDS_LEN };
    let fits = |b: &(usize, usize)| b.1 >= slide + block.len();
    let moved = match pick(&buffers, first_page(flags), slide + block.len(), taken) {
        picked if free => picked.ok().filter(fits),
        picked => Some(picked?),
    };
    let in_gap = moved.as_ref().is_some_and(fits);
    let moved_len = moved.map_or(0, |m| m.1);
    let need = table_len + moved_len + if in_gap { 0 } else { block.len() };
    let (new_flags, page) = add_page(flags, need).ok_or("no page can be added behind the last one")?;

    let base = old.len();
    let remap = |at: usize| match moved {
        _ if at == table => base,
        Some((start, len)) if (start..start + len).contains(&at) => base + table_len + at - start,
        Some((start, _)) if (WORDS..start).contains(&at) => at + slide,
        _ => at,
    };
    let mut new = old.clone();
    new.resize(base + page, 0);
    for &(site, target) in &refs {
        new[site..site + 8].copy_from_slice(&(ROOT + remap(target) as u64).to_le_bytes());
    }
    new.copy_within(table..table + 16, base);
    new[base + 8] += 1;
    new[table..table + 16].fill(0);
    let mut block_at = base + table_len;
    if let Some((start, len)) = moved {
        new.copy_within(start..start + len, base + table_len);
        new.copy_within(WORDS..start, WORDS + slide);
        new[start + slide..start + len].fill(0);
        block_at = if in_gap { start + slide } else { base + table_len + len };
    }
    if block_at + block.len() > MAX_BLOCK {
        return Err("no room for the block in the first 16 MB".into());
    }
    new[block_at..block_at + block.len()].copy_from_slice(&block);

    // the words
    let bones = match params.root_word {
        RootWord::BoneCount => bone_count(&old_mem)?,
        RootWord::Zero => 0,
    };
    new[WORDS..WORDS + 4].copy_from_slice(&bones.to_le_bytes());
    for (i, part) in [block_at & 0xFF, block_at >> 8 & 0xFF, block_at >> 16].into_iter().enumerate() {
        let word = (f32::from(noise.words[i]) / 32.0).to_bits() & 0xFFFF_0000 | part as u32;
        new[WORDS + 4 + 4 * i..WORDS + 8 + 4 * i].copy_from_slice(&word.to_le_bytes());
    }

    // never hand out a file that lost something: follow the pointers again and compare
    let broken = || "the file cannot be locked: its structures overlap".to_string();
    let new_mem = Mem { system: &new, graphics: &graphics };
    let after = count_geometries(&new_mem)?.geometries;
    let geometry = |p: u64| offset(p).map_or(p, |at| ROOT + remap(at) as u64);
    if after != geometries.iter().map(|&p| geometry(p)).collect() {
        return Err(broken());
    }
    for &p in &geometries {
        for (a, b) in buffers_of(&old_mem, p)?.into_iter().zip(buffers_of(&new_mem, geometry(p))?) {
            let same = match (a, b) {
                (None, None) => true,
                (Some((a, n)), Some((b, m))) => n == m && b == remap(a) && old.get(a..a + n) == new.get(b..b + n),
                _ => false,
            };
            if !same {
                return Err(broken());
            }
        }
    }
    let mut graphics = graphics;
    if params.zero_counts {
        zero_counts(&mut new, &mut graphics, &after)?;
    }
    match detect_segments(&new, &graphics) {
        LockState::Locked { evidence } if evidence[0] == (Evidence::Flag { block_offset: block_at }) && (!params.zero_counts || after.is_empty() || evidence.len() == 2) => {}
        _ => return Err(broken()),
    }
    let mut header = file[..16].to_vec();
    header[8..12].copy_from_slice(&new_flags.to_le_bytes());
    pack(header, &new, &graphics, params.trailer)
}

/// The block for a thumbnail, with the lock flag set.
///
/// The plain payload is `u32 clock, 0, 1, JPEG`. It is scrambled by XORing the 4-byte key
/// `(clock >> 24, 0, head[2], head[3])` onto bytes i..i+4 for every i, so the first and last three
/// bytes get only a part of the key.
fn seal(thumbnail: &[u8], noise: Noise) -> Result<Vec<u8>, String> {
    if !thumbnail.starts_with(&[0xFF, 0xD8, 0xFF]) || !thumbnail.ends_with(&[0xFF, 0xD9]) || thumbnail.len() > 0x8000 {
        return Err("the thumbnail is not a JPEG file of at most 32 KB".into());
    }
    let [a, b] = noise.head.to_le_bytes();
    let tag = (noise.clock >> 24) as u8;
    let key = [tag, 0, a ^ 0xA0, b ^ 0x37];
    let mut payload = noise.clock.to_le_bytes().to_vec();
    payload.extend([0, 1]);
    payload.extend(thumbnail);
    let mut out = vec![a, b, key[2], key[3]];
    out.extend((payload.len() as u32 | u32::from(tag) << 24).to_le_bytes());
    for i in 0..payload.len() - 3 {
        for (x, k) in payload[i..i + 4].iter_mut().zip(key) {
            *x ^= k;
        }
    }
    out.extend(payload);
    Ok(out)
}

/// Offset of a system pointer.
fn offset(p: u64) -> Option<usize> {
    (p >> 28 == 5).then_some((p & 0x0FFF_FFFF) as usize)
}

fn page_count(flags: u32) -> u32 {
    CLASSES.iter().map(|&(at, width, _)| flags >> at & ((1 << width) - 1)).sum()
}

fn first_page(flags: u32) -> usize {
    let class = CLASSES.iter().find(|&&(at, width, _)| flags >> at & ((1 << width) - 1) != 0);
    class.map_or(0, |c| (0x200u64 << (flags & 0xF)) * c.2) as usize
}

/// The smallest page of at least `need` bytes that comes last (pages are stored large to small).
pub(crate) fn add_page(flags: u32, need: usize) -> Option<(u32, usize)> {
    for &(at, width, pages) in CLASSES.iter().rev() {
        let size = ((0x200u64 << (flags & 0xF)) * pages) as usize;
        let (n, max) = (flags >> at & ((1 << width) - 1), (1 << width) - 1);
        if size >= need && n < max {
            return Some((flags + (1 << at), size));
        }
        if n > 0 {
            return None;
        }
    }
    None
}

/// Vertex and index data of a geometry: offset and length in the system segment.
fn buffers_of(m: &Mem, geometry: u64) -> R<[Option<(usize, usize)>; 3]> {
    let (vb, ib) = (m.ptr(geometry, 0x18)?, m.ptr(geometry, 0x38)?);
    let vertices = usize::from(m.u16(vb, 8)?) as u64 * u64::from(m.u32(vb, 0x18)?);
    let indices = 2 * u64::from(m.u32(ib, 8)?);
    let find = |p: u64, len: u64| -> R<Option<(usize, usize)>> {
        let Some(at) = offset(p) else { return Ok(None) };
        let end = (at as u64).checked_add(len).filter(|&e| e <= m.system.len() as u64);
        end.map(|_| Some((at, len as usize))).ok_or_else(|| "a vertex or index buffer leads out of the file".into())
    };
    Ok([find(m.ptr(vb, 0x10)?, vertices)?, find(m.ptr(vb, 0x20)?, vertices)?, find(m.ptr(ib, 0x10)?, indices)?])
}

fn buffers(m: &Mem, geometries: &HashSet<u64>) -> R<BTreeMap<usize, usize>> {
    let mut out: BTreeMap<usize, usize> = BTreeMap::new();
    for &p in geometries {
        for (at, len) in buffers_of(m, p)?.into_iter().flatten().filter(|b| b.1 > 0) {
            let l = out.entry(at).or_default();
            *l = len.max(*l);
        }
    }
    let ends = out.iter().map(|(a, n)| a + n);
    if ends.zip(out.keys().skip(1)).any(|(end, &next)| end > next) {
        return Err("vertex or index buffers overlap".into());
    }
    Ok(out)
}

/// Every pointer into the system segment, as (where it is stored, where it leads). Pointers are
/// stored at multiples of 8. Vertex and index data is left out: it holds none.
fn references(system: &[u8], buffers: &BTreeMap<usize, usize>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    let ends = buffers.iter().map(|(&a, &n)| (a, a + n)).chain([(system.len(), system.len())]);
    for (start, end) in ends {
        for at in (from..(start + 1).saturating_sub(8)).step_by(8) {
            if let Some(to) = bytes(system, at).map(u64::from_le_bytes).and_then(offset).filter(|&to| to < system.len()) {
                out.push((at, to));
            }
        }
        from = end.next_multiple_of(8);
    }
    out
}

/// The buffer of the first page to move away: the smallest one of at least `want` bytes, else the
/// smallest one. Returns its offset and its length rounded up to 16.
fn pick(buffers: &BTreeMap<usize, usize>, page: usize, want: usize, taken: impl Fn(usize, usize) -> bool) -> R<(usize, usize)> {
    let whole = buffers.range(WORDS..page).map(|(&at, &len)| (at, len.next_multiple_of(16)));
    let movable = whole.filter(|&(at, len)| at % 16 == 0 && at + len <= page && !taken(at + 1, at + len));
    movable.min_by_key(|&(at, len)| (len < want, len, at)).ok_or_else(|| "no vertex or index buffer in the first page can make room".into())
}

fn bone_count(m: &Mem) -> R<u32> {
    let drawable = m.ptr(ROOT, 0x30)?;
    let skeleton = if drawable == 0 { 0 } else { m.ptr(drawable, 0x18)? };
    if skeleton == 0 {
        return Ok(0);
    }
    m.u16(skeleton, 0x5E).map(u32::from)
}
