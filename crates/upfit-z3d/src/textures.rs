//! Embedded textures (services::CTexturesService) and DDS export
//! (port of z3d.py decode_textures / dds_bytes).
//!
//! u32 npaths, npaths*str, u32 ntex, ntex * { u32 id, str name, str source,
//! str dictionary, u32 max_mip, (max_mip+1) * { u32 format, u32 w, u32 h,
//! u32 pitch, u32 size, size bytes } }.
//! format: FourCC ('DXT1'/'DXT5') or a number: D3DFORMAT for v0x30104 data,
//! DXGI_FORMAT for v>=0x30300 (ZMod 3.3).

use crate::prim::{put_u32, rstr, u32_at, u32s, R};
use crate::Z3dError;

pub fn d3d_format_name(code: u32) -> Option<&'static str> {
    Some(match code {
        21 => "A8R8G8B8",
        22 => "X8R8G8B8",
        28 => "A8",
        36 => "A16B16G16R16",
        50 => "L8",
        _ => return None,
    })
}

const DXGI: [(u32, &str); 8] = [
    (28, "R8G8B8A8_UNORM"),
    (71, "BC1_UNORM"),
    (74, "BC2_UNORM"),
    (77, "BC3_UNORM"),
    (98, "BC7_UNORM"),
    (87, "B8G8R8A8_UNORM"),
    (83, "BC5_UNORM"),
    (80, "BC4_UNORM"),
];

pub fn dxgi_format_name(code: u32) -> Option<&'static str> {
    DXGI.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

pub fn dxgi_format_code(name: &str) -> Option<u32> {
    DXGI.iter().find(|(_, n)| *n == name).map(|(c, _)| *c)
}

