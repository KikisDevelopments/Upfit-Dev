//! Scene textures (DDS from the .z3d) -> `.ytd`.

use upfit_rage::{Texture, TextureFormat, Ytd};
use upfit_scene::Scene;

/// Largest texture side of an export; it only goes to `+hi.ytd` (top mips are dropped above it).
/// The game's own cars stop at 2048, but the reference car has its liveries at 4096 DXT5 in
/// `+hi.ytd` and works in the game. Nothing larger is proven.
pub const MAX_SIZE: u32 = 4096;

/// Largest side of a base copy that has a full-size copy in `+hi.ytd`. For a 4096 sheet this is
/// a quarter, not the vanilla half: the same as in the author's car, and the base dictionary
/// stays inside the vanilla 16 MB (four half-size sheets alone would be 22 MB).
pub const MAX_BASE_SIDE: u32 = 1024;

/// Largest side in a dictionary without a `+hi` partner: the vanilla maximum.
const MAX_UNSPLIT: u32 = 2048;

/// Texture name as referenced by shaders: file stem, lower case.
pub fn tex_name(n: &str) -> String {
    let s = n.rsplit(['/', '\\']).next().unwrap_or(n);
    let s = match s.rfind('.') {
        Some(i) => &s[..i],
        None => s,
    };
    s.to_ascii_lowercase()
}

/// True if the source says the texture lives in the shared vehicle dictionary.
pub fn is_shared(dict: &str) -> bool {
    let d = dict.to_ascii_lowercase();
    d.starts_with("vehshare")
}

/// The texture came out of a car's own `.ytd` (the importer names the file; a texture of a `.z3d`
/// has a source id, and its dictionary is what the author typed in ZModeler).
fn from_own_ytd(t: &upfit_scene::Texture) -> bool {
    t.source_id.is_none() && t.dictionary.to_ascii_lowercase().ends_with(".ytd") && !is_shared(&t.dictionary)
}

/// Textures the export keeps although no material names them.
///
/// * Everything from the car's own `.ytd`. The game picks a livery by its number
///   (`<car>_sign_1`, `_sign_2` ...) and the materials name only one of them. Measured on the 772
///   game cars with an own `.ytd`: 221 hold 327 such textures: 125 liveries, and normal maps, cloth
///   and specular maps nothing in the two `.yft` files refers to.
/// * For every source: the other numbers of a livery a material uses.
///
/// Dictionaries the game shares between cars (`vehshare`) stay out, as for used textures.
pub fn carried(scene: &Scene, used: &std::collections::BTreeSet<String>) -> std::collections::BTreeSet<String> {
    let families: std::collections::BTreeSet<&str> = used.iter().filter_map(|n| crate::liveries::split(n)).map(|(f, _)| f).collect();
    scene
        .textures
        .iter()
        .filter(|t| !is_shared(&t.dictionary))
        .map(|t| (tex_name(&t.name), from_own_ytd(t)))
        .filter(|(n, own)| !used.contains(n) && (*own || crate::liveries::split(n).is_some_and(|(f, _)| families.contains(f))))
        .map(|(n, _)| n)
        .collect()
}

fn dds_header_len(dds: &[u8]) -> Option<usize> {
    if dds.len() < 128 || &dds[0..4] != b"DDS " {
        return None;
    }
    let fourcc = &dds[84..88];
    Some(if fourcc == b"DX10" { 148 } else { 128 })
}

enum Conv {
    Pass(TextureFormat),
    /// 16-bit-per-channel RGBA -> A8R8G8B8 (high bytes).
    Rgba16,
    /// X8R8G8B8 -> A8R8G8B8 (alpha 255).
    Xrgb,
}

fn conv_for(fmt: &str) -> Option<Conv> {
    Some(match fmt {
        "DXT1" | "DXGI:BC1_UNORM" => Conv::Pass(TextureFormat::DXT1),
        "DXT3" | "DXGI:BC2_UNORM" => Conv::Pass(TextureFormat::DXT3),
        "DXT5" | "DXGI:BC3_UNORM" => Conv::Pass(TextureFormat::DXT5),
        "ATI1" | "DXGI:BC4_UNORM" => Conv::Pass(TextureFormat::ATI1),
        "ATI2" | "DXGI:BC5_UNORM" => Conv::Pass(TextureFormat::ATI2),
        "DXGI:BC7_UNORM" => Conv::Pass(TextureFormat::BC7),
        "D3D:A8R8G8B8" | "DXGI:B8G8R8A8_UNORM" => Conv::Pass(TextureFormat::A8R8G8B8),
        "DXGI:R8G8B8A8_UNORM" => Conv::Pass(TextureFormat::A8B8G8R8),
        "D3D:X8R8G8B8" => Conv::Xrgb,
        "D3D:A8" => Conv::Pass(TextureFormat::A8),
        "D3D:L8" => Conv::Pass(TextureFormat::L8),
        "D3D:A16B16G16R16" => Conv::Rgba16,
        _ => return None,
    })
}

