//! DDS -> GPU-ready texture data.
//!
//! * Header parsing: `ddsfile` (MIT). CPU block decoding fallback: `bcdec_rs` (MIT).
//! * BC1/BC2/BC3/BC7 (and BC4/BC5) are uploaded natively when the device has
//!   `TEXTURE_COMPRESSION_BC` and mip 0 is block aligned; otherwise every mip is decoded to RGBA8.
//! * A8R8G8B8 / X8R8G8B8 / B8G8R8A8 are uploaded as `Bgra8UnormSrgb` (X8: alpha forced to 255),
//!   R8G8B8A8 as `Rgba8UnormSrgb`.
//! * Colour formats use the `*Srgb` variants so sampling returns linear values (diffuse maps are
//!   authored in sRGB). BC4/BC5 stay UNORM.
//! * Single-level textures get a CPU-generated mip chain (box filter in linear space).
//!
//! Runs on the loader thread; the result is a list of mip byte blobs ready for `write_texture`.

use anyhow::{anyhow, bail, Result};
use ddsfile::{D3DFormat, Dds, DxgiFormat};
use eframe::wgpu::TextureFormat as F;

#[derive(Clone, Debug)]
pub struct Prepared {
    pub format: F,
    pub width: u32,
    pub height: u32,
    /// Mip levels, tightly packed (block rows for BC formats).
    pub mips: Vec<Vec<u8>>,
    /// How the data got here (for the UI / report): "BC3 native", "BC1 -> RGBA8 (CPU)", ...
    pub path: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Src {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Bc7,
    Bgra8 { force_alpha: bool },
    Rgba8,
}

impl Src {
    fn block_bytes(self) -> Option<usize> {
        match self {
            Src::Bc1 | Src::Bc4 => Some(8),
            Src::Bc2 | Src::Bc3 | Src::Bc5 | Src::Bc7 => Some(16),
            _ => None,
        }
    }
    fn native(self) -> F {
        match self {
            Src::Bc1 => F::Bc1RgbaUnormSrgb,
            Src::Bc2 => F::Bc2RgbaUnormSrgb,
            Src::Bc3 => F::Bc3RgbaUnormSrgb,
            Src::Bc4 => F::Bc4RUnorm,
            Src::Bc5 => F::Bc5RgUnorm,
            Src::Bc7 => F::Bc7RgbaUnormSrgb,
            Src::Bgra8 { .. } => F::Bgra8UnormSrgb,
            Src::Rgba8 => F::Rgba8UnormSrgb,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Src::Bc1 => "BC1",
            Src::Bc2 => "BC2",
            Src::Bc3 => "BC3",
            Src::Bc4 => "BC4",
            Src::Bc5 => "BC5",
            Src::Bc7 => "BC7",
            Src::Bgra8 { force_alpha: false } => "BGRA8",
            Src::Bgra8 { force_alpha: true } => "BGRX8",
            Src::Rgba8 => "RGBA8",
        }
    }
    /// Byte size of one mip level.
    fn level_size(self, w: u32, h: u32) -> usize {
        match self.block_bytes() {
            Some(b) => (w.div_ceil(4) as usize) * (h.div_ceil(4) as usize) * b,
            None => (w as usize) * (h as usize) * 4,
        }
    }
}

fn classify(dds: &Dds) -> Option<Src> {
    if let Some(f) = dds.get_dxgi_format() {
        return Some(match f {
            DxgiFormat::BC1_UNorm | DxgiFormat::BC1_UNorm_sRGB | DxgiFormat::BC1_Typeless => Src::Bc1,
            DxgiFormat::BC2_UNorm | DxgiFormat::BC2_UNorm_sRGB | DxgiFormat::BC2_Typeless => Src::Bc2,
            DxgiFormat::BC3_UNorm | DxgiFormat::BC3_UNorm_sRGB | DxgiFormat::BC3_Typeless => Src::Bc3,
            DxgiFormat::BC4_UNorm | DxgiFormat::BC4_Typeless => Src::Bc4,
            DxgiFormat::BC5_UNorm | DxgiFormat::BC5_Typeless => Src::Bc5,
            DxgiFormat::BC7_UNorm | DxgiFormat::BC7_UNorm_sRGB | DxgiFormat::BC7_Typeless => Src::Bc7,
            DxgiFormat::R8G8B8A8_UNorm | DxgiFormat::R8G8B8A8_UNorm_sRGB | DxgiFormat::R8G8B8A8_Typeless => Src::Rgba8,
            DxgiFormat::B8G8R8A8_UNorm | DxgiFormat::B8G8R8A8_UNorm_sRGB | DxgiFormat::B8G8R8A8_Typeless => {
                Src::Bgra8 { force_alpha: false }
            }
            DxgiFormat::B8G8R8X8_UNorm | DxgiFormat::B8G8R8X8_UNorm_sRGB => Src::Bgra8 { force_alpha: true },
            _ => return None,
        });
    }
    Some(match dds.get_d3d_format()? {
        D3DFormat::DXT1 => Src::Bc1,
        D3DFormat::DXT2 | D3DFormat::DXT3 => Src::Bc2,
        D3DFormat::DXT4 | D3DFormat::DXT5 => Src::Bc3,
        D3DFormat::A8R8G8B8 => Src::Bgra8 { force_alpha: false },
        D3DFormat::X8R8G8B8 => Src::Bgra8 { force_alpha: true },
        D3DFormat::A8B8G8R8 => Src::Rgba8,
        _ => return None,
    })
}

/// Decode one compressed level to tightly packed RGBA8.
fn decode_level(src: Src, data: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let bw = w.div_ceil(4);
    let bh = h.div_ceil(4);
    let bb = src.block_bytes().unwrap();
    // decode into a block-padded buffer, then crop
    let pw = bw * 4;
    let ph = bh * 4;
    let mut out = vec![0u8; pw * ph * 4];
    let pitch = pw * 4;
    let mut tmp_r = [0u8; 16];
    let mut tmp_rg = [0u8; 32];
    for by in 0..bh {
        for bx in 0..bw {
            let k = (by * bw + bx) * bb;
            let Some(blk) = data.get(k..k + bb) else { continue };
            let o = by * 4 * pitch + bx * 16;
            match src {
                Src::Bc1 => bcdec_rs::bc1(blk, &mut out[o..], pitch),
                Src::Bc2 => bcdec_rs::bc2(blk, &mut out[o..], pitch),
                Src::Bc3 => bcdec_rs::bc3(blk, &mut out[o..], pitch),
                Src::Bc7 => bcdec_rs::bc7(blk, &mut out[o..], pitch),
                Src::Bc4 => {
                    bcdec_rs::bc4(blk, &mut tmp_r, 4, false);
                    for y in 0..4 {
                        for x in 0..4 {
                            let v = tmp_r[y * 4 + x];
                            out[o + y * pitch + x * 4..][..4].copy_from_slice(&[v, v, v, 255]);
                        }
                    }
                }
                Src::Bc5 => {
                    bcdec_rs::bc5(blk, &mut tmp_rg, 8, false);
                    for y in 0..4 {
                        for x in 0..4 {
                            let r = tmp_rg[y * 8 + x * 2];
                            let g = tmp_rg[y * 8 + x * 2 + 1];
                            out[o + y * pitch + x * 4..][..4].copy_from_slice(&[r, g, 0, 255]);
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    if pw == w && ph == h {
        return out;
    }
    let mut crop = vec![0u8; w * h * 4];
    for y in 0..h {
        crop[y * w * 4..(y + 1) * w * 4].copy_from_slice(&out[y * pitch..y * pitch + w * 4]);
    }
    crop
}

fn s2l_table() -> [f32; 256] {
    let mut t = [0.0; 256];
    for (i, v) in t.iter_mut().enumerate() {
        let c = i as f32 / 255.0;
        *v = if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    }
    t
}

fn l2s(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

/// Box-filtered mip chain for an 8-bit 4-channel image (`srgb`: colour channels are sRGB-encoded;
/// alpha is always linear). Works for RGBA and BGRA alike (channels 0..2 treated equally).
pub fn build_mips(level0: Vec<u8>, w: u32, h: u32, srgb: bool) -> Vec<Vec<u8>> {
    let lut = s2l_table();
    let mut mips = vec![level0];
    let (mut w, mut h) = (w as usize, h as usize);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = mips.last().unwrap();
        let mut dst = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0f32; 4];
                let mut n = 0.0;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        let p = &src[(sy * w + sx) * 4..][..4];
                        for c in 0..3 {
                            acc[c] += if srgb { lut[p[c] as usize] } else { p[c] as f32 / 255.0 };
                        }
                        acc[3] += p[3] as f32 / 255.0;
                        n += 1.0;
                    }
                }
                let d = &mut dst[(y * nw + x) * 4..][..4];
                for c in 0..3 {
                    let v = acc[c] / n;
                    d[c] = if srgb { l2s(v) } else { (v * 255.0 + 0.5) as u8 };
                }
                d[3] = (acc[3] / n * 255.0 + 0.5) as u8;
            }
        }
        mips.push(dst);
        w = nw;
        h = nh;
    }
    mips
}

/// Parse a complete .dds file and produce GPU-ready mips.
pub fn prepare(bytes: &[u8], bc_supported: bool) -> Result<Prepared> {
    let dds = Dds::read(bytes).map_err(|e| anyhow!("dds header: {e}"))?;
    let src = classify(&dds).ok_or_else(|| anyhow!("unsupported DDS pixel format"))?;
    let (w, h) = (dds.get_width(), dds.get_height());
    if w == 0 || h == 0 {
        bail!("empty texture");
    }
    let levels = dds.get_num_mipmap_levels().max(1);
    let data = dds.get_data(0).map_err(|e| anyhow!("dds data: {e}"))?;
    // slice the mip chain (stop at the first truncated level)
    let mut raw: Vec<&[u8]> = vec![];
    let mut off = 0;
    let (mut lw, mut lh) = (w, h);
    for _ in 0..levels {
        let n = src.level_size(lw, lh);
        let Some(s) = data.get(off..off + n) else { break };
        raw.push(s);
        off += n;
        if lw == 1 && lh == 1 {
            break;
        }
        lw = (lw / 2).max(1);
        lh = (lh / 2).max(1);
    }
    if raw.is_empty() {
        bail!("dds data shorter than mip 0");
    }
    let full_chain = raw.len() > 1 || (w <= 4 && h <= 4);
    let aligned = w % 4 == 0 && h % 4 == 0;
    match src.block_bytes() {
        Some(_) if bc_supported && aligned && full_chain => Ok(Prepared {
            format: src.native(),
            width: w,
            height: h,
            mips: raw.iter().map(|s| s.to_vec()).collect(),
            path: format!("{} native", src.name()),
        }),
        Some(_) => {
            // CPU decode (no BC support, unaligned, or single level that needs mips)
            let srgb = !matches!(src, Src::Bc4 | Src::Bc5);
            let format = if srgb { F::Rgba8UnormSrgb } else { F::Rgba8Unorm };
            let mips = if full_chain {
                let (mut lw, mut lh) = (w, h);
                raw.iter()
                    .map(|s| {
                        let m = decode_level(src, s, lw, lh);
                        lw = (lw / 2).max(1);
                        lh = (lh / 2).max(1);
                        m
                    })
                    .collect()
            } else {
                build_mips(decode_level(src, raw[0], w, h), w, h, srgb)
            };
            Ok(Prepared {
                format,
                width: w,
                height: h,
                mips,
                path: format!("{} -> RGBA8 (CPU{})", src.name(), if full_chain { "" } else { ", mips generated" }),
            })
        }
        None => {
            let mut mips: Vec<Vec<u8>> = raw.iter().map(|s| s.to_vec()).collect();
            if let Src::Bgra8 { force_alpha: true } = src {
                for m in &mut mips {
                    for px in m.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
            }
            let generated = !full_chain;
            if generated {
                mips = build_mips(mips.remove(0), w, h, true);
            }
            Ok(Prepared {
                format: src.native(),
                width: w,
                height: h,
                mips,
                path: format!("{} native{}", src.name(), if generated { ", mips generated" } else { "" }),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dds_header(w: u32, h: u32, mips: u32, fourcc: &[u8; 4]) -> Vec<u8> {
        let mut o = b"DDS ".to_vec();
        let put = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_le_bytes());
        put(&mut o, 124);
        for v in [0x1 | 0x2 | 0x4 | 0x1000 | 0x20000 | 0x80000, h, w, 0, 0, mips] {
            put(&mut o, v);
        }
        o.extend_from_slice(&[0u8; 44]);
        put(&mut o, 32);
        put(&mut o, 0x4);
        o.extend_from_slice(fourcc);
        for _ in 0..5 {
            put(&mut o, 0);
        }
        for v in [0x1000 | 0x400008, 0, 0, 0, 0] {
            put(&mut o, v);
        }
        o
    }

    #[test]
    fn bc1_native_and_cpu() {
        // 8x8 DXT1, 4 mips (8,4,2,1): 4 blocks + 1 + 1 + 1 = 7 blocks of 8 bytes; solid red
        let mut d = dds_header(8, 8, 4, b"DXT1");
        let blk = [0x00u8, 0xF8, 0x00, 0xF8, 0, 0, 0, 0]; // c0 = c1 = pure red (565)
        for _ in 0..7 {
            d.extend_from_slice(&blk);
        }
        let n = prepare(&d, true).unwrap();
        assert_eq!(n.format, F::Bc1RgbaUnormSrgb);
        assert_eq!(n.mips.len(), 4);
        assert_eq!(n.mips[0].len(), 32);
        let c = prepare(&d, false).unwrap();
        assert_eq!(c.format, F::Rgba8UnormSrgb);
        assert_eq!(c.mips.len(), 4);
        assert_eq!(c.mips[0].len(), 8 * 8 * 4);
        assert_eq!(&c.mips[0][..4], &[255, 0, 0, 255]);
        assert_eq!(c.mips[3].len(), 4);
    }

    #[test]
    fn mip_chain_generation() {
        let m = build_mips(vec![255; 16 * 8 * 4], 16, 8, true);
        assert_eq!(m.len(), 5); // 16x8, 8x4, 4x2, 2x1, 1x1
        assert_eq!(m.last().unwrap(), &vec![255, 255, 255, 255]);
    }
}
