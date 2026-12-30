//! Light preview: siren playback + light-ID preview, drawn after the scene passes into
//! the same MSAA targets with pipelines of its own (`shaders/lights.wgsl`).
//!
//! * Emissive pass: the `vehicle_lightsemissive` triangles (own small vertex buffer: render-space
//!   position + channel) re-drawn on top of the scene. Channel 0..31 = vertex light ID (Colour0
//!   alpha), 32..95 = siren row (geometry under bone `sirenN`). A lit channel writes its colour
//!   into the HDR + glow targets (bloom), an unlit one a dark lens, so only what is "on" glows.
//!   That colour is the lens's own texture, brightened; the colour of the channel is the fallback.
//! * Corona pass: additive discs at siren bone positions (pulled toward the camera), facing the camera or
//!   a direction of their own.
//!
//! The lens of each siren is grown and turned about its origin in the vertex shader, from two
//! vectors per siren in the uniform buffer; the vertex buffer stays as it is from frame to frame. The scene
//! passes leave out every lens meanwhile ([`Lights::owns`]), or each would also stand where it is modelled.

use super::{ViewportRenderer, DEPTH, HDR, MSAA};
use crate::siren_cast::{Cast, MAX_CAST};
use eframe::wgpu;
use wgpu::util::DeviceExt;

/// Channels: light IDs 0..31, sirens 32..95.
pub const CHANNELS: usize = 96;
pub const SIREN_BASE: u32 = 32;
pub const SIRENS: usize = CHANNELS - SIREN_BASE as usize;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LightVertex {
    pub pos: [f32; 3],
    pub channel: u32,
    pub uv: [f32; 2],
    /// brightness painted on the lens (`siren_motion::painted_brightness`); the last one: 255 = it has a texture
    pub color: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CoronaInstance {
    /// render-space centre, world size (radius)
    pub pos_size: [f32; 4],
    /// linear rgb, intensity
    pub color: [f32; 4],
    /// direction it faces (0 0 0 = always the camera), pull towards the camera (world)
    pub dir_pull: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LightU {
    /// per channel: linear rgb + intensity (0 = off; < 0 = channel not driven, keep it dark)
    ch: [[f32; 4]; CHANNELS],
    /// depth pull (clip z per w), off-lens brightness, extra corona pull (world), cosine of full glow
    params: [f32; 4],
    /// per siren: origin + scale, cosine + sine of its heading (`siren_motion::Lens::gpu`)
    lens: [[[f32; 4]; 2]; SIRENS],
    /// strength of the glow, -, -, -
    look: [f32; 4],
}

pub(super) struct Lights {
    p_emit: wgpu::RenderPipeline,
    p_corona: wgpu::RenderPipeline,
    ub: wgpu::Buffer,
    bg: wgpu::BindGroup,
    vb: Option<wgpu::Buffer>,
    /// material of the scene, first vertex, number of vertices
    parts: Vec<(usize, u32, u32)>,
    coronas: Option<(wgpu::Buffer, u32)>,
    pub(super) active: bool,
    /// per draw of the scene: a lens, drawn here
    lens_draws: Vec<bool>,
    /// the sirens are on, so the lenses are turned and scaled
    moving: bool,
    /// the lights the sirens cast on the scene, and the ground (centre, radius)
    casts: [Cast; MAX_CAST],
    cast_n: usize,
    ground: Option<[f32; 4]>,
    /// strength of the view's own lamps meanwhile
    lamps: f32,
    /// View > Light preview > Glow: 0 = none, 1 = normal
    glow: f32,
    /// the car on a dark floor, without grid, marks and selection colours
    stage: bool,
}

impl Lights {
    pub(super) fn new(device: &wgpu::Device, globals_bgl: &wgpu::BindGroupLayout, mat_bgl: &wgpu::BindGroupLayout) -> Lights {
        let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lights.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/lights.wgsl").into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lights"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let ub = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lights-u"),
            size: std::mem::size_of::<LightU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("lights"), layout: &bgl, entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("lights"), bind_group_layouts: &[Some(globals_bgl), Some(&bgl)], immediate_size: 0 });
        let emit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("lights-emit"), bind_group_layouts: &[Some(globals_bgl), Some(&bgl), Some(mat_bgl)], immediate_size: 0 });
        let depth = |write: bool| {
            Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(write),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            })
        };
        let emit_vb = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<LightVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32, 2 => Float32x2, 3 => Unorm8x4],
        };
        // see-through texels of a lens let what is behind it show
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        // the picture's alpha, 1 everywhere else, is taken away where a lens is. The glow discs are drawn by
        // that alpha and post.wgsl lays only a part of the bloom there, so the light around a lens does not hide it.
        let lens = Some(wgpu::BlendState {
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            ..wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
        });
        let replace = [
            Some(wgpu::ColorTargetState { format: HDR, blend: lens, write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: over, write_mask: wgpu::ColorWrites::ALL }),
        ];
        let p_emit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lights-emit"),
            layout: Some(&emit_layout),
            vertex: wgpu::VertexState { module: &sm, entry_point: Some("vs_emit"), compilation_options: Default::default(), buffers: &[Some(emit_vb)] },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            // a moved lens is not in the scene's depth, so it has to hide what is behind it by itself
            depth_stencil: depth(true),
            multisample: wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState { module: &sm, entry_point: Some("fs_emit"), compilation_options: Default::default(), targets: &replace }),
            multiview_mask: None,
            cache: None,
        });
        let add = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let around = wgpu::BlendState { color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::DstAlpha, ..add.color }, ..add };
        let additive = [
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(around), write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(add), write_mask: wgpu::ColorWrites::ALL }),
        ];
        let inst = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<CoronaInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
        };
        let p_corona = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lights-corona"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &sm, entry_point: Some("vs_corona"), compilation_options: Default::default(), buffers: &[Some(inst)] },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: depth(false),
            multisample: wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState { module: &sm, entry_point: Some("fs_corona"), compilation_options: Default::default(), targets: &additive }),
            multiview_mask: None,
            cache: None,
        });
        Lights { p_emit, p_corona, ub, bg, vb: None, parts: Vec::new(), coronas: None, active: false, lens_draws: Vec::new(), moving: false, casts: bytemuck::Zeroable::zeroed(), cast_n: 0, ground: None, lamps: 1.0, glow: 1.0, stage: false }
    }

    /// The scene passes skip this draw: it is a lens and the preview draws it, lit or not, a siren's turned and scaled.
    pub(super) fn owns(&self, draw: usize) -> bool {
        self.active && self.lens_draws.get(draw).copied().unwrap_or(false)
    }

    /// What the scene shader gets: the lights, how many, the ground, the view's own lamps. `shaded` = this view shows lit surfaces; the
    /// ground is left out for an eye below it, or it would hide the car.
    pub(super) fn cast(&self, shaded: bool, eye_y: f32) -> ([Cast; MAX_CAST], usize, Option<[f32; 4]>, f32) {
        let on = self.active && self.moving && shaded;
        (self.casts, if on { self.cast_n } else { 0 }, self.ground.filter(|g| on && eye_y > g[1]), if on { self.lamps } else { 1.0 })
    }

    /// `shaded` as for [`Lights::cast`].
    pub(super) fn stage(&self, shaded: bool) -> bool {
        self.stage && self.active && shaded
    }

    pub(super) fn draw(&self, rp: &mut wgpu::RenderPass<'_>, globals: &wgpu::BindGroup, materials: &[wgpu::BindGroup]) {
        if !self.active {
            return;
        }
        rp.set_bind_group(0, globals, &[]);
        rp.set_bind_group(1, &self.bg, &[]);
        if let Some(vb) = &self.vb {
            rp.set_pipeline(&self.p_emit);
            rp.set_vertex_buffer(0, vb.slice(..));
            for (material, first, n) in &self.parts {
                // the bind group the scene passes use, so the texture is not copied
                let Some(m) = materials.get(*material) else { continue };
                rp.set_bind_group(2, m, &[]);
                rp.draw(*first..*first + *n, 0..1);
            }
        }
        if let Some((ib, n)) = &self.coronas {
            rp.set_pipeline(&self.p_corona);
            rp.set_vertex_buffer(0, ib.slice(..));
            rp.draw(0..6, 0..*n);
        }
    }
}

