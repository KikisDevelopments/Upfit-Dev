//! Measurements of exported / vanilla files (shared by `health_report_files`,
//! `health_report_with_export` and the corpus example `health_corpus`).

use super::{BufferHealth, CollisionHealth, TextureHealth};

/// Numbers of one `.yft`.
#[derive(Debug, Clone, Default)]
pub struct YftMeasure {
    /// Drawable LOD slot (0 = High .. 3 = VLow) -> (triangles, vertices, geometries).
    pub slots: [(usize, usize, usize); 4],
    pub shaders: usize,
    pub bones: Vec<String>,
    pub buffers: Vec<BufferHealth>,
    pub collision: CollisionHealth,
}

pub fn measure_yft(bytes: &[u8], label: &str) -> Result<YftMeasure, String> {
    let y = upfit_rage::Yft::read(bytes).map_err(|e| format!("{label}: {e}"))?;
    let d = y.drawable().ok_or_else(|| format!("{label}: no drawable"))?;
    let mut m = YftMeasure { shaders: d.shaders().len(), bones: d.bones().iter().map(|b| b.name.clone()).collect(), ..Default::default() };
    const SLOT: [&str; 4] = ["High", "Med", "Low", "VLow"];
    for i in 0..4 {
        let mut gi = 0;
        for model in d.lod_models(i) {
            for g in &model.geometries {
                // a locked file hides this count; the index count is always there
                m.slots[i].0 += if g.triangle_count != 0 { g.triangle_count } else { g.index_count / 3 } as usize;
                m.slots[i].1 += g.vertices() as usize;
                m.slots[i].2 += 1;
                let (vb, stride) = g.vertex_buffer.as_ref().map(|v| (v.data.len() as u64, v.stride as usize)).unwrap_or((0, g.vertex_stride as usize));
                let ib = g.index_buffer.as_ref().map(|b| b.index_count as u64 * 2).unwrap_or(g.index_count as u64 * 2);
                let shader = d.shaders().get(g.shader_index as usize).map(|s| format!("shader {:08x}", s.name_hash)).unwrap_or_default();
                m.buffers.push(BufferHealth { geometry: format!("{label} {} #{gi} {shader}", SLOT[i]), vertices: g.vertices() as usize, vertex_stride: stride, vertex_bytes: vb, index_bytes: ib });
                gi += 1;
            }
        }
    }
    if let Some(pl) = y.fragment.physics.as_ref().and_then(|p| p.lods[0].as_ref()) {
        if let Some(b) = &pl.bound {
            for c in b.children() {
                if let Some(cb) = &c.bound {
                    m.collision.bounds += 1;
                    if let Some(g) = cb.geometry() {
                        m.collision.polygons += g.polygons.len();
                    }
                }
            }
        }
    }
    Ok(m)
}

pub fn measure_ytd(bytes: &[u8], label: &str) -> Result<Vec<TextureHealth>, String> {
    let t = upfit_rage::Ytd::read(bytes).map_err(|e| format!("{label}: {e}"))?;
    Ok(t.dictionary
        .textures
        .iter()
        .map(|x| texture_health(x.name(), x.width as u32, x.height as u32, &x.format_name, x.levels as u32, x.data.len() as u64))
        .collect())
}

pub fn texture_health(name: &str, w: u32, h: u32, format: &str, mips: u32, bytes: u64) -> TextureHealth {
    TextureHealth {
        name: name.to_string(),
        width: w,
        height: h,
        format: format.to_string(),
        mips,
        bytes,
        oversized: false,
        non_power_of_two: !(w.is_power_of_two() && h.is_power_of_two()),
        // uncompressed vanilla textures are single-level by design; only a
        // block-compressed texture bigger than a mip tail is expected to carry mips
        no_mips: mips <= 1 && w.max(h) > 16 && is_block_compressed(format),
    }
}

/// DXT / BC formats (by name as `upfit_rage` / the z3d decoder print them).
pub fn is_block_compressed(format: &str) -> bool {
    let f = format.to_ascii_uppercase();
    f.contains("DXT") || f.contains("BC") || f.contains("ATI")
}
