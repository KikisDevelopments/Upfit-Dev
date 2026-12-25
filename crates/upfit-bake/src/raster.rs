//! UV-space rasteriser shared by AO texture bakes and render-to-texture: every texel whose
//! centre lies inside a triangle's UV footprint gets that triangle + barycentric weights.
//! UV convention: DirectX (u right, v down, v = 0 is the top row), as GTA stores it. UVs
//! outside 0..1 are wrapped into the tile (a part tiled several times is an overlap).

use crate::{UvOverlap, BakeError};

/// One covered texel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Index into the caller's target list.
    pub target: u32,
    /// Triangle index in that target's mesh.
    pub tri: u32,
    pub bary: [f32; 3],
}

/// Raster result.
#[derive(Debug, Clone, Default)]
pub struct Coverage {
    pub width: u32,
    pub height: u32,
    /// First hit per texel (`None` = empty).
    pub first: Vec<Option<Hit>>,
    /// Further hits of overlapping texels (texel index, hit), kept only when overlaps are allowed.
    pub extra: Vec<(u32, Hit)>,
    pub overlaps: Vec<UvOverlap>,
    /// (node name, faces) skipped because their UVs span more than one texture tile.
    pub tiled: Vec<(String, usize)>,
}

/// Barycentric margin below which a texel centre counts as "on the shared edge" of two
/// neighbouring triangles rather than inside both.
const EDGE: f32 = 1e-3;

/// Rasterise. `tris(target)` yields (triangle index, three UVs) for each target; `names` are the
/// targets' node names and `nodes` their node indices (for the overlap report).
pub fn rasterise(width: u32, height: u32, targets: &[(usize, String, Vec<[[f32; 2]; 3]>)], keep_overlaps: bool) -> Result<Coverage, BakeError> {
    let (w, h) = (width as usize, height as usize);
    let mut cov = Coverage { width, height, first: vec![None; w * h], ..Default::default() };
    // overlap bookkeeping per (target a, target b)
    let mut ov: std::collections::BTreeMap<(u32, u32), (usize, Vec<(u32, u32)>)> = Default::default();
    // extra hits kept for averaging are capped at one per texel (memory and time stay bounded on
    // heavily overlapping parts)
    let extra_cap = w * h;
    let mut tiled: Vec<usize> = vec![0; targets.len()];
    for (ti, (_, _, tris)) in targets.iter().enumerate() {
        for (fi, uv) in tris.iter().enumerate() {
            // a face whose UVs span more than one tile repeats the texture (tiling): it has no
            // unique texels to bake into
            let span_u = uv.iter().map(|q| q[0]).fold(f32::MIN, f32::max) - uv.iter().map(|q| q[0]).fold(f32::MAX, f32::min);
            let span_v = uv.iter().map(|q| q[1]).fold(f32::MIN, f32::max) - uv.iter().map(|q| q[1]).fold(f32::MAX, f32::min);
            if !(span_u <= 1.0 + 1e-4 && span_v <= 1.0 + 1e-4) {
                tiled[ti] += 1;
                continue;
            }
            // wrap the triangle into the 0..1 tile by its centroid (a corner sitting exactly on
            // 1.0 must not shift the whole triangle out of the tile)
            let du = ((uv[0][0] + uv[1][0] + uv[2][0]) / 3.0).floor();
            let dv = ((uv[0][1] + uv[1][1] + uv[2][1]) / 3.0).floor();
            let p: [[f32; 2]; 3] = uv.map(|q| [(q[0] - du) * width as f32, (q[1] - dv) * height as f32]);
            let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
            if !area.is_finite() || area.abs() < 1e-12 {
                continue;
            }
            let minx = p.iter().map(|q| q[0]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
            let maxx = p.iter().map(|q| q[0]).fold(f32::MIN, f32::max).ceil().min(width as f32) as i64;
            let miny = p.iter().map(|q| q[1]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
            let maxy = p.iter().map(|q| q[1]).fold(f32::MIN, f32::max).ceil().min(height as f32) as i64;
            for y in miny..maxy {
                for x in minx..maxx {
                    let c = [x as f32 + 0.5, y as f32 + 0.5];
                    let w0 = ((p[1][0] - c[0]) * (p[2][1] - c[1]) - (p[2][0] - c[0]) * (p[1][1] - c[1])) / area;
                    let w1 = ((p[2][0] - c[0]) * (p[0][1] - c[1]) - (p[0][0] - c[0]) * (p[2][1] - c[1])) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 {
                        continue;
                    }
                    let hit = Hit { target: ti as u32, tri: fi as u32, bary: [w0.max(0.0), w1.max(0.0), w2.max(0.0)] };
                    let idx = y as usize * w + x as usize;
                    match cov.first[idx] {
                        None => cov.first[idx] = Some(hit),
                        Some(prev) => {
                            let inside = |b: [f32; 3]| b.iter().all(|&v| v > EDGE);
                            if inside(prev.bary) && inside(hit.bary) {
                                let key = (prev.target.min(hit.target), prev.target.max(hit.target));
                                let e = ov.entry(key).or_default();
                                e.0 += 1;
                                if e.1.len() < 8 {
                                    e.1.push((prev.tri, hit.tri));
                                }
                                if keep_overlaps && cov.extra.len() < extra_cap {
                                    cov.extra.push((idx as u32, hit));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    cov.tiled = targets.iter().zip(&tiled).filter(|(_, &n)| n > 0).map(|((_, name, _), &n)| (name.clone(), n)).collect();
    for ((a, b), (texels, examples)) in ov {
        let (an, bn) = (&targets[a as usize], &targets[b as usize]);
        cov.overlaps.push(UvOverlap {
            node: an.0,
            name: an.1.clone(),
            texels,
            examples: if a == b { examples } else { Vec::new() },
            with: if a == b { Vec::new() } else { vec![bn.1.clone()] },
        });
    }
    Ok(cov)
}

/// Grow covered texels outward by `padding` pixels (each step: an empty texel next to filled
/// ones takes their average). Deterministic.
pub fn dilate(pixels: &mut [[f32; 4]], filled: &mut [bool], width: u32, height: u32, padding: u32) {
    let (w, h) = (width as i64, height as i64);
    for _ in 0..padding {
        let mut add: Vec<(usize, [f32; 4])> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if filled[i] {
                    continue;
                }
                let mut acc = [0f32; 4];
                let mut n = 0;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (nx, ny) = (x + dx, y + dy);
                        if (dx != 0 || dy != 0) && nx >= 0 && ny >= 0 && nx < w && ny < h {
                            let j = (ny * w + nx) as usize;
                            if filled[j] {
                                for k in 0..4 {
                                    acc[k] += pixels[j][k];
                                }
                                n += 1;
                            }
                        }
                    }
                }
                if n > 0 {
                    add.push((i, acc.map(|v| v / n as f32)));
                }
            }
        }
        if add.is_empty() {
            break;
        }
        for (i, v) in add {
            pixels[i] = v;
            filled[i] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_halves_do_not_overlap_but_a_copy_does() {
        let quad = vec![[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], [[0.0, 0.0], [1.0, 1.0], [0.0, 1.0]]];
        let c = rasterise(16, 16, &[(0, "a".into(), quad.clone())], false).unwrap();
        assert!(c.overlaps.is_empty());
        assert_eq!(c.first.iter().filter(|x| x.is_some()).count(), 256);
        let mut twice = quad.clone();
        twice.extend(quad);
        let c = rasterise(16, 16, &[(0, "a".into(), twice)], false).unwrap();
        assert_eq!(c.overlaps.len(), 1);
        assert!(c.overlaps[0].texels > 200);
    }
}
