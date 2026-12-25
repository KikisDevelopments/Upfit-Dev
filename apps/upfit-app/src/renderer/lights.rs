//! Light preview: siren playback + light-ID preview, drawn after the scene passes into
//! the same MSAA targets with pipelines of its own (`shaders/lights.wgsl`).
//!
//! * Emissive pass: the `vehicle_lightsemissive` triangles (own small vertex buffer: render-space
//!   position + channel) re-drawn on top of the scene. Channel 0..31 = vertex light ID (Colour0
//!   alpha), 32..95 = siren row (geometry under bone `sirenN`). A lit channel writes its colour
//!   into the HDR + glow targets (bloom), an unlit one a dark lens, so only what is "on" glows.
//! * Corona pass: additive camera-facing discs at siren bone positions (pulled toward the camera).

use super::{ViewportRenderer, DEPTH, HDR, MSAA};
use eframe::wgpu;
use wgpu::util::DeviceExt;

/// Channels: light IDs 0..31, sirens 32..95.
pub const CHANNELS: usize = 96;
pub const SIREN_BASE: u32 = 32;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LightVertex {
    pub pos: [f32; 3],
    pub channel: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CoronaInstance {
    /// render-space centre, world size (radius)
    pub pos_size: [f32; 4],
    /// linear rgb, intensity
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LightU {
    /// per channel: linear rgb + intensity (0 = off; < 0 = channel not driven, keep it dark)
    ch: [[f32; 4]; CHANNELS],
    /// depth pull (clip z per w), off-lens brightness, corona pull (world), -
    params: [f32; 4],
}

pub(super) struct Lights {
    p_emit: wgpu::RenderPipeline,
    p_corona: wgpu::RenderPipeline,
    ub: wgpu::Buffer,
    bg: wgpu::BindGroup,
    vb: Option<(wgpu::Buffer, u32)>,
    coronas: Option<(wgpu::Buffer, u32)>,
    pub(super) active: bool,
}

impl Lights {
    pub(super) fn new(device: &wgpu::Device, globals_bgl: &wgpu::BindGroupLayout) -> Lights {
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
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32],
        };
        let replace = [
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL }),
        ];
        let p_emit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lights-emit"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &sm, entry_point: Some("vs_emit"), compilation_options: Default::default(), buffers: &[Some(emit_vb)] },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: depth(false),
            multisample: wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState { module: &sm, entry_point: Some("fs_emit"), compilation_options: Default::default(), targets: &replace }),
            multiview_mask: None,
            cache: None,
        });
        let add = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let additive = [
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(add), write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(add), write_mask: wgpu::ColorWrites::ALL }),
        ];
        let inst = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<CoronaInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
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
        Lights { p_emit, p_corona, ub, bg, vb: None, coronas: None, active: false }
    }

    pub(super) fn draw(&self, rp: &mut wgpu::RenderPass<'_>, globals: &wgpu::BindGroup) {
        if !self.active {
            return;
        }
        rp.set_bind_group(0, globals, &[]);
        rp.set_bind_group(1, &self.bg, &[]);
        if let Some((vb, n)) = &self.vb {
            rp.set_pipeline(&self.p_emit);
            rp.set_vertex_buffer(0, vb.slice(..));
            rp.draw(0..*n, 0..1);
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

    /// Emissive triangles of the preview (triangle list, render space). Empty clears them.
    pub fn set_light_geometry(&mut self, verts: &[LightVertex]) {
        self.lights.vb = (!verts.is_empty()).then(|| {
            (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("lights-vb"), contents: bytemuck::cast_slice(verts), usage: wgpu::BufferUsages::VERTEX }), verts.len() as u32)
        });
    }

    /// Per-frame state: channel colours (linear rgb + intensity; 0 = off) and coronas.
    pub fn set_light_state(&mut self, channels: &[[f32; 4]; CHANNELS], coronas: &[CoronaInstance], depth_pull: f32, corona_pull: f32) {
        let u = LightU { ch: *channels, params: [depth_pull, 0.035, corona_pull, 0.0] };
        self.queue.write_buffer(&self.lights.ub, 0, bytemuck::bytes_of(&u));
        self.lights.coronas = (!coronas.is_empty()).then(|| {
            (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("lights-coronas"), contents: bytemuck::cast_slice(coronas), usage: wgpu::BufferUsages::VERTEX }), coronas.len() as u32)
        });
    }
}
