//! Breakable vehicle glass: the fragment's `VehicleGlassWindows` block.
//!
//! Rules measured on the 1,548 vanilla `.yft` and a ZModeler export of the reference car:
//! * Only the base `<name>.yft` carries the block (686/774 base files, 0/774 `_hi`; the author's
//!   `reference_hi.yft` has none). Every base file with a glass-material physics child has one.
//! * One window per physics child whose bound is entirely car glass (materials 120-123):
//!   4,643/4,646 such children; 17/19 children mixing glass with body material get none.
//!   Windows are sorted by `item_id` = physics child index (686/686 files).
//! * `unk_ushort1` = index (in the High LOD model) of the `vehicle_vehglass` geometry holding the
//!   window's vertices (4,645/4,645; vanilla merges all outer glass into one geometry, so most
//!   windows of a car name the same index).
//! * Two window forms. "Placeholder" (436 vanilla windows incl. 244 bulletproof 123 parts, and
//!   all 10 of the author's): 1x1, no shatter rows, projection all zero except row 3 =
//!   (0.5, 0.5, 0, 0.5), data min/max 0, flags (0, 2). The window breaks but leaves no
//!   residual glass on the frame (Sollumz "Simple" mode). "Mapped" (4,209 windows, never on
//!   123): a shatter map whose projection is derived from the glass vertices by
//!   [`derive_projection`] (median residual 0.007 px vs vanilla).
//!
//! The exporter writes placeholders - the form the author's working file uses (glass shatters
//! in game) and vanilla accepts on every glass type. Generating real shatter maps needs the
//! map value rule (a smooth field that is NOT a plain distance-to-edge ramp).

use glam::{DVec3, Vec3};
use upfit_rage::fragment::{VehicleGlassWindows, VehicleWindow};

use crate::mesh::{stride_of, GeoOut};
use crate::yft::{BoundOut, ChildOut, ShaderOut};

/// Collision materials of car glass (Sollumz order): weak, medium, strong, bulletproof.
pub const GLASS_MATERIALS: std::ops::RangeInclusive<u8> = 120..=123;
/// Cracks texture tiling ZModeler writes on every window of the author's export (vanilla
/// windows vary per part, median 2.19).
pub const PLACEHOLDER_TILING: f32 = 2.345;
/// Shatter-map pixels per metre (vanilla minimum; each axis is rounded up so the glass spans an
/// integer number of pixels).
pub const PIXELS_PER_METRE: f64 = 40.0;
/// Empty-pixel border vanilla leaves around the glass before cropping.
pub const MAP_MARGIN: f64 = 1.5;

/// True when every polygon of the child's bound is car glass (vanilla rule for a window).
pub fn child_is_glass(c: &ChildOut) -> bool {
    match &c.bound {
        BoundOut::Geometry(g) => {
            !g.tri_mat.is_empty() && g.tri_mat.iter().all(|&m| g.materials.get(m as usize).is_some_and(|w| GLASS_MATERIALS.contains(&((w & 0xFF) as u8))))
        }
        _ => GLASS_MATERIALS.contains(&c.material),
    }
}

/// Positions of the vertices of `g` skinned to `bone` (blend index byte 2, identity palette as
/// the exporter writes it).
pub fn bone_positions(g: &GeoOut, bone: usize) -> Vec<Vec3> {
    let stride = g.stride as usize;
    if stride == 0 || g.flags & 1 == 0 {
        return Vec::new();
    }
    let bi = (g.flags & 0x4 != 0).then(|| stride_of(g.flags & 0x3));
    let mut out = Vec::new();
    for v in 0..g.vertex_count {
        let o = v * stride;
        let Some(rec) = g.vertices.get(o..o + stride) else { break };
        let on_bone = match bi {
            Some(b) => rec[b + 2] as usize == bone,
            None => bone == 0,
        };
        if on_bone {
            let f = |k: usize| f32::from_le_bytes(rec[4 * k..4 * k + 4].try_into().unwrap());
            out.push(Vec3::new(f(0), f(1), f(2)));
        }
    }
    out
}

