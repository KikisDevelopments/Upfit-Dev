//! Reading single texels of a DDS file without decoding all of it, and the average colour of a
//! part's texture under its faces. Block formats decode only the 4x4 blocks that are
//! asked for, so a 4096 px BC7 texture costs as much as a small one.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::Instant;

use upfit_scene::Scene;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bc {
    B1,
    B2,
    B3,
    B4,
    B5,
    B7,
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Block(Bc),
    /// Bytes per pixel + channel masks (a mask of 0 = the channel is not stored).
    Masks { bytes: usize, rgba: [u32; 4], grey: bool },
    /// 16 bits per channel, R G B A.
    Rgba16,
}

/// Random access to the top mip level of a DDS file.
pub struct TexelReader<'a> {
    data: &'a [u8],
    pub width: u32,
    pub height: u32,
    kind: Kind,
    /// last decoded block
    cache: Cell<(usize, [u8; 64])>,
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

impl<'a> TexelReader<'a> {
    /// `Err` = not a DDS, a format that is not supported, or too little data.
    pub fn new(b: &'a [u8]) -> Result<TexelReader<'a>, String> {
        if b.len() < 128 || !b.starts_with(b"DDS ") {
            return Err("not a DDS texture".into());
        }
        let (h, w) = (u32_at(b, 12), u32_at(b, 16));
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(format!("texture size {w}x{h} is not supported"));
        }
        let (flags, fourcc) = (u32_at(b, 80), &b[84..88]);
        let mut at = 128;
        const BGRA: [u32; 4] = [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];
        const RGBA: [u32; 4] = [0x0000_00FF, 0x0000_FF00, 0x00FF_0000, 0xFF00_0000];
        let masks = |rgba| Kind::Masks { bytes: 4, rgba, grey: false };
        let kind = if flags & 0x4 != 0 {
            match fourcc {
                b"DXT1" => Kind::Block(Bc::B1),
                b"DXT2" | b"DXT3" => Kind::Block(Bc::B2),
                b"DXT4" | b"DXT5" => Kind::Block(Bc::B3),
                b"ATI1" | b"BC4U" => Kind::Block(Bc::B4),
                b"ATI2" | b"BC5U" => Kind::Block(Bc::B5),
                [36, 0, 0, 0] => Kind::Rgba16, // D3DFMT_A16B16G16R16
                b"DX10" => {
                    if b.len() < 148 {
                        return Err("the texture's DDS header is cut off".into());
                    }
                    at = 148;
                    match u32_at(b, 128) {
                        70..=72 => Kind::Block(Bc::B1),
                        73..=75 => Kind::Block(Bc::B2),
                        76..=78 => Kind::Block(Bc::B3),
                        79 | 80 => Kind::Block(Bc::B4),
                        82 | 83 => Kind::Block(Bc::B5),
                        97..=99 => Kind::Block(Bc::B7),
                        11 => Kind::Rgba16,
                        27..=29 => masks(RGBA),
                        87 | 90 | 91 => masks(BGRA),
                        88 | 92 | 93 => masks([BGRA[0], BGRA[1], BGRA[2], 0]),
                        f => return Err(format!("texture format DXGI {f} is not supported")),
                    }
                }
                f => return Err(format!("texture compression {:?} is not supported", String::from_utf8_lossy(f))),
            }
        } else {
            let bits = u32_at(b, 88);
            if !matches!(bits, 8 | 16 | 24 | 32) {
                return Err(format!("{bits}-bit textures are not supported"));
            }
            let mut m = [u32_at(b, 92), u32_at(b, 96), u32_at(b, 100), u32_at(b, 104)];
            // ALPHAPIXELS 0x1 / ALPHA 0x2: otherwise the alpha mask means nothing
            if flags & 0x3 == 0 {
                m[3] = 0;
            }
            // LUMINANCE 0x20000: one channel, kept in the red mask
            Kind::Masks { bytes: bits as usize / 8, rgba: m, grey: flags & 0x2_0000 != 0 }
        };
        let (wz, hz) = (w as usize, h as usize);
        let need = match kind {
            Kind::Block(f) => wz.div_ceil(4) * hz.div_ceil(4) * block_bytes(f),
            Kind::Masks { bytes, .. } => wz * hz * bytes,
            Kind::Rgba16 => wz * hz * 8,
        };
        let data = b.get(at..at + need).ok_or("the texture's data is cut off")?;
        Ok(TexelReader { data, width: w, height: h, kind, cache: Cell::new((usize::MAX, [0; 64])) })
    }

