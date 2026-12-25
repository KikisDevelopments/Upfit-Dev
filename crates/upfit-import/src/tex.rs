//! Texture files for generic imports: `.dds` passes through (format read from its header);
//! `.png` / `.jpg` are decoded to an uncompressed A8R8G8B8 DDS the exporter compresses to
//! BC1/BC3 with mips (`upfit_export::ytd::conform`).

use std::path::{Path, PathBuf};
use upfit_limits::{check_deflated_image, check_image, MAX_IMAGE_FILE, MAX_MODEL_IMAGES, MIB};
use upfit_scene::Texture;

/// `Err` when the images of one model already fill the memory they may use together.
pub(crate) fn room(have: &[Texture]) -> Result<(), String> {
    let used: u64 = have.iter().map(|t| t.dds.as_ref().map_or(0, |d| d.len() as u64)).sum();
    if used >= MAX_MODEL_IMAGES {
        return Err(format!("the images of this model are over the limit of {} MiB together", MAX_MODEL_IMAGES / MIB));
    }
    Ok(())
}

/// Load an image file as a scene texture named after its file stem.
pub fn load(path: &Path, dictionary: &str) -> Result<Texture, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if len > MAX_IMAGE_FILE {
        return Err(format!("{}: {} MiB is over the limit of {} MiB for one image", path.display(), len / MIB, MAX_IMAGE_FILE / MIB));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    from_bytes(&name, &bytes, dictionary).map_err(|e| format!("{}: {e}", path.display()))
}

/// Decode image bytes (DDS / PNG / JPEG, sniffed by magic).
pub fn from_bytes(name: &str, bytes: &[u8], dictionary: &str) -> Result<Texture, String> {
    if bytes.starts_with(b"DDS ") {
        let (format, w, h, mips) = dds_info(bytes).ok_or("unsupported DDS pixel format")?;
        check_image(w as u64, h as u64)?;
        return Ok(Texture { name: name.into(), dds: Some(bytes.to_vec()), width: w, height: h, mip_levels: mips, format, dictionary: dictionary.into(), source_id: None });
    }
    let (w, h, rgba) = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        decode_png(bytes)?
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(bytes)?
    } else {
        return Err("not a DDS, PNG or JPEG image".into());
    };
    Ok(rgba_texture(name, w, h, &rgba, dictionary))
}

/// An uncompressed A8R8G8B8 DDS texture from RGBA8 pixels.
pub fn rgba_texture(name: &str, w: u32, h: u32, rgba: &[u8], dictionary: &str) -> Texture {
    let mut dds = dds_header_argb(w, h);
    dds.extend(rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]));
    Texture { name: name.into(), dds: Some(dds), width: w, height: h, mip_levels: 1, format: "D3D:A8R8G8B8".into(), dictionary: dictionary.into(), source_id: None }
}

fn decode_png(b: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(b));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().map_err(|e| format!("png: {e}"))?;
    // the header is a claim: check it before allocating
    let (iw, ih, row) = (r.info().width, r.info().height, r.info().raw_row_length());
    check_deflated_image(iw as u64, ih as u64, row as u64, b.len())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("png: image too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| format!("png: {e}"))?;
    let (w, h) = (info.width, info.height);
    let px = (w * h) as usize;
    let data = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("png: palette not expanded".into()),
    };
    if rgba.len() < px * 4 {
        return Err("png: short pixel data".into());
    }
    Ok((w, h, rgba))
}

fn decode_jpeg(b: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::DecoderOptions;
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(b), opts);
    d.decode_headers().map_err(|e| format!("jpeg: {e:?}"))?;
    let head = d.info().ok_or("jpeg: no header")?;
    check_image(head.width as u64, head.height as u64)?;
    let px = d.decode().map_err(|e| format!("jpeg: {e:?}"))?;
    let info = d.info().ok_or("jpeg: no header")?;
    let (w, h) = (info.width as u32, info.height as u32);
    if px.len() < (w * h * 4) as usize {
        return Err("jpeg: short pixel data".into());
    }
    Ok((w, h, px))
}

