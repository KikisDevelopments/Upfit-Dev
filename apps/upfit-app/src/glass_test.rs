//! Offscreen regression test for glass drawing (no sample files needed).
//!
//! A hand-made scene: an opaque red quad behind a glass quad (`vehicle_vehglass`) whose diffuse
//! texture is solid black (alpha 255, like the black frit border of a windscreen) on its left
//! half and a light tint (alpha 40) on its right half. Rendered with the real viewport pipelines
//! and read back. In older versions the glass ignored its texture and drew one colour at 55 %
//! for the whole pane, so the red quad showed through the black border.

use eframe::egui_wgpu;
use eframe::wgpu;
use glam::{Mat4, Vec3};

use crate::renderer::{DrawState, FrameParams, ViewportRenderer};
use crate::scene::{Draw, MatKind, Material, Scene, TexInfo, Vertex};
use crate::textures::Prepared;

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

pub fn render_state() -> Option<egui_wgpu::RenderState> {
    // the tests run on several threads; one device at a time is created
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let fmt = wgpu::TextureFormat::Rgba8Unorm;
    let renderer = egui_wgpu::Renderer::new(&device, fmt, egui_wgpu::RendererOptions { msaa_samples: 1, depth_stencil_format: None, dithering: false, predictable_texture_filtering: false });
    Some(egui_wgpu::RenderState {
        available_adapters: vec![adapter.clone()],
        adapter,
        instance,
        device,
        queue,
        target_format: fmt,
        renderer: std::sync::Arc::new(egui::mutex::RwLock::new(renderer)),
    })
}
use eframe::egui;

fn quad(v: &mut Vec<Vertex>, ix: &mut Vec<u32>, z: f32, half: f32) -> (u32, u32) {
    let b = v.len() as u32;
    let first = ix.len() as u32;
    for (x, y, u, w) in [(-half, -half, 0.0, 1.0), (half, -half, 1.0, 1.0), (half, half, 1.0, 0.0), (-half, half, 0.0, 0.0)] {
        v.push(Vertex { pos: [x, y, z], nrm: [0.0, 0.0, 1.0], uv: [u, w], color: [255; 4], uv2: [u, w] });
    }
    ix.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    (first, 6)
}

fn material(name: &str, shader: &str, kind: MatKind, color: [f32; 3], alpha: f32, diffuse: Option<usize>) -> Material {
    Material {
        name: name.into(),
        shader: shader.into(),
        kind,
        color,
        alpha,
        gloss: 0.0,
        emissive: [0.0; 3],
        tris: 2,
        slots: vec![],
        params: vec![],
        diffuse,
        tint: [1.0; 3],
        cutout: false,
        alpha_layer: false,
        on_uv2: false,
        detail: Default::default(),
    }
}

/// 8x8 texture: left half black alpha 255 (solid border), right half white alpha 40 (clear).
fn glass_texture() -> TexInfo {
    let (w, h) = (8u32, 8u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for _y in 0..h {
        for x in 0..w {
            if x < w / 2 {
                px.extend_from_slice(&[0, 0, 0, 255]);
            } else {
                px.extend_from_slice(&[255, 255, 255, 40]);
            }
        }
    }
    TexInfo {
        name: "test_windows.png".into(),
        width: w,
        height: h,
        mips: 1,
        format: "A8R8G8B8".into(),
        dictionary: String::new(),
        diffuse_use: true,
        prepared: Some(Prepared { format: wgpu::TextureFormat::Rgba8UnormSrgb, width: w, height: h, mips: vec![px], path: "test".into() }),
        note: String::new(),
        on_gpu: false,
        source_bytes: 0,
    }
}

pub fn scene() -> Scene {
    let (mut v, mut ix) = (vec![], vec![]);
    let (f0, c0) = quad(&mut v, &mut ix, -1.0, 1.5); // red box face behind
    let (f1, c1) = quad(&mut v, &mut ix, 0.0, 0.6); // glass in front
    let draw = |node, material, first_index, index_count| Draw { node, material, first_index, index_count, min: Vec3::splat(-1.0), max: Vec3::splat(1.0), submesh: None };
    Scene {
        path: Default::default(),
        file_name: "glass_test".into(),
        source: "z3d",
        nodes: vec![],
        roots: vec![],
        materials: vec![
            material("red box", "vehicle_mesh", MatKind::Opaque, [1.0, 0.0, 0.0], 1.0, None),
            material("car_windows vehglass", "vehicle_vehglass", MatKind::Glass, [0.005, 0.007, 0.01], 0.55, Some(0)),
        ],
        textures: vec![glass_texture()],
        draws: vec![draw(0, 0, f0, c0), draw(1, 1, f1, c1)],
        vertices: v,
        indices: ix,
        min: Vec3::splat(-1.0),
        max: Vec3::splat(1.0),
        total_tris: 4,
        has_vertex_colors: false,
        lods: vec![],
        timings: vec![],
        load_ms: 0.0,
        doc: None,
        doc_materials: 2,
        project: None,
        journal_replayed: 0,
        tri_face: vec![],
        vbase: vec![],
    }
}

pub fn frame(textures: bool) -> FrameParams {
    let eye = Vec3::new(0.0, 0.0, 3.0);
    FrameParams {
        view: Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y),
        proj: Mat4::perspective_rh(50f32.to_radians(), 1.0, 0.05, 50.0),
        eye,
        radius: 1.5,
        grid_spacing: 1.0,
        ground_y: -5.0,
        grid_center: [0.0, 0.0],
        grid_extent: 1.0,
        show_grid: false,
        glow: false,
        vertex_colors: false,
        textures,
        vcol_mode: 0,
        brush: None,
        wire: false,
        grid_plane: None,
        ref_images: vec![],
        detail: true,
    }
}

