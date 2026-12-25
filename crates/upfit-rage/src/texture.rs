//! Texture dictionaries (`.ytd`, also embedded in shader groups) and texture references.

use serde::Serialize;

use crate::common::FileBase;
use crate::error::{Error, Result};
use crate::reader::{Reader, View};

/// Legacy (gen8 PC) texture format codes: D3DFORMAT numbers or FourCC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TextureFormat(pub u32);

impl TextureFormat {
    pub const A8R8G8B8: TextureFormat = TextureFormat(21);
    pub const X8R8G8B8: TextureFormat = TextureFormat(22);
    pub const A1R5G5B5: TextureFormat = TextureFormat(25);
    pub const A8: TextureFormat = TextureFormat(28);
    pub const A8B8G8R8: TextureFormat = TextureFormat(32);
    pub const L8: TextureFormat = TextureFormat(50);
    pub const DXT1: TextureFormat = TextureFormat(u32::from_le_bytes(*b"DXT1"));
    pub const DXT3: TextureFormat = TextureFormat(u32::from_le_bytes(*b"DXT3"));
    pub const DXT5: TextureFormat = TextureFormat(u32::from_le_bytes(*b"DXT5"));
    pub const ATI1: TextureFormat = TextureFormat(u32::from_le_bytes(*b"ATI1"));
    pub const ATI2: TextureFormat = TextureFormat(u32::from_le_bytes(*b"ATI2"));
    pub const BC7: TextureFormat = TextureFormat(u32::from_le_bytes(*b"BC7 "));

    /// Human name, e.g. `D3DFMT_DXT5` (same spelling as the CodeWalker XML for diffing).
    pub fn name(self) -> String {
        match self.0 {
            21 => "D3DFMT_A8R8G8B8".into(),
            22 => "D3DFMT_X8R8G8B8".into(),
            25 => "D3DFMT_A1R5G5B5".into(),
            28 => "D3DFMT_A8".into(),
            32 => "D3DFMT_A8B8G8R8".into(),
            50 => "D3DFMT_L8".into(),
            v => {
                let b = v.to_le_bytes();
                if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
                    format!("D3DFMT_{}", String::from_utf8_lossy(&b).trim_end())
                } else {
                    format!("UNKNOWN_{v}")
                }
            }
        }
    }

    /// (block width/height in pixels, bytes per block). Uncompressed formats use 1x1 "blocks".
    pub fn block_info(self) -> Option<(u32, u32)> {
        Some(match self {
            TextureFormat::DXT1 | TextureFormat::ATI1 => (4, 8),
            TextureFormat::DXT3 | TextureFormat::DXT5 | TextureFormat::ATI2 | TextureFormat::BC7 => (4, 16),
            TextureFormat::A8R8G8B8 | TextureFormat::X8R8G8B8 | TextureFormat::A8B8G8R8 => (1, 4),
            TextureFormat::A1R5G5B5 => (1, 2),
            TextureFormat::A8 | TextureFormat::L8 => (1, 1),
            _ => return None,
        })
    }

    /// Byte size of one 2D mip level.
    pub fn level_size(self, w: u32, h: u32) -> Option<u64> {
        let (bw, bb) = self.block_info()?;
        let bx = w.max(1).div_ceil(bw) as u64;
        let by = h.max(1).div_ceil(bw) as u64;
        Some(bx * by * bb as u64)
    }

    /// Row pitch of level 0 (what the `stride` field stores).
    pub fn row_pitch(self, w: u32) -> Option<u32> {
        let (bw, bb) = self.block_info()?;
        Some(w.max(1).div_ceil(bw) * bb)
    }
}

/// The 80-byte `grcTexture` base. In drawables this is what a shader texture parameter points at
/// (a by-name reference into an external `.ytd`); in dictionaries it is the head of [`Texture`].
#[derive(Clone, Debug, Serialize)]
pub struct TextureBase {
    pub addr: u64,
    pub name: Option<String>,
    pub name_ptr: u64,
    pub vft: u32,
    /// `usage_data & 0x1F` is the usage (DIFFUSE=..); the rest are usage flags.
    pub usage_data: u32,
    pub extra_flags: u32,
    /// The complete 80 bytes as stored (pointers included) for byte-exact writing.
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub const TEXTURE_BASE_SIZE: usize = 80;
pub const TEXTURE_SIZE: usize = 144;

impl TextureBase {
    fn from_view(r: &Reader, v: View) -> Result<Self> {
        let name_ptr = v.u64(0x28);
        Ok(TextureBase {
            addr: v.addr,
            name: r.cstring(name_ptr, "texture name")?,
            name_ptr,
            vft: v.u32(0),
            usage_data: v.u32(0x40),
            extra_flags: v.u32(0x48),
            raw: v.b[..TEXTURE_BASE_SIZE].to_vec(),
        })
    }
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, TEXTURE_BASE_SIZE, "TextureBase")?;
        Self::from_view(r, v)
    }
    pub fn usage(&self) -> u32 {
        self.usage_data & 0x1F
    }
}

