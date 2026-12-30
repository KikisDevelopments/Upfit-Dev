//! wgpu viewport renderer.
//!
//! Integration with egui: we render into our own offscreen textures and register the final
//! `Rgba8Unorm` texture with egui-wgpu (`Renderer::register_native_texture`), then paint it as an
//! image filling the viewport tab rect. Rendering is encoded + submitted on the same
//! device/queue eframe uses, *before* egui's own frame is submitted, so the texture is ready
//! when egui samples it. Texture size == viewport rect × pixels_per_point (exact physical
//! pixels), recreated on resize/DPI change.

use std::time::Instant;

use eframe::egui;
use eframe::egui_wgpu;
use eframe::wgpu;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::scene::{MatKind, Scene, Vertex};
use crate::textures::Prepared;

mod col_overlay;
pub mod lazy;
mod lights;
mod overlay;
// reference images (blueprints) in the views
pub mod refimage;
pub use col_overlay::ColVertex;
pub use overlay::{dot_color, DotInstance};
pub use lights::{CoronaInstance, LightVertex, CHANNELS as LIGHT_CHANNELS, SIRENS as LIGHT_SIRENS, SIREN_BASE};

pub const MSAA: u32 = 4;
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const OUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DRAW_STRIDE: u64 = 256;
/// Bytes of [`DrawU`] the shaders read; every bind group and the layout use this one value
/// (a leftover 80 ended the program when an edit made more draws than before).
const DRAW_BIND: Option<wgpu::BufferSize> = wgpu::BufferSize::new(128);

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    key_dir: [f32; 4],
    fill_dir: [f32; 4],
    grid: [f32; 4],
    grid_center: [f32; 4],
    misc: [f32; 4],
    /// vertex-colour channel view: mode (0 off, 1 RGB, 2 R, 3 G, 4 B, 5 A grey,
    /// 6 A light-ID palette), -, -, -
    vcol: [f32; 4],
    /// brush cursor: world centre xyz, radius (<= 0 = hidden)
    brush: [f32; 4],
    /// orthographic view grid plane: u axis, v axis (unit, world), plane origin +
    /// mode (w: 0 = ground grid of the perspective view, 1 = view-plane grid)
    grid_u: [f32; 4],
    grid_v: [f32; 4],
    grid_o: [f32; 4],
    /// theme colours of the view (`theme::renderer_colors`)
    th: [[f32; 4]; 9],
    /// lights the sirens cast: how many, strength of the view's own lamps; the ground's centre and
    /// radius; the lights
    cast_n: [f32; 4],
    ground: [f32; 4],
    casts: [crate::siren_cast::Cast; crate::siren_cast::MAX_CAST],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DrawU {
    color: [f32; 4],
    emissive: [f32; 4],
    params: [f32; 4],
    /// has diffuse texture, cutout, 0, 0
    extra: [f32; 4],
    /// diffuse multiplier (rgb)
    tint: [f32; 4],
    /// has normal map, has spec map, placeholder diffuse, bumpiness
    detail: [f32; 4],
    /// spec map intensity mask (rgb), specular intensity multiplier
    spec: [f32; 4],
    /// highlight colour (rgb), 1 = use it instead of the accent
    highlight: [f32; 4],
    _pad: [f32; 32], // pad to 256 (dynamic offset alignment)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostU {
    texel: [f32; 2],
    dir: [f32; 2],
    params: [f32; 4],
}

/// Per-draw state decided by the app (visibility/selection/isolate).
#[derive(Clone, Copy, Default)]
pub struct DrawState {
    pub visible: bool,
    /// 0 = no, 1 = node selection (orange), 2 = material highlight (accent blue)
    pub selected: u8,
    pub ghost: bool,
    /// a disabled node (visible, not selectable): drawn dimmed and greyed
    pub dim: bool,
    /// a stock part the mod-kit wizard will hide ("parts that disappear"): drawn
    /// like a disabled part (dim + hatch) but in a red tint, opaque, so it reads as "goes away"
    pub mark: bool,
    /// highlight colour (linear rgb) instead of the accent blue of `selected` = 2
    pub tint: Option<[f32; 3]>,
}

pub struct FrameParams {
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: Vec3,
    pub radius: f32,
    pub grid_spacing: f32,
    pub ground_y: f32,
    pub grid_center: [f32; 2],
    pub grid_extent: f32,
    pub show_grid: bool,
    pub glow: bool,
    pub vertex_colors: bool,
    pub textures: bool,
    /// Vertex-colour channel view mode (see [`VcolMode`]); unlit, exact byte values on screen.
    pub vcol_mode: u32,
    /// Vertex-paint brush cursor (world centre, world radius).
    pub brush: Option<(Vec3, f32)>,
    /// Wireframe shading (hidden-line: triangle edges, depth-tested).
    pub wire: bool,
    /// Orthographic view grid in the view plane: (u axis, v axis, plane origin);
    /// `grid_center` is then the (u, v) centre of the grid square. None = ground grid.
    pub grid_plane: Option<(Vec3, Vec3, Vec3)>,
    /// Reference images of this pane (behind / in front of the model).
    pub ref_images: Vec<refimage::RefQuad>,
    /// View > Detail maps (normal + specular maps, placeholder diffuse fix)
    pub detail: bool,
}

/// Viewport vertex-colour channel views (View > Vertex colour).
pub mod vcol_mode {
    pub const OFF: u32 = 0;
    pub const RGB: u32 = 1;
    pub const R: u32 = 2;
    pub const G: u32 = 3;
    pub const B: u32 = 4;
    pub const A_GREY: u32 = 5;
    pub const A_IDS: u32 = 6;
}

struct Tex {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
}

fn make_tex(
    device: &wgpu::Device,
    label: &str,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    samples: u32,
    usage: wgpu::TextureUsages,
) -> Tex {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    Tex { tex, view }
}