#[test]
fn glass_texture_alpha_solid_border_and_clear_pane() {
    let Some(rs) = render_state() else {
        eprintln!("no GPU adapter: glass test skipped");
        return;
    };
    let mut r = ViewportRenderer::new(&rs);
    let mut s = scene();
    let gs = r.uploader().upload(&mut s);
    r.set_scene(Some(gs));
    r.update_draws(&s, &[DrawState { visible: true, ..Default::default() }; 2]);
    let n = 128u32;
    r.ensure_size(&rs, [n, n]);
    r.render(&frame(true));
    let img = r.read_output().expect("readback");
    let px = |x: f32, y: f32| *img.get_pixel((x * n as f32) as u32, (y * n as f32) as u32);
    // glass covers about 0.32..0.68 of the view, the red quad 0.1..0.9 (perspective)
    let red_only = px(0.18, 0.5);
    let border = px(0.4, 0.5);
    let clear = px(0.6, 0.5);
    eprintln!("red only {red_only:?}, behind the black border {border:?}, behind the clear pane {clear:?}");
    for p in [red_only, border, clear] {
        assert_eq!(p[3], 255, "viewport output must be opaque (alpha 1): {p:?}");
    }
    assert!(red_only[0] > 150 && red_only[1] < 60, "the box alone reads red: {red_only:?}");
    // solid border (texture alpha 1): hides the box completely
    assert!(border[0] < 40 && border[1] < 40 && border[2] < 40, "black border must hide the box: {border:?}");
    // clear pane (texture alpha 40/255): the box shows through, slightly changed by the glass
    assert!(clear[0] > 120 && clear[0] as i32 > clear[1] as i32 + 60, "box must show through the clear glass: {clear:?}");
    assert!(clear != red_only, "the glass must still be drawn over the box: {clear:?} vs {red_only:?}");

    // textures off: the old flat name-derived look (one colour, 55 %) - the box shows through
    // everywhere, darkened
    r.render(&frame(false));
    let img = r.read_output().expect("readback");
    let p = *img.get_pixel((0.4 * n as f32) as u32, (0.5 * n as f32) as u32);
    assert_eq!(p[3], 255);
    assert!(p[0] > 20 && p[0] < red_only[0], "untextured glass: tinted see-through: {p:?}");
}

