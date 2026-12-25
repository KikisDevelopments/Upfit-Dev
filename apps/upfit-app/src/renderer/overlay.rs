//! Selection overlay: selected faces as a translucent fill plus their edges, drawn
//! after the scene passes into the same MSAA targets with the scene's vertex buffer and two
//! small index buffers of their own (rebuilt when the selection changes). Lives in its own
//! pipelines + shader (`shaders/selection.wgsl`) so scene shader modes stay independent.
//!
//! Also: [`ViewportRenderer::replace_indices`] re-uploads the flattened index buffer + per-draw
//! state after the render scene re-flattened its draws (per-polygon material assign, hidden faces).

use super::{GpuScene, ViewportRenderer, DEPTH, DRAW_STRIDE, HDR, MSAA};
use crate::scene::Scene;
use eframe::wgpu;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SelU {
    fill: [f32; 4],
    edge: [f32; 4],
    /// fill pull, edge pull, dot pull (clip z per w), -
    bias: [f32; 4],
    /// 2 / viewport width px, 2 / viewport height px (vertex dots)
    view: [f32; 4],
}

/// One vertex dot: drawn as a screen-aligned square of `size` px half-width at
/// `pos`, depth-tested against the scene so dots of hidden geometry (the bonnet's inner panel
/// under its skin) do not show through.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DotInstance {
    pub pos: [f32; 3],
    pub size: f32,
    /// linear rgb + alpha
    pub color: [f32; 4],
}

/// sRGB colour to the overlay's linear rgba.
pub fn dot_color(c: eframe::egui::Color32, a: f32) -> [f32; 4] {
    let l = lin(c);
    [l[0], l[1], l[2], a]
}

pub(super) struct Overlay {
    p_fill: wgpu::RenderPipeline,
    p_edge: wgpu::RenderPipeline,
    /// Colours/bias uniform (kept alive by the bind group; theme changes would rewrite it).
    #[allow(dead_code)]
    ub: wgpu::Buffer,
    bg: wgpu::BindGroup,
    fill: Option<(wgpu::Buffer, u32)>,
    edges: Option<(wgpu::Buffer, u32)>,
    /// vertex dots (depth-tested / drawn through)
    p_dot: wgpu::RenderPipeline,
    p_dot_through: wgpu::RenderPipeline,
    dots: Option<(wgpu::Buffer, u32)>,
    dots_through: bool,
    u: SelU,
}

fn lin(c: eframe::egui::Color32) -> [f32; 3] {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    [f(c.r()), f(c.g()), f(c.b())]
}

impl Overlay {
    pub(super) fn new(device: &wgpu::Device, globals_bgl: &wgpu::BindGroupLayout, vbl: &wgpu::VertexBufferLayout) -> Overlay {
        let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("selection.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/selection.wgsl").into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("selection"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let (f, e) = (lin(crate::theme::SELECT_FACE()), lin(crate::theme::SELECT_EDGE()));
        let u = SelU { fill: [f[0], f[1], f[2], 0.42], edge: [e[0], e[1], e[2], 0.95], bias: [2.0e-5, 4.0e-5, 3.0e-5, 0.0], view: [2.0 / 1600.0, 2.0 / 900.0, 0.0, 0.0] };
        let ub = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("selection-u"),
            contents: bytemuck::bytes_of(&u),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("selection"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("selection"),
            bind_group_layouts: &[Some(globals_bgl), Some(&bgl)],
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
        let mk = |label: &str, vs: &str, fs: &str, topology: wgpu::PrimitiveTopology| {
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
                fragment: Some(wgpu::FragmentState { module: &sm, entry_point: Some(fs), compilation_options: Default::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        let dot_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<DotInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 12, shader_location: 1 },
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16, shader_location: 2 },
            ],
        };
        let mk_dot = |label: &str, cmp: wgpu::CompareFunction| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &sm, entry_point: Some("vs_dot"), compilation_options: Default::default(), buffers: &[Some(dot_layout.clone())] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(false), depth_compare: Some(cmp), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState { module: &sm, entry_point: Some("fs_dot"), compilation_options: Default::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        Overlay {
            p_fill: mk("selection-fill", "vs_fill", "fs_fill", wgpu::PrimitiveTopology::TriangleList),
            p_edge: mk("selection-edge", "vs_edge", "fs_edge", wgpu::PrimitiveTopology::LineList),
            ub,
            bg,
            fill: None,
            edges: None,
            p_dot: mk_dot("vertex-dots", wgpu::CompareFunction::LessEqual),
            p_dot_through: mk_dot("vertex-dots-through", wgpu::CompareFunction::Always),
            dots: None,
            dots_through: false,
            u,
        }
    }

    /// Viewport size in pixels (the dots are sized in pixels).
    pub(super) fn set_view(&mut self, queue: &wgpu::Queue, size: [u32; 2]) {
        let v = [2.0 / size[0].max(1) as f32, 2.0 / size[1].max(1) as f32, 0.0, 0.0];
        // the selection colours follow the theme
        let (f, e) = (lin(crate::theme::SELECT_FACE()), lin(crate::theme::SELECT_EDGE()));
        let (f, e) = ([f[0], f[1], f[2], 0.42], [e[0], e[1], e[2], 0.95]);
        if v != self.u.view || f != self.u.fill || e != self.u.edge {
            self.u.view = v;
            self.u.fill = f;
            self.u.edge = e;
            queue.write_buffer(&self.ub, 0, bytemuck::bytes_of(&self.u));
        }
    }

    pub(super) fn draw(&self, rp: &mut wgpu::RenderPass<'_>, globals: &wgpu::BindGroup, gs: &GpuScene) {
        if self.fill.is_none() && self.edges.is_none() && self.dots.is_none() {
            return;
        }
        rp.set_bind_group(0, globals, &[]);
        rp.set_bind_group(1, &self.bg, &[]);
        rp.set_vertex_buffer(0, gs.vb.slice(..));
        if let Some((ib, n)) = &self.fill {
            rp.set_pipeline(&self.p_fill);
            rp.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..*n, 0, 0..1);
        }
        if let Some((ib, n)) = &self.edges {
            rp.set_pipeline(&self.p_edge);
            rp.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..*n, 0, 0..1);
        }
        if let Some((vb, n)) = &self.dots {
            rp.set_pipeline(if self.dots_through { &self.p_dot_through } else { &self.p_dot });
            rp.set_vertex_buffer(0, vb.slice(..));
            rp.draw(0..6, 0..*n);
        }
    }
}