fn dds_header_argb(w: u32, h: u32) -> Vec<u8> {
    let mut o = Vec::with_capacity(128);
    let mut u = |v: u32| o.extend_from_slice(&v.to_le_bytes());
    // magic, size, flags (caps|height|width|pitch|pixelformat), h, w, pitch, depth, mips
    u(u32::from_le_bytes(*b"DDS "));
    u(124);
    u(0x1 | 0x2 | 0x4 | 0x8 | 0x1000);
    u(h);
    u(w);
    u(w * 4);
    u(0);
    u(1);
    for _ in 0..11 {
        u(0);
    }
    // pixel format: size, flags (RGB|ALPHAPIXELS), fourcc 0, bits 32, masks R G B A
    u(32);
    u(0x40 | 0x1);
    u(0);
    u(32);
    u(0x00FF_0000);
    u(0x0000_FF00);
    u(0x0000_00FF);
    u(0xFF00_0000);
    // caps (texture), caps2..4, reserved
    u(0x1000);
    u(0);
    u(0);
    u(0);
    u(0);
    o
}

/// (scene format string, width, height, mip levels) of a DDS file.
pub fn dds_info(b: &[u8]) -> Option<(String, u32, u32, u32)> {
    if b.len() < 128 || !b.starts_with(b"DDS ") {
        return None;
    }
    let u = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let (h, w, mips) = (u(12), u(16), u(28).max(1));
    let pf_flags = u(80);
    let fourcc = &b[84..88];
    let fmt = if pf_flags & 0x4 != 0 {
        match fourcc {
            b"DXT1" => "DXT1".to_string(),
            b"DXT3" => "DXT3".into(),
            b"DXT5" => "DXT5".into(),
            b"ATI1" | b"BC4U" => "ATI1".into(),
            b"ATI2" | b"BC5U" => "ATI2".into(),
            b"DX10" if b.len() >= 148 => match u(128) {
                71 | 72 => "DXT1".into(),
                74 | 75 => "DXT3".into(),
                77 | 78 => "DXT5".into(),
                80 => "ATI1".into(),
                83 => "ATI2".into(),
                98 | 99 => "DXGI:BC7_UNORM".into(),
                87 => "DXGI:B8G8R8A8_UNORM".into(),
                28 => "DXGI:R8G8B8A8_UNORM".into(),
                _ => return None,
            },
            _ => return None,
        }
    } else {
        let (bits, r, a) = (u(88), u(92), u(104));
        match (bits, r, a, pf_flags & 0x1 != 0) {
            (32, 0x00FF_0000, 0xFF00_0000, _) => "D3D:A8R8G8B8".into(),
            (32, 0x00FF_0000, _, false) => "D3D:X8R8G8B8".into(),
            (32, 0x0000_00FF, _, _) => "DXGI:R8G8B8A8_UNORM".into(),
            (8, _, _, true) if r == 0 => "D3D:A8".into(),
            (8, _, _, _) => "D3D:L8".into(),
            _ => return None,
        }
    };
    Some((fmt, w, h, mips))
}

/// Most `..` a reference may start with: `../textures/a.png` is common, more than two levels above
/// the model is not part of what somebody sent as one folder.
const MAX_PARENTS: usize = 2;

/// `raw` as a path relative to the model's folder. `None` for everything else a file can name: an
/// absolute path, a drive, a server (`//host/share`: opening it makes Windows sign in there), a
/// device, or a path that climbs further than [`MAX_PARENTS`].
fn relative(raw: &str) -> Option<PathBuf> {
    if raw.starts_with(['/', '\\']) || raw.contains(|c: char| c == ':' || c.is_control()) {
        return None;
    }
    let (mut up, mut down): (usize, Vec<&str>) = (0, vec![]);
    for part in raw.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if down.is_empty() && up < MAX_PARENTS => up += 1,
            ".." => return None,
            p if is_device(p) => return None,
            p => down.push(p),
        }
    }
    (!down.is_empty()).then(|| std::iter::repeat_n("..", up).chain(down).collect())
}