struct Targets {
    size: [u32; 2],
    msaa_color: Tex,
    msaa_glow: Tex,
    depth: Tex,
    hdr: Tex,
    glow: Tex,
    half: [Tex; 2],
    quarter: [Tex; 2],
    output: Tex,
    /// (bind group, uniform buffer, target index) per post pass, in order
    post: Vec<(wgpu::BindGroup, wgpu::Buffer)>,
}

/// GPU resources of one loaded scene. Built on the loader thread ([`Uploader::upload`]).
pub struct GpuScene {
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    /// triangle edges as a line list (2 x the index buffer: edges of triangle t sit
    /// at 6t..6t+6), drawn by wireframe views with the per-draw ranges doubled
    eb: wgpu::Buffer,
    draw_ub: wgpu::Buffer,
    draw_bg: wgpu::BindGroup,
    /// (first index, count) per draw
    ranges: Vec<(u32, u32)>,
    /// material index per draw
    draw_mat: Vec<usize>,
    /// one bind group (diffuse view + sampler) per material
    mat_bg: Vec<wgpu::BindGroup>,
    /// GPU textures by scene texture index (diffuse-used ones only)
    pub textures: Vec<Option<wgpu::Texture>>,
    opaque: Vec<usize>,
    blend: Vec<usize>,
    /// textured glass draws whose solid texels (texture alpha ~1: black frit
    /// border, black trim on a glass shader) are drawn in the opaque pass with depth write;
    /// the same draws' see-through texels go through the blend pass
    glass_solid: Vec<usize>,
    pub stats: UploadStats,
}

#[derive(Clone, Debug, Default)]
pub struct UploadStats {
    pub ms: f64,
    pub geometry_bytes: u64,
    pub texture_bytes: u64,
    pub textures: u32,
    pub bc_native: u32,
}

/// Everything needed to create scene GPU resources off the UI thread (wgpu handles are
/// `Clone + Send + Sync`).
#[derive(Clone)]
pub struct Uploader {
    device: wgpu::Device,
    queue: wgpu::Queue,
    draw_bgl: wgpu::BindGroupLayout,
    mat_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    pub bc: bool,
}

pub struct ViewportRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    globals_ub: wgpu::Buffer,
    globals_bg: wgpu::BindGroup,
    draw_bgl: wgpu::BindGroupLayout,
    mat_bgl: wgpu::BindGroupLayout,
    post_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    tex_sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    pub bc_supported: bool,
    p_background: wgpu::RenderPipeline,
    p_opaque: wgpu::RenderPipeline,
    p_blend: wgpu::RenderPipeline,
    /// the opaque pipeline with a depth bias (solid texels of alpha-textured layers)
    p_opaque_bias: wgpu::RenderPipeline,
    p_grid: wgpu::RenderPipeline,
    /// the plain ground of the light preview
    p_ground: wgpu::RenderPipeline,
    p_down: wgpu::RenderPipeline,
    p_blur: wgpu::RenderPipeline,
    p_composite: wgpu::RenderPipeline,
    /// wireframe views (depth-only triangles, then depth-tested triangle edges)
    p_wire_depth: wgpu::RenderPipeline,
    p_wire: wgpu::RenderPipeline,
    /// one set of render targets + egui texture per viewport pane; `targets` /
    /// `texture_id` hold the slot in use ([`ViewportRenderer::use_slot`])
    slots: Vec<(Option<Targets>, Option<egui::TextureId>)>,
    cur_slot: usize,
    /// Selection overlay pipelines + index buffers (`renderer/overlay.rs`).
    overlay: overlay::Overlay,
    /// Collision overlay pipelines + vertex buffers (`renderer/col_overlay.rs`).
    col_overlay: col_overlay::ColOverlay,
    /// Light preview pipelines (`renderer/lights.rs`).
    lights: lights::Lights,
    /// reference image quads + texture cache
    refs: refimage::RefImages,
    targets: Option<Targets>,
    scene: Option<GpuScene>,
    pub texture_id: Option<egui::TextureId>,
    pub last_cpu_ms: f64,
    /// Channel view active: glass draws go through the opaque pass (alpha readable), set by the
    /// app before [`ViewportRenderer::update_draws`].
    pub vcol_mode: u32,
    /// Copy of an earlier output (LOD split compare): texture, egui id, size.
    aux: Option<(Tex, egui::TextureId, [u32; 2])>,
    /// Draws shown with the UV checker texture (the UV editor's "checker on the
    /// model"), and the checker's material bind group.
    checker: Vec<bool>,
    checker_bg: Option<wgpu::BindGroup>,
    /// Draws shown with a preview texture (the AO bake result before Keep /
    /// Discard) and its material bind group; wins over the checker.
    preview: Vec<bool>,
    preview_bg: Option<wgpu::BindGroup>,
}