/// Result of texture conversion.
#[derive(Default, Debug)]
pub struct TexReport {
    pub written: Vec<String>,
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
    /// Those of `written` that no material names ([`carried`]).
    pub unused: Vec<String>,
}

/// Smallest max side of a texture that gets a full-resolution copy in `<name>+hi.ytd`.
/// Vanilla (513 vehicles with a `+hi.ytd`, 1,644 split textures, `examples/hi_ytd_rule`): every
/// `+hi` texture is exactly 2x its base copy (same format, one more mip level, i.e. the base
/// copy is the `+hi` one minus its top mip); base sides with a `+hi` copy are 128..1024 and the
/// share rises with size (128: 35 %, 256: 36 %, 512: 73 %, 1024: 56 %). We split everything
/// from 512 up: that is the vanilla majority and keeps the base dictionary small.
pub const HI_MIN_SIDE: u32 = 512;

/// Base + `+hi` dictionaries of an export.
pub struct YtdOut {
    pub base: Vec<u8>,
    /// `<name>+hi.ytd`: full-resolution copies of the split textures (None when nothing splits).
    pub hi: Option<Vec<u8>>,
    /// Names of the textures that have a `+hi` copy.
    pub split: Vec<String>,
}

/// Build a `.ytd` holding every scene texture referenced by `used` (names as in shaders) or
/// [`carried`] that is not in the shared vehicle dictionary. Returns `None` if no texture qualifies. No `+hi`
/// split (see [`build_ytds`]).
pub fn build_ytd(scene: &Scene, used: &std::collections::BTreeSet<String>, rep: &mut TexReport) -> Option<Vec<u8>> {
    let kept = collect(scene, used, MAX_UNSPLIT, rep)?;
    for t in &kept {
        rep.written.push(describe(t));
    }
    Ytd::from_textures(kept).ok()?.write().ok()
}

/// [`build_ytd`] plus the vanilla `+hi.ytd` split: every texture with a side >= [`HI_MIN_SIDE`]
/// (and a mip chain) goes full-size to `+hi`, the base keeps it without its top mip (half
/// size), at most [`MAX_BASE_SIDE`]. The reference car base dictionary was 18 MB (> 16 MB, the vanilla maximum).
pub fn build_ytds(scene: &Scene, used: &std::collections::BTreeSet<String>, rep: &mut TexReport) -> Option<YtdOut> {
    let kept = collect(scene, used, MAX_SIZE, rep)?;
    let mut base = Vec::with_capacity(kept.len());
    let mut hi = Vec::new();
    let mut split = Vec::new();
    for t in kept {
        match base_copy(&t) {
            Some(b) if (t.width.max(t.height) as u32) >= HI_MIN_SIDE => {
                rep.written.push(format!("{} (+hi {}x{} mips{})", describe(&b), t.width, t.height, t.levels));
                split.push(t.name().to_string());
                base.push(b);
                hi.push(t);
            }
            _ => {
                rep.written.push(describe(&t));
                base.push(t);
            }
        }
    }
    if !split.is_empty() {
        rep.notes.push(format!("+hi.ytd: {} textures >= {HI_MIN_SIDE} px at full size, base copies at half size (vanilla 2x rule), at most {MAX_BASE_SIDE} px", split.len()));
    }
    let base = Ytd::from_textures(base).ok()?.write().ok()?;
    let hi = if hi.is_empty() { None } else { Some(Ytd::from_textures(hi).ok()?.write().ok()?) };
    Some(YtdOut { base, hi, split })
}

fn describe(t: &Texture) -> String {
    format!("{} {}x{} {} mips{}", t.name(), t.width, t.height, t.format.name(), t.levels)
}

/// The base dictionary's copy of a texture that goes to `+hi`: half size, at most
/// [`MAX_BASE_SIDE`] as far as there are mips.
fn base_copy(t: &Texture) -> Option<Texture> {
    let mut b = drop_top_mip(t)?;
    while b.width.max(b.height) as u32 > MAX_BASE_SIDE {
        let Some(next) = drop_top_mip(&b) else { break };
        b = next;
    }
    Some(b)
}