/// `CON`, `NUL.png`, `com1.txt` ...: Windows can open a device under these names.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"));
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$") || numbered("com") || numbered("lpt")
}

/// Where a file that a model names lies: relative to `base`, or, for a reference that may not be
/// followed, its bare file name in `base`.
pub(crate) fn beside(raw: &str, base: &Path) -> PathBuf {
    let name = || raw.rsplit(['/', '\\', ':']).next().and_then(relative);
    base.join(relative(raw).or_else(name).unwrap_or_else(|| "unnamed".into()))
}

/// Find a texture file a model names: relative to `base`, then by file name in `base` and every
/// search folder (case-insensitive), then with `.dds` / `.png` / `.jpg` swapped in. An absolute
/// path or a server from the file is never opened: only its file name counts.
pub fn resolve(raw: &str, base: &Path, dirs: &[PathBuf]) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches('"').replace('\\', "/");
    if raw.is_empty() {
        return None;
    }
    let p = Path::new(&raw);
    if let Some(f) = relative(&raw).map(|r| base.join(r)).filter(|f| f.is_file()) {
        return Some(f);
    }
    let file = p.file_name()?.to_string_lossy().into_owned();
    let stem = p.file_stem()?.to_string_lossy().into_owned();
    let mut folders = vec![base.to_path_buf()];
    folders.extend(dirs.iter().cloned());
    let mut names = vec![file.clone()];
    for e in ["dds", "png", "jpg", "jpeg"] {
        names.push(format!("{stem}.{e}"));
    }
    for d in &folders {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        let entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        for n in &names {
            if let Some(f) = entries.iter().find(|e| e.is_file() && e.file_name().is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case(n))) {
                return Some(f.clone());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argb_dds_round_trip() {
        let t = rgba_texture("t", 2, 1, &[255, 0, 0, 255, 0, 255, 0, 128], "x.ytd");
        let d = t.dds.as_ref().unwrap();
        assert_eq!(d.len(), 128 + 8);
        assert_eq!(dds_info(d), Some(("D3D:A8R8G8B8".into(), 2, 1, 1)));
        assert_eq!(&d[128..132], &[0, 0, 255, 255]);
    }

    #[test]
    fn s6_references_stay_near_the_model() {
        let b = Path::new("m");
        for (raw, want) in [("a.png", "m/a.png"), ("tex/a b.png", "m/tex/a b.png"), (r".\tex\a.png", "m/tex/a.png"), ("../t/a.png", "m/../t/a.png"), ("../../a.png", "m/../../a.png")] {
            assert_eq!(beside(raw, b), Path::new(want), "{raw}");
        }
        // not followed: only the file name is looked for, next to the model
        for raw in ["//host/share/x.png", r"\\host\share\x.png", r"\\?\UNC\host\s\x.png", r"\\.\pipe\x.png", r"C:\a\x.png", "C:x.png", "/x.png", "a/../../x.png", "../../../x.png"] {
            assert_eq!(relative(raw), None, "{raw}");
            assert_eq!(beside(raw, b), Path::new("m/x.png"), "{raw}");
        }
        for raw in ["NUL", "aux.png", "t/COM1.dds", "..", "", ".", "a\n.png", "//"] {
            assert_eq!(relative(raw), None, "{raw:?}");
            assert_eq!(beside(raw, b), Path::new("m/unnamed"), "{raw:?}");
        }
        assert!(relative("console.png").is_some() && relative("com10.png").is_some());
    }

    #[test]
    fn png_decodes() {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, 2, 2);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120]).unwrap();
        }
        let t = from_bytes("p", &out, "d").unwrap();
        assert_eq!((t.width, t.height, t.format.as_str()), (2, 2, "D3D:A8R8G8B8"));
        assert_eq!(&t.dds.as_ref().unwrap()[128..132], &[30, 20, 10, 255]);
        assert!(from_bytes("x", b"garbage", "d").is_err());
    }
}