/// Side length of mip level `l` (levels come from the file and may be 32 or more).
pub(crate) fn mip(side: u32, l: u32) -> u32 {
    side.checked_shr(l).unwrap_or(0).max(1)
}

/// A full texture (`grcTextureDX11`, 144 bytes) with its pixel data from the graphics segment.
#[derive(Clone, Debug, Serialize)]
pub struct Texture {
    pub base: TextureBase,
    pub width: u16,
    pub height: u16,
    pub depth: u16,
    pub stride: u16,
    pub format: TextureFormat,
    pub format_name: String,
    pub levels: u8,
    pub data_ptr: u64,
    /// Mip chain, level 0 first, tightly packed.
    #[serde(serialize_with = "crate::reader::ser_len")]
    pub data: Vec<u8>,
    /// Bytes 0x50..0x90 as stored (for the writer).
    #[serde(skip)]
    pub raw_ext: Vec<u8>,
}

impl Texture {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, TEXTURE_SIZE, "Texture")?;
        let base = TextureBase::from_view(r, v)?;
        let width = v.u16(0x50);
        let height = v.u16(0x52);
        let depth = v.u16(0x54);
        let stride = v.u16(0x56);
        let format = TextureFormat(v.u32(0x58));
        let levels = v.u8(0x5D);
        let data_ptr = v.u64(0x70);
        let mut len = Self::data_len(format, width as u32, height as u32, depth.max(1) as u32, levels as u32)
            .ok_or_else(|| Error::Unsupported(format!("texture format {}", format.name())))?;
        // A few textures (e.g. `script_rt_*` render-target placeholders) are flagged DXT1 but
        // store 32-bit pixels: their `stride` (bytes per pixel row) disagrees with the format.
        // The stored size then follows the stride: stride*height for level 0, /4 per level.
        let fmt_level0 = format.level_size(width as u32, height as u32).unwrap_or(0);
        let stride_level0 = stride as u64 * height as u64;
        if stride_level0 > fmt_level0 {
            len = (0..levels as u32).map(|l| stride_level0.checked_shr(2 * l).unwrap_or(0)).sum::<u64>() * depth.max(1) as u64;
        }
        let data = if data_ptr == 0 { Vec::new() } else { r.bytes(data_ptr, len as usize, "texture data")? };
        Ok(Texture {
            base,
            width,
            height,
            depth,
            stride,
            format,
            format_name: format.name(),
            levels,
            data_ptr,
            data,
            raw_ext: v.b[0x50..TEXTURE_SIZE].to_vec(),
        })
    }

    /// Size of the whole mip chain.
    pub fn data_len(format: TextureFormat, w: u32, h: u32, depth: u32, levels: u32) -> Option<u64> {
        let mut total = 0;
        for l in 0..levels {
            total += format.level_size(mip(w, l), mip(h, l))? * depth as u64;
        }
        Some(total)
    }

    pub fn name(&self) -> &str {
        self.base.name.as_deref().unwrap_or("")
    }

    /// Encode as a `.dds` file (legacy header; DX10 extension header for BC7).
    pub fn to_dds(&self) -> Vec<u8> {
        dds_bytes(self.format, self.width as u32, self.height as u32, self.levels as u32, &self.data)
    }
}