/// The texture without its top mip level (None for single-level textures).
pub fn drop_top_mip(t: &Texture) -> Option<Texture> {
    if t.levels < 2 {
        return None;
    }
    let top = t.format.level_size(t.width as u32, t.height as u32)? as usize;
    let (w, h) = ((t.width / 2).max(1), (t.height / 2).max(1));
    Texture::new(t.name(), t.format, w, h, t.levels - 1, t.data.get(top..)?.to_vec()).ok()
}

/// Convert + conform every used, embeddable scene texture. Only textures that survive both
/// steps are returned (the report's `written` list is filled by the caller, so a texture that
/// `conform` skips - `script_rt_*` - is never also listed as written).
fn collect(scene: &Scene, used: &std::collections::BTreeSet<String>, max: u32, rep: &mut TexReport) -> Option<Vec<Texture>> {
    let carried = carried(scene, used);
    let mut out: Vec<Texture> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for t in &scene.textures {
        let name = tex_name(&t.name);
        if !(used.contains(&name) || carried.contains(&name)) || !seen.insert(name.clone()) {
            continue;
        }
        if is_shared(&t.dictionary) {
            rep.notes.push(format!("{name}: from {} (game-shared), not embedded", t.dictionary));
            continue;
        }
        let Some(dds) = &t.dds else {
            rep.skipped.push(format!("{name}: no pixel data ({})", t.format));
            continue;
        };
        match convert(&name, &t.format, t.width, t.height, t.mip_levels, max, dds) {
            Ok((tex, note)) => {
                if let Some(n) = note {
                    rep.notes.push(n);
                }
                out.push(tex);
            }
            Err(e) => rep.skipped.push(format!("{name}: {e}")),
        }
    }
    let mut kept = Vec::with_capacity(out.len());
    for t in out {
        match conform(t) {
            Ok((Some(t), note)) => {
                if let Some(n) = note {
                    rep.notes.push(n);
                }
                kept.push(t);
            }
            Ok((None, note)) => rep.skipped.push(note.unwrap_or_default()),
            Err(e) => rep.skipped.push(e),
        }
    }
    rep.unused = kept.iter().map(|t| t.name().to_string()).filter(|n| carried.contains(n)).collect();
    (!kept.is_empty()).then_some(kept)
}

fn convert(name: &str, fmt: &str, w: u32, h: u32, mips: u32, max: u32, dds: &[u8]) -> Result<(Texture, Option<String>), String> {
    let hl = dds_header_len(dds).ok_or("not a DDS")?;
    let conv = conv_for(fmt).ok_or_else(|| format!("unsupported source format {fmt}"))?;
    let mut data = dds[hl..].to_vec();
    let mut note = None;
    let format = match conv {
        Conv::Pass(f) => f,
        Conv::Xrgb => {
            for px in data.chunks_exact_mut(4) {
                px[3] = 255;
            }
            TextureFormat::A8R8G8B8
        }
        Conv::Rgba16 => {
            // A16B16G16R16: memory order R16 G16 B16 A16 -> BGRA8
            data = data.chunks_exact(8).flat_map(|p| [p[5], p[3], p[1], p[7]]).collect();
            note = Some(format!("{name}: converted A16B16G16R16 -> A8R8G8B8"));
            TextureFormat::A8R8G8B8
        }
    };
    let level_len = |l: u32| format.level_size((w >> l).max(1), (h >> l).max(1)).unwrap_or(0) as usize;
    // keep the levels that are fully present
    let mut levels = 0u32;
    let mut total = 0usize;
    while levels < mips.max(1) && total + level_len(levels) <= data.len() {
        total += level_len(levels);
        levels += 1;
    }
    if levels == 0 {
        return Err(format!("pixel data too short ({} bytes)", data.len()));
    }
    data.truncate(total);
    // drop top mips above `max`
    let mut skip = 0;
    while (w >> skip).max(h >> skip) > max && skip + 1 < levels {
        skip += 1;
    }
    let (mut w2, mut h2) = (w, h);
    if skip > 0 {
        let cut: usize = (0..skip).map(level_len).sum();
        data.drain(..cut);
        w2 = (w >> skip).max(1);
        h2 = (h >> skip).max(1);
        levels -= skip;
        note = Some(format!("{name}: {w}x{h} reduced to {w2}x{h2} (dropped {skip} top mip(s))"));
    }
    if w2.max(h2) > max {
        note = Some(format!("{name}: {w2}x{h2} exceeds {max} and has no smaller mip; kept as is"));
    }
    let t = Texture::new(name, format, w2 as u16, h2 as u16, levels as u8, data).map_err(|e| e.to_string())?;
    Ok((t, note))
}

