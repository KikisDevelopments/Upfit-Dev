//! Image helpers: an RGBA8 image type, PNG / DDS writers, and a reader for PNG / JPEG / DDS
//! (uncompressed 32-bit, BC1 / BC2 / BC3 / BC4 / BC5 through `texpresso`, top mip only). Used
//! by bakes and by background reference images.

use serde::{Deserialize, Serialize};

/// Straight (not premultiplied) RGBA8, row-major, top row first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> RgbaImage {
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..width as usize * height as usize {
            pixels.extend_from_slice(&fill);
        }
        RgbaImage { width, height, pixels }
    }
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }
    pub fn set(&mut self, x: u32, y: u32, c: [u8; 4]) {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels[i..i + 4].copy_from_slice(&c);
    }
    /// Bilinear sample at UV (0..1, wrapping; v = 0 is the top row, DirectX convention).
    pub fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [0.5, 0.5, 0.5, 1.0];
        }
        let x = u.rem_euclid(1.0) * self.width as f32 - 0.5;
        let y = v.rem_euclid(1.0) * self.height as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let w = self.width as i64;
        let h = self.height as i64;
        let px = |xi: i64, yi: i64| {
            let c = self.get(xi.rem_euclid(w) as u32, yi.rem_euclid(h) as u32);
            c.map(|v| v as f32 / 255.0)
        };
        let (a, b, c, d) = (px(x0 as i64, y0 as i64), px(x0 as i64 + 1, y0 as i64), px(x0 as i64, y0 as i64 + 1), px(x0 as i64 + 1, y0 as i64 + 1));
        [0, 1, 2, 3].map(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
    }
}

/// Encode as an 8-bit RGBA PNG (deterministic: same pixels = same bytes).
pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&img.pixels).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Encode as an uncompressed single-level DDS (D3D `A8R8G8B8`, BGRA byte order): the format
/// vanilla uses for uncompressed vehicle textures (single mip level).
pub fn encode_dds(img: &RgbaImage) -> Vec<u8> {
    let mut b = Vec::with_capacity(128 + img.pixels.len());
    let w32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    b.extend_from_slice(b"DDS ");
    w32(&mut b, 124); // header size
    w32(&mut b, 0x1 | 0x2 | 0x4 | 0x1000 | 0x8); // CAPS | HEIGHT | WIDTH | PIXELFORMAT | PITCH
    w32(&mut b, img.height);
    w32(&mut b, img.width);
    w32(&mut b, img.width * 4); // pitch
    w32(&mut b, 0); // depth
    w32(&mut b, 1); // mip count
    for _ in 0..11 {
        w32(&mut b, 0);
    }
    // pixel format
    w32(&mut b, 32);
    w32(&mut b, 0x1 | 0x40); // ALPHAPIXELS | RGB
    w32(&mut b, 0);
    w32(&mut b, 32);
    w32(&mut b, 0x00FF_0000);
    w32(&mut b, 0x0000_FF00);
    w32(&mut b, 0x0000_00FF);
    w32(&mut b, 0xFF00_0000);
    w32(&mut b, 0x1000); // caps: TEXTURE
    for _ in 0..4 {
        w32(&mut b, 0);
    }
    for p in img.pixels.chunks_exact(4) {
        b.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
    }
    b
}

/// Decode PNG / JPEG / DDS bytes into RGBA8 (DDS: top mip level).
pub fn decode(bytes: &[u8]) -> Result<RgbaImage, String> {
    if bytes.starts_with(b"\x89PNG") {
        decode_png(bytes)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        decode_jpeg(bytes)
    } else if bytes.starts_with(b"DDS ") {
        decode_dds(bytes)
    } else {
        Err("not a PNG, JPEG or DDS file".into())
    }
}

fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("PNG too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    let n = w as usize * h as usize;
    let src = &buf[..info.buffer_size()];
    let pixels: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => src.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => src.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => src.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    };
    if pixels.len() != n * 4 {
        return Err("PNG size mismatch".into());
    }
    Ok(RgbaImage { width: w, height: h, pixels })
}