fn dds_bytes(format: TextureFormat, w: u32, h: u32, mips: u32, data: &[u8]) -> Vec<u8> {
    const DDSD_CAPS: u32 = 0x1;
    const DDSD_HEIGHT: u32 = 0x2;
    const DDSD_WIDTH: u32 = 0x4;
    const DDSD_PITCH: u32 = 0x8;
    const DDSD_PIXELFORMAT: u32 = 0x1000;
    const DDSD_MIPMAPCOUNT: u32 = 0x20000;
    const DDSD_LINEARSIZE: u32 = 0x80000;
    const DDPF_ALPHAPIXELS: u32 = 0x1;
    const DDPF_ALPHA: u32 = 0x2;
    const DDPF_FOURCC: u32 = 0x4;
    const DDPF_RGB: u32 = 0x40;
    const DDPF_LUMINANCE: u32 = 0x20000;

    let compressed = format.block_info().map(|(bw, _)| bw == 4).unwrap_or(false);
    let mut flags = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT;
    let pitch_or_linear = if compressed {
        flags |= DDSD_LINEARSIZE;
        format.level_size(w, h).unwrap_or(0) as u32
    } else {
        flags |= DDSD_PITCH;
        format.row_pitch(w).unwrap_or(0)
    };
    if mips > 1 {
        flags |= DDSD_MIPMAPCOUNT;
    }
    // pixel format: flags, fourcc, bitcount, r, g, b, a masks
    let (pf_flags, fourcc, bits, r, g, b, a, dx10): (u32, u32, u32, u32, u32, u32, u32, Option<u32>) = match format {
        TextureFormat::BC7 => (DDPF_FOURCC, u32::from_le_bytes(*b"DX10"), 0, 0, 0, 0, 0, Some(98)),
        TextureFormat::A8R8G8B8 => (DDPF_RGB | DDPF_ALPHAPIXELS, 0, 32, 0xFF0000, 0xFF00, 0xFF, 0xFF00_0000, None),
        TextureFormat::X8R8G8B8 => (DDPF_RGB, 0, 32, 0xFF0000, 0xFF00, 0xFF, 0, None),
        TextureFormat::A8B8G8R8 => (DDPF_RGB | DDPF_ALPHAPIXELS, 0, 32, 0xFF, 0xFF00, 0xFF0000, 0xFF00_0000, None),
        TextureFormat::A1R5G5B5 => (DDPF_RGB | DDPF_ALPHAPIXELS, 0, 16, 0x7C00, 0x3E0, 0x1F, 0x8000, None),
        TextureFormat::A8 => (DDPF_ALPHA, 0, 8, 0, 0, 0, 0xFF, None),
        TextureFormat::L8 => (DDPF_LUMINANCE, 0, 8, 0xFF, 0, 0, 0, None),
        f => (DDPF_FOURCC, f.0, 0, 0, 0, 0, 0, None),
    };
    let mut o = Vec::with_capacity(148 + data.len());
    let mut p = |v: u32| o.extend_from_slice(&v.to_le_bytes());
    p(u32::from_le_bytes(*b"DDS "));
    p(124);
    p(flags);
    p(h);
    p(w);
    p(pitch_or_linear);
    p(0); // depth
    p(mips.max(1));
    for _ in 0..11 {
        p(0);
    }
    p(32);
    p(pf_flags);
    p(fourcc);
    p(bits);
    p(r);
    p(g);
    p(b);
    p(a);
    let caps = 0x1000 | if mips > 1 { 0x0040_0008 } else { 0 };
    p(caps);
    p(0);
    p(0);
    p(0);
    p(0);
    if let Some(dxgi) = dx10 {
        p(dxgi);
        p(3); // D3D10_RESOURCE_DIMENSION_TEXTURE2D
        p(0);
        p(1);
        p(0);
    }
    o.extend_from_slice(data);
    o
}

/// `rage::pgDictionary<grcTexture>` (64 bytes).
#[derive(Clone, Debug, Serialize)]
pub struct TextureDictionary {
    pub addr: u64,
    pub file: FileBase,
    pub unknown_10: [u32; 4],
    /// Sorted JOAAT hashes of lowercase names; parallel to `textures`.
    pub hashes: Vec<u32>,
    pub hashes_ptr: u64,
    pub hashes_capacity: u16,
    pub textures_ptr: u64,
    pub textures_capacity: u16,
    pub textures: Vec<Texture>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub const TEXTURE_DICTIONARY_SIZE: usize = 64;

impl TextureDictionary {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        let v = r.view(ptr, TEXTURE_DICTIONARY_SIZE, "TextureDictionary")?;
        let hashes_ptr = v.u64(0x20);
        let hcount = v.u16(0x28) as usize;
        let textures_ptr = v.u64(0x30);
        let tcount = v.u16(0x38) as usize;
        let tcap = v.u16(0x3A);
        let hashes = r.u32s(hashes_ptr, hcount, "txd hashes")?;
        let ptrs = r.u64s(textures_ptr, (tcap as usize).max(tcount), "txd texture pointers")?;
        let mut textures = Vec::with_capacity(tcount.min(ptrs.len()));
        for p in ptrs.iter().take(tcount) {
            textures.push(Texture::read(r, *p)?);
        }
        Ok(TextureDictionary {
            addr: ptr,
            file: FileBase::read(r, &v)?,
            unknown_10: [v.u32(0x10), v.u32(0x14), v.u32(0x18), v.u32(0x1C)],
            hashes,
            hashes_ptr,
            hashes_capacity: v.u16(0x2A),
            textures_ptr,
            textures_capacity: tcap,
            textures,
            raw: v.b.to_vec(),
        })
    }
}