impl ViewportRenderer {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let device = rs.device.clone();
        let queue = rs.queue.clone();
        let scene_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/scene.wgsl").into()),
        });
        let post_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
        });
        let globals_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let draw_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("draw"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: DRAW_BIND,
                },
                count: None,
            }],
        });
        let mat_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // normal map, specular map (linear views)
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        // trilinear + 8x anisotropic, wrap (GTA UVs tile)
        let tex_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("diffuse"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let white = {
            let t = device.create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("white"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255, 255, 255, 255],
            );
            t.create_view(&Default::default())
        };
        let bc_supported = device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
            && std::env::var_os("UPFIT_NO_BC").is_none();
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let globals_ub = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals_ub.as_entire_binding() }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&globals_bgl), Some(&draw_bgl), Some(&mat_bgl)],
            immediate_size: 0,
        });
        let bg_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene-globals"),
            bind_group_layouts: &[Some(&globals_bgl)],
            immediate_size: 0,
        });
        let post_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&post_bgl)],
            immediate_size: 0,
        });

        let vbl = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Unorm8x4, 4 => Float32x2],
        };
        let premul = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let targets_opaque = [
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL }),
        ];
        let targets_blend = [
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(premul), write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: HDR, blend: Some(premul), write_mask: wgpu::ColorWrites::ALL }),
        ];
        let depth = |write: bool, cmp: wgpu::CompareFunction| {
            Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(write),
                depth_compare: Some(cmp),
                stencil: Default::default(),
                bias: Default::default(),
            })
        };
        // layers drawn ON a surface (decals, badges, the solid texels of glass and
        // alpha-textured shaders) are pulled slightly towards the camera so they never z-fight
        let depth_bias = |write: bool, cmp: wgpu::CompareFunction| {
            Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(write),
                depth_compare: Some(cmp),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState { constant: -2, slope_scale: -1.0, clamp: 0.0 },
            })
        };
        let ms = wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false };
        let prim = wgpu::PrimitiveState { cull_mode: None, ..Default::default() };
        let mk = |label: &str,
                  layout: &wgpu::PipelineLayout,
                  vs: &str,
                  fs: &str,
                  buffers: &[Option<wgpu::VertexBufferLayout>],
                  targets: &[Option<wgpu::ColorTargetState>],
                  ds: Option<wgpu::DepthStencilState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &scene_sm,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: prim,
                depth_stencil: ds,
                multisample: ms,
                fragment: Some(wgpu::FragmentState {
                    module: &scene_sm,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let vb_some = [Some(vbl.clone())];
        let overlay = overlay::Overlay::new(&device, &globals_bgl, &vbl);
        let col_overlay = col_overlay::ColOverlay::new(&device, &globals_bgl);
        let lights = lights::Lights::new(&device, &globals_bgl, &mat_bgl);
        let refs = refimage::RefImages::new(&device, &globals_bgl);
        let p_background = mk("background", &bg_layout, "vs_full", "fs_background", &[], &targets_opaque, depth(false, wgpu::CompareFunction::Always));
        let p_opaque = mk("opaque", &scene_layout, "vs_mesh", "fs_opaque", &vb_some, &targets_opaque, depth(true, wgpu::CompareFunction::Less));
        let p_blend = mk("blend", &scene_layout, "vs_mesh", "fs_blend", &vb_some, &targets_blend, depth_bias(false, wgpu::CompareFunction::LessEqual));
        let p_opaque_bias = mk("opaque layer", &scene_layout, "vs_mesh", "fs_opaque", &vb_some, &targets_opaque, depth_bias(true, wgpu::CompareFunction::Less));
        let p_grid = mk("grid", &bg_layout, "vs_grid", "fs_grid", &[], &targets_blend, depth(false, wgpu::CompareFunction::LessEqual));
        // never wins against the tyres that stand on it; writes no depth, so the grid still shows on top
        let p_ground = mk("ground", &bg_layout, "vs_ground", "fs_ground", &[], &targets_blend, depth(false, wgpu::CompareFunction::Less));
        // wireframe views - globals + per-draw uniforms only (no material textures)
        let wire_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wire"),
            bind_group_layouts: &[Some(&globals_bgl), Some(&draw_bgl)],
            immediate_size: 0,
        });
        let targets_mask = [
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::empty() }),
            Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::empty() }),
        ];
        let p_wire_depth = mk("wire-depth", &wire_layout, "vs_mesh", "fs_depth_only", &vb_some, &targets_mask, depth(true, wgpu::CompareFunction::Less));
        let p_wire = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wire"),
            layout: Some(&wire_layout),
            vertex: wgpu::VertexState { module: &scene_sm, entry_point: Some("vs_wire"), compilation_options: Default::default(), buffers: &vb_some },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::LineList, cull_mode: None, ..Default::default() },
            depth_stencil: depth(false, wgpu::CompareFunction::LessEqual),
            multisample: ms,
            fragment: Some(wgpu::FragmentState { module: &scene_sm, entry_point: Some("fs_wire"), compilation_options: Default::default(), targets: &targets_opaque }),
            multiview_mask: None,
            cache: None,
        });

        let mk_post = |label: &str, fs: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&post_layout),
                vertex: wgpu::VertexState {
                    module: &post_sm,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &post_sm,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let p_down = mk_post("bloom-down", "fs_down", HDR);
        let p_blur = mk_post("bloom-blur", "fs_blur", HDR);
        let p_composite = mk_post("composite", "fs_composite", OUT);

        Self {
            device,
            queue,
            globals_ub,
            globals_bg,
            draw_bgl,
            mat_bgl,
            post_bgl,
            sampler,
            tex_sampler,
            white,
            bc_supported,
            p_background,
            p_opaque,
            p_blend,
            p_opaque_bias,
            p_grid,
            p_ground,
            p_down,
            p_blur,
            p_composite,
            p_wire_depth,
            p_wire,
            slots: Vec::new(),
            cur_slot: 0,
            overlay,
            col_overlay,
            lights,
            refs,
            targets: None,
            scene: None,
            texture_id: None,
            last_cpu_ms: 0.0,
            vcol_mode: 0,
            aux: None,
            checker: Vec::new(),
            checker_bg: None,
            preview: Vec::new(),
            preview_bg: None,
        }
    }

    /// Show the UV checker on these draws (per draw index; empty = none).
    pub fn set_checker(&mut self, draws: &[bool]) {
        self.checker = draws.to_vec();
        if self.checker_bg.is_none() && self.checker.iter().any(|x| *x) {
            let mips = crate::textures::build_mips(crate::uv_editor::checker_rgba(512), 512, 512, true);
            let p = Prepared { format: wgpu::TextureFormat::Rgba8UnormSrgb, width: 512, height: 512, mips, path: "uv checker".into() };
            let tex = self.uploader().create_texture("uv_checker", &p);
            let view = tex.create_view(&Default::default());
            self.checker_bg = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("uv checker"),
                layout: &self.mat_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.tex_sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.white) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.white) },
                ],
            }));
        }
    }

    fn checker_on(&self, draw: usize) -> bool {
        self.checker_bg.is_some() && self.checker.get(draw).copied().unwrap_or(false)
    }

    /// Show `rgba` (sRGB) on these draws instead of their diffuse (None / empty
    /// mask = off). Untinted, so a grey AO bake reads as it is.
    pub fn set_preview_texture(&mut self, draws: &[bool], image: Option<(u32, u32, &[u8])>) {
        self.preview = draws.to_vec();
        self.preview_bg = None;
        let Some((w, h, px)) = image.filter(|_| draws.iter().any(|x| *x)) else {
            self.preview.clear();
            return;
        };
        let mips = crate::textures::build_mips(px.to_vec(), w, h, true);
        let p = Prepared { format: wgpu::TextureFormat::Rgba8UnormSrgb, width: w, height: h, mips, path: "bake preview".into() };
        let tex = self.uploader().create_texture("bake_preview", &p);
        let view = tex.create_view(&Default::default());
        self.preview_bg = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bake preview"),
            layout: &self.mat_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.tex_sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.white) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.white) },
            ],
        }));
    }

    fn preview_on(&self, draw: usize) -> bool {
        self.preview_bg.is_some() && self.preview.get(draw).copied().unwrap_or(false)
    }

    /// Copy the current output into a second egui texture (the LOD panel renders L0,
    /// snapshots it here, then renders the reviewed LOD; the viewport shows both side by side).
    /// Additive: a GPU texture-to-texture copy, no change to the render passes.
    pub fn snapshot_output(&mut self, rs: &egui_wgpu::RenderState) -> Option<egui::TextureId> {
        let size = self.targets.as_ref()?.size;
        if self.aux.as_ref().is_none_or(|a| a.2 != size) {
            let tex = make_tex(&self.device, "viewport-aux", size[0], size[1], OUT, 1, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
            let mut r = rs.renderer.write();
            let id = match self.aux.take() {
                Some((_, id, _)) => {
                    r.update_egui_texture_from_wgpu_texture(&self.device, &tex.view, wgpu::FilterMode::Nearest, id);
                    id
                }
                None => r.register_native_texture(&self.device, &tex.view, wgpu::FilterMode::Nearest),
            };
            self.aux = Some((tex, id, size));
        }
        let t = self.targets.as_ref()?;
        let (aux, id, _) = self.aux.as_ref()?;
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_texture(t.output.tex.as_image_copy(), aux.tex.as_image_copy(), wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 });
        self.queue.submit([enc.finish()]);
        Some(*id)
    }

    /// The aux texture of [`ViewportRenderer::snapshot_output`] at the current size.
    pub fn aux_texture_id(&self) -> Option<egui::TextureId> {
        let size = self.targets.as_ref()?.size;
        self.aux.as_ref().filter(|a| a.2 == size).map(|a| a.1)
    }

    pub fn size(&self) -> Option<[u32; 2]> {
        self.targets.as_ref().map(|t| t.size)
    }

    /// Switch the render targets + egui texture to pane `i` (each pane keeps its own
    /// size and image; the scene, overlays and pipelines are shared).
    pub fn use_slot(&mut self, i: usize) {
        if i == self.cur_slot {
            return;
        }
        while self.slots.len() <= i.max(self.cur_slot) {
            self.slots.push((None, None));
        }
        self.slots[self.cur_slot] = (self.targets.take(), self.texture_id.take());
        let (t, id) = std::mem::take(&mut self.slots[i]);
        self.targets = t;
        self.texture_id = id;
        self.cur_slot = i;
    }

    /// (Re)create render targets for a new physical size; re-registers the egui texture.
    pub fn ensure_size(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2]) -> bool {
        let size = [size[0].max(16), size[1].max(16)];
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return false;
        }
        let d = &self.device;
        let [w, h] = size;
        let ra = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let rt = ra | wgpu::TextureUsages::TEXTURE_BINDING;
        let (hw, hh) = ((w / 2).max(1), (h / 2).max(1));
        let (qw, qh) = ((w / 4).max(1), (h / 4).max(1));
        let msaa_color = make_tex(d, "msaa-color", w, h, HDR, MSAA, ra);
        let msaa_glow = make_tex(d, "msaa-glow", w, h, HDR, MSAA, ra);
        let depth = make_tex(d, "depth", w, h, DEPTH, MSAA, ra);
        let hdr = make_tex(d, "hdr", w, h, HDR, 1, rt);
        let glow = make_tex(d, "glow", w, h, HDR, 1, rt);
        let half = [make_tex(d, "half0", hw, hh, HDR, 1, rt), make_tex(d, "half1", hw, hh, HDR, 1, rt)];
        let quarter = [make_tex(d, "q0", qw, qh, HDR, 1, rt), make_tex(d, "q1", qw, qh, HDR, 1, rt)];
        let output = make_tex(d, "viewport-out", w, h, OUT, 1, rt | wgpu::TextureUsages::COPY_SRC);

        let tx = |x: u32, y: u32| [1.0 / x as f32, 1.0 / y as f32];
        let mut post = vec![];
        let mut add = |src: [&wgpu::TextureView; 3], u: PostU| {
            let ub = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("post-u"),
                contents: bytemuck::bytes_of(&u),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post"),
                layout: &self.post_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src[0]) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(src[1]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(src[2]) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 4, resource: ub.as_entire_binding() },
                ],
            });
            post.push((bg, ub));
        };
        let p = |texel, dir| PostU { texel, dir, params: [0.0; 4] };
        // 0: glow -> half0, 1: half0 -> half1 (H), 2: half1 -> half0 (V)
        add([&glow.view, &glow.view, &glow.view], p(tx(w, h), [0.0, 0.0]));
        add([&half[0].view, &half[0].view, &half[0].view], p(tx(hw, hh), [1.0, 0.0]));
        add([&half[1].view, &half[1].view, &half[1].view], p(tx(hw, hh), [0.0, 1.0]));
        // 3: half0 -> q0, 4: q0 -> q1 (H), 5: q1 -> q0 (V)
        add([&half[0].view, &half[0].view, &half[0].view], p(tx(hw, hh), [0.0, 0.0]));
        add([&quarter[0].view, &quarter[0].view, &quarter[0].view], p(tx(qw, qh), [1.0, 0.0]));
        add([&quarter[1].view, &quarter[1].view, &quarter[1].view], p(tx(qw, qh), [0.0, 1.0]));
        // 6: composite(hdr, half0, q0) -> output
        add([&hdr.view, &half[0].view, &quarter[0].view], p(tx(w, h), [0.0, 0.0]));

        // register / update the egui texture
        {
            let mut r = rs.renderer.write();
            match self.texture_id {
                Some(id) => r.update_egui_texture_from_wgpu_texture(d, &output.view, wgpu::FilterMode::Nearest, id),
                None => self.texture_id = Some(r.register_native_texture(d, &output.view, wgpu::FilterMode::Nearest)),
            }
        }
        self.targets = Some(Targets { size, msaa_color, msaa_glow, depth, hdr, glow, half, quarter, output, post });
        true
    }

    pub fn uploader(&self) -> Uploader {
        Uploader {
            device: self.device.clone(),
            queue: self.queue.clone(),
            draw_bgl: self.draw_bgl.clone(),
            mat_bgl: self.mat_bgl.clone(),
            sampler: self.tex_sampler.clone(),
            white: self.white.clone(),
            bc: self.bc_supported,
        }
    }

    pub fn set_scene(&mut self, gs: Option<GpuScene>) {
        self.scene = gs;
    }

    /// Rewrite per-draw uniforms and pass lists (cheap; called when selection/visibility changes).
    pub fn update_draws(&mut self, scene: &Scene, states: &[DrawState]) {
        let Some(gs) = self.scene.as_mut() else { return };
        let mut data: Vec<DrawU> = Vec::with_capacity(scene.draws.len());
        gs.opaque.clear();
        gs.blend.clear();
        gs.glass_solid.clear();
        let mut ghosts = vec![];
        for (i, dr) in scene.draws.iter().enumerate() {
            let m = &scene.materials[dr.material];
            let st = states.get(i).copied().unwrap_or_default();
            let glass = m.kind == MatKind::Glass;
            // an alpha / decal-bucket shader (badges, decals, dash) with a texture
            let em = if m.kind == MatKind::Emissive { 1.0 } else { 0.0 };
            let textured = m.diffuse.is_some_and(|t| gs.textures.get(t).is_some_and(|x| x.is_some()));
            // the UV checker replaces the diffuse map (untinted) on the edited part
            let ck = (self.checker_bg.is_some() && self.checker.get(i).copied().unwrap_or(false)) || (self.preview_bg.is_some() && self.preview.get(i).copied().unwrap_or(false));
            let textured = textured || ck;
            let tint = if ck { [1.0, 1.0, 1.0] } else { m.tint };
            data.push(DrawU {
                color: [m.color[0], m.color[1], m.color[2], m.alpha],
                emissive: [m.emissive[0], m.emissive[1], m.emissive[2], em],
                params: [m.gloss, st.selected as f32, if st.ghost { 1.0 } else if st.dim { 0.25 } else { 0.0 }, glass as u32 as f32],
                extra: [if self.preview_bg.is_some() && self.preview.get(i).copied().unwrap_or(false) { 2.0 } else { textured as u32 as f32 }, m.cutout as u32 as f32, st.mark as u32 as f32, (m.alpha_layer && !glass) as u32 as f32],
                tint: [tint[0], tint[1], tint[2], if m.on_uv2 && !ck { 2.0 } else { 1.0 }],
                detail: {
                    let dt = &m.detail;
                    let has = |t: Option<usize>| t.is_some_and(|t| gs.textures.get(t).is_some_and(|x| x.is_some())) && !ck;
                    [has(dt.normal) as u32 as f32, has(dt.spec) as u32 as f32, (dt.placeholder && !ck) as u32 as f32, dt.bump]
                },
                spec: [m.detail.spec_mask[0], m.detail.spec_mask[1], m.detail.spec_mask[2], m.detail.spec_mult],
                highlight: st.tint.map(|t| [t[0], t[1], t[2], 1.0]).unwrap_or_default(),
                _pad: [0.0; 32],
            });
            if !st.visible {
                continue;
            }
            if st.ghost {
                ghosts.push(i);
            } else if glass && self.vcol_mode == 0 {
                gs.blend.push(i);
                if textured {
                    gs.glass_solid.push(i);
                }
            } else if m.alpha_layer && textured && self.vcol_mode == 0 {
                // decal / badge layers: solid texels (and the whole layer with
                // textures off) in the biased opaque pass, see-through texels blended
                gs.blend.push(i);
                gs.glass_solid.push(i);
            } else {
                gs.opaque.push(i);
            }
        }
        // fewer bind-group switches: opaque draws grouped by material
        let dm = &gs.draw_mat;
        gs.opaque.sort_by_key(|i| dm[*i]);
        gs.blend.extend(ghosts);
        if !data.is_empty() {
            self.queue.write_buffer(&gs.draw_ub, 0, bytemuck::cast_slice(&data));
        }
    }

    /// Rebuild per-material bind groups and the per-draw material list after the scene's
    /// materials changed (Materials editor: edit, duplicate, assign, texture swap).
    pub fn rebuild_materials(&mut self, scene: &Scene) {
        let Some(gs) = self.scene.as_mut() else { return };
        let views: Vec<Option<wgpu::TextureView>> = gs.textures.iter().map(|t| t.as_ref().map(|t| t.create_view(&Default::default()))).collect();
        let lin = linear_views(&gs.textures);
        gs.mat_bg = scene
            .materials
            .iter()
            .map(|m| {
                let view = m.diffuse.and_then(|t| views.get(t).and_then(|v| v.as_ref())).unwrap_or(&self.white);
                let nv = m.detail.normal.and_then(|t| lin.get(t).and_then(|v| v.as_ref())).unwrap_or(&self.white);
                let sv = m.detail.spec.and_then(|t| lin.get(t).and_then(|v| v.as_ref())).unwrap_or(&self.white);
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("material"),
                    layout: &self.mat_bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.tex_sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(nv) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(sv) },
                    ],
                })
            })
            .collect();
        gs.draw_mat = scene.draws.iter().map(|d| d.material).collect();
    }

    /// Upload the prepared texture `ti` of `scene` (texture-swap preview). Returns true when a
    /// new GPU texture was created.
    pub fn upload_texture(&mut self, scene: &mut Scene, ti: usize) -> bool {
        let up = self.uploader();
        let Some(gs) = self.scene.as_mut() else { return false };
        let Some(info) = scene.textures.get_mut(ti) else { return false };
        let Some(p) = info.prepared.take() else { return false };
        let t = up.create_texture(&info.name, &p);
        info.on_gpu = true;
        if gs.textures.len() <= ti {
            gs.textures.resize_with(ti + 1, || None);
        }
        gs.textures[ti] = Some(t);
        true
    }

    /// Small egui-displayable views of the uploaded diffuse textures (non-sRGB view of the
    /// sRGB texture so egui gets gamma-encoded values), base mip chosen near 128 px.
    pub fn register_thumbnails(&mut self, rs: &egui_wgpu::RenderState) -> Vec<(usize, egui::TextureId)> {
        let Some(gs) = self.scene.as_ref() else { return vec![] };
        let mut out = vec![];
        let mut r = rs.renderer.write();
        for (i, t) in gs.textures.iter().enumerate() {
            let Some(t) = t else { continue };
            let mut mip = 0;
            while mip + 1 < t.mip_level_count() && (t.width() >> mip) > 128 && (t.height() >> mip) > 128 {
                mip += 1;
            }
            let view = t.create_view(&wgpu::TextureViewDescriptor {
                format: Some(t.format().remove_srgb_suffix()),
                base_mip_level: mip,
                mip_level_count: Some(1),
                ..Default::default()
            });
            out.push((i, r.register_native_texture(&self.device, &view, wgpu::FilterMode::Linear)));
        }
        out
    }

    pub fn free_thumbnails(&mut self, rs: &egui_wgpu::RenderState, ids: &[(usize, egui::TextureId)]) {
        let mut r = rs.renderer.write();
        for (_, id) in ids {
            r.free_texture(id);
        }
    }

    pub fn render(&mut self, fp: &FrameParams) {
        let t0 = Instant::now();
        let Some(t) = self.targets.as_ref() else { return };
        let vp = fp.proj * fp.view;
        let key = Vec3::new(0.45, 0.80, 0.40).normalize();
        let fill = Vec3::new(-0.6, 0.25, -0.55).normalize();
        let (casts, cast_n, ground, lamps) = self.lights.cast(!fp.wire && fp.vcol_mode == 0, fp.eye.y);
        let stage = self.lights.stage(!fp.wire && fp.vcol_mode == 0);
        let g = Globals {
            view_proj: vp.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            cam_pos: [fp.eye.x, fp.eye.y, fp.eye.z, fp.radius],
            key_dir: [key.x, key.y, key.z, 0.0],
            fill_dir: [fill.x, fill.y, fill.z, 0.0],
            grid: [fp.grid_spacing, fp.ground_y, fp.grid_extent, fp.show_grid as u32 as f32],
            grid_center: [fp.grid_center[0], fp.grid_center[1], 0.0, 0.0],
            misc: [0.035, fp.glow as u32 as f32, fp.vertex_colors as u32 as f32, fp.textures as u32 as f32],
            vcol: [fp.vcol_mode as f32, fp.detail as u32 as f32, 0.0, 0.0],
            brush: match fp.brush {
                Some((c, r)) => [c.x, c.y, c.z, r],
                None => [0.0, 0.0, 0.0, -1.0],
            },
            grid_u: fp.grid_plane.map(|p| [p.0.x, p.0.y, p.0.z, 0.0]).unwrap_or([1.0, 0.0, 0.0, 0.0]),
            grid_v: fp.grid_plane.map(|p| [p.1.x, p.1.y, p.1.z, 0.0]).unwrap_or([0.0, 0.0, 1.0, 0.0]),
            grid_o: fp.grid_plane.map(|p| [p.2.x, p.2.y, p.2.z, 1.0]).unwrap_or([0.0; 4]),
            th: {
                let mut c = crate::theme::renderer_colors();
                // the ground line to the front is Y (green) under the Blender keys
                if crate::axes::z_up() {
                    c.swap(7, 8);
                }
                c
            },
            cast_n: [cast_n as f32, lamps, stage as u32 as f32, 0.0],
            ground: ground.unwrap_or_default(),
            casts,
        };
        // channel views read exact byte values: no bloom, no vignette; wireframe: no glow
        let glow = fp.glow && fp.vcol_mode == 0 && !fp.wire;
        self.queue.write_buffer(&self.globals_ub, 0, bytemuck::bytes_of(&g));
        self.overlay.set_view(&self.queue, t.size);
        let comp = PostU {
            texel: [1.0 / t.size[0] as f32, 1.0 / t.size[1] as f32],
            dir: [0.0, 0.0],
            // light preview: more of the narrow blur, less of the wide one, so that the glow hugs the lens
            params: [if self.lights.active { 1.5 } else { 1.1 }, if self.lights.active { 0.6 } else { 1.6 }, glow as u32 as f32, if fp.vcol_mode == 0 { 0.35 } else { 0.0 }],
        };
        self.queue.write_buffer(&t.post[6].1, 0, bytemuck::bytes_of(&comp));

        self.refs.prepare(&self.queue, &fp.ref_images);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("viewport") });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &t.msaa_color.view,
                        depth_slice: None,
                        resolve_target: Some(&t.hdr.view),
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Discard },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &t.msaa_glow.view,
                        depth_slice: None,
                        resolve_target: Some(&t.glow.view),
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Discard },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth.view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_bind_group(0, &self.globals_bg, &[]);
            rp.set_pipeline(&self.p_background);
            rp.draw(0..3, 0..1);
            // reference images behind the model
            self.refs.draw(&mut rp, &self.globals_bg, &fp.ref_images, false);
            if let Some(gs) = self.scene.as_ref() {
                rp.set_vertex_buffer(0, gs.vb.slice(..));
                rp.set_index_buffer(gs.ib.slice(..), wgpu::IndexFormat::Uint32);
                if fp.wire {
                    // hidden-line wireframe - opaque triangles fill depth only (glass
                    // stays see-through), then every visible draw's triangle edges, depth-tested
                    rp.set_pipeline(&self.p_wire_depth);
                    for &i in gs.opaque.iter().filter(|&&i| !self.lights.owns(i)) {
                        let (first, count) = gs.ranges[i];
                        rp.set_bind_group(1, &gs.draw_bg, &[(i as u64 * DRAW_STRIDE) as u32]);
                        rp.draw_indexed(first..first + count, 0, 0..1);
                    }
                    rp.set_index_buffer(gs.eb.slice(..), wgpu::IndexFormat::Uint32);
                    rp.set_pipeline(&self.p_wire);
                    for &i in gs.opaque.iter().chain(gs.blend.iter()).filter(|&&i| !self.lights.owns(i)) {
                        let (first, count) = gs.ranges[i];
                        rp.set_bind_group(1, &gs.draw_bg, &[(i as u64 * DRAW_STRIDE) as u32]);
                        rp.draw_indexed(first * 2..(first + count) * 2, 0, 0..1);
                    }
                } else {
                    rp.set_pipeline(&self.p_opaque);
                    let mut cur_mat = usize::MAX;
                    for &i in gs.opaque.iter().filter(|&&i| !self.lights.owns(i)) {
                        let (first, count) = gs.ranges[i];
                        if self.preview_on(i) {
                            rp.set_bind_group(2, self.preview_bg.as_ref().unwrap(), &[]);
                            cur_mat = usize::MAX;
                        } else if self.checker_on(i) {
                            rp.set_bind_group(2, self.checker_bg.as_ref().unwrap(), &[]);
                            cur_mat = usize::MAX;
                        } else if gs.draw_mat[i] != cur_mat {
                            cur_mat = gs.draw_mat[i];
                            rp.set_bind_group(2, &gs.mat_bg[cur_mat], &[]);
                        }
                        rp.set_bind_group(1, &gs.draw_bg, &[(i as u64 * DRAW_STRIDE) as u32]);
                        rp.draw_indexed(first..first + count, 0, 0..1);
                    }
                    // the solid texels of textured glass and decal / badge layers
                    // (fs_opaque discards the rest), depth-biased over the surface under them
                    rp.set_pipeline(&self.p_opaque_bias);
                    for &i in gs.glass_solid.iter().filter(|&&i| !self.lights.owns(i)) {
                        let (first, count) = gs.ranges[i];
                        rp.set_bind_group(2, &gs.mat_bg[gs.draw_mat[i]], &[]);
                        rp.set_bind_group(1, &gs.draw_bg, &[(i as u64 * DRAW_STRIDE) as u32]);
                        rp.draw_indexed(first..first + count, 0, 0..1);
                    }
                }
            }
            if ground.is_some() {
                rp.set_pipeline(&self.p_ground);
                rp.draw(0..6, 0..1);
            }
            if fp.show_grid && !stage {
                rp.set_pipeline(&self.p_grid);
                rp.draw(0..6, 0..1);
            }
            if let Some(gs) = self.scene.as_ref() {
                if !fp.wire {
                    rp.set_pipeline(&self.p_blend);
                    for &i in gs.blend.iter().filter(|&&i| !self.lights.owns(i)) {
                        let (first, count) = gs.ranges[i];
                        rp.set_bind_group(2, &gs.mat_bg[gs.draw_mat[i]], &[]);
                        rp.set_bind_group(1, &gs.draw_bg, &[(i as u64 * DRAW_STRIDE) as u32]);
                        rp.draw_indexed(first..first + count, 0, 0..1);
                    }
                }
                self.lights.draw(&mut rp, &self.globals_bg, &gs.mat_bg);
                if !stage {
                    self.overlay.draw(&mut rp, &self.globals_bg, gs);
                    self.col_overlay.draw(&mut rp, &self.globals_bg);
                }
            }
            // reference images in front of the model
            self.refs.draw(&mut rp, &self.globals_bg, &fp.ref_images, true);
        }
        // bloom chain + composite
        let passes: [(&wgpu::RenderPipeline, &wgpu::TextureView); 7] = [
            (&self.p_down, &t.half[0].view),
            (&self.p_blur, &t.half[1].view),
            (&self.p_blur, &t.half[0].view),
            (&self.p_down, &t.quarter[0].view),
            (&self.p_blur, &t.quarter[1].view),
            (&self.p_blur, &t.quarter[0].view),
            (&self.p_composite, &t.output.view),
        ];
        for (k, (pipe, dst)) in passes.iter().enumerate() {
            if !glow && k < 6 {
                continue;
            }
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: dst,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(pipe);
            rp.set_bind_group(0, &t.post[k].0, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        self.last_cpu_ms = t0.elapsed().as_secs_f64() * 1000.0;
    }

    /// Re-upload flattened vertices `first..first + v.len()` (live vertex-paint colour updates).
    /// Is this reference image already on the GPU?
    pub fn ref_image_loaded(&self, key: u64) -> bool {
        self.refs.has(key)
    }

    /// Upload a reference image (RGBA8, sRGB) once under `key`.
    pub fn upload_ref_image(&mut self, key: u64, w: u32, h: u32, rgba: &[u8]) {
        self.refs.upload(&self.device, &self.queue, key, w, h, rgba);
    }

    pub fn write_vertices(&self, first: usize, v: &[Vertex]) {
        let Some(gs) = self.scene.as_ref() else { return };
        if v.is_empty() {
            return;
        }
        let stride = std::mem::size_of::<Vertex>() as u64;
        // write_buffer needs 4-byte aligned sizes: Vertex is 36 bytes
        self.queue.write_buffer(&gs.vb, first as u64 * stride, bytemuck::cast_slice(v));
    }

    /// Block until the GPU is idle (used for benchmarking GPU+CPU frame cost).
    pub fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Copy the output texture back to the CPU (sRGB-encoded RGBA8).
    pub fn read_output(&self) -> Option<image::RgbaImage> {
        let t = self.targets.as_ref()?;
        let [w, h] = t.size;
        let bpr = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (bpr * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &t.output.tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().ok()?.ok()?;
        let data = slice.get_mapped_range().ok()?;
        let mut img = image::RgbaImage::new(w, h);
        for y in 0..h {
            let row = &data[(y * bpr) as usize..(y * bpr + w * 4) as usize];
            let px: &mut [u8] = &mut img;
            px[(y * w * 4) as usize..((y + 1) * w * 4) as usize].copy_from_slice(row);
        }
        drop(data);
        buf.unmap();
        Some(img)
    }
}

/// The triangle edges of `indices` as a line list (edges of triangle t at 6t..6t+6),
/// so a draw's edge range is its index range doubled.
pub(crate) fn edge_list(indices: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(indices.len() * 2);
    for t in indices.chunks_exact(3) {
        out.extend_from_slice(&[t[0], t[1], t[1], t[2], t[2], t[0]]);
    }
    out
}

pub(crate) fn edge_buffer(d: &wgpu::Device, indices: &[u32]) -> wgpu::Buffer {
    let e = edge_list(indices);
    let contents: &[u8] = if e.is_empty() { &[0u8; 24] } else { bytemuck::cast_slice(&e) };
    d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("edges"), contents, usage: wgpu::BufferUsages::INDEX })
}

