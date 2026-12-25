//! Colour ("rainbow") livery template (WildFyr "Create Rainbow Templates" and "How to
//! render colourful templates"): every painted face at its place on the livery sheet,
//! coloured by the direction it faces on the car, with the wireframe multiplied on top. A painter
//! sees which area is a side, the roof or the rear. Axes as in the guide's object-space bake: X to
//! the car's right = red, Y to the front = green, Z up = blue.

use glam::{Mat3, Vec3};
use upfit_scene::Scene;

use super::{layout_rgba, shader_uv, LayoutOptions, UvRole};
use crate::{node_mesh, MeshError};

/// The three pictures, RGBA8, rows top-down.
pub struct ColourTemplate {
    pub size: u32,
    /// Direction colours, transparent where nothing is mapped.
    pub normals: Vec<u8>,
    /// Black lines on transparent.
    pub wire: Vec<u8>,
    /// `wire` multiplied over `normals`.
    pub combined: Vec<u8>,
    pub faces: usize,
    /// Share of the sheet that is covered.
    pub covered: f32,
}

/// `(material, UV channel)` of every material whose shader has a livery (second diffuse) texture.
pub fn livery_materials(scene: &Scene) -> Vec<(usize, u8)> {
    let mut v = vec![];
    for (i, m) in scene.materials.iter().enumerate() {
        let Some(u) = m.shader.as_deref().and_then(shader_uv) else { continue };
        if let Some(s) = u.samplers.iter().find(|s| s.2 == UvRole::Livery) {
            v.push((i, s.1));
        }
    }
    v
}

/// Draw the livery faces of `nodes`.
pub fn colour_template(scene: &Scene, nodes: &[usize], size: u32) -> Result<ColourTemplate, MeshError> {
    if !(16..=8192).contains(&size) {
        return Err(MeshError::Invalid("template size must be 16..8192 pixels".into()));
    }
    let mats = livery_materials(scene);
    let n = size as usize;
    let mut normals = vec![0u8; n * n * 4];
    let mut wire = vec![0u8; n * n * 4];
    let mut faces = 0;
    for &node in nodes {
        let (_, m) = node_mesh(scene, node)?;
        let w = Mat3::from_mat4(scene.world_transform(node));
        let turn = if w.determinant().abs() > 1e-12 { w.inverse().transpose() } else { w };
        for &(mat, ch) in &mats {
            let Some(uv) = m.uvs.get(ch as usize).or(m.uvs.last()) else { continue };
            let mut any = false;
            for sm in m.submeshes.iter().filter(|s| s.material == mat && s.count > 0) {
                for t in m.indices[sm.start as usize..(sm.start + sm.count) as usize].chunks_exact(3) {
                    let i = [t[0] as usize, t[1] as usize, t[2] as usize];
                    let p = i.map(|k| Vec3::from(m.positions[k]));
                    let flat = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                    let nr = i.map(|k| turn * m.normals.as_ref().and_then(|v| v.get(k)).map_or(flat, |v| Vec3::from(*v)));
                    raster(&mut normals, n, i.map(|k| uv[k]), nr);
                    faces += 1;
                    any = true;
                }
            }
            if any {
                let o = LayoutOptions { size: [size, size], background: [0; 4], fill: None, outline: [0, 0, 0, 255], seam: None, all_edges: true, material: Some(mat), ..Default::default() };
                let l = layout_rgba(scene, &[node], ch.min(m.uvs.len() as u8 - 1), &o)?;
                for (a, b) in wire.chunks_exact_mut(4).zip(l.chunks_exact(4)) {
                    a[3] = a[3].max(b[3]);
                }
            }
        }
    }
    let mut combined = normals.clone();
    for (c, l) in combined.chunks_exact_mut(4).zip(wire.chunks_exact(4)) {
        let a = l[3] as u32;
        (0..3).for_each(|k| c[k] = (c[k] as u32 * (255 - a) / 255) as u8);
        c[3] = c[3].max(l[3]);
    }
    let covered = normals.chunks_exact(4).filter(|p| p[3] > 0).count() as f32 / (n * n) as f32;
    Ok(ColourTemplate { size, normals, wire, combined, faces, covered })
}

/// Direction in ZModeler axes -> colour (GTA axes: X right, Y front, Z up).
pub fn direction_colour(v: Vec3) -> [u8; 4] {
    let g = Vec3::new(-v.x, -v.z, v.y).normalize_or_zero();
    let c = |x: f32| ((x * 0.5 + 0.5) * 255.0).round() as u8;
    [c(g.x), c(g.y), c(g.z), 255]
}