/// The vanilla placeholder window (no shatter map) for physics child `item_id` whose glass is in
/// High-LOD geometry `geometry`.
pub fn placeholder_window(item_id: u16, geometry: u16, tiling: f32) -> VehicleWindow {
    let mut projection = [[0f32; 4]; 4];
    projection[3] = [0.5, 0.5, 0.0, 0.5];
    VehicleWindow {
        offset: 0,
        projection,
        item_id,
        unk_ushort1: geometry,
        shatter_map_width: 1,
        shatter_map_rows: 1,
        item_data_byte_length: 0,
        unk_ushort3: 0,
        unk_uint2: 0,
        unk_uint3: 0,
        data_min: 0.0,
        data_max: 0.0,
        unk_ushort4: 0,
        unk_ushort5: 2,
        cracks_texture_tiling: tiling,
        unk_uint4: 0,
        unk_uint5: 0,
        row_offsets: Vec::new(),
        rows: Vec::new(),
        padding: Vec::new(),
    }
}

/// Plan the windows of one fragment: one placeholder per all-glass child that has
/// `vehicle_vehglass` vertices on its bone in the High model `high`. Returns the windows (sorted
/// by child index) and the glass children skipped for lack of such geometry.
pub fn plan_windows(children: &[ChildOut], high: &[GeoOut], shaders: &[ShaderOut]) -> (Vec<VehicleWindow>, Vec<usize>) {
    let is_vehglass = |g: &GeoOut| shaders.get(g.shader as usize).is_some_and(|s| s.template.name.as_deref() == Some("vehicle_vehglass"));
    let mut windows = Vec::new();
    let mut skipped = Vec::new();
    for (i, c) in children.iter().enumerate() {
        if !child_is_glass(c) {
            continue;
        }
        match high.iter().position(|g| is_vehglass(g) && !bone_positions(g, c.bone).is_empty()) {
            Some(gi) => windows.push(placeholder_window(i as u16, gi as u16, PLACEHOLDER_TILING)),
            None => skipped.push(i),
        }
    }
    (windows, skipped)
}

/// Serialized `VehicleGlassWindows` block (vanilla layout) for the planned windows, or `None`.
pub fn windows_block(windows: Vec<VehicleWindow>) -> Option<Vec<u8>> {
    if windows.is_empty() {
        return None;
    }
    Some(VehicleGlassWindows::from_windows(windows).block.bytes)
}

/// A shatter-map projection derived from the window's glass vertices (model space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    /// Rows as stored: `pixel = p.x * m[0] + p.y * m[1] + p.z * m[2] + m[3]` (x = column,
    /// y = row, z = metres off the glass mid-plane). `m[3][3]` is written as 1 (vanilla stores
    /// an unexplained value there, CodeWalker notes the game ignores it).
    pub matrix: [[f32; 4]; 4],
    /// Uncropped map size (glass extent + 1.5 px border each side).
    pub width: u16,
    pub rows: u16,
}

/// Vanilla projection rule (fitted on 4,209 mapped windows):
/// * normal `n` = least-variance axis of the vertices (PCA), signed so its largest component is
///   negative (4,209/4,209);
/// * column axis `u = normalize(Z x n)` (4,175/4,209; the rest are near-horizontal helicopter
///   glass), row axis `v = u x n` (4,183/4,209) - rows run downwards;
/// * per axis the glass extent `e` maps to `N = floor(40 e) + 1` whole pixels (scale `N / e`,
///   4,209/4,209 within float noise), offset so the glass starts 1.5 px in; vanilla then crops
///   empty border rows/columns (integer shifts of the offset);
/// * depth column = `n` (unit, metres), offset so the glass mid-plane is 0 (symmetric range).
pub fn derive_projection(points: &[Vec3]) -> Option<Projection> {
    if points.len() < 3 {
        return None;
    }
    let pts: Vec<DVec3> = points.iter().map(|p| p.as_dvec3()).collect();
    let c = pts.iter().copied().sum::<DVec3>() / pts.len() as f64;
    let mut cov = [[0f64; 3]; 3];
    for p in &pts {
        let d = *p - c;
        let a = d.to_array();
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += a[i] * a[j];
            }
        }
    }
    let mut n = smallest_eigenvector(cov);
    let a = n.abs();
    let k = if a.x >= a.y && a.x >= a.z { 0 } else if a.y >= a.z { 1 } else { 2 };
    if n.to_array()[k] > 0.0 {
        n = -n;
    }
    let mut u = DVec3::Z.cross(n);
    if u.length() < 1e-6 {
        u = DVec3::X.cross(n);
    }
    let u = u.normalize();
    let v = u.cross(n);
    let mut m = [[0f32; 4]; 4];
    let mut dims = [0u16; 2];
    for (ax, dir) in [u, v].into_iter().enumerate() {
        let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.dot(dir)), hi.max(p.dot(dir))));
        let e = hi - lo;
        let px = (e * PIXELS_PER_METRE + 1e-4).floor() + 1.0;
        let s = if e > 1e-6 { px / e } else { PIXELS_PER_METRE };
        for r in 0..3 {
            m[r][ax] = (dir.to_array()[r] * s) as f32;
        }
        m[3][ax] = (MAP_MARGIN - lo * s) as f32;
        dims[ax] = (px as u16).saturating_add(3);
    }
    let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.dot(n)), hi.max(p.dot(n))));
    for r in 0..3 {
        m[r][2] = n.to_array()[r] as f32;
    }
    m[3][2] = (-(lo + hi) * 0.5) as f32;
    m[3][3] = 1.0;
    Some(Projection { matrix: m, width: dims[0], rows: dims[1] })
}

