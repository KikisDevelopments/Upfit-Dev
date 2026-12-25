//! Reference images (blueprints) drawn inside the viewport pass. Behind the model:
//! drawn right after the background, no depth test / write (opaque parts cover it; the
//! hidden-line wireframe writes depth only, so a wire view shows the image through the car).
//! In front: drawn after every overlay. Each image = one textured quad whose display-space
//! corners come from the app per pane render (`FrameParams::ref_images`). Textures are cached by
//! the app's key (content hash of the image blob) and uploaded once.

use std::collections::HashMap;

use super::{DEPTH, HDR, MSAA};
use eframe::wgpu;
use wgpu::util::DeviceExt;

/// One image to draw in this pane render.
#[derive(Clone, Debug)]
pub struct RefQuad {
    /// cache key (the app's image id / blob hash)
    pub key: u64,
    /// display-space corners: top-left, top-right, bottom-right, bottom-left
    pub corners: [glam::Vec3; 4],
    pub opacity: f32,
    pub front: bool,
    pub highlight: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct QuadU {
    c: [[f32; 4]; 4],
    params: [f32; 4],
}

struct Entry {
    ub: wgpu::Buffer,
    bg: wgpu::BindGroup,
    _tex: wgpu::Texture,
}

pub(super) struct RefImages {
    pipe: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    cache: HashMap<u64, Entry>,
}

impl RefImages {
    pub(super) fn new(device: &wgpu::Device, globals_bgl: &wgpu::BindGroupLayout) -> RefImages {
        let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("refimage.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/refimage.wgsl").into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("refimage"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("refimage"), bind_group_layouts: &[Some(globals_bgl), Some(&bgl)], immediate_size: 0 });
        let premul = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent::OVER,
        };
        let targets = [
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(premul), write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::empty() }),
        ];
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("refimage"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &sm, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState { module: &sm, entry_point: Some("fs"), compilation_options: Default::default(), targets: &targets }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("refimage"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        RefImages { pipe, bgl, sampler, cache: HashMap::new() }
    }

    pub(super) fn has(&self, key: u64) -> bool {
        self.cache.contains_key(&key)
    }

    /// Upload an RGBA8 (sRGB) image once under `key`.
    pub(super) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: u64, w: u32, h: u32, rgba: &[u8]) {
        if self.cache.contains_key(&key) || w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
            return;
        }
        let tex = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("refimage"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &rgba[..(w * h * 4) as usize],
        );
        let view = tex.create_view(&Default::default());
        let ub = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("refimage-quad"),
            contents: bytemuck::bytes_of(&QuadU { c: [[0.0; 4]; 4], params: [0.0; 4] }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("refimage"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        self.cache.insert(key, Entry { ub, bg, _tex: tex });
    }

    /// Write this render's quads (before the pass begins). Each key is drawn once per render.
    pub(super) fn prepare(&self, queue: &wgpu::Queue, quads: &[RefQuad]) {
        for q in quads {
            if let Some(e) = self.cache.get(&q.key) {
                let c = q.corners.map(|v| [v.x, v.y, v.z, 1.0]);
                queue.write_buffer(&e.ub, 0, bytemuck::bytes_of(&QuadU { c, params: [q.opacity.clamp(0.0, 1.0), q.highlight as u32 as f32, 0.0, 0.0] }));
            }
        }
    }

    pub(super) fn draw(&self, rp: &mut wgpu::RenderPass<'_>, globals: &wgpu::BindGroup, quads: &[RefQuad], front: bool) {
        let mut set = false;
        for q in quads.iter().filter(|q| q.front == front) {
            let Some(e) = self.cache.get(&q.key) else { continue };
            if !set {
                rp.set_pipeline(&self.pipe);
                rp.set_bind_group(0, globals, &[]);
                set = true;
            }
            rp.set_bind_group(1, &e.bg, &[]);
            rp.draw(0..6, 0..1);
        }
    }
}