fn raster(px: &mut [u8], n: usize, uv: [[f32; 2]; 3], nr: [Vec3; 3]) {
    let p = uv.map(|u| [u[0] * n as f32, u[1] * n as f32]);
    if p.iter().flatten().any(|x| !x.is_finite()) {
        return;
    }
    let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    if area.abs() < 1e-6 {
        return;
    }
    let lo = |k: usize| p.iter().map(|q| q[k]).fold(f32::MAX, f32::min).floor().clamp(0.0, n as f32) as usize;
    let hi = |k: usize| p.iter().map(|q| q[k]).fold(f32::MIN, f32::max).ceil().clamp(0.0, n as f32) as usize;
    for y in lo(1)..hi(1) {
        for x in lo(0)..hi(0) {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let e = |a: [f32; 2], b: [f32; 2]| ((b[0] - a[0]) * (fy - a[1]) - (b[1] - a[1]) * (fx - a[0])) / area;
            let w = [e(p[1], p[2]), e(p[2], p[0]), e(p[0], p[1])];
            if w.iter().all(|v| *v >= -1e-4) {
                let c = direction_colour(nr[0] * w[0] + nr[1] * w[1] + nr[2] * w[2]);
                px[(y * n + x) * 4..][..4].copy_from_slice(&c);
            }
        }
    }
}

/// RGBA8 -> PNG bytes.
pub fn png_bytes(px: &[u8], size: u32) -> Result<Vec<u8>, MeshError> {
    let bad = |e: png::EncodingError| MeshError::Invalid(format!("png: {e}"));
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(bad)?;
    w.write_image_data(px).map_err(bad)?;
    w.finish().map_err(bad)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::{Material, Mesh, Node, NodeKind, SubMesh};

    #[test]
    fn faces_land_on_the_livery_channel_in_their_colour() {
        let mut s = Scene::default();
        for sh in ["vehicle_paint3", "vehicle_mesh"] {
            let mut m = Material::named(sh);
            m.shader = Some(sh.into());
            s.materials.push(m);
        }
        assert_eq!(livery_materials(&s), [(0, 1)]);
        let mut m = Mesh::default();
        // a face looking up, and one of another material that must not show
        m.positions = vec![[0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 1.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        m.normals = Some(vec![[0.0, 1.0, 0.0]; 6]);
        m.uvs = vec![vec![[0.9, 0.9]; 6], vec![[0.0, 0.0], [0.5, 0.0], [0.0, 0.5], [0.5, 0.5], [1.0, 0.5], [0.5, 1.0]]];
        m.indices = vec![0, 1, 2, 3, 4, 5];
        m.submeshes = vec![SubMesh { material: 0, start: 0, count: 3 }, SubMesh { material: 1, start: 3, count: 3 }];
        s.meshes.push(m);
        let mut n = Node::new("roof", NodeKind::Mesh);
        n.mesh = Some(0);
        s.add_node(n, None);
        let t = colour_template(&s, &[0], 64).unwrap();
        let at = |p: &[u8], x: usize, y: usize| <[u8; 4]>::try_from(&p[(y * 64 + x) * 4..][..4]).unwrap();
        assert_eq!(t.faces, 1);
        // up = blue
        assert_eq!(at(&t.normals, 5, 5), [128, 128, 255, 255]);
        assert_eq!(at(&t.combined, 5, 5), [128, 128, 255, 255]);
        assert_eq!(at(&t.normals, 40, 40)[3], 0);
        assert!((t.covered - 0.125).abs() < 0.02);
        // the long edge runs through (16, 16): dark in the combined picture, by as much as the line is there
        let (l, c) = (15..=16).flat_map(|y| (15..=16).map(move |x| (x, y))).map(|(x, y)| (at(&t.wire, x, y)[3], at(&t.combined, x, y))).max_by_key(|v| v.0).unwrap();
        assert!(l > 120 && (c[2] as i32) <= 256 - l as i32, "{l} {c:?}");
        // the car's left side (+X here) is the low end of red, its front (-Z) the high end of green
        assert_eq!(direction_colour(Vec3::X)[0], 0);
        assert_eq!(direction_colour(-Vec3::Z)[1], 255);
        assert_eq!(&png_bytes(&t.combined, 64).unwrap()[1..4], b"PNG");
        assert!(colour_template(&s, &[0], 9000).is_err());
    }
}