/// Apply a stored projection (row-vector convention) to a point.
pub fn project(m: &[[f32; 4]; 4], p: Vec3) -> Vec3 {
    Vec3::new(
        p.x * m[0][0] + p.y * m[1][0] + p.z * m[2][0] + m[3][0],
        p.x * m[0][1] + p.y * m[1][1] + p.z * m[2][1] + m[3][1],
        p.x * m[0][2] + p.y * m[1][2] + p.z * m[2][2] + m[3][2],
    )
}

/// Eigenvector of the smallest eigenvalue of a symmetric 3x3 matrix (cyclic Jacobi).
fn smallest_eigenvector(mut a: [[f64; 3]; 3]) -> DVec3 {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..50 {
        let off = a[0][1].abs() + a[0][2].abs() + a[1][2].abs();
        if off < 1e-18 {
            break;
        }
        for (p, q) in [(0usize, 1usize), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-30 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let t = if theta == 0.0 { 1.0 } else { t };
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in v.iter_mut() {
                let (vp, vq) = (row[p], row[q]);
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    let k = (0..3).min_by(|&i, &j| a[i][i].partial_cmp(&a[j][j]).unwrap()).unwrap();
    DVec3::new(v[0][k], v[1][k], v[2][k]).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_block_layout() {
        // two placeholders: header 16 + table 2 x 8, windows 112 B each, round-trips the reader
        let b = windows_block(vec![placeholder_window(5, 25, PLACEHOLDER_TILING), placeholder_window(6, 25, PLACEHOLDER_TILING)]).unwrap();
        let v = VehicleGlassWindows::parse(&b).unwrap();
        assert_eq!(v.total_length as usize, b.len());
        assert_eq!(b.len(), 16 + 2 * 8 + 2 * 112);
        assert_eq!(v.windows.len(), 2);
        assert_eq!(v.windows[1].item_id, 6);
        assert_eq!(v.windows[0].projection[3], [0.5, 0.5, 0.0, 0.5]);
        assert_eq!(v.to_bytes(), b);
        // odd count: zero pad entry keeps the first window 16-aligned
        let b = windows_block(vec![placeholder_window(1, 2, 1.0)]).unwrap();
        assert_eq!(b.len(), 16 + 2 * 8 + 112);
        assert_eq!(VehicleGlassWindows::parse(&b).unwrap().windows[0].offset, 32);
    }

    #[test]
    fn projection_of_a_side_window() {
        // flat 0.8 m x 0.4 m pane in the plane x = 0.9 (a side window)
        let mut pts = Vec::new();
        for i in 0..=8 {
            for j in 0..=4 {
                let y = -0.4 + 0.1 * i as f32;
                let z = 0.5 + 0.1 * j as f32;
                pts.push(Vec3::new(0.9, y, z));
            }
        }
        let p = derive_projection(&pts).unwrap();
        // normal = -X (dominant component negative), columns along Z x n = -Y, rows downwards
        assert!((p.matrix[0][2] + 1.0).abs() < 1e-5, "{:?}", p.matrix);
        assert_eq!((p.width, p.rows), (33 + 3, 17 + 3));
        let a = project(&p.matrix, Vec3::new(0.9, 0.4, 0.9));
        let b = project(&p.matrix, Vec3::new(0.9, -0.4, 0.5));
        assert!((a.x - 1.5).abs() < 1e-3 && (a.y - 1.5).abs() < 1e-3, "{a}");
        assert!((b.x - 34.5).abs() < 1e-3 && (b.y - 18.5).abs() < 1e-3, "{b}");
        assert!(a.z.abs() < 1e-5);
    }
}