    /// Straight RGBA8 of one texel (`x < width`, `y < height`).
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let (x, y, w) = (x as usize, y as usize, self.width as usize);
        match self.kind {
            Kind::Block(f) => {
                let k = y / 4 * w.div_ceil(4) + x / 4;
                let (at, mut px) = self.cache.get();
                if at != k {
                    let n = block_bytes(f);
                    px = decode_block(f, &self.data[k * n..(k + 1) * n]);
                    self.cache.set((k, px));
                }
                let o = (y % 4 * 4 + x % 4) * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]]
            }
            Kind::Masks { bytes, rgba, grey } => {
                let o = (y * w + x) * bytes;
                let v = self.data[o..o + bytes].iter().rev().fold(0u32, |a, b| a << 8 | *b as u32);
                let ch = |m: u32, none: u8| {
                    if m == 0 {
                        return none;
                    }
                    let top = m >> m.trailing_zeros();
                    (((v & m) >> m.trailing_zeros()) as u64 * 255 / top as u64) as u8
                };
                let a = ch(rgba[3], 255);
                if grey {
                    let l = ch(rgba[0], 0);
                    return [l, l, l, a];
                }
                [ch(rgba[0], 0), ch(rgba[1], 0), ch(rgba[2], 0), a]
            }
            Kind::Rgba16 => {
                let o = (y * w + x) * 8;
                [1, 3, 5, 7].map(|k| self.data[o + k])
            }
        }
    }

    /// The texel under UV (wrapping, v = 0 is the top row).
    pub fn at_uv(&self, u: f32, v: f32) -> [u8; 4] {
        let p = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
        self.get(p(u, self.width), p(v, self.height))
    }
}

fn block_bytes(f: Bc) -> usize {
    if matches!(f, Bc::B1 | Bc::B4) {
        8
    } else {
        16
    }
}

fn decode_block(f: Bc, b: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    match f {
        Bc::B1 => bcdec_rs::bc1(b, &mut out, 16),
        Bc::B2 => bcdec_rs::bc2(b, &mut out, 16),
        Bc::B3 => bcdec_rs::bc3(b, &mut out, 16),
        Bc::B7 => bcdec_rs::bc7(b, &mut out, 16),
        Bc::B4 => {
            let mut t = [0u8; 16];
            bcdec_rs::bc4(b, &mut t, 4, false);
            out.chunks_exact_mut(4).zip(t).for_each(|(o, v)| o.copy_from_slice(&[v, v, v, 255]));
        }
        Bc::B5 => {
            let mut t = [0u8; 32];
            bcdec_rs::bc5(b, &mut t, 8, false);
            out.chunks_exact_mut(4).zip(t.chunks_exact(2)).for_each(|(o, v)| o.copy_from_slice(&[v[0], v[1], 0, 255]));
        }
    }
    out
}

/// What [`surface_colours`] looks at.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceOptions {
    /// Texels read per material at most.
    pub samples: u32,
    /// Stop here and return what was measured (`partial`).
    pub deadline: Option<Instant>,
}

impl Default for SurfaceOptions {
    fn default() -> Self {
        SurfaceOptions { samples: 2048, deadline: None }
    }
}

/// The texture colour under the faces of one material.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceColour {
    pub material: usize,
    /// Texture index in the scene.
    pub texture: Option<usize>,
    /// Mean colour, sRGB 0..1: averaged in linear light, texels weighted by their alpha (all alike
    /// when every texel is fully transparent). None = see `problem`.
    pub rgb: Option<[f32; 3]>,
    /// Mean alpha 0..1.
    pub alpha: f32,
    /// Part of the looked-at surface that has this material, 0..1.
    pub share: f32,
    pub samples: u32,
    /// The deadline cut the measurement short.
    pub partial: bool,
    pub problem: Option<String>,
}

pub fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Average texture colour under the faces of `nodes`' own geometry, one entry per material in
/// order of area. `faces` = (node, submesh) filter; `texture` names the texture of a material (or
/// why there is none) and `bytes` gives a texture's DDS file. The points are spread evenly over
/// the surface and are the same on every run. UV channel 0, where vehicle shaders read the diffuse.
pub fn surface_colours<'b>(
    scene: &Scene,
    nodes: &[usize],
    faces: &dyn Fn(usize, usize) -> bool,
    texture: &dyn Fn(usize) -> Result<usize, String>,
    bytes: &dyn Fn(usize) -> Option<&'b [u8]>,
    opts: SurfaceOptions,
) -> Vec<SurfaceColour> {
    // material -> [(mesh, corner indices, area)]
    let mut by: BTreeMap<usize, Vec<(usize, [usize; 3], f64)>> = BTreeMap::new();
    for &n in nodes {
        let Some(k) = scene.nodes[n].mesh else { continue };
        let (m, w) = (&scene.meshes[k], scene.world_transform(n));
        for (_, s) in m.submeshes.iter().enumerate().filter(|(j, _)| faces(n, *j)) {
            let list = by.entry(s.material).or_default();
            let end = (s.start as usize + s.count as usize).min(m.indices.len());
            for t in m.indices[(s.start as usize).min(end)..end].chunks_exact(3) {
                let c = [t[0] as usize, t[1] as usize, t[2] as usize];
                let p = c.map(|i| w.transform_point3(glam::Vec3::from(m.positions[i])));
                let area = (p[1] - p[0]).cross(p[2] - p[0]).length() as f64 * 0.5;
                if area.is_finite() && area > 0.0 {
                    list.push((k, c, area));
                }
            }
        }
    }
    let whole: f64 = by.values().flatten().map(|f| f.2).sum();
    let mut out = vec![];
    for (material, list) in by {
        let area: f64 = list.iter().map(|f| f.2).sum();
        let mut r = SurfaceColour { material, texture: None, rgb: None, alpha: 0.0, share: if whole > 0.0 { (area / whole) as f32 } else { 0.0 }, samples: 0, partial: false, problem: None };
        match measure(scene, &list, area, material, texture, bytes, opts, &mut r) {
            Ok(()) => {}
            Err(e) => r.problem = Some(e),
        }
        out.push(r);
    }
    out.sort_by(|a, b| b.share.total_cmp(&a.share).then(a.material.cmp(&b.material)));
    out
}