impl ViewportRenderer {
    /// Light preview on/off (off = the scene renders exactly as before).
    pub fn set_light_preview_active(&mut self, on: bool) {
        self.lights.active = on;
    }

    /// Strength of the halo and of the glow discs of the light preview; 0 = lenses only.
    pub fn set_light_glow(&mut self, glow: f32) {
        self.lights.glow = glow;
    }

    /// The stage of the light preview (`siren_stage`). It has effect with [`Self::set_cast_light`]'s ground.
    pub fn set_light_stage(&mut self, on: bool) {
        self.lights.stage = on;
    }

    /// Emissive triangles of the preview (triangle list, render space). Empty clears them.
    /// `parts`: material of the scene, first vertex and number of vertices, together all of `verts`.
    /// `lens_draws`: which draws of the scene are a lens (all of their triangles are in `verts`).
    pub fn set_light_geometry(&mut self, verts: &[LightVertex], parts: Vec<(usize, u32, u32)>, lens_draws: Vec<bool>) {
        self.lights.parts = parts;
        self.lights.lens_draws = lens_draws;
        self.lights.vb = (!verts.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("lights-vb"), contents: bytemuck::cast_slice(verts), usage: wgpu::BufferUsages::VERTEX })
        });
    }

    /// Per-frame state: the lights the sirens cast (at most [`MAX_CAST`]) and the ground they fall on
    /// (centre, radius); `lamps` = strength of the view's own lamps meanwhile, 1 = as always. They go into the uniform buffer that is written for every picture anyway.
    pub fn set_cast_light(&mut self, lights: &[(u32, Cast)], ground: Option<[f32; 4]>, lamps: f32) {
        self.lights.lamps = lamps;
        self.lights.cast_n = lights.len().min(MAX_CAST);
        for (to, (_, c)) in self.lights.casts.iter_mut().zip(lights) {
            *to = *c;
        }
        self.lights.ground = ground;
    }

    /// Per-frame state: channel colours (linear rgb + intensity; 0 = off), the lens of every siren and coronas.
    /// `lenses` None = the sirens are off: every lens stays as modelled, in the scene.
    pub fn set_light_state(&mut self, channels: &[[f32; 4]; CHANNELS], lenses: Option<&[crate::siren_motion::Lens; SIRENS]>, coronas: &[CoronaInstance], depth_pull: f32, corona_pull: f32) {
        self.lights.moving = lenses.is_some();
        let still = [crate::siren_motion::Lens::default(); SIRENS];
        let lens = lenses.unwrap_or(&still).map(|l| l.gpu());
        let u = LightU { ch: *channels, params: [depth_pull, 0.035 * if lenses.is_some() { self.lights.lamps } else { 1.0 }, corona_pull, crate::siren_motion::GLOW_FULL_AT], lens, look: [self.lights.glow, 0.0, 0.0, 0.0] };
        self.queue.write_buffer(&self.lights.ub, 0, bytemuck::bytes_of(&u));
        self.lights.coronas = (!coronas.is_empty()).then(|| {
            (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("lights-coronas"), contents: bytemuck::cast_slice(coronas), usage: wgpu::BufferUsages::VERTEX }), coronas.len() as u32)
        });
    }
}