impl Uploader {
    /// Create vertex/index/uniform buffers, upload the prepared diffuse textures (taking them out
    /// of `scene`) and build per-material bind groups. Waits for the GPU so the timing is real.
    pub fn upload(&self, scene: &mut Scene) -> GpuScene {
        let t0 = Instant::now();
        let d = &self.device;
        let vb = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vb"),
            contents: bytemuck::cast_slice(&scene.vertices),
            // COPY_DST: vertex paint rewrites colour ranges in place
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        let ib = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ib"),
            contents: bytemuck::cast_slice(&scene.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let eb = edge_buffer(d, &scene.indices);
        let n = scene.draws.len().max(1) as u64;
        let draw_ub = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draw-u"),
            size: n * DRAW_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let draw_bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("draw"),
            layout: &self.draw_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &draw_ub,
                    offset: 0,
                    size: DRAW_BIND,
                }),
            }],
        });
        let mut stats = UploadStats {
            geometry_bytes: (std::mem::size_of_val(scene.vertices.as_slice()) + scene.indices.len() * 4) as u64,
            ..Default::default()
        };
        let mut textures: Vec<Option<wgpu::Texture>> = Vec::with_capacity(scene.textures.len());
        for ti in scene.textures.iter_mut() {
            let Some(p) = ti.prepared.take() else {
                textures.push(None);
                continue;
            };
            let t = self.create_texture(&ti.name, &p);
            stats.texture_bytes += p.mips.iter().map(|m| m.len() as u64).sum::<u64>();
            stats.textures += 1;
            stats.bc_native += p.format.is_compressed() as u32;
            ti.on_gpu = true;
            textures.push(Some(t));
        }
        let views: Vec<Option<wgpu::TextureView>> =
            textures.iter().map(|t| t.as_ref().map(|t| t.create_view(&Default::default()))).collect();
        let lin = linear_views(&textures);
        let mat_bg = scene
            .materials
            .iter()
            .map(|m| {
                let view = m.diffuse.and_then(|t| views.get(t).and_then(|v| v.as_ref())).unwrap_or(&self.white);
                let nv = m.detail.normal.and_then(|t| lin.get(t).and_then(|v| v.as_ref())).unwrap_or(&self.white);
                let sv = m.detail.spec.and_then(|t| lin.get(t).and_then(|v| v.as_ref())).unwrap_or(&self.white);
                d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("material"),
                    layout: &self.mat_bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(nv) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(sv) },
                    ],
                })
            })
            .collect();
        // flush the staged texture writes and wait, so "upload" includes the GPU copies
        self.queue.submit(std::iter::empty());
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        stats.ms = t0.elapsed().as_secs_f64() * 1000.0;
        GpuScene {
            vb,
            ib,
            eb,
            draw_ub,
            draw_bg,
            ranges: scene.draws.iter().map(|d| (d.first_index, d.index_count)).collect(),
            draw_mat: scene.draws.iter().map(|d| d.material).collect(),
            mat_bg,
            textures,
            opaque: vec![],
            blend: vec![],
            glass_solid: vec![],
            stats,
        }
    }

    pub fn create_texture(&self, name: &str, p: &Prepared) -> wgpu::Texture {
        let fmt = p.format;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(name),
            size: wgpu::Extent3d { width: p.width, height: p.height, depth_or_array_layers: 1 },
            mip_level_count: p.mips.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[fmt.remove_srgb_suffix()],
        });
        let (bw, bh) = fmt.block_dimensions();
        let bb = fmt.block_copy_size(None).unwrap_or(4);
        for (level, data) in p.mips.iter().enumerate() {
            let w = (p.width >> level).max(1);
            let h = (p.height >> level).max(1);
            let blocks_w = w.div_ceil(bw);
            let blocks_h = h.div_ceil(bh);
            // physical (block-padded) extent of this mip
            let size = wgpu::Extent3d { width: blocks_w * bw, height: blocks_h * bh, depth_or_array_layers: 1 };
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(blocks_w * bb), rows_per_image: Some(blocks_h) },
                size,
            );
        }
        tex
    }
}

/// Linear (non-sRGB) views of the uploaded textures, for normal / specular maps
/// (data, not colour: an sRGB view would bend 0.5 = flat into 0.21 = tilted).
fn linear_views(textures: &[Option<wgpu::Texture>]) -> Vec<Option<wgpu::TextureView>> {
    textures.iter().map(|t| t.as_ref().map(|t| t.create_view(&wgpu::TextureViewDescriptor { format: Some(t.format().remove_srgb_suffix()), ..Default::default() }))).collect()
}
