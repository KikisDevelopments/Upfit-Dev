//! Collision overlay: `[COL]` triangles as a translucent, per-surface coloured fill
//! plus edges, from an own vertex buffer (the Collision panel builds it from the document; the
//! scene's flattened buffers are not touched, so generated collision meshes show at once).
//! Own pipelines + shader (`shaders/collision.wgsl`), drawn after the selection overlay.

use super::{ViewportRenderer, DEPTH, HDR, MSAA};
use eframe::wgpu;
use wgpu::util::DeviceExt;

/// One overlay vertex: display-space position + sRGB colour with alpha.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ColVertex {
    pub pos: [f32; 3],
    pub color: [u8; 4],
}

pub(super) struct ColOverlay {
    p_fill: wgpu::RenderPipeline,
    p_edge: wgpu::RenderPipeline,
    fill: Option<(wgpu::Buffer, u32)>,
    edges: Option<(wgpu::Buffer, u32)>,
}

impl ColOverlay {
    pub(super) fn new(device: &wgpu::Device, globals_bgl: &wgpu::BindGroupLayout) -> ColOverlay {
        let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("collision.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/collision.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("collision"),
            bind_group_layouts: &[Some(globals_bgl)],
            immediate_size: 0,
        });
        let premul = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent::OVER,
        };
        let targets = [
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(premul), write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::empty() }),
        ];
        let vbl = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<ColVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 12, shader_location: 1 },
            ],
        };
        let mk = |label: &str, vs: &str, topology: wgpu::PrimitiveTopology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &sm, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[Some(vbl.clone())] },
                primitive: wgpu::PrimitiveState { topology, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState { module: &sm, entry_point: Some("fs"), compilation_options: Default::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        ColOverlay { p_fill: mk("collision-fill", "vs_fill", wgpu::PrimitiveTopology::TriangleList), p_edge: mk("collision-edge", "vs_edge", wgpu::PrimitiveTopology::LineList), fill: None, edges: None }
    }

    pub(super) fn draw(&self, rp: &mut wgpu::RenderPass<'_>, globals: &wgpu::BindGroup) {
        if self.fill.is_none() && self.edges.is_none() {
            return;
        }
        rp.set_bind_group(0, globals, &[]);
        if let Some((vb, n)) = &self.fill {
            rp.set_pipeline(&self.p_fill);
            rp.set_vertex_buffer(0, vb.slice(..));
            rp.draw(0..*n, 0..1);
        }
        if let Some((vb, n)) = &self.edges {
            rp.set_pipeline(&self.p_edge);
            rp.set_vertex_buffer(0, vb.slice(..));
            rp.draw(0..*n, 0..1);
        }
    }
}

impl ViewportRenderer {
    /// Collision overlay: `fill` = triangle list, `edges` = line list (display space). Empty
    /// slices clear it.
    pub fn set_collision_overlay(&mut self, fill: &[ColVertex], edges: &[ColVertex]) {
        let mk = |label: &str, v: &[ColVertex]| {
            (!v.is_empty()).then(|| (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytemuck::cast_slice(v), usage: wgpu::BufferUsages::VERTEX }), v.len() as u32))
        };
        self.col_overlay.fill = mk("collision-fill-vb", fill);
        self.col_overlay.edges = mk("collision-edge-vb", edges);
    }
}