/// A decal / badge layer (`vehicle_decal`, alpha bucket) coplanar with an
/// opaque grey surface. Its texture is solid blue (alpha 255) on the left half and alpha 0 on the
/// right half: the left shows the texture, the right the surface. In older versions the decal was
/// alpha-tested only (`< 0.35` discarded) with no depth bias, and dash / badge shaders with a
/// `[PAINT:n]` name were darkened to black.
#[test]
fn decal_layer_texture_alpha_over_surface() {
    let Some(rs) = render_state() else {
        eprintln!("no GPU adapter: decal test skipped");
        return;
    };
    let (w, h) = (8u32, 8u32);
    let mut px = Vec::new();
    for _y in 0..h {
        for x in 0..w {
            px.extend_from_slice(if x < w / 2 { &[20, 60, 255, 255] } else { &[255, 0, 255, 0] });
        }
    }
    let mut tex = glass_texture();
    tex.name = "test_decal.dds".into();
    tex.prepared = Some(Prepared { format: wgpu::TextureFormat::Rgba8UnormSrgb, width: w, height: h, mips: vec![px], path: "test".into() });
    let mut s = scene();
    // same plane: the surface and the decal both at z = 0
    s.vertices.iter_mut().take(4).for_each(|v| v.pos[2] = 0.0);
    s.materials[0] = material("grey surface", "vehicle_mesh", MatKind::Opaque, [0.5, 0.5, 0.5], 1.0, None);
    let mut decal = material("decal [PAINT:2]", "vehicle_decal", MatKind::Opaque, [0.5, 0.5, 0.5], 1.0, Some(0));
    decal.alpha_layer = true;
    s.materials[1] = decal;
    s.textures = vec![tex];
    let mut r = ViewportRenderer::new(&rs);
    let gs = r.uploader().upload(&mut s);
    r.set_scene(Some(gs));
    r.update_draws(&s, &[DrawState { visible: true, ..Default::default() }; 2]);
    let n = 128u32;
    r.ensure_size(&rs, [n, n]);
    r.render(&frame(true));
    let img = r.read_output().expect("readback");
    let px = |x: f32, y: f32| *img.get_pixel((x * n as f32) as u32, (y * n as f32) as u32);
    // surface 0.12..0.88, decal 0.30..0.70 at distance 3
    let surface = px(0.2, 0.5);
    let solid = px(0.38, 0.5);
    let clear = px(0.62, 0.5);
    eprintln!("surface {surface:?}, decal solid {solid:?}, decal clear {clear:?}");
    assert!(solid[2] as i32 > solid[0] as i32 + 60, "solid decal texels show the blue texture: {solid:?}");
    for (a, b) in surface.0.iter().zip(clear.0.iter()) {
        assert!((*a as i32 - *b as i32).abs() <= 6, "alpha-0 decal texels show the surface: {clear:?} vs {surface:?}");
    }
    assert_eq!(solid[3], 255);
}

/// The blend state ZModeler stores in the .z3d wins over the shader-family rule.
/// Same coplanar setup as above (left half solid blue, right half magenta with alpha 0):
/// a `vehicle_badges` material stored as "No alpha blend" (One / Zero) draws opaque (the
/// magenta shows, the texture alpha is ignored); a `vehicle_mesh` material stored as "Standard
/// Alpha Blend" (Source alpha / Inv. source alpha) follows the texture alpha.
#[test]
fn stored_blend_state_overrides_shader_family() {
    let Some(rs) = render_state() else {
        eprintln!("no GPU adapter: stored blend test skipped");
        return;
    };
    let (w, h) = (8u32, 8u32);
    let mut px = Vec::new();
    for _y in 0..h {
        for x in 0..w {
            px.extend_from_slice(if x < w / 2 { &[20, 60, 255, 255] } else { &[255, 0, 255, 0] });
        }
    }
    let run = |top: Material| {
        let mut tex = glass_texture();
        tex.name = "test_badge.dds".into();
        tex.prepared = Some(Prepared { format: wgpu::TextureFormat::Rgba8UnormSrgb, width: w, height: h, mips: vec![px.clone()], path: "test".into() });
        let mut s = scene();
        // the top quad stays a little in front of the surface (as a badge on a panel)
        s.materials[0] = material("grey surface", "vehicle_mesh", MatKind::Opaque, [0.5, 0.5, 0.5], 1.0, None);
        s.materials[1] = top;
        s.textures = vec![tex];
        let mut r = ViewportRenderer::new(&rs);
        let gs = r.uploader().upload(&mut s);
        r.set_scene(Some(gs));
        r.update_draws(&s, &[DrawState { visible: true, ..Default::default() }; 2]);
        let n = 128u32;
        r.ensure_size(&rs, [n, n]);
        r.render(&frame(true));
        let img = r.read_output().expect("readback");
        let px = |x: f32| *img.get_pixel((x * n as f32) as u32, (0.5 * n as f32) as u32);
        (px(0.2), px(0.62))
    };
    // shader-family rule says alpha layer; the file says "No alpha blend"
    let mut badges = material("car_badges", "vehicle_badges", MatKind::Opaque, [0.5, 0.5, 0.5], 1.0, Some(0));
    badges.alpha_layer = true;
    crate::scene::stored_blend(&mut badges, Some([2, 1, 128]));
    assert!(!badges.alpha_layer && !badges.cutout);
    let (surface, clear) = run(badges);
    eprintln!("stored opaque: surface {surface:?}, alpha-0 texel {clear:?}");
    assert!(clear[0] as i32 > surface[0] as i32 + 30 && (clear[1] as i32) < surface[1] as i32 - 30, "stored 'No alpha blend' draws the texel opaque: {clear:?} vs {surface:?}");
    // shader-family rule says opaque; the file says "Standard Alpha Blend" from the texture
    let mut mesh = material("mesh blended", "vehicle_mesh", MatKind::Opaque, [0.5, 0.5, 0.5], 1.0, Some(0));
    crate::scene::stored_blend(&mut mesh, Some([5, 6, 128]));
    assert!(mesh.alpha_layer);
    let (surface, clear) = run(mesh);
    eprintln!("stored alpha blend: surface {surface:?}, alpha-0 texel {clear:?}");
    for (a, b) in surface.0.iter().zip(clear.0.iter()) {
        assert!((*a as i32 - *b as i32).abs() <= 6, "stored 'Standard Alpha Blend' follows the texture alpha: {clear:?} vs {surface:?}");
    }
}