#[derive(Debug, Clone, PartialEq)]
pub struct MipLevel {
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub size: u32,
    /// Offset of the pixel data inside the CTexturesService body.
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextureRec {
    pub id: u32,
    pub name: String,
    pub source_path: String,
    pub dictionary: String,
    /// Offset of the record inside the CTexturesService body.
    pub offset: usize,
    pub levels: Vec<MipLevel>,
}

impl TextureRec {
    pub fn mip_levels(&self) -> usize {
        self.levels.len()
    }
    pub fn level_data<'a>(&self, body: &'a [u8], i: usize) -> &'a [u8] {
        let l = &self.levels[i];
        &body[l.offset..l.offset + l.size as usize]
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TexturesRec {
    /// Object id of the CTexturesService the data came from.
    pub service: Option<u32>,
    pub search_paths: Vec<String>,
    pub textures: Vec<TextureRec>,
}

fn is_fourcc(f: &[u8; 4]) -> bool {
    f[..3].iter().all(|c| c.is_ascii_alphanumeric()) && f.iter().all(|c| c.is_ascii()) && f[0] >= 0x41
}

pub fn decode_textures(b: &[u8], version: Option<u32>) -> R<TexturesRec> {
    let mut o = 4;
    let mut search_paths = Vec::new();
    for _ in 0..u32_at(b, 0)? {
        let (s, o2) = rstr(b, o)?;
        search_paths.push(s);
        o = o2;
    }
    let n = u32_at(b, o)?;
    o += 4;
    let mut textures = Vec::new();
    for _ in 0..n {
        let start = o;
        let id = u32_at(b, o)?;
        o += 4;
        let (name, o1) = rstr(b, o)?;
        let (source_path, o2) = rstr(b, o1)?;
        let (dictionary, o3) = rstr(b, o2)?;
        o = o3;
        let maxmip = u32_at(b, o)?;
        o += 4;
        let mut levels = Vec::new();
        for _ in 0..=maxmip as u64 {
            let fmt: [u8; 4] = crate::prim::slice(b, o, 4)?.try_into().unwrap();
            let [width, height, pitch, size] = u32s::<4>(b, o + 4)?;
            let format = if is_fourcc(&fmt) {
                fmt.iter().map(|&c| c as char).collect()
            } else {
                let code = u32::from_le_bytes(fmt);
                if version.is_some_and(|v| v >= 0x30300) {
                    format!("DXGI:{}", dxgi_format_name(code).map(str::to_string).unwrap_or(code.to_string()))
                } else {
                    format!("D3D:{}", d3d_format_name(code).map(str::to_string).unwrap_or(code.to_string()))
                }
            };
            crate::prim::slice(b, o + 20, size as usize)?;
            levels.push(MipLevel { format, width, height, pitch, size, offset: o + 20 });
            o += 20 + size as usize;
        }
        textures.push(TextureRec { id, name, source_path, dictionary, offset: start, levels });
    }
    if o != b.len() {
        return Err(Z3dError::Format("textures service not fully consumed".into()));
    }
    Ok(TexturesRec { service: None, search_paths, textures })
}

fn pixel_format(out: &mut Vec<u8>, flags: u32, fourcc: &[u8; 4], rgb: [u32; 5]) {
    put_u32(out, 32);
    put_u32(out, flags);
    out.extend_from_slice(fourcc);
    for v in rgb {
        put_u32(out, v);
    }
}

/// Complete .dds file for a texture (None for formats without a mapping:
/// D3D A8/L8, unknown DXGI codes).
pub fn dds_bytes(t: &TextureRec, body: &[u8]) -> Option<Vec<u8>> {
    let lv = &t.levels;
    let l0 = lv.first()?;
    let (w, h) = (l0.width, l0.height);
    let fmt = l0.format.as_str();
    let mut flags: u32 = 0x1 | 0x2 | 0x4 | 0x1000 | 0x20000;
    let caps: u32 = 0x1000 | if lv.len() > 1 { 0x400008 } else { 0 };
    let mut pf = Vec::with_capacity(32);
    let mut dx10: Option<u32> = None;
    
    let pl = match fmt {
        "DXT1" | "DXT3" | "DXT5" => {
            pixel_format(&mut pf, 0x4, fmt.as_bytes().try_into().ok()?, [0; 5]);
            flags |= 0x80000;
            l0.size
        }
        "D3D:A8R8G8B8" | "D3D:X8R8G8B8" => {
            let amask = if fmt == "D3D:A8R8G8B8" { 0xFF00_0000 } else { 0 };
            pixel_format(
                &mut pf,
                0x40 | if amask != 0 { 0x1 } else { 0 },
                b"\0\0\0\0",
                [32, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, amask],
            );
            flags |= 0x8;
            l0.pitch
        }
        "D3D:A16B16G16R16" => {
            // D3DFMT_A16B16G16R16 (36) as a numeric FourCC, the legacy DDS convention; ZModeler
            // stores PNG-sourced 16-bit images this way (the reference car's 4096x4096 car_sign_1 livery)
            pixel_format(&mut pf, 0x4, &36u32.to_le_bytes(), [0; 5]);
            flags |= 0x8;
            l0.pitch
        }
        f if f.starts_with("DXGI:") => {
            dx10 = Some(dxgi_format_code(&f[5..])?);
            pixel_format(&mut pf, 0x4, b"DX10", [0; 5]);
            flags |= 0x80000;
            l0.size
        }
        _ => return None,
    };
    let total: usize = lv.iter().map(|l| l.size as usize).sum();
    let mut out = Vec::with_capacity(128 + 20 + total);
    out.extend_from_slice(b"DDS ");
    put_u32(&mut out, 124);
    for v in [flags, h, w, pl, 0, lv.len() as u32] {
        put_u32(&mut out, v);
    }
    out.extend_from_slice(&[0u8; 44]);
    out.extend_from_slice(&pf);
    for v in [caps, 0, 0, 0, 0] {
        put_u32(&mut out, v);
    }
    if let Some(code) = dx10 {
        for v in [code, 3, 0, 1, 0] {
            put_u32(&mut out, v);
        }
    }
    for i in 0..lv.len() {
        out.extend_from_slice(t.level_data(body, i));
    }
    Some(out)
}
