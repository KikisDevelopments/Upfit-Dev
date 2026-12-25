//! Materials (port of z3d.py decode_material).
//!
//! Proven: str name, [CShaderMaterial: str shader], ..., texture stage records
//! `<u32 slot_bit><u32 texture_id> ...`, trailing user-props chunk = GTA shader
//! parameters. The middle block (colours, render states) is only partially
//! decoded; texture/preset references are found by scanning every byte
//! offset for a known id, exactly like the Python reference.

use crate::nodes::{decode_userprops, USERPROPS_HDR};
use crate::prim::{f32s, rstr, u32_at, R};
use std::collections::HashMap;

pub fn tex_slot_name(bits: u32) -> Option<&'static str> {
    Some(match bits {
        0x20 => "diffuse",
        0x40 => "diffuse2?",
        0x100 => "normal",
        0x400 => "dirt/diffuse2?",
        0x1000 => "specular",
        0x2000 => "environment",
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaterialTexture {
    /// byte offset of the texture id inside the material body
    pub offset: usize,
    pub slot_bits: Option<u32>,
    pub slot: Option<&'static str>,
    pub texture_id: u32,
    pub texture: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaterialPreset {
    pub offset: usize,
    pub preset_id: u32,
    pub preset: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaterialRec {
    pub id: u32,
    pub cls: String,
    pub version: Option<u32>,
    pub name: String,
    pub shader: Option<String>,
    /// UNPROVEN: first RGBA quad in [0,1] with a == 1 within 64 bytes after
    /// the header (rounded to 6 decimals like the Python reference).
    pub diffuse_guess: Option<[f64; 4]>,
    /// ZModeler material diffuse colour (RGBA) read at its fixed position: right
    /// after the name (+ shader) strings a CShaderMaterial (v0x03000900) has 3 header words
    /// `0, flags, 0` and then the colour block diffuse, ambient, specular, ... (4 x f32 each),
    /// followed by the specular power; a plain CMaterial (v0x03000000) has 4 zero words before
    /// it. `None` for other layouts (e.g. ZModeler 3.3 files). Unlike `diffuse_guess` this reads
    /// white (1,1,1,1) correctly (the guess returns (0,0,0,1) for it: it matches the misaligned
    /// quad `0, flags, 0, 1.0`).
    pub diffuse: Option<[f32; 4]>,
    /// ZModeler "Parameters: Alpha, Blend, Depth" (CShaderMaterial layout of
    /// [`Self::diffuse`]): `[source, destination, alpha clip threshold]` as D3D9 blend factors
    /// (1 = Zero, 2 = One, 5 = Source alpha, 6 = Inv. source alpha), read 19 words after the
    /// colour block start. Proven on the repo reference car sample: opaque vehicle_mesh materials store
    /// 2 / 1 ("No alpha blend"), every vehglass 5 / 6 ("Standard Alpha Blend"), clip 128 (the
    /// greyed default). `None` for other layouts.
    pub blend: Option<[u32; 3]>,
    pub shader_params: Vec<(String, String)>,
    pub textures: Vec<MaterialTexture>,
    pub presets: Vec<MaterialPreset>,
}

fn round6(x: f32) -> f64 {
    format!("{:.6}", x as f64).parse().unwrap_or(x as f64)
}

pub fn decode_material(
    id: u32,
    cls: &str,
    version: Option<u32>,
    b: &[u8],
    tex_ids: &HashMap<u32, String>,
    preset_ids: &HashMap<u32, String>,
) -> R<MaterialRec> {
    let (name, mut o) = rstr(b, 0)?;
    let mut shader = None;
    if cls == "rend::CShaderMaterial" {
        let (s, o2) = rstr(b, o)?;
        shader = Some(s);
        o = o2;
    }
    let mut diffuse_guess = None;
    let lim = (o + 64).min(b.len().saturating_sub(16));
    for p in o..lim {
        let f = f32s::<4>(b, p)?;
        if f.iter().all(|&x| (0.0..=1.0).contains(&x)) && f[3] == 1.0 && f[..3].iter().any(|&x| x != 0.0) {
            diffuse_guess = Some([round6(f[0]), round6(f[1]), round6(f[2]), round6(f[3])]);
            break;
        }
    }
    let diffuse = decode_diffuse(b, o, cls);
    let blend = decode_blend(b, o, cls);
    let mut end = b.len();
    let mut shader_params = Vec::new();
    if let Some(i) = rfind(b, USERPROPS_HDR) {
        let (p, _) = decode_userprops(b, i)?;
        shader_params = p.into_iter().map(|p| (p.key, p.value)).collect();
        end = i;
    }
    let mut textures = Vec::new();
    let mut presets = Vec::new();
    let mut k = o;
    while k + 3 < end {
        let v = u32_at(b, k)?;
        if let Some(t) = tex_ids.get(&v) {
            let slot_bits = if k >= 4 { Some(u32_at(b, k - 4)?) } else { None };
            textures.push(MaterialTexture {
                offset: k,
                slot_bits,
                slot: slot_bits.and_then(tex_slot_name),
                texture_id: v,
                texture: t.clone(),
            });
        } else if let Some(p) = preset_ids.get(&v) {
            presets.push(MaterialPreset { offset: k, preset_id: v, preset: p.clone() });
        }
        k += 1;
    }
    Ok(MaterialRec {
        id,
        cls: cls.to_string(),
        version,
        name,
        shader,
        diffuse_guess,
        diffuse,
        blend,
        shader_params,
        textures,
        presets,
    })
}

/// See [`MaterialRec::blend`].
fn decode_blend(b: &[u8], o: usize, cls: &str) -> Option<[u32; 3]> {
    if cls != "rend::CShaderMaterial" {
        return None;
    }
    let w = |k: usize| u32_at(b, o + 4 * k).ok();
    (w(0)? == 0 && w(1)? < 0x10000 && w(2)? == 0).then_some(())?;
    let (s, d, c) = (w(22)?, w(23)?, w(24)?);
    ((1..=13).contains(&s) && (1..=13).contains(&d) && c <= 255).then_some([s, d, c])
}

/// See [`MaterialRec::diffuse`].
fn decode_diffuse(b: &[u8], o: usize, cls: &str) -> Option<[f32; 4]> {
    let w = |k: usize| u32_at(b, o + 4 * k).ok();
    let at = if cls == "rend::CShaderMaterial" {
        // 0, flags (small), 0
        (w(0)? == 0 && w(1)? < 0x10000 && w(2)? == 0).then_some(12)?
    } else {
        (w(0)? == 0 && w(1)? == 0 && w(2)? == 0 && w(3)? == 0).then_some(16)?
    };
    let f = f32s::<4>(b, o + at).ok()?;
    f.iter().all(|x| (0.0..=1.0).contains(x)).then_some(f)
}

fn rfind(h: &[u8], n: &[u8]) -> Option<usize> {
    if h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).rev().find(|&i| &h[i..i + n.len()] == n)
}