/// Bring a texture inside the envelope of the vanilla vehicle corpus (8,361 textures):
/// * `script_rt_*` names are render-target slots the game owns (vanilla keeps them in shared
///   interior dictionaries, 1 level, render-target usage): never embedded.
/// * Uncompressed 32-bit textures are BC-compressed (BC3 with alpha, BC1 opaque): vanilla has
///   only 51 uncompressed A8R8G8B8, all single-level, and our M1 dictionary was 28 MB physical
///   (largest vanilla base `.ytd`: 16 MB; police: 0.9 MB).
/// * BC mip chains stop at a 4-pixel minimum side (7,950 of 8,226 vanilla BC textures).
pub fn conform(t: Texture) -> Result<(Option<Texture>, Option<String>), String> {
    let name = t.name().to_string();
    if name.starts_with("script_rt") {
        return Ok((None, Some(format!("{name}: render-target slot name, not embedded (vanilla keeps script_rt_* in shared interior dictionaries)"))));
    }
    let (w, h) = (t.width as usize, t.height as usize);
    let rgba_of = |t: &Texture| -> Option<Vec<u8>> {
        let n = w * h * 4;
        let d = t.data.get(..n)?;
        Some(match t.format {
            f if f == TextureFormat::A8R8G8B8 => d.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect(),
            f if f == TextureFormat::A8B8G8R8 => d.to_vec(),
            _ => return None,
        })
    };
    if let Some(rgba) = rgba_of(&t) {
        let alpha = rgba.chunks_exact(4).any(|p| p[3] < 250);
        let (bc, fmt) = if alpha { (texpresso::Format::Bc3, TextureFormat::DXT5) } else { (texpresso::Format::Bc1, TextureFormat::DXT1) };
        let levels = bc_levels(w, h);
        let mut data = Vec::new();
        let mut cur = rgba;
        let (mut cw, mut ch) = (w, h);
        for l in 0..levels {
            if l > 0 {
                let (nw, nh) = ((cw / 2).max(1), (ch / 2).max(1));
                cur = downsample(&cur, cw, ch, nw, nh);
                cw = nw;
                ch = nh;
            }
            let mut out = vec![0u8; bc.compressed_size(cw, ch)];
            bc.compress(&cur, cw, ch, texpresso::Params { algorithm: texpresso::Algorithm::RangeFit, ..Default::default() }, &mut out);
            data.extend(out);
        }
        let nt = Texture::new(&name, fmt, t.width, t.height, levels as u8, data).map_err(|e| format!("{name}: {e}"))?;
        return Ok((Some(nt), Some(format!("{name}: {}x{} {} -> {} ({} levels)", w, h, t.format.name(), fmt.name(), levels))));
    }
    if t.format.0 > 255 && t.levels as usize > bc_levels(w, h) {
        let levels = bc_levels(w, h);
        let len = Texture::data_len(t.format, w as u32, h as u32, 1, levels as u32).unwrap_or(0) as usize;
        let nt = Texture::new(&name, t.format, t.width, t.height, levels as u8, t.data[..len].to_vec()).map_err(|e| format!("{name}: {e}"))?;
        return Ok((Some(nt), Some(format!("{name}: mip chain cut from {} to {levels} levels (4-pixel minimum)", t.levels))));
    }
    Ok((Some(t), None))
}

/// Mip levels down to a 4-pixel minimum side (at least 1).
fn bc_levels(w: usize, h: usize) -> usize {
    let mut n = 1;
    while (w >> n).min(h >> n) >= 4 {
        n += 1;
    }
    n
}

/// Box filter to (nw, nh) (each a half of the source or 1).
fn downsample(src: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut out = vec![0u8; nw * nh * 4];
    let (sx, sy) = (w / nw, h / nh);
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let mut acc = 0u32;
                for dy in 0..sy {
                    for dx in 0..sx {
                        acc += src[((y * sy + dy) * w + x * sx + dx) * 4 + c] as u32;
                    }
                }
                out[(y * nw + x) * 4 + c] = (acc / (sx * sy) as u32) as u8;
            }
        }
    }
    out
}

/// Re-write an existing `.ytd` through [`conform`] (bisect build G). Returns bytes + notes.
pub fn conform_ytd(bytes: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let y = Ytd::read(bytes).map_err(|e| e.to_string())?;
    let mut notes = Vec::new();
    let mut kept = Vec::new();
    for t in y.dictionary.textures {
        let (t, note) = conform(t)?;
        notes.extend(note);
        kept.extend(t);
    }
    let y = Ytd::from_textures(kept).map_err(|e| e.to_string())?;
    Ok((y.write().map_err(|e| e.to_string())?, notes))
}