#[allow(clippy::too_many_arguments)]
fn measure<'b>(
    scene: &Scene,
    list: &[(usize, [usize; 3], f64)],
    area: f64,
    material: usize,
    texture: &dyn Fn(usize) -> Result<usize, String>,
    bytes: &dyn Fn(usize) -> Option<&'b [u8]>,
    opts: SurfaceOptions,
    r: &mut SurfaceColour,
) -> Result<(), String> {
    let t = texture(material)?;
    r.texture = Some(t);
    let b = bytes(t).ok_or("the texture's pixels are not available here")?;
    let tex = TexelReader::new(b)?;
    if area <= 0.0 {
        return Err("the faces have no area".into());
    }
    let n = opts.samples.max(1);
    let step = area / n as f64;
    let (mut done, mut face) = (0.0, 0);
    // weighted by alpha, and unweighted for textures that are transparent everywhere
    let (mut sum, mut flat, mut alpha) = ([0.0f64; 3], [0.0f64; 3], 0.0f64);
    for i in 0..n {
        if i % 256 == 0 && opts.deadline.is_some_and(|d| Instant::now() >= d) {
            r.partial = true;
            break;
        }
        // stratified along the running area: half a step in
        let want = (i as f64 + 0.5) * step;
        while face + 1 < list.len() && done + list[face].2 < want {
            done += list[face].2;
            face += 1;
        }
        let (k, c, _) = list[face];
        let Some(uv) = scene.meshes[k].uvs.first() else { return Err("the geometry has no UVs".into()) };
        // R2 low-discrepancy sequence, folded into the triangle
        let f = |g: f64| (0.5 + (i + 1) as f64 * g).fract() as f32;
        let (mut a, mut b2) = (f(0.754_877_666_246_692_7), f(0.569_840_290_998_053_3));
        if a + b2 > 1.0 {
            (a, b2) = (1.0 - a, 1.0 - b2);
        }
        let get = |q: usize| [0, 1, 2].map(|j| uv.get(c[j]).map_or(0.0, |x| x[q]));
        let mix = |v: [f32; 3]| v[0] * (1.0 - a - b2) + v[1] * a + v[2] * b2;
        let (u, v) = (mix(get(0)), mix(get(1)));
        if !u.is_finite() || !v.is_finite() {
            continue;
        }
        let px = tex.at_uv(u, v);
        let al = px[3] as f64 / 255.0;
        for q in 0..3 {
            let l = to_linear(px[q] as f32 / 255.0) as f64;
            sum[q] += l * al;
            flat[q] += l;
        }
        alpha += al;
        r.samples += 1;
    }
    if r.samples == 0 {
        return Err("no texel could be read in the time allowed".into());
    }
    let (s, w) = if alpha > 1e-3 { (sum, alpha) } else { (flat, r.samples as f64) };
    r.rgb = Some(s.map(|x| (to_srgb((x / w) as f32).clamp(0.0, 1.0) * 10000.0).round() / 10000.0));
    r.alpha = (alpha / r.samples as f64) as f32;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{decode, encode_dds, RgbaImage};
    use upfit_scene::{Material, Mesh, Node, NodeKind, SubMesh};

    fn header(w: u32, h: u32, flags: u32, fourcc: &[u8; 4], bits: u32, masks: [u32; 4]) -> Vec<u8> {
        let mut b = encode_dds(&RgbaImage::new(1, 1, [0; 4]))[..128].to_vec();
        let mut put = |o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(12, h);
        put(16, w);
        put(80, flags);
        put(88, bits);
        (0..4).for_each(|i| put(92 + i * 4, masks[i]));
        b[84..88].copy_from_slice(fourcc);
        b
    }

    #[test]
    fn single_texels_match_the_full_decode() {
        let mut img = RgbaImage::new(6, 5, [10, 20, 30, 255]);
        img.set(5, 4, [200, 100, 50, 128]);
        let d = encode_dds(&img);
        let r = TexelReader::new(&d).unwrap();
        for (x, y) in [(0, 0), (5, 4), (3, 2)] {
            assert_eq!(r.get(x, y), img.get(x, y));
        }
        // BC1 / BC3 with different blocks, against the texpresso decoder
        for (cc, n) in [(b"DXT1", 8), (b"DXT5", 16)] {
            let mut b = header(8, 8, 4, cc, 0, [0; 4]);
            b.extend((0..n * 4).map(|i| (i * 73 + 19) as u8));
            let (full, r) = (decode(&b).unwrap(), TexelReader::new(&b).unwrap());
            for y in 0..8 {
                for x in 0..8 {
                    let (p, q) = (full.get(x, y), r.get(x, y));
                    assert!((0..4).all(|i| p[i].abs_diff(q[i]) <= 1), "{x},{y}: {p:?} {q:?}");
                }
            }
        }
    }

    #[test]
    fn small_formats() {
        // R5G6B5, L8, A8, 16 bits per channel
        let mut b = header(1, 1, 0x40, &[0; 4], 16, [0xF800, 0x07E0, 0x001F, 0]);
        b.extend(0xF800u16.to_le_bytes());
        assert_eq!(TexelReader::new(&b).unwrap().get(0, 0), [255, 0, 0, 255]);
        let mut b = header(1, 1, 0x2_0000, &[0; 4], 8, [0xFF, 0, 0, 0]);
        b.push(90);
        assert_eq!(TexelReader::new(&b).unwrap().get(0, 0), [90, 90, 90, 255]);
        let mut b = header(1, 1, 0x2, &[0; 4], 8, [0, 0, 0, 0xFF]);
        b.push(7);
        assert_eq!(TexelReader::new(&b).unwrap().get(0, 0), [0, 0, 0, 7]);
        let mut b = header(1, 1, 0x4, &[36, 0, 0, 0], 64, [0; 4]);
        b.extend([0, 255, 0, 128, 0, 0, 0, 255]);
        assert_eq!(TexelReader::new(&b).unwrap().get(0, 0), [255, 128, 0, 255]);
        assert!(TexelReader::new(&b[..130]).is_err());
        assert!(TexelReader::new(b"DDS").is_err());
    }

    fn quad(uv: [[f32; 2]; 4]) -> Scene {
        let mut s = Scene { materials: vec![Material::named("a")], ..Default::default() };
        s.meshes.push(Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            uvs: vec![uv.to_vec()],
            indices: vec![0, 1, 2, 0, 2, 3],
            submeshes: vec![SubMesh { material: 0, start: 0, count: 6 }],
            ..Default::default()
        });
        s.add_node(Node { mesh: Some(0), ..Node::new("lens", NodeKind::Mesh) }, None);
        s
    }

    #[test]
    fn colour_under_the_faces() {
        // left half red, right half transparent blue
        let mut img = RgbaImage::new(16, 16, [255, 0, 0, 255]);
        (0..16).for_each(|y| (8..16).for_each(|x| img.set(x, y, [0, 0, 255, 0])));
        let d = encode_dds(&img);
        let run = |s: &Scene, o| surface_colours(s, &[0], &|_, _| true, &|_| Ok(0), &|_| Some(&d), o).remove(0);
        let left = run(&quad([[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]]), Default::default());
        assert_eq!((left.rgb, left.alpha, left.samples), (Some([1.0, 0.0, 0.0]), 1.0, 2048));
        // the whole texture: transparent texels do not colour the result
        let all = run(&quad([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]), Default::default());
        assert_eq!(all.rgb, Some([1.0, 0.0, 0.0]));
        assert!((all.alpha - 0.5).abs() < 0.02, "{}", all.alpha);
        // only transparent texels: still a colour, and UVs outside 0..1 wrap
        let right = run(&quad([[1.5, 0.0], [2.0, 0.0], [2.0, 1.0], [1.5, 1.0]]), Default::default());
        assert_eq!((right.rgb, right.alpha), (Some([0.0, 0.0, 1.0]), 0.0));
        // no time: said so
        let none = run(&quad([[0.0; 2]; 4]), SurfaceOptions { deadline: Some(Instant::now()), ..Default::default() });
        assert!(none.partial && none.rgb.is_none() && none.problem.is_some());
        let gone = surface_colours(&quad([[0.0; 2]; 4]), &[0], &|_, _| true, &|_| Err("no texture".into()), &|_| None, Default::default()).remove(0);
        assert_eq!(gone.problem.as_deref(), Some("no texture"));
    }
}