fn decode_jpeg(bytes: &[u8]) -> Result<RgbaImage, String> {
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::DecoderOptions;
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(bytes), opts);
    let px = d.decode().map_err(|e| format!("{e:?}"))?;
    let (w, h) = d.dimensions().ok_or("JPEG without size")?;
    if px.len() != w * h * 4 {
        return Err("JPEG size mismatch".into());
    }
    Ok(RgbaImage { width: w as u32, height: h as u32, pixels: px })
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn decode_dds(b: &[u8]) -> Result<RgbaImage, String> {
    if b.len() < 128 {
        return Err("DDS truncated".into());
    }
    let h = u32_at(b, 12);
    let w = u32_at(b, 16);
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(format!("DDS size {w}x{h} not supported"));
    }
    let pf_flags = u32_at(b, 80);
    let fourcc = &b[84..88];
    let mut data_off = 128;
    let mut format = None;
    if pf_flags & 0x4 != 0 {
        format = match fourcc {
            b"DXT1" => Some(texpresso::Format::Bc1),
            b"DXT3" => Some(texpresso::Format::Bc2),
            b"DXT5" => Some(texpresso::Format::Bc3),
            b"ATI1" | b"BC4U" => Some(texpresso::Format::Bc4),
            b"ATI2" | b"BC5U" => Some(texpresso::Format::Bc5),
            b"DX10" => {
                if b.len() < 148 {
                    return Err("DDS DX10 header truncated".into());
                }
                data_off = 148;
                match u32_at(b, 128) {
                    70..=72 => Some(texpresso::Format::Bc1),
                    73..=75 => Some(texpresso::Format::Bc2),
                    76..=78 => Some(texpresso::Format::Bc3),
                    79..=81 => Some(texpresso::Format::Bc4),
                    82..=84 => Some(texpresso::Format::Bc5),
                    27..=29 => None, // R8G8B8A8: handled below
                    87 | 91 => None, // B8G8R8A8
                    f => return Err(format!("DDS DXGI format {f} is not supported (BC1-5 and 32-bit RGBA only)")),
                }
            }
            f => return Err(format!("DDS compression {:?} is not supported", String::from_utf8_lossy(f))),
        };
    }
    let n = w as usize * h as usize;
    if let Some(f) = format {
        let size = f.compressed_size(w as usize, h as usize);
        let src = b.get(data_off..data_off + size).ok_or("DDS data truncated")?;
        let mut out = vec![0u8; n * 4];
        f.decompress(src, w as usize, h as usize, &mut out);
        return Ok(RgbaImage { width: w, height: h, pixels: out });
    }
    // uncompressed 32-bit with masks (or DX10 RGBA / BGRA)
    let (rm, gm, bm, am, bits) = if data_off == 148 {
        match u32_at(b, 128) {
            87 | 91 => (0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000, 32),
            _ => (0x0000_00FF, 0x0000_FF00, 0x00FF_0000, 0xFF00_0000, 32),
        }
    } else {
        (u32_at(b, 92), u32_at(b, 96), u32_at(b, 100), if pf_flags & 0x1 != 0 { u32_at(b, 104) } else { 0 }, u32_at(b, 88))
    };
    if bits != 32 {
        return Err(format!("DDS with {bits}-bit pixels is not supported"));
    }
    let src = b.get(data_off..data_off + n * 4).ok_or("DDS data truncated")?;
    let ch = |v: u32, m: u32| if m == 0 { 255 } else { ((v & m) >> m.trailing_zeros()) as u8 };
    let mut out = Vec::with_capacity(n * 4);
    for p in src.chunks_exact(4) {
        let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        out.extend_from_slice(&[ch(v, rm), ch(v, gm), ch(v, bm), ch(v, am)]);
    }
    Ok(RgbaImage { width: w, height: h, pixels: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_and_dds_roundtrip() {
        let mut img = RgbaImage::new(5, 3, [10, 20, 30, 255]);
        img.set(4, 2, [200, 100, 50, 128]);
        let p = encode_png(&img).unwrap();
        assert_eq!(decode(&p).unwrap(), img);
        assert_eq!(p, encode_png(&img).unwrap(), "deterministic");
        let d = encode_dds(&img);
        assert_eq!(d.len(), 128 + 5 * 3 * 4);
        assert_eq!(decode(&d).unwrap(), img);
        assert!(decode(b"nope").is_err());
    }
}
