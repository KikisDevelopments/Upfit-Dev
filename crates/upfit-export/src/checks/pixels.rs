//! Cheap look at a texture's colours for the checks: a grid of 4x4 blocks of the top
//! level, never the whole picture. The checks run after every edit.

use upfit_scene::Texture;

/// Lowest, mean and highest value of red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stats {
    pub min: [u8; 3],
    pub mean: [f32; 3],
    pub max: [u8; 3],
}

const GRID: usize = 32;

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}

/// None = no pixels here, or a format this does not read (BC7, 16 bits a colour ...).
pub(crate) fn channel_stats(t: &Texture) -> Option<Stats> {
    let b = t.dds.as_deref().filter(|b| b.starts_with(b"DDS "))?;
    let (h, w) = (u32_at(b, 12)? as usize, u32_at(b, 16)? as usize);
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let four = b.get(84..88)?;
    let compressed = u32_at(b, 80)? & 0x4 != 0;
    let bc = match four {
        _ if !compressed => None,
        b"DXT1" => Some(texpresso::Format::Bc1),
        b"DXT3" => Some(texpresso::Format::Bc2),
        b"DXT5" => Some(texpresso::Format::Bc3),
        _ => return None,
    };
    let mut px: Vec<[u8; 3]> = vec![];
    if let Some(f) = bc {
        let (bw, bh, size) = (w.div_ceil(4), h.div_ceil(4), f.block_size());
        for y in 0..GRID.min(bh) {
            for x in 0..GRID.min(bw) {
                let k = (y * bh / GRID.min(bh)) * bw + x * bw / GRID.min(bw);
                let src = b.get(128 + k * size..128 + (k + 1) * size)?;
                let mut out = [0u8; 64];
                f.decompress(src, 4, 4, &mut out);
                px.extend(out.chunks_exact(4).map(|p| [p[0], p[1], p[2]]));
            }
        }
    } else {
        if u32_at(b, 88)? != 32 {
            return None;
        }
        let shift = [92, 96, 100].map(|o| u32_at(b, o).filter(|m| *m != 0 && m.count_ones() == 8).map(|m| m.trailing_zeros()));
        let [Some(r), Some(g), Some(bl)] = shift else { return None };
        let n = GRID * 4;
        for y in 0..n.min(h) {
            for x in 0..n.min(w) {
                let k = (y * h / n.min(h)) * w + x * w / n.min(w);
                let v = u32_at(b, 128 + k * 4)?;
                px.push([(v >> r) as u8, (v >> g) as u8, (v >> bl) as u8]);
            }
        }
    }
    let mut s = Stats { min: [255; 3], mean: [0.0; 3], max: [0; 3] };
    for p in &px {
        for c in 0..3 {
            s.min[c] = s.min[c].min(p[c]);
            s.max[c] = s.max[c].max(p[c]);
            s.mean[c] += p[c] as f32 / px.len() as f32;
        }
    }
    Some(s)
}