/// Detail maps. A lit grey quad (`vehicle_mesh`, which has a `bumpsampler` in the
/// vanilla shader table) with a normal map whose left half tilts towards +X and right half
/// towards -X: with detail maps on the two halves are measurably different in brightness, with
/// them off (or in older versions) the quad is evenly lit.
#[test]
fn normal_map_tilts_change_brightness_only_with_detail_maps() {
    let Some(rs) = render_state() else {
        eprintln!("no GPU adapter: normal map test skipped");
        return;
    };
    let (w, h) = (8u32, 8u32);
    let mut px = Vec::new();
    for _y in 0..h {
        for x in 0..w {
            // linear data: r = 0.5 + 0.35 (left) / 0.5 - 0.35 (right), g = 0.5 (no tilt in y)
            px.extend_from_slice(if x < w / 2 { &[217, 128, 255, 255] } else { &[38, 128, 255, 255] });
        }
    }
    let mut tex = glass_texture();
    tex.name = "test_nrml.dds".into();
    tex.prepared = Some(Prepared { format: wgpu::TextureFormat::Rgba8Unorm, width: w, height: h, mips: vec![px], path: "test".into() });
    let mut s = scene();
    let mut m = material("leather", "vehicle_mesh", MatKind::Opaque, [0.4, 0.4, 0.4], 1.0, None);
    m.detail.normal = Some(0);
    s.materials[0] = m.clone();
    s.materials[1] = m;
    s.textures = vec![tex];
    // only the back quad (the front one hidden)
    let mut r = ViewportRenderer::new(&rs);
    let gs = r.uploader().upload(&mut s);
    r.set_scene(Some(gs));
    r.update_draws(&s, &[DrawState { visible: true, ..Default::default() }, DrawState { visible: false, ..Default::default() }]);
    let n = 128u32;
    r.ensure_size(&rs, [n, n]);
    let lum = |r: &mut ViewportRenderer, detail: bool| {
        let mut f = frame(true);
        f.detail = detail;
        r.render(&f);
        let img = r.read_output().expect("readback");
        let l = |x: f32| {
            let p = img.get_pixel((x * n as f32) as u32, (0.5 * n as f32) as u32);
            p[0] as i32 + p[1] as i32 + p[2] as i32
        };
        (l(0.3), l(0.7))
    };
    let (on_l, on_r) = lum(&mut r, true);
    let (off_l, off_r) = lum(&mut r, false);
    eprintln!("detail on: left {on_l} right {on_r}; off: left {off_l} right {off_r}");
    assert!((on_l - on_r).abs() >= 30, "opposite tilts must light differently with detail maps on: {on_l} vs {on_r}");
    assert!((off_l - off_r).abs() <= 6, "detail maps off: evenly lit: {off_l} vs {off_r}");
}

/// An edit that makes more draws than the car had when it was loaded (generated LODs,
/// new parts) needs a bigger per-draw buffer. The new parts must be drawn.
#[test]
fn more_draws_than_at_load() {
    let Some(rs) = render_state() else {
        eprintln!("no GPU adapter: draw buffer test skipped");
        return;
    };
    let mut r = ViewportRenderer::new(&rs);
    let mut s = scene();
    let all = std::mem::take(&mut s.draws);
    s.draws = vec![all[1].clone()];
    let gs = r.uploader().upload(&mut s);
    r.set_scene(Some(gs));
    let n = 64u32;
    r.ensure_size(&rs, [n, n]);
    let mut red = |s: &Scene| {
        r.replace_indices(s);
        r.update_draws(s, &vec![DrawState { visible: true, ..Default::default() }; s.draws.len()]);
        r.render(&frame(true));
        r.read_output().expect("readback").get_pixel((0.18 * n as f32) as u32, n / 2)[0]
    };
    assert!(red(&s) < 60, "only the glass in the middle");
    s.draws = all;
    assert!(red(&s) > 150, "the red box was added");
}