impl ViewportRenderer {
    /// Selected-face overlay: `fill` = triangle list, `edges` = line list, both indexing the
    /// scene's flattened vertex buffer. Empty slices clear the overlay.
    pub fn set_selection_overlay(&mut self, fill: &[u32], edges: &[u32]) {
        let mk = |label: &str, v: &[u32]| {
            (!v.is_empty()).then(|| {
                (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytemuck::cast_slice(v), usage: wgpu::BufferUsages::INDEX }), v.len() as u32)
            })
        };
        self.overlay.fill = mk("selection-fill-ib", fill);
        self.overlay.edges = mk("selection-edge-ib", edges);
    }

    /// Vertex dots of the vertex level (empty = none). `through` = draw them over the
    /// geometry in front (Select through on); otherwise they are depth-tested.
    pub fn set_vertex_dots(&mut self, dots: &[DotInstance], through: bool) {
        self.overlay.dots_through = through;
        self.overlay.dots = (!dots.is_empty()).then(|| {
            (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("vertex-dots"), contents: bytemuck::cast_slice(dots), usage: wgpu::BufferUsages::VERTEX }), dots.len() as u32)
        });
    }

    /// Replace the whole vertex buffer (a mesh edit changed vertex counts but not the
    /// node list, so the render scene re-flattens its geometry without touching textures).
    pub fn replace_vertices(&mut self, scene: &Scene) {
        let Some(gs) = self.scene.as_mut() else { return };
        let contents: &[u8] = if scene.vertices.is_empty() { &[0u8; 48] } else { bytemuck::cast_slice(&scene.vertices) };
        gs.vb = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("vb"), contents, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST });
    }

    /// Re-upload the flattened index buffer and per-draw tables after
    /// [`Scene::flatten_draws`] (vertices unchanged).
    pub fn replace_indices(&mut self, scene: &Scene) {
        let Some(gs) = self.scene.as_mut() else { return };
        let d = &self.device;
        let contents: &[u8] = if scene.indices.is_empty() { &[0u8; 12] } else { bytemuck::cast_slice(&scene.indices) };
        gs.ib = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("ib"), contents, usage: wgpu::BufferUsages::INDEX });
        gs.eb = super::edge_buffer(d, &scene.indices);
        let n = scene.draws.len().max(1) as u64;
        if gs.draw_ub.size() < n * DRAW_STRIDE {
            gs.draw_ub = d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("draw-u"),
                size: n * DRAW_STRIDE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gs.draw_bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("draw"),
                layout: &self.draw_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &gs.draw_ub, offset: 0, size: super::DRAW_BIND }),
                }],
            });
        }
        gs.ranges = scene.draws.iter().map(|d| (d.first_index, d.index_count)).collect();
        gs.draw_mat = scene.draws.iter().map(|d| d.material).collect();
        gs.opaque.clear();
        gs.blend.clear();
    }
}
