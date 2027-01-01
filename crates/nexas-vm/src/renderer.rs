use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use nexas_assets::{strip_path, to_lower_ascii, NexasVfs, RuleMask, SpmBounds, SpmModel};
use wgpu::util::DeviceExt;

use crate::font::{FontSystem, ATLAS_SIZE};
use crate::scene::{
    video_key, ObjectGroup, ObjectKind, PlaneState, RasterAnim, SceneObject, StandState,
    TransitionKind, FADE_ADD, FADE_ALPHA, FADE_ALPHAADD, FADE_FADE, FADE_FLASH, FADE_MUL,
    FILTER_FLIP, FILTER_MIRROR, FILTER_MONO, FILTER_NEGATIVE, FILTER_SEPIA, FILTER_SEPIAALPHA,
    OBJATTR_MASK, OBJATTR_NOFADE, OBJATTR_NOLINKPLANE, OBJATTR_NOSCROLL, OBJATTR_NOSHAKE,
    OBJATTR_TOP, OBJATTR_WINDOW,
};
use crate::video::FULLSCREEN_MOVIE_ID;
use crate::vm::{AssetMetrics, NexasVm};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct QuadVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub params: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ScreenUniform {
    size: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct PostUniform {
    trans_kind: u32,
    trans_progress: f32,
    rule_flags: u32,
    is_srgb_target: u32,
    fade_level: f32,
    flash_level: f32,
    sepia: f32,
    mono_neg: u32,
    viewport: [f32; 4],
    shake_zoom: [f32; 4],
    zoom_center_rot: [f32; 4],
    fx_extra: [f32; 4],
    trans_in_zoom: [f32; 4],
    trans_out_zoom: [f32; 4],
    trans_rot_dir: [f32; 4],
    trans_wave: [f32; 4],
    fade_rgb: [f32; 4],
    flash_rgb: [f32; 4],
}

impl Default for PostUniform {
    fn default() -> Self {
        Self {
            trans_kind: 0,
            trans_progress: 0.0,
            rule_flags: 0,
            is_srgb_target: 0,
            fade_level: 1.0,
            flash_level: 0.0,
            sepia: 0.0,
            mono_neg: 0,
            viewport: [0.0, 0.0, 1.0, 1.0],
            shake_zoom: [0.0, 0.0, 1.0, 1.0],
            zoom_center_rot: [0.5, 0.5, 0.0, 16.0 / 9.0],
            fx_extra: [0.0, 0.0, 0.0, 0.0],
            trans_in_zoom: [1.0, 1.0, 0.5, 0.5],
            trans_out_zoom: [1.0, 1.0, 0.5, 0.5],
            trans_rot_dir: [0.0, 0.0, 0.0, 0.0],
            trans_wave: [5.0, 5.0, 0.0, 0.0],
            fade_rgb: [1.0, 1.0, 1.0, 1.0],
            flash_rgb: [1.0, 1.0, 1.0, 1.0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendMode {
    Alpha,
    Additive,
    Multiply,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct YuvUniform {
    flags: u32,
    _pad: [u32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TexHandle {
    White,
    FontAtlas,
    PlaneCapture,
    Cached(u32),
    Movie(i32),
}

struct MovieGpuSurface {
    width: u32,
    height: u32,
    last_seq: u64,
    last_flags: i32,
    y_tex: wgpu::Texture,
    u_tex: wgpu::Texture,
    v_tex: wgpu::Texture,
    yuv_ubo: wgpu::Buffer,
    yuv_bg: wgpu::BindGroup,
    #[allow(dead_code)]
    rgba_tex: wgpu::Texture,
    rgba_view: wgpu::TextureView,
    sprite_bg: wgpu::BindGroup,
}

struct CachedTexture {
    width: u32,
    height: u32,
    alpha_mask: Option<Vec<u8>>,
    #[allow(dead_code)]
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    last_used: u64,
    byte_size: usize,
}

struct PersistentMeshBuffers {
    vbuf: wgpu::Buffer,
    vcap: usize,
    ibuf: wgpu::Buffer,
    icap: usize,
}

impl PersistentMeshBuffers {
    fn new(device: &wgpu::Device, label: &str, init_verts: usize, init_idxs: usize) -> Self {
        let vcap = init_verts.max(256);
        let icap = init_idxs.max(384);
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(&format!("{label}-vbuf")),
            size: (vcap * std::mem::size_of::<QuadVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ibuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(&format!("{label}-ibuf")),
            size: (icap * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { vbuf, vcap, ibuf, icap }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, label: &str, verts: &[QuadVertex], idxs: &[u32]) {
        if verts.len() > self.vcap {
            self.vcap = verts.len().next_power_of_two().max(512);
            self.vbuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("{label}-vbuf")),
                size: (self.vcap * std::mem::size_of::<QuadVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if idxs.len() > self.icap {
            self.icap = idxs.len().next_power_of_two().max(768);
            self.ibuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("{label}-ibuf")),
                size: (self.icap * std::mem::size_of::<u32>()) as u64,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        queue.write_buffer(&self.vbuf, 0, bytemuck::cast_slice(verts));
        queue.write_buffer(&self.ibuf, 0, bytemuck::cast_slice(idxs));
    }
}

pub struct DrawBatch {
    vertices: Vec<QuadVertex>,
    indices: Vec<u32>,
    runs: Vec<(TexHandle, BlendMode, u32, u32)>, // (tex, blend, index_start, index_count)
}

impl DrawBatch {
    pub fn new() -> Self {
        Self {
            vertices: Vec::with_capacity(4096),
            indices: Vec::with_capacity(6144),
            runs: Vec::with_capacity(128),
        }
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.runs.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_quad(
        &mut self,
        tex: TexHandle,
        blend: BlendMode,
        p0: [f32; 2],
        p1: [f32; 2],
        p2: [f32; 2],
        p3: [f32; 2],
        u0: f32,
        v0: f32,
        u1: f32,
        v1: f32,
        color: [f32; 4],
        params: [f32; 4],
    ) {
        let base = self.vertices.len() as u32;
        self.vertices.push(QuadVertex { pos: p0, uv: [u0, v0], color, params });
        self.vertices.push(QuadVertex { pos: p1, uv: [u1, v0], color, params });
        self.vertices.push(QuadVertex { pos: p2, uv: [u1, v1], color, params });
        self.vertices.push(QuadVertex { pos: p3, uv: [u0, v1], color, params });
        let idx_start = self.indices.len() as u32;
        self.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);

        if let Some(last) = self.runs.last_mut() {
            if last.0 == tex && last.1 == blend {
                last.3 += 6;
                return;
            }
        }
        self.runs.push((tex, blend, idx_start, 6));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_rect(
        &mut self,
        tex: TexHandle,
        blend: BlendMode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        u0: f32,
        v0: f32,
        u1: f32,
        v1: f32,
        color: [f32; 4],
        params: [f32; 4],
    ) {
        self.push_quad(
            tex,
            blend,
            [x, y],
            [x + w, y],
            [x + w, y + h],
            [x, y + h],
            u0,
            v0,
            u1,
            v1,
            color,
            params,
        );
    }

    pub fn push_solid(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        self.push_rect(
            TexHandle::White,
            BlendMode::Alpha,
            x,
            y,
            w,
            h,
            0.0,
            0.0,
            1.0,
            1.0,
            color,
            [2.0, 0.0, 0.0, 0.0],
        );
    }
}

pub struct WgpuRenderer {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: Option<wgpu::Surface<'static>>,
    pub surface_config: Option<wgpu::SurfaceConfiguration>,
    pub virtual_w: u32,
    pub virtual_h: u32,
    pub output_w: u32,
    pub output_h: u32,

    // Pipelines & layouts
    screen_bg: wgpu::BindGroup,
    tex_bgl: wgpu::BindGroupLayout,
    post_bgl: wgpu::BindGroupLayout,
    sampler_linear: wgpu::Sampler,
    pipe_alpha: wgpu::RenderPipeline,
    pipe_add: wgpu::RenderPipeline,
    pipe_mul: wgpu::RenderPipeline,
    post_pipe_rgba8: wgpu::RenderPipeline,
    yuv_bgl: wgpu::BindGroupLayout,
    yuv_pipe: wgpu::RenderPipeline,
    mask_pipe: wgpu::RenderPipeline,
    present_pipe: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    shader_module: wgpu::ShaderModule,

    // Offscreen virtual targets (Rgba8Unorm)
    scene_tex: wgpu::Texture,
    scene_view: wgpu::TextureView,
    #[allow(dead_code)]
    prev_scene_tex: wgpu::Texture,
    prev_scene_view: wgpu::TextureView,
    plane_capture_tex: wgpu::Texture,
    plane_capture_bg: wgpu::BindGroup,
    #[allow(dead_code)]
    plane_content_tex: wgpu::Texture,
    plane_content_view: wgpu::TextureView,
    #[allow(dead_code)]
    plane_mask_tex: wgpu::Texture,
    plane_mask_view: wgpu::TextureView,
    mask_bg: wgpu::BindGroup,
    final_tex: wgpu::Texture,
    final_view: wgpu::TextureView,
    white_bg: wgpu::BindGroup,
    #[allow(dead_code)]
    white_r8_view: wgpu::TextureView,
    font_tex: wgpu::Texture,
    font_bg: wgpu::BindGroup,
    post_ubo: wgpu::Buffer,
    capture_prev_ubo: wgpu::Buffer,
    capture_prev_bg: wgpu::BindGroup,
    last_world_post: PostUniform,
    present_ubo: wgpu::Buffer,
    present_bg: wgpu::BindGroup,
    post_bgs: HashMap<i32, wgpu::BindGroup>,
    scene_mesh: PersistentMeshBuffers,
    ui_mesh: PersistentMeshBuffers,

    // Caches
    vfs: Arc<NexasVfs>,
    textures_by_name: HashMap<String, u32>,
    textures_by_id: HashMap<u32, CachedTexture>,
    missing_textures: HashMap<String, bool>,
    next_tex_id: u32,
    total_tex_bytes: usize,
    frame_counter: u64,
    spms: HashMap<String, Arc<SpmModel>>,
    rule_views: HashMap<i32, (wgpu::Texture, wgpu::TextureView)>,
    movie_surfaces: HashMap<i32, MovieGpuSurface>,
    save_thumb_revs: HashMap<usize, u64>,

    pub batch: DrawBatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderBackend {
    #[default]
    Auto,
    Vulkan,
    OpenGl,
    Dx12,
}

impl RenderBackend {
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "opengl" | "gl" | "gles" | "opengl-es" | "opengles" => Self::OpenGl,
            "vulkan" | "vk" => Self::Vulkan,
            "dx12" | "d3d12" | "directx12" => Self::Dx12,
            _ => Self::Auto,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vulkan => "vulkan",
            Self::OpenGl => "opengl",
            Self::Dx12 => "dx12",
        }
    }

    pub fn to_wgpu_backends(self) -> wgpu::Backends {
        match self {
            Self::Vulkan => wgpu::Backends::VULKAN,
            Self::OpenGl => wgpu::Backends::GL,
            Self::Dx12 => wgpu::Backends::DX12,
            Self::Auto => {
                if cfg!(target_os = "android") {
                    wgpu::Backends::VULKAN | wgpu::Backends::GL
                } else {
                    wgpu::Backends::DX12 | wgpu::Backends::VULKAN | wgpu::Backends::GL
                }
            }
        }
    }
}

impl WgpuRenderer {
    pub fn new(
        vfs: Arc<NexasVfs>,
        virtual_w: u32,
        virtual_h: u32,
        initial_surface: Option<(wgpu::Instance, wgpu::Surface<'static>, u32, u32)>,
    ) -> Result<Self, String> {
        Self::new_with_backend(vfs, virtual_w, virtual_h, RenderBackend::Auto, initial_surface)
    }

    pub fn new_with_backend(
        vfs: Arc<NexasVfs>,
        virtual_w: u32,
        virtual_h: u32,
        requested_backend: RenderBackend,
        initial_surface: Option<(wgpu::Instance, wgpu::Surface<'static>, u32, u32)>,
    ) -> Result<Self, String> {
        let request_for = |inst: &wgpu::Instance, surf: Option<&wgpu::Surface<'static>>| {
            pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surf,
                force_fallback_adapter: false,
            }))
            .or_else(|| {
                pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: surf,
                    force_fallback_adapter: true,
                }))
            })
        };

        let (instance, surface, out_w, out_h, adapter) = match initial_surface {
            Some((inst, surf, w, h)) => {
                let adp = request_for(&inst, Some(&surf))
                    .ok_or_else(|| "No compatible wgpu GPU adapter found".to_owned())?;
                (inst, Some(surf), w.max(1), h.max(1), adp)
            }
            None => {
                let inst = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                    backends: requested_backend.to_wgpu_backends(),
                    ..Default::default()
                });
                if let Some(adp) = request_for(&inst, None) {
                    (inst, None, virtual_w.max(1), virtual_h.max(1), adp)
                } else if requested_backend != RenderBackend::Auto {
                    log::warn!(
                        "Requested renderer {:?} unavailable on this device, falling back to Auto",
                        requested_backend
                    );
                    let fallback = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                        backends: RenderBackend::Auto.to_wgpu_backends(),
                        ..Default::default()
                    });
                    let adp = request_for(&fallback, None)
                        .ok_or_else(|| "No compatible wgpu GPU adapter found".to_owned())?;
                    (fallback, None, virtual_w.max(1), virtual_h.max(1), adp)
                } else {
                    return Err("No compatible wgpu GPU adapter found".to_owned());
                }
            }
        };

        log::info!("wgpu adapter: {:?}", adapter.get_info());

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("nexas-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        ))
        .map_err(|e| format!("wgpu request_device failed: {e}"))?;

        let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nexas-shaders"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });

        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nexas-linear-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        // Screen uniform group 0
        let screen_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let screen_ubo = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("screen-ubo"),
            contents: bytemuck::bytes_of(&ScreenUniform {
                size: [virtual_w as f32, virtual_h as f32],
                _pad: [0.0, 0.0],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let screen_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen-bg"),
            layout: &screen_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen_ubo.as_entire_binding(),
            }],
        });

        // Texture bind group layout (group 1)
        let tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tex-bgl"),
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
            ],
        });

        let sprite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite-pipe-layout"),
            bind_group_layouts: &[&screen_bgl, &tex_bgl],
            push_constant_ranges: &[],
        });

        let make_sprite_pipe = |label: &str, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sprite_layout),
                vertex: wgpu::VertexState {
                    module: &shader_module,
                    entry_point: Some("sprite_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<QuadVertex>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x2,
                            1 => Float32x2,
                            2 => Float32x4,
                            3 => Float32x4
                        ],
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader_module,
                    entry_point: Some("sprite_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };

        let pipe_alpha = make_sprite_pipe(
            "sprite-alpha",
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            },
        );
        let pipe_add = make_sprite_pipe(
            "sprite-add",
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
        );
        let pipe_mul = make_sprite_pipe(
            "sprite-mul",
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Dst,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
        );

        // Post-FX bind group layout
        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let post_pipe_rgba8 =
            Self::create_post_pipeline(&device, &post_bgl, &shader_module, wgpu::TextureFormat::Rgba8Unorm);

        // GPU YUV420p -> RGBA8 conversion pipeline (reuses post_vs fullscreen triangle.)
        let yuv_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("yuv-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let yuv_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("yuv-pipe-layout"),
            bind_group_layouts: &[&yuv_bgl],
            push_constant_ranges: &[],
        });
        let yuv_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yuv-pipe"),
            layout: Some(&yuv_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader_module,
                entry_point: Some("post_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader_module,
                entry_point: Some("yuv_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let make_rt = |label: &str| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: virtual_w.max(1),
                    height: virtual_h.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            (tex, view)
        };

        let (scene_tex, scene_view) = make_rt("scene-rt");
        let (prev_scene_tex, prev_scene_view) = make_rt("prev-scene-rt");
        let (plane_capture_tex, plane_capture_view) = make_rt("plane-capture-rt");
        let plane_capture_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plane-capture-bg"),
            layout: &tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&plane_capture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler_linear),
                },
            ],
        });
        let (plane_content_tex, plane_content_view) = make_rt("plane-content-rt");
        let (plane_mask_tex, plane_mask_view) = make_rt("plane-mask-rt");
        let mask_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mask-bgl"),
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let mask_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mask-pipe-layout"),
            bind_group_layouts: &[&mask_bgl],
            push_constant_ranges: &[],
        });
        let mask_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mask-pipe"),
            layout: Some(&mask_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader_module,
                entry_point: Some("post_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader_module,
                entry_point: Some("mask_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let mask_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mask-bg"),
            layout: &mask_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&plane_content_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&plane_mask_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler_linear),
                },
            ],
        });
        let (final_tex, final_view) = make_rt("final-rt");

        // 1x1 white RGBA texture
        let white_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("white-1x1"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            white_tex.as_image_copy(),
            &[255u8, 255, 255, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let white_view = white_tex.create_view(&Default::default());
        let white_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("white-bg"),
            layout: &tex_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&white_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler_linear) },
            ],
        });

        // 1x1 R8 white fallback for rule mask
        let white_r8 = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("white-r8"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            white_r8.as_image_copy(),
            &[255u8],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let white_r8_view = white_r8.create_view(&Default::default());

        // Font R8 atlas texture
        let font_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("font-atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let font_view = font_tex.create_view(&Default::default());
        let font_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("font-bg"),
            layout: &tex_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&font_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler_linear) },
            ],
        });

        let post_ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post-ubo"),
            size: std::mem::size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let capture_prev_ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture-prev-ubo"),
            size: std::mem::size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let capture_prev_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("capture-prev-bg"),
            layout: &post_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: capture_prev_ubo.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&scene_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&scene_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&white_r8_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&sampler_linear) },
            ],
        });
        let present_ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("present-ubo"),
            size: std::mem::size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let present_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("present-bg-cached"),
            layout: &post_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: present_ubo.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&final_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&final_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&white_r8_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&sampler_linear) },
            ],
        });
        let mut post_bgs = HashMap::new();
        post_bgs.insert(
            -1,
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post-bg-default"),
                layout: &post_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: post_ubo.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&scene_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&prev_scene_view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&white_r8_view) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&sampler_linear) },
                ],
            }),
        );
        let scene_mesh = PersistentMeshBuffers::new(&device, "scene-mesh", 2048, 3072);
        let ui_mesh = PersistentMeshBuffers::new(&device, "ui-mesh", 8192, 12288);

        let mut renderer = Self {
            instance,
            adapter,
            device,
            queue,
            surface: None,
            surface_config: None,
            virtual_w: virtual_w.max(1),
            virtual_h: virtual_h.max(1),
            output_w: out_w,
            output_h: out_h,
            screen_bg,
            tex_bgl,
            post_bgl,
            sampler_linear,
            pipe_alpha,
            pipe_add,
            pipe_mul,
            post_pipe_rgba8,
            yuv_bgl,
            yuv_pipe,
            mask_pipe,
            present_pipe: None,
            shader_module,
            scene_tex,
            scene_view,
            prev_scene_tex,
            prev_scene_view,
            plane_capture_tex,
            plane_capture_bg,
            plane_content_tex,
            plane_content_view,
            plane_mask_tex,
            plane_mask_view,
            mask_bg,
            final_tex,
            final_view,
            white_bg,
            white_r8_view,
            font_tex,
            font_bg,
            post_ubo,
            capture_prev_ubo,
            capture_prev_bg,
            last_world_post: PostUniform::default(),
            present_ubo,
            present_bg,
            post_bgs,
            scene_mesh,
            ui_mesh,
            vfs,
            textures_by_name: HashMap::new(),
            textures_by_id: HashMap::new(),
            missing_textures: HashMap::new(),
            next_tex_id: 1,
            total_tex_bytes: 0,
            frame_counter: 0,
            spms: HashMap::new(),
            rule_views: HashMap::new(),
            movie_surfaces: HashMap::new(),
            save_thumb_revs: HashMap::new(),
            batch: DrawBatch::new(),
        };

        if let Some(s) = surface {
            renderer.attach_surface(s, out_w, out_h);
        }
        Ok(renderer)
    }

    fn create_post_pipeline(
        device: &wgpu::Device,
        post_bgl: &wgpu::BindGroupLayout,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post-pipe-layout"),
            bind_group_layouts: &[post_bgl],
            push_constant_ranges: &[],
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post-pipe"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("post_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("post_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
    }

    pub fn active_backend_name(&self) -> &'static str {
        match self.adapter.get_info().backend {
            wgpu::Backend::Vulkan => "Vulkan",
            wgpu::Backend::Gl => "OpenGL",
            wgpu::Backend::Dx12 => "DX12",
            wgpu::Backend::Metal => "Metal",
            wgpu::Backend::BrowserWebGpu => "WebGPU",
            wgpu::Backend::Empty => "Unknown",
        }
    }

    pub fn replace_vfs(&mut self, vfs: Arc<NexasVfs>) {
        self.vfs = vfs;
        self.textures_by_name.clear();
        self.textures_by_id.clear();
        self.missing_textures.clear();
        self.total_tex_bytes = 0;
        self.spms.clear();
    }

    pub fn attach_surface(&mut self, surface: wgpu::Surface<'static>, width: u32, height: u32) {
        let caps = surface.get_capabilities(&self.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f == wgpu::TextureFormat::Rgba8Unorm || *f == wgpu::TextureFormat::Bgra8Unorm)
            .or_else(|| caps.formats.first().copied())
            .unwrap_or(wgpu::TextureFormat::Rgba8Unorm);
        let alpha_mode = caps
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Opaque);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&self.device, &config);
        let need_pipe = self.present_pipe.as_ref().is_none_or(|(f, _)| *f != format);
        if need_pipe {
            let p = Self::create_post_pipeline(&self.device, &self.post_bgl, &self.shader_module, format);
            self.present_pipe = Some((format, p));
        }
        self.output_w = config.width;
        self.output_h = config.height;
        self.surface = Some(surface);
        self.surface_config = Some(config);
    }

    pub fn detach_surface(&mut self) {
        self.surface = None;
        self.surface_config = None;
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.output_w = width;
        self.output_h = height;
        if let (Some(s), Some(cfg)) = (&self.surface, &mut self.surface_config) {
            cfg.width = width;
            cfg.height = height;
            s.configure(&self.device, cfg);
        }
    }

    /// Compute normalized aspect-preserving viewport `[x0, y0, x1, y1]` inside `(output_w, output_h)`.
    pub fn letterbox_viewport(&self) -> [f32; 4] {
        let ow = self.output_w.max(1) as f32;
        let oh = self.output_h.max(1) as f32;
        let target_aspect = self.virtual_w as f32 / self.virtual_h.max(1) as f32;
        let win_aspect = ow / oh;
        if win_aspect > target_aspect {
            let rw = target_aspect / win_aspect;
            let pad = (1.0 - rw) * 0.5;
            [pad, 0.0, 1.0 - pad, 1.0]
        } else {
            let rh = win_aspect / target_aspect;
            let pad = (1.0 - rh) * 0.5;
            [0.0, pad, 1.0, 1.0 - pad]
        }
    }

    pub fn screen_to_virtual(&self, sx: f32, sy: f32) -> (f32, f32) {
        let vp = self.letterbox_viewport();
        let ow = self.output_w.max(1) as f32;
        let oh = self.output_h.max(1) as f32;
        let nx = sx / ow;
        let ny = sy / oh;
        let vx = ((nx - vp[0]) / (vp[2] - vp[0]).max(0.0001)) * self.virtual_w as f32;
        let vy = ((ny - vp[1]) / (vp[3] - vp[1]).max(0.0001)) * self.virtual_h as f32;
        (
            vx.clamp(0.0, self.virtual_w as f32),
            vy.clamp(0.0, self.virtual_h as f32),
        )
    }

    // -------------------------------------------------------------------------
    // Texture and SPM Cache (synchronous LRU)
    // -------------------------------------------------------------------------

    pub fn get_or_load_texture(&mut self, name: &str) -> Option<(TexHandle, u32, u32)> {
        let key = to_lower_ascii(strip_path(name.trim()));
        if key.is_empty() || self.missing_textures.contains_key(&key) {
            return None;
        }
        if let Some(&id) = self.textures_by_name.get(&key) {
            if let Some(ct) = self.textures_by_id.get_mut(&id) {
                ct.last_used = self.frame_counter;
                return Some((TexHandle::Cached(id), ct.width, ct.height));
            }
        }
        let Some(nb) = self.vfs.read_image(name) else {
            self.missing_textures.insert(key, true);
            return None;
        };
        let Ok(dyn_img) = image::load_from_memory(&nb.data) else {
            self.missing_textures.insert(key, true);
            return None;
        };
        let has_alpha = dyn_img.color().has_alpha();
        let mut rgba = dyn_img.to_rgba8();
        let (w, h) = rgba.dimensions();
        if has_alpha {
            Self::bleed_transparent_edges(w, h, rgba.as_mut());
        }
        Some(self.upload_rgba_cached(&key, w, h, rgba.as_raw(), has_alpha))
    }

    /// Composite a Visual's `base_file` + `parts_file` 1:1 in exact pixel space into a single
    /// cached GPU texture (matching Windows NeXAS surface composition). Eliminates ALL bilinear
    /// dark cutout seams ("CG pecah") around 1-bit `parts_file` expression/face overlays at any
    /// zoom level or screen scaling.
    pub fn get_or_load_visual_composite(
        &mut self,
        base_file: &str,
        parts_file: &str,
        parts_x: i32,
        parts_y: i32,
    ) -> Option<(TexHandle, u32, u32)> {
        if parts_file.trim().is_empty() {
            return self.get_or_load_texture(base_file);
        }
        let bkey = to_lower_ascii(strip_path(base_file.trim()));
        let pkey = to_lower_ascii(strip_path(parts_file.trim()));
        if bkey.is_empty() {
            return None;
        }
        let key = format!("__cg_comp:{bkey}|{pkey}|{parts_x},{parts_y}");
        if let Some(&id) = self.textures_by_name.get(&key) {
            if let Some(ct) = self.textures_by_id.get_mut(&id) {
                ct.last_used = self.frame_counter;
                return Some((TexHandle::Cached(id), ct.width, ct.height));
            }
        }
        let Some(base_nb) = self.vfs.read_image(base_file) else {
            self.missing_textures.insert(bkey, true);
            return None;
        };
        let Ok(base_dyn) = image::load_from_memory(&base_nb.data) else {
            self.missing_textures.insert(bkey, true);
            return None;
        };
        let base_has_alpha = base_dyn.color().has_alpha();
        let mut comp = base_dyn.to_rgba8();
        let (bw, bh) = comp.dimensions();
        if let Some(part_nb) = self.vfs.read_image(parts_file) {
            if let Ok(part_dyn) = image::load_from_memory(&part_nb.data) {
                let part = part_dyn.to_rgba8();
                let (pw, ph) = part.dimensions();
                let comp_raw = comp.as_mut();
                let part_raw = part.as_raw();
                for py in 0..ph {
                    let dy = parts_y + py as i32;
                    if dy < 0 || dy >= bh as i32 {
                        continue;
                    }
                    let dst_row = (dy as u32 * bw * 4) as usize;
                    let src_row = (py * pw * 4) as usize;
                    for px in 0..pw {
                        let dx = parts_x + px as i32;
                        if dx < 0 || dx >= bw as i32 {
                            continue;
                        }
                        let si = src_row + (px as usize) * 4;
                        let sa = part_raw[si + 3] as u32;
                        if sa == 0 {
                            continue;
                        }
                        let di = dst_row + (dx as usize) * 4;
                        if sa == 255 {
                            comp_raw[di] = part_raw[si];
                            comp_raw[di + 1] = part_raw[si + 1];
                            comp_raw[di + 2] = part_raw[si + 2];
                            comp_raw[di + 3] = 255;
                        } else {
                            let inv = 255 - sa;
                            comp_raw[di] = ((part_raw[si] as u32 * sa + comp_raw[di] as u32 * inv) / 255) as u8;
                            comp_raw[di + 1] = ((part_raw[si + 1] as u32 * sa + comp_raw[di + 1] as u32 * inv) / 255) as u8;
                            comp_raw[di + 2] = ((part_raw[si + 2] as u32 * sa + comp_raw[di + 2] as u32 * inv) / 255) as u8;
                            comp_raw[di + 3] = (sa + (comp_raw[di + 3] as u32 * inv) / 255).min(255) as u8;
                        }
                    }
                }
            }
        }
        if base_has_alpha {
            Self::bleed_transparent_edges(bw, bh, comp.as_mut());
        }
        Some(self.upload_rgba_cached(&key, bw, bh, comp.as_raw(), base_has_alpha))
    }

    /// Dilate opaque neighbor RGB into adjacent `alpha == 0` pixels (keeping `alpha == 0`) so
    /// hardware bilinear filtering never interpolates transparent black `[0,0,0,0]` into visible
    /// sprite/CG/stand edges when scaled on mobile screens.
    fn bleed_transparent_edges(w: u32, h: u32, rgba: &mut [u8]) {
        if w < 2 || h < 2 {
            return;
        }
        let has_transparent = rgba.chunks_exact(4).any(|p| p[3] == 0);
        if !has_transparent {
            return;
        }
        let wu = w as usize;
        let hu = h as usize;
        let stride = wu * 4;
        // Collect edge updates so reads don't cascade across zero-alpha interior
        let mut updates: Vec<(usize, u8, u8, u8)> = Vec::new();
        for y in 0..hu {
            let row = y * stride;
            for x in 0..wu {
                let idx = row + x * 4;
                if rgba[idx + 3] != 0 {
                    continue;
                }
                let mut r_sum = 0u32;
                let mut g_sum = 0u32;
                let mut b_sum = 0u32;
                let mut cnt = 0u32;
                let mut sample = |ni: usize| {
                    if rgba[ni + 3] > 0 {
                        r_sum += rgba[ni] as u32;
                        g_sum += rgba[ni + 1] as u32;
                        b_sum += rgba[ni + 2] as u32;
                        cnt += 1;
                    }
                };
                if x > 0 { sample(idx - 4); }
                if x + 1 < wu { sample(idx + 4); }
                if y > 0 { sample(idx - stride); }
                if y + 1 < hu { sample(idx + stride); }
                if cnt > 0 {
                    updates.push((idx, (r_sum / cnt) as u8, (g_sum / cnt) as u8, (b_sum / cnt) as u8));
                }
            }
        }
        for (idx, r, g, b) in updates {
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
        }
    }

    pub fn get_or_load_external_png(&mut self, path: &Path) -> Option<(TexHandle, u32, u32)> {
        let key = format!("__ext:{}", path.to_string_lossy());
        if let Some(&id) = self.textures_by_name.get(&key) {
            if let Some(ct) = self.textures_by_id.get_mut(&id) {
                ct.last_used = self.frame_counter;
                return Some((TexHandle::Cached(id), ct.width, ct.height));
            }
        }
        let bytes = std::fs::read(path).ok()?;
        let dyn_img = image::load_from_memory(&bytes).ok()?;
        let has_alpha = dyn_img.color().has_alpha();
        let rgba = dyn_img.to_rgba8();
        let (w, h) = rgba.dimensions();
        Some(self.upload_rgba_cached(&key, w, h, rgba.as_raw(), has_alpha))
    }

    pub fn invalidate_external_png(&mut self, path: &Path) {
        let key = format!("__ext:{}", path.to_string_lossy());
        if let Some(id) = self.textures_by_name.remove(&key) {
            if let Some(old) = self.textures_by_id.remove(&id) {
                self.total_tex_bytes = self.total_tex_bytes.saturating_sub(old.byte_size);
            }
        }
    }

    pub fn invalidate_save_thumb(&mut self, slot: usize) {
        self.save_thumb_revs.remove(&slot);
        let key = format!("__savethumb:{slot}");
        if let Some(id) = self.textures_by_name.remove(&key) {
            if let Some(old) = self.textures_by_id.remove(&id) {
                self.total_tex_bytes = self.total_tex_bytes.saturating_sub(old.byte_size);
            }
        }
    }

    pub fn get_or_load_save_thumb(
        &mut self,
        saves: &crate::save::SaveManager,
        slot: usize,
    ) -> Option<(TexHandle, u32, u32)> {
        let rev = saves.slot_revision(slot);
        let key = format!("__savethumb:{slot}");
        if self.save_thumb_revs.get(&slot).copied() == Some(rev) {
            if let Some(&id) = self.textures_by_name.get(&key) {
                if let Some(ct) = self.textures_by_id.get_mut(&id) {
                    ct.last_used = self.frame_counter;
                    return Some((TexHandle::Cached(id), ct.width, ct.height));
                }
            }
        } else {
            self.invalidate_save_thumb(slot);
        }
        let (rgba, w, h) = saves.load_slot_thumbnail_rgba(slot)?;
        self.save_thumb_revs.insert(slot, rev);
        Some(self.upload_rgba_cached(&key, w, h, &rgba, false))
    }

    fn upload_rgba_cached(&mut self, key: &str, w: u32, h: u32, rgba: &[u8], keep_alpha_mask: bool) -> (TexHandle, u32, u32) {
        self.evict_textures_if_needed(240 * 1024 * 1024);

        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(key),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            tex.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&Default::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.tex_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
            ],
        });

        // Lazy alpha_mask: 99% of textures (BGs/CGs/stands/UI) never use pixel-level hit testing,
        // so defer allocating/populating the multi-megabyte mask until image_alpha_at() actually needs it.
        let _ = keep_alpha_mask;
        let alpha_mask = None;

        let id = self.next_tex_id;
        self.next_tex_id += 1;
        let byte_size = (w * h * 4) as usize;
        self.total_tex_bytes += byte_size;
        self.textures_by_name.insert(key.to_owned(), id);
        self.textures_by_id.insert(
            id,
            CachedTexture {
                width: w,
                height: h,
                alpha_mask,
                texture: tex,
                bind_group,
                last_used: self.frame_counter,
                byte_size,
            },
        );
        (TexHandle::Cached(id), w, h)
    }

    fn evict_textures_if_needed(&mut self, budget: usize) {
        if self.total_tex_bytes < budget || self.textures_by_id.len() <= 16 {
            return;
        }
        let mut items: Vec<(u32, u64)> = self
            .textures_by_id
            .iter()
            .map(|(&id, ct)| (id, ct.last_used))
            .collect();
        items.sort_by_key(|&(_, lu)| lu);
        for (id, lu) in items {
            if self.total_tex_bytes < (budget * 3) / 4 || lu + 4 >= self.frame_counter {
                break;
            }
            if let Some(old) = self.textures_by_id.remove(&id) {
                self.total_tex_bytes = self.total_tex_bytes.saturating_sub(old.byte_size);
                self.textures_by_name.retain(|_, v| *v != id);
            }
        }
    }

    pub fn get_spm(&mut self, name: &str) -> Option<Arc<SpmModel>> {
        let key = to_lower_ascii(strip_path(name.trim()));
        if key.is_empty() {
            return None;
        }
        if let Some(m) = self.spms.get(&key) {
            return Some(Arc::clone(m));
        }
        let nb = self.vfs.read_spm(name)?;
        let model = Arc::new(SpmModel::parse(&nb.data, self.vfs.encoding()).ok()?);
        self.spms.insert(key, Arc::clone(&model));
        Some(model)
    }

    fn get_or_load_rule(&mut self, rule_no: i32) {
        if self.rule_views.contains_key(&rule_no) {
            return;
        }
        // RULE_EYE=0 -> rule01.fil, rule_no N -> rule{N+1:02}.fil
        let candidates = [
            format!("rule{:02}.fil", rule_no + 1),
            format!("rule{:02}.fil", rule_no),
            format!("rule{}.fil", rule_no + 1),
        ];
        for cand in &candidates {
            if let Some(nb) = self.vfs.read_rule(cand) {
                if let Ok(mask) = RuleMask::parse(&nb.data) {
                    let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(cand),
                        size: wgpu::Extent3d {
                            width: mask.width,
                            height: mask.height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::R8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    });
                    self.queue.write_texture(
                        tex.as_image_copy(),
                        &mask.pixels,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(mask.width),
                            rows_per_image: Some(mask.height),
                        },
                        wgpu::Extent3d {
                            width: mask.width,
                            height: mask.height,
                            depth_or_array_layers: 1,
                        },
                    );
                    let view = tex.create_view(&Default::default());
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("post-bg-rule"),
                        layout: &self.post_bgl,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: self.post_ubo.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.scene_view) },
                            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.prev_scene_view) },
                            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view) },
                            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
                        ],
                    });
                    self.post_bgs.insert(rule_no, bg);
                    self.rule_views.insert(rule_no, (tex, view));
                    return;
                }
            }
        }
    }

    pub fn sync_font_atlas(&mut self, font: &mut FontSystem) {
        if !font.atlas_dirty {
            return;
        }
        let y0 = font.dirty_min_y.min(ATLAS_SIZE - 1);
        let y1 = font.dirty_max_y.clamp(y0 + 1, ATLAS_SIZE);
        let rows = y1 - y0;
        let start = (y0 * ATLAS_SIZE) as usize;
        let end = (y1 * ATLAS_SIZE) as usize;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.font_tex,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: y0, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &font.atlas_pixels[start..end],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_SIZE),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: rows,
                depth_or_array_layers: 1,
            },
        );
        font.atlas_dirty = false;
        font.dirty_min_y = ATLAS_SIZE;
        font.dirty_max_y = 0;
    }

    // -------------------------------------------------------------------------
    // High-Level Drawing Helpers (SPM, Sprites, Text)
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn draw_spm(
        &mut self,
        spm_name: &str,
        anim_no: i32,
        pat_override: i32,
        elapsed_ms: i64,
        looping: bool,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        rotate_deg: f32,
        pivot_x: f32,
        pivot_y: f32,
        tint: [f32; 4],
        filter_params: [f32; 4],
        force_blend: Option<BlendMode>,
        mirror_x: bool,
        mirror_y: bool,
    ) {
        if tint[3] <= 0.002 {
            return;
        }
        let Some(model) = self.get_spm(spm_name) else {
            return;
        };
        let pats = model.resolve_patterns_at_time(anim_no, pat_override, elapsed_ms, looping);
        if pats.is_empty() {
            return;
        }

        let rad = rotate_deg.to_radians();
        let (sin_r, cos_r) = rad.sin_cos();

        for pat in pats {
            for ly in &pat.layers {
                if ly.img_idx < 0 || (ly.img_idx as usize) >= model.images.len() {
                    continue;
                }
                let img_name = &model.images[ly.img_idx as usize];
                let Some((tex, tw, th)) = self.get_or_load_texture(img_name) else {
                    continue;
                };
                if tw == 0 || th == 0 {
                    continue;
                }
                let layer_a = (ly.alpha as f32 / 255.0) * tint[3];
                if layer_a <= 0.002 {
                    continue;
                }
                let col = [tint[0], tint[1], tint[2], layer_a];
                let blend = force_blend.unwrap_or(if ly.additive {
                    BlendMode::Additive
                } else {
                    BlendMode::Alpha
                });

                let mut u0 = ly.src_left as f32 / tw as f32;
                let mut v0 = ly.src_top as f32 / th as f32;
                let mut u1 = ly.src_right as f32 / tw as f32;
                let mut v1 = ly.src_bottom as f32 / th as f32;
                if ((ly.flags & 1) != 0) ^ mirror_x {
                    std::mem::swap(&mut u0, &mut u1);
                }
                if ((ly.flags & 2) != 0) ^ mirror_y {
                    std::mem::swap(&mut v0, &mut v1);
                }

                // MirrorObject mirrors SPM geometry around its local pivot,
                // needed for ChatFrameR*.spm right-aligned bubbles whose layers sit at negative X.
                let (lx0, lx1) = if mirror_x {
                    (2.0 * pivot_x - ly.dst_right as f32, 2.0 * pivot_x - ly.dst_left as f32)
                } else {
                    (ly.dst_left as f32, ly.dst_right as f32)
                };
                let (ly0, ly1) = if mirror_y {
                    (2.0 * pivot_y - ly.dst_bottom as f32, 2.0 * pivot_y - ly.dst_top as f32)
                } else {
                    (ly.dst_top as f32, ly.dst_bottom as f32)
                };

                let xform = |px: f32, py: f32| -> [f32; 2] {
                    let dx = (px - pivot_x) * scale_x;
                    let dy = (py - pivot_y) * scale_y;
                    let rx = dx * cos_r - dy * sin_r + pivot_x + x;
                    let ry = dx * sin_r + dy * cos_r + pivot_y + y;
                    [rx, ry]
                };

                self.batch.push_quad(
                    tex,
                    blend,
                    xform(lx0, ly0),
                    xform(lx1, ly0),
                    xform(lx1, ly1),
                    xform(lx0, ly1),
                    u0,
                    v0,
                    u1,
                    v1,
                    col,
                    filter_params,
                );
            }
        }
    }

    /// SPM drawer with sinusoidal horizontal/vertical raster wave deformation
    /// (`RasterXObject`, `RasterYObject`, `WaveXObject`, `WaveYObject`, and `*Stand` equivalents).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_spm_raster(
        &mut self,
        spm_name: &str,
        anim_no: i32,
        pat_override: i32,
        elapsed_ms: i64,
        looping: bool,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        rotate_deg: f32,
        pivot_x: f32,
        pivot_y: f32,
        tint: [f32; 4],
        filter_params: [f32; 4],
        force_blend: Option<BlendMode>,
        mirror_x: bool,
        mirror_y: bool,
        raster_x: &RasterAnim,
        raster_y: &RasterAnim,
    ) {
        if !raster_x.active && !raster_y.active {
            self.draw_spm(
                spm_name,
                anim_no,
                pat_override,
                elapsed_ms,
                looping,
                x,
                y,
                scale_x,
                scale_y,
                rotate_deg,
                pivot_x,
                pivot_y,
                tint,
                filter_params,
                force_blend,
                mirror_x,
                mirror_y,
            );
            return;
        }
        if tint[3] <= 0.002 {
            return;
        }
        let Some(model) = self.get_spm(spm_name) else {
            return;
        };
        let pats = model.resolve_patterns_at_time(anim_no, pat_override, elapsed_ms, looping);
        if pats.is_empty() {
            return;
        }

        let rad = rotate_deg.to_radians();
        let (sin_r, cos_r) = rad.sin_cos();
        let ax = raster_x.current_amp();
        let wlx = raster_x.wavelength.max(4.0);
        let phx = raster_x.phase();
        let ay = raster_y.current_amp();
        let wly = raster_y.wavelength.max(4.0);
        let phy = raster_y.phase();

        for pat in pats {
            for ly in &pat.layers {
                if ly.img_idx < 0 || (ly.img_idx as usize) >= model.images.len() {
                    continue;
                }
                let img_name = &model.images[ly.img_idx as usize];
                let Some((tex, tw, th)) = self.get_or_load_texture(img_name) else {
                    continue;
                };
                if tw == 0 || th == 0 {
                    continue;
                }
                let layer_a = (ly.alpha as f32 / 255.0) * tint[3];
                if layer_a <= 0.002 {
                    continue;
                }
                let col = [tint[0], tint[1], tint[2], layer_a];
                let blend = force_blend.unwrap_or(if ly.additive {
                    BlendMode::Additive
                } else {
                    BlendMode::Alpha
                });

                let mut u0 = ly.src_left as f32 / tw as f32;
                let mut v0 = ly.src_top as f32 / th as f32;
                let mut u1 = ly.src_right as f32 / tw as f32;
                let mut v1 = ly.src_bottom as f32 / th as f32;
                if ((ly.flags & 1) != 0) ^ mirror_x {
                    std::mem::swap(&mut u0, &mut u1);
                }
                if ((ly.flags & 2) != 0) ^ mirror_y {
                    std::mem::swap(&mut v0, &mut v1);
                }

                let (lx0, lx1) = if mirror_x {
                    (2.0 * pivot_x - ly.dst_right as f32, 2.0 * pivot_x - ly.dst_left as f32)
                } else {
                    (ly.dst_left as f32, ly.dst_right as f32)
                };
                let (ly0, ly1) = if mirror_y {
                    (2.0 * pivot_y - ly.dst_bottom as f32, 2.0 * pivot_y - ly.dst_top as f32)
                } else {
                    (ly.dst_top as f32, ly.dst_bottom as f32)
                };

                let xform = |px: f32, py: f32| -> [f32; 2] {
                    let dx = (px - pivot_x) * scale_x;
                    let dy = (py - pivot_y) * scale_y;
                    let rx = dx * cos_r - dy * sin_r + pivot_x + x;
                    let ry = dx * sin_r + dy * cos_r + pivot_y + y;
                    [rx, ry]
                };

                if ax > 0.05 {
                    let h = (ly1 - ly0).abs();
                    let strips = ((h / 2.5).ceil() as usize).clamp(4, 96);
                    for s in 0..strips {
                        let t0 = s as f32 / strips as f32;
                        let t1 = (s + 1) as f32 / strips as f32;
                        let sy0 = ly0 + (ly1 - ly0) * t0;
                        let sy1 = ly0 + (ly1 - ly0) * t1;
                        let sv0 = v0 + (v1 - v0) * t0;
                        let sv1 = v0 + (v1 - v0) * t1;
                        let dx0 = ax * ((sy0 / wlx) * std::f32::consts::TAU + phx).sin();
                        let dx1 = ax * ((sy1 / wlx) * std::f32::consts::TAU + phx).sin();
                        self.batch.push_quad(
                            tex,
                            blend,
                            xform(lx0 + dx0, sy0),
                            xform(lx1 + dx0, sy0),
                            xform(lx1 + dx1, sy1),
                            xform(lx0 + dx1, sy1),
                            u0,
                            sv0,
                            u1,
                            sv1,
                            col,
                            filter_params,
                        );
                    }
                } else if ay > 0.05 {
                    let w = (lx1 - lx0).abs();
                    let strips = ((w / 2.5).ceil() as usize).clamp(4, 96);
                    for s in 0..strips {
                        let t0 = s as f32 / strips as f32;
                        let t1 = (s + 1) as f32 / strips as f32;
                        let sx0 = lx0 + (lx1 - lx0) * t0;
                        let sx1 = lx0 + (lx1 - lx0) * t1;
                        let su0 = u0 + (u1 - u0) * t0;
                        let su1 = u0 + (u1 - u0) * t1;
                        let dy0 = ay * ((sx0 / wly) * std::f32::consts::TAU + phy).sin();
                        let dy1 = ay * ((sx1 / wly) * std::f32::consts::TAU + phy).sin();
                        self.batch.push_quad(
                            tex,
                            blend,
                            xform(sx0, ly0 + dy0),
                            xform(sx1, ly0 + dy1),
                            xform(sx1, ly1 + dy1),
                            xform(sx0, ly1 + dy0),
                            su0,
                            v0,
                            su1,
                            v1,
                            col,
                            filter_params,
                        );
                    }
                } else {
                    self.batch.push_quad(
                        tex,
                        blend,
                        xform(lx0, ly0),
                        xform(lx1, ly0),
                        xform(lx1, ly1),
                        xform(lx0, ly1),
                        u0,
                        v0,
                        u1,
                        v1,
                        col,
                        filter_params,
                    );
                }
            }
        }
    }

    /// Axis-aligned clipped SPM drawer with mirror & pivot support (used for ADV Display Sample
    /// previews and `ClipObject`-clipped SPM objects such as LIME phonechat bubbles & avatars).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_spm_clipped_ex(
        &mut self,
        spm_name: &str,
        anim_no: i32,
        pat_override: i32,
        elapsed_ms: i64,
        looping: bool,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        pivot_x: f32,
        pivot_y: f32,
        tint: [f32; 4],
        filter_params: [f32; 4],
        force_blend: Option<BlendMode>,
        mirror_x: bool,
        mirror_y: bool,
        clip: [f32; 4], // [x0, y0, x1, y1]
    ) {
        if tint[3] <= 0.002 {
            return;
        }
        let Some(model) = self.get_spm(spm_name) else {
            return;
        };
        let pats = model.resolve_patterns_at_time(anim_no, pat_override, elapsed_ms, looping);
        if pats.is_empty() {
            return;
        }
        let [cx0, cy0, cx1, cy1] = clip;
        for pat in pats {
            for ly in &pat.layers {
                if ly.img_idx < 0 || (ly.img_idx as usize) >= model.images.len() {
                    continue;
                }
                let img_name = &model.images[ly.img_idx as usize];
                let Some((tex, tw, th)) = self.get_or_load_texture(img_name) else {
                    continue;
                };
                if tw == 0 || th == 0 {
                    continue;
                }
                let layer_a = (ly.alpha as f32 / 255.0) * tint[3];
                if layer_a <= 0.002 {
                    continue;
                }
                let col = [tint[0], tint[1], tint[2], layer_a];
                let blend = force_blend.unwrap_or(if ly.additive {
                    BlendMode::Additive
                } else {
                    BlendMode::Alpha
                });

                let mut u0 = ly.src_left as f32 / tw as f32;
                let mut v0 = ly.src_top as f32 / th as f32;
                let mut u1 = ly.src_right as f32 / tw as f32;
                let mut v1 = ly.src_bottom as f32 / th as f32;
                if ((ly.flags & 1) != 0) ^ mirror_x {
                    std::mem::swap(&mut u0, &mut u1);
                }
                if ((ly.flags & 2) != 0) ^ mirror_y {
                    std::mem::swap(&mut v0, &mut v1);
                }

                let (lx0, lx1) = if mirror_x {
                    (2.0 * pivot_x - ly.dst_right as f32, 2.0 * pivot_x - ly.dst_left as f32)
                } else {
                    (ly.dst_left as f32, ly.dst_right as f32)
                };
                let (ly0, ly1) = if mirror_y {
                    (2.0 * pivot_y - ly.dst_bottom as f32, 2.0 * pivot_y - ly.dst_top as f32)
                } else {
                    (ly.dst_top as f32, ly.dst_bottom as f32)
                };

                let dx0 = (lx0 - pivot_x) * scale_x + pivot_x + x;
                let dy0 = (ly0 - pivot_y) * scale_y + pivot_y + y;
                let dx1 = (lx1 - pivot_x) * scale_x + pivot_x + x;
                let dy1 = (ly1 - pivot_y) * scale_y + pivot_y + y;
                let dw = dx1 - dx0;
                let dh = dy1 - dy0;
                if dw.abs() < 0.01 || dh.abs() < 0.01 {
                    continue;
                }
                let nx0 = dx0.max(cx0);
                let ny0 = dy0.max(cy0);
                let nx1 = dx1.min(cx1);
                let ny1 = dy1.min(cy1);
                if nx1 <= nx0 || ny1 <= ny0 {
                    continue;
                }
                let tx0 = (nx0 - dx0) / dw;
                let tx1 = (nx1 - dx0) / dw;
                let ty0 = (ny0 - dy0) / dh;
                let ty1 = (ny1 - dy0) / dh;
                let nu0 = u0 + (u1 - u0) * tx0;
                let nu1 = u0 + (u1 - u0) * tx1;
                let nv0 = v0 + (v1 - v0) * ty0;
                let nv1 = v0 + (v1 - v0) * ty1;
                self.batch.push_rect(
                    tex,
                    blend,
                    nx0,
                    ny0,
                    nx1 - nx0,
                    ny1 - ny0,
                    nu0,
                    nv0,
                    nu1,
                    nv1,
                    col,
                    filter_params,
                );
            }
        }
    }

    /// Axis-aligned clipped SPM drawer (used for ADV Display Sample previews so stands & windows
    /// never bleed outside the rounded sample box).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_spm_clipped(
        &mut self,
        spm_name: &str,
        anim_no: i32,
        pat_override: i32,
        elapsed_ms: i64,
        looping: bool,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        tint: [f32; 4],
        clip: [f32; 4], // [x0, y0, x1, y1]
    ) {
        self.draw_spm_clipped_ex(
            spm_name,
            anim_no,
            pat_override,
            elapsed_ms,
            looping,
            x,
            y,
            scale_x,
            scale_y,
            0.0,
            0.0,
            tint,
            [0.0; 4],
            None,
            false,
            false,
            clip,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        font: &mut FontSystem,
        text: &str,
        x: f32,
        y: f32,
        px: f32,
        char_spacing: f32,
        color: [f32; 4],
        outline_col: Option<[f32; 4]>,
        shadow: bool,
    ) -> f32 {
        self.draw_text_styled(
            font,
            text,
            x,
            y,
            px,
            char_spacing,
            color,
            outline_col,
            if outline_col.is_some() { 1 } else { 0 },
            if shadow { 1 } else { 0 },
            0,
            0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_styled(
        &mut self,
        font: &mut FontSystem,
        text: &str,
        x: f32,
        y: f32,
        px: f32,
        char_spacing: f32,
        color: [f32; 4],
        outline_col: Option<[f32; 4]>,
        outline_level: i32,
        shadow_level: i32,
        bold_level: i32,
        grad_type: i32,
    ) -> f32 {
        self.draw_text_styled_wh(
            font,
            text,
            x,
            y,
            px,
            px,
            char_spacing,
            color,
            outline_col,
            outline_level,
            shadow_level,
            bold_level,
            grad_type,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_styled_wh(
        &mut self,
        font: &mut FontSystem,
        text: &str,
        mut x: f32,
        y: f32,
        px_w: f32,
        px_h: f32,
        char_spacing: f32,
        color: [f32; 4],
        outline_col: Option<[f32; 4]>,
        outline_level: i32,
        shadow_level: i32,
        bold_level: i32,
        grad_type: i32,
    ) -> f32 {
        let mut count = 0usize;
        let grad_tint = match grad_type {
            1 => [0.78, 0.90, 1.0, 1.0],
            2 => [1.0, 0.92, 0.78, 1.0],
            3 => [0.85, 0.85, 0.92, 1.0],
            _ => [1.0, 1.0, 1.0, 1.0],
        };
        let fg_col = [
            (color[0] * grad_tint[0]).clamp(0.0, 1.0),
            (color[1] * grad_tint[1]).clamp(0.0, 1.0),
            (color[2] * grad_tint[2]).clamp(0.0, 1.0),
            color[3],
        ];
        for ch in text.chars() {
            if count > 0 {
                x += char_spacing;
            }
            let g = font.get_glyph_wh(ch, px_w, px_h);
            if g.width > 0.0 && g.height > 0.0 {
                let gx = (x + g.bearing_x).round();
                let gy = (y + g.bearing_y).round();
                if shadow_level > 0 {
                    let sh_off = if shadow_level >= 2 { 3.5 } else { 2.4 };
                    let sh_a = if shadow_level >= 2 { 0.76 } else { 0.56 };
                    self.batch.push_rect(
                        TexHandle::FontAtlas,
                        BlendMode::Alpha,
                        gx + sh_off,
                        gy + sh_off,
                        g.width,
                        g.height,
                        g.u0,
                        g.v0,
                        g.u1,
                        g.v1,
                        [0.0, 0.0, 0.0, color[3] * sh_a],
                        [1.0, 0.0, 0.0, 0.0],
                    );
                }
                if outline_level > 0 {
                    if let Some(oc) = outline_col {
                        let base_r = (px_h / 20.0).clamp(1.2, 2.4);
                        let r = if outline_level >= 2 { base_r * 1.35 } else { base_r };
                        let d = r * 0.72;
                        // Always use full 8-directional ring (matching Windows NeXAS GDI/FreeType outlines)
                        let offsets_8: [(f32, f32); 8] = [
                            (-r, 0.0), (r, 0.0), (0.0, -r), (0.0, r),
                            (-d, -d), (d, -d), (-d, d), (d, d),
                        ];
                        for &(ox, oy) in &offsets_8 {
                            self.batch.push_rect(
                                TexHandle::FontAtlas,
                                BlendMode::Alpha,
                                gx + ox,
                                gy + oy,
                                g.width,
                                g.height,
                                g.u0,
                                g.v0,
                                g.u1,
                                g.v1,
                                [oc[0], oc[1], oc[2], color[3] * oc[3]],
                                [1.0, 0.0, 0.0, 0.0],
                            );
                        }
                    }
                }
                self.batch.push_rect(
                    TexHandle::FontAtlas,
                    BlendMode::Alpha,
                    gx,
                    gy,
                    g.width,
                    g.height,
                    g.u0,
                    g.v0,
                    g.u1,
                    g.v1,
                    fg_col,
                    [1.0, 0.0, 0.0, 0.0],
                );
                if bold_level > 0 {
                    let bx = if bold_level >= 2 { 1.4 } else { 0.85 };
                    self.batch.push_rect(
                        TexHandle::FontAtlas,
                        BlendMode::Alpha,
                        gx + bx,
                        gy,
                        g.width,
                        g.height,
                        g.u0,
                        g.v0,
                        g.u1,
                        g.v1,
                        fg_col,
                        [1.0, 0.0, 0.0, 0.0],
                    );
                    if bold_level >= 2 {
                        self.batch.push_rect(
                            TexHandle::FontAtlas,
                            BlendMode::Alpha,
                            gx,
                            gy + 0.75,
                            g.width,
                            g.height,
                            g.u0,
                            g.v0,
                            g.u1,
                            g.v1,
                            fg_col,
                            [1.0, 0.0, 0.0, 0.0],
                        );
                    }
                }
            }
            x += g.advance;
            count += 1;
        }
        x
    }

    /// Draw text with optional screen-space axis-aligned clipping (used for `ClipObject`-clipped
    /// `SetFontObject` text objects such as scrolling LIME phonechat messages).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_clipped(
        &mut self,
        font: &mut FontSystem,
        text: &str,
        mut x: f32,
        y: f32,
        px: f32,
        char_spacing: f32,
        color: [f32; 4],
        outline_col: Option<[f32; 4]>,
        outline_level: i32,
        shadow_level: i32,
        bold_level: i32,
        clip: Option<[f32; 4]>,
    ) -> f32 {
        let Some([cx0, cy0, cx1, cy1]) = clip else {
            return self.draw_text_styled(
                font,
                text,
                x,
                y,
                px,
                char_spacing,
                color,
                outline_col,
                outline_level,
                shadow_level,
                bold_level,
                0,
            );
        };
        let mut count = 0usize;
        let push_clipped_glyph = |batch: &mut DrawBatch,
                                  gx: f32,
                                  gy: f32,
                                  gw: f32,
                                  gh: f32,
                                  u0: f32,
                                  v0: f32,
                                  u1: f32,
                                  v1: f32,
                                  col: [f32; 4]| {
            if gw < 0.01 || gh < 0.01 {
                return;
            }
            let nx0 = gx.max(cx0);
            let ny0 = gy.max(cy0);
            let nx1 = (gx + gw).min(cx1);
            let ny1 = (gy + gh).min(cy1);
            if nx1 <= nx0 || ny1 <= ny0 {
                return;
            }
            let tx0 = (nx0 - gx) / gw;
            let tx1 = (nx1 - gx) / gw;
            let ty0 = (ny0 - gy) / gh;
            let ty1 = (ny1 - gy) / gh;
            batch.push_rect(
                TexHandle::FontAtlas,
                BlendMode::Alpha,
                nx0,
                ny0,
                nx1 - nx0,
                ny1 - ny0,
                u0 + (u1 - u0) * tx0,
                v0 + (v1 - v0) * ty0,
                u0 + (u1 - u0) * tx1,
                v0 + (v1 - v0) * ty1,
                col,
                [1.0, 0.0, 0.0, 0.0],
            );
        };
        for ch in text.chars() {
            if count > 0 {
                x += char_spacing;
            }
            let g = font.get_glyph(ch, px);
            if g.width > 0.0 && g.height > 0.0 {
                let gx = (x + g.bearing_x).round();
                let gy = (y + g.bearing_y).round();
                if shadow_level > 0 {
                    let sh_off = if shadow_level >= 2 { 3.5 } else { 2.4 };
                    let sh_a = if shadow_level >= 2 { 0.76 } else { 0.56 };
                    push_clipped_glyph(
                        &mut self.batch,
                        gx + sh_off,
                        gy + sh_off,
                        g.width,
                        g.height,
                        g.u0,
                        g.v0,
                        g.u1,
                        g.v1,
                        [0.0, 0.0, 0.0, color[3] * sh_a],
                    );
                }
                if outline_level > 0 {
                    if let Some(oc) = outline_col {
                        let base_r = (px / 18.0).clamp(1.4, 2.6);
                        let r = if outline_level >= 2 { base_r * 1.38 } else { base_r };
                        let d = r * 0.72;
                        for (ox, oy) in [
                            (-r, 0.0), (r, 0.0), (0.0, -r), (0.0, r),
                            (-d, -d), (d, -d), (-d, d), (d, d),
                        ] {
                            push_clipped_glyph(
                                &mut self.batch,
                                gx + ox,
                                gy + oy,
                                g.width,
                                g.height,
                                g.u0,
                                g.v0,
                                g.u1,
                                g.v1,
                                [oc[0], oc[1], oc[2], color[3] * oc[3]],
                            );
                        }
                    }
                }
                push_clipped_glyph(
                    &mut self.batch,
                    gx,
                    gy,
                    g.width,
                    g.height,
                    g.u0,
                    g.v0,
                    g.u1,
                    g.v1,
                    color,
                );
                if bold_level > 0 {
                    push_clipped_glyph(
                        &mut self.batch,
                        gx + 0.85,
                        gy,
                        g.width,
                        g.height,
                        g.u0,
                        g.v0,
                        g.u1,
                        g.v1,
                        color,
                    );
                }
            }
            x += g.advance;
            count += 1;
        }
        x
    }

    // -------------------------------------------------------------------------
    // Frame Composition (Scene -> Post/Transitions -> Native UI -> Present)
    // -------------------------------------------------------------------------

    fn sync_movie_textures(&mut self, vm: &NexasVm, encoder: &mut wgpu::CommandEncoder) {
        let active_ids = vm.videos.active_ids();
        self.movie_surfaces.retain(|id, _| active_ids.contains(id));

        for id in active_ids {
            let Some(player) = vm.videos.get(id) else {
                continue;
            };
            let last_seq = self.movie_surfaces.get(&id).map(|s| s.last_seq).unwrap_or(0);
            let Some(frame) = player.latest_frame_if_newer(last_seq) else {
                continue;
            };
            let w = frame.width.max(2);
            let h = frame.height.max(2);
            let cw = w.div_ceil(2);
            let ch = h.div_ceil(2);

            let needs_realloc = self
                .movie_surfaces
                .get(&id)
                .is_none_or(|s| s.width != w || s.height != h);

            if needs_realloc {
                let make_r8 = |label: &str, tw: u32, th: u32| {
                    self.device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: tw,
                            height: th,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::R8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    })
                };
                let y_tex = make_r8("movie-y", w, h);
                let u_tex = make_r8("movie-u", cw, ch);
                let v_tex = make_r8("movie-v", cw, ch);
                let y_view = y_tex.create_view(&Default::default());
                let u_view = u_tex.create_view(&Default::default());
                let v_view = v_tex.create_view(&Default::default());

                let yuv_ubo = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("movie-yuv-ubo"),
                    contents: bytemuck::bytes_of(&YuvUniform {
                        flags: frame.flags as u32,
                        _pad: [0; 3],
                    }),
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                });
                let yuv_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("movie-yuv-bg"),
                    layout: &self.yuv_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: yuv_ubo.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&y_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&u_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(&v_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                        },
                    ],
                });

                let rgba_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("movie-rgba"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let rgba_view = rgba_tex.create_view(&Default::default());
                let sprite_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("movie-sprite-bg"),
                    layout: &self.tex_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&rgba_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                        },
                    ],
                });

                self.movie_surfaces.insert(
                    id,
                    MovieGpuSurface {
                        width: w,
                        height: h,
                        last_seq: 0,
                        last_flags: frame.flags,
                        y_tex,
                        u_tex,
                        v_tex,
                        yuv_ubo,
                        yuv_bg,
                        rgba_tex,
                        rgba_view,
                        sprite_bg,
                    },
                );
            }

            if let Some(surf) = self.movie_surfaces.get_mut(&id) {
                if surf.last_flags != frame.flags {
                    self.queue.write_buffer(
                        &surf.yuv_ubo,
                        0,
                        bytemuck::bytes_of(&YuvUniform {
                            flags: frame.flags as u32,
                            _pad: [0; 3],
                        }),
                    );
                    surf.last_flags = frame.flags;
                }
                self.queue.write_texture(
                    surf.y_tex.as_image_copy(),
                    &frame.y,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w),
                        rows_per_image: Some(h),
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
                self.queue.write_texture(
                    surf.u_tex.as_image_copy(),
                    &frame.u,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(cw),
                        rows_per_image: Some(ch),
                    },
                    wgpu::Extent3d {
                        width: cw,
                        height: ch,
                        depth_or_array_layers: 1,
                    },
                );
                self.queue.write_texture(
                    surf.v_tex.as_image_copy(),
                    &frame.v,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(cw),
                        rows_per_image: Some(ch),
                    },
                    wgpu::Extent3d {
                        width: cw,
                        height: ch,
                        depth_or_array_layers: 1,
                    },
                );
                {
                    let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("yuv-to-rgba"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &surf.rgba_view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                    });
                    rp.set_pipeline(&self.yuv_pipe);
                    rp.set_bind_group(0, &surf.yuv_bg, &[]);
                    rp.draw(0..3, 0..1);
                }
                surf.last_seq = frame.seq;
            }
        }
    }

    pub fn render_frame(&mut self, vm: &mut NexasVm, font: &mut FontSystem, present_to_surface: bool) {
        self.frame_counter += 1;
        font.set_active_font(vm.persistent.config.font_index);

        // Preload rule mask (and its cached bind group) if needed
        let uses_rule = matches!(
            vm.transition.kind,
            TransitionKind::RuleFadeIn
                | TransitionKind::RuleFadeOut
                | TransitionKind::RuleFlashIn
                | TransitionKind::RuleFlashOut
                | TransitionKind::RuleCrossFade
        );
        if uses_rule {
            self.get_or_load_rule(vm.transition.rule_no);
        }

        // Acquire swapchain frame upfront so Pass 3 records into the SAME single command buffer.
        let mut acquired_frame: Option<wgpu::SurfaceTexture> = None;
        if present_to_surface {
            if let (Some(surface), Some(cfg), Some(_)) =
                (&self.surface, &self.surface_config, &self.present_pipe)
            {
                match surface.get_current_texture() {
                    Ok(f) => acquired_frame = Some(f),
                    Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                        surface.configure(&self.device, cfg);
                    }
                    Err(_) => {}
                }
            }
        }

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nexas-frame-encoder"),
        });

        // If a CrossFade / RuleCrossFade / ZoomCrossFade / ScrollCrossFade just started, bake the
        // PREVIOUS frame's exact camera & post-FX state (`last_world_post`) into `prev_scene_tex`!
        // Bake Scene A with its active camera state so transitions keep visual continuity.
        if vm.transition.need_capture_prev {
            if vm.faded_out_black || vm.effects.fade_level.value() <= 1.0 {
                let _clear_prev = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear-prev-black"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.prev_scene_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            } else {
                let mut bake_u = self.last_world_post;
                bake_u.trans_kind = 0;
                bake_u.trans_progress = 0.0;
                bake_u.is_srgb_target = 0;
                bake_u.viewport = [0.0, 0.0, 1.0, 1.0];
                self.queue.write_buffer(&self.capture_prev_ubo, 0, bytemuck::bytes_of(&bake_u));
                let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("bake-prev-world-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.prev_scene_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                rp.set_pipeline(&self.post_pipe_rgba8);
                rp.set_bind_group(0, &self.capture_prev_bg, &[]);
                rp.draw(0..3, 0..1);
            }
            vm.transition.need_capture_prev = false;
        }

        // If any plane requested SetVisual(-1) screen capture, snapshot scene_tex BEFORE Pass 1 overwrites it.
        let need_plane_cap = vm.planes.values().any(|p| p.need_capture_screen);
        if need_plane_cap {
            encoder.copy_texture_to_texture(
                self.scene_tex.as_image_copy(),
                self.plane_capture_tex.as_image_copy(),
                wgpu::Extent3d {
                    width: self.virtual_w,
                    height: self.virtual_h,
                    depth_or_array_layers: 1,
                },
            );
            for p in vm.planes.values_mut() {
                p.need_capture_screen = false;
            }
        }

        // Upload any freshly decoded YUV420p video frames & convert on GPU -> RGBA8 before drawing.
        self.sync_movie_textures(vm, &mut encoder);

        // Fullscreen PlayMovie fast path (renders aspect-fitted video + cursor directly to final_tex)
        if vm.fullscreen_movie.active {
            self.batch.clear();
            let [br, bg, bb] = vm.fullscreen_movie.bg_rgb;
            let vw = self.virtual_w as f32;
            let vh = self.virtual_h as f32;
            if let Some(surf) = self.movie_surfaces.get(&FULLSCREEN_MOVIE_ID) {
                let mw = surf.width.max(1) as f32;
                let mh = surf.height.max(1) as f32;
                let scale = (vw / mw).min(vh / mh);
                let dw = mw * scale;
                let dh = mh * scale;
                let dx = (vw - dw) * 0.5;
                let dy = (vh - dh) * 0.5;
                self.batch.push_rect(
                    TexHandle::Movie(FULLSCREEN_MOVIE_ID),
                    BlendMode::Alpha,
                    dx,
                    dy,
                    dw,
                    dh,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    [1.0, 1.0, 1.0, 1.0],
                    [0.0, 0.0, 0.0, 0.0],
                );
            }
            if vm.cursor_visible && vm.persistent.config.cursor_mode {
                self.draw_native_cursor(vm);
            }
            self.flush_batch_to_target(
                &mut encoder,
                true,
                &self.final_view as *const wgpu::TextureView,
                Some(wgpu::Color {
                    r: br as f64 / 255.0,
                    g: bg as f64 / 255.0,
                    b: bb as f64 / 255.0,
                    a: 1.0,
                }),
            );
            if let Some(ref frame) = acquired_frame {
                self.encode_present_pass(&mut encoder, frame);
            }
            self.queue.submit(Some(encoder.finish()));
            if let Some(frame) = acquired_frame {
                frame.present();
            }
            return;
        }

        // --- PASS 1: Render World (Planes, BG Objects, Stands, Top Objects, Particles) into scene_tex ---
        let bg_color = wgpu::Color {
            r: vm.effects.bg_r as f64 / 255.0,
            g: vm.effects.bg_g as f64 / 255.0,
            b: vm.effects.bg_b as f64 / 255.0,
            a: 1.0,
        };
        let has_any_mask = vm.objects.values().any(|o| {
            !o.hidden
                && (o.attr & OBJATTR_MASK) != 0
                && (o.attr & (OBJATTR_WINDOW | OBJATTR_NOFADE)) == 0
                && vm.planes.get(&o.plane_id).is_some_and(|p| p.visible)
        });
        if has_any_mask {
            self.render_masked_world_passes(&mut encoder, vm, font, bg_color);
        } else {
            self.batch.clear();
            self.build_world_batch(vm, font);
            self.sync_font_atlas(font);
            self.flush_batch_to_target(
                &mut encoder,
                false,
                &self.scene_view as *const wgpu::TextureView,
                Some(bg_color),
            );
        }

        // --- PASS 2A: Composite scene_tex (+ prev_scene_tex + rule_tex + PostFX) into final_tex ---
        let tk = match vm.transition.kind {
            TransitionKind::None => 0u32,
            TransitionKind::FadeIn => 1,
            TransitionKind::FadeOut => 2,
            TransitionKind::FlashIn => 3,
            TransitionKind::FlashOut => 4,
            TransitionKind::CrossFade => 5,
            TransitionKind::RuleFadeIn => 6,
            TransitionKind::RuleFadeOut => 7,
            TransitionKind::RuleFlashIn => 8,
            TransitionKind::RuleFlashOut => 9,
            TransitionKind::RuleCrossFade => 10,
            TransitionKind::CurtainFadeIn => 11,
            TransitionKind::CurtainFadeOut => 12,
            TransitionKind::ZoomFadeIn => 13,
            TransitionKind::ZoomFadeOut => 14,
            TransitionKind::ZoomCrossFade => 15,
            TransitionKind::MosaicFadeIn => 16,
            TransitionKind::MosaicFadeOut => 17,
            TransitionKind::MosaicFlashIn => 18,
            TransitionKind::MosaicCrossFade => 19,
            TransitionKind::ScrollFadeIn => 20,
            TransitionKind::ScrollFadeOut => 21,
            TransitionKind::ScrollCrossFade => 22,
            TransitionKind::WaveFadeIn => 23,
            TransitionKind::WaveFadeOut => 24,
            TransitionKind::WaveCrossFade => 25,
            TransitionKind::RotateFadeIn => 26,
            TransitionKind::RotateFadeOut => 27,
            TransitionKind::RotateCrossFade => 28,
            TransitionKind::TurnFadeIn => 29,
            TransitionKind::TurnFadeOut => 30,
            TransitionKind::AddIn => 31,
            TransitionKind::AddOut => 32,
            TransitionKind::ZoomFlashIn => 33,
            TransitionKind::ZoomFlashOut => 34,
            TransitionKind::ZoomAddIn => 35,
            TransitionKind::ZoomAddOut => 36,
            TransitionKind::RotateFlashIn => 37,
            TransitionKind::RotateFlashOut => 38,
            TransitionKind::RotateAddIn => 39,
            TransitionKind::RotateAddOut => 40,
            TransitionKind::MosaicFlashOut => 41,
            TransitionKind::MosaicAddIn => 42,
            TransitionKind::MosaicAddOut => 43,
            TransitionKind::ScrollFlashIn => 44,
            TransitionKind::ScrollFlashOut => 45,
            TransitionKind::ScrollAddIn => 46,
            TransitionKind::ScrollAddOut => 47,
            TransitionKind::ScrollIn => 48,
            TransitionKind::ScrollOut => 49,
            TransitionKind::SideCurtainFadeIn => 50,
            TransitionKind::SideCurtainFadeOut => 51,
            TransitionKind::TurnFlashIn => 52,
            TransitionKind::TurnFlashOut => 53,
            TransitionKind::WaveFlashIn => 54,
            TransitionKind::WaveFlashOut => 55,
            TransitionKind::ScrollCross => 56,
        };
        let mono_neg = u32::from(vm.effects.mono) | (u32::from(vm.effects.negative) << 1);
        let vw_f = self.virtual_w.max(1) as f32;
        let vh_f = self.virtual_h.max(1) as f32;
        let blur_r = (vm.effects.pinboke.value().clamp(0.0, 100.0) / 100.0) * 0.0085;
        let mosaic_px = vm.effects.mosaic.value().clamp(0.0, 128.0);
        let tr = &vm.transition;
        let post_data = PostUniform {
            trans_kind: tk,
            trans_progress: tr.progress(),
            rule_flags: tr.rule_flags as u32,
            is_srgb_target: 0,
            fade_level: if vm.faded_out_black && !tr.is_active() {
                0.0
            } else {
                (vm.effects.fade_level.value() / 100.0).clamp(0.0, 1.0)
            },
            flash_level: (vm.effects.flash_level.value() / 100.0).clamp(0.0, 1.0),
            sepia: (vm.effects.sepia.value() / 100.0).clamp(0.0, 1.0),
            mono_neg,
            viewport: [0.0, 0.0, 1.0, 1.0],
            shake_zoom: [
                vm.effects.shake.offset_x / vw_f,
                vm.effects.shake.offset_y / vh_f,
                (vm.effects.zoom_x.value() / 100.0).max(0.01),
                (vm.effects.zoom_y.value() / 100.0).max(0.01),
            ],
            zoom_center_rot: [
                vm.effects.zoom_cx.value() / vw_f,
                vm.effects.zoom_cy.value() / vh_f,
                vm.effects.rotate.value().to_radians(),
                vw_f / vh_f,
            ],
            fx_extra: [
                blur_r,
                mosaic_px,
                tr.param as f32,
                (vm.clock_ms / 1000.0) as f32,
            ],
            trans_in_zoom: [
                tr.in_zx.max(0.01),
                tr.in_zy.max(0.01),
                tr.in_cx,
                tr.in_cy,
            ],
            trans_out_zoom: [
                tr.out_zx.max(0.01),
                tr.out_zy.max(0.01),
                tr.out_cx,
                tr.out_cy,
            ],
            trans_rot_dir: [
                tr.in_rot_rad,
                tr.out_rot_rad,
                tr.dir_in as f32,
                tr.dir_out as f32,
            ],
            trans_wave: [tr.wave_strength, tr.wave_fineness, 0.0, 0.0],
            fade_rgb: [
                vm.effects.fade_r as f32 / 255.0,
                vm.effects.fade_g as f32 / 255.0,
                vm.effects.fade_b as f32 / 255.0,
                1.0,
            ],
            flash_rgb: [
                vm.effects.flash_r as f32 / 255.0,
                vm.effects.flash_g as f32 / 255.0,
                vm.effects.flash_b as f32 / 255.0,
                1.0,
            ],
        };
        self.last_world_post = PostUniform {
            trans_kind: 0,
            trans_progress: 0.0,
            ..post_data
        };
        self.queue.write_buffer(&self.post_ubo, 0, bytemuck::bytes_of(&post_data));

        // --- PASS 2 (SINGLE MERGED RENDER PASS on final_view: PostFX + UI) ---
        // Merging PostFX and UI into ONE RenderPass eliminates TBDR LoadOp::Load tile-reload stalls on Android GPUs.
        if vm.waiting_choice && vm.overlay == crate::scene::OverlayState::None {
            vm.last_choice_rects = self.compute_native_choice_rects(vm, font);
        } else if !vm.waiting_choice && !vm.last_choice_rects.is_empty() {
            vm.last_choice_rects.clear();
        }
        self.batch.clear();
        self.build_ui_batch(vm, font);
        self.sync_font_atlas(font);

        let has_ui_batch = !self.batch.vertices.is_empty() && !self.batch.indices.is_empty();
        if has_ui_batch {
            self.ui_mesh.upload(
                &self.device,
                &self.queue,
                "ui-mesh",
                &self.batch.vertices,
                &self.batch.indices,
            );
        }
        let post_bg = if uses_rule {
            self.post_bgs
                .get(&vm.transition.rule_no)
                .unwrap_or_else(|| &self.post_bgs[&-1])
        } else {
            &self.post_bgs[&-1]
        };
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post-and-ui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.final_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rp.set_pipeline(&self.post_pipe_rgba8);
            rp.set_bind_group(0, post_bg, &[]);
            rp.draw(0..3, 0..1);

            if has_ui_batch {
                let v_bytes = (self.batch.vertices.len() * std::mem::size_of::<QuadVertex>()) as u64;
                let i_bytes = (self.batch.indices.len() * std::mem::size_of::<u32>()) as u64;
                rp.set_bind_group(0, &self.screen_bg, &[]);
                rp.set_vertex_buffer(0, self.ui_mesh.vbuf.slice(0..v_bytes));
                rp.set_index_buffer(self.ui_mesh.ibuf.slice(0..i_bytes), wgpu::IndexFormat::Uint32);
                let mut last_blend = None;
                for &(tex, blend, start, count) in &self.batch.runs {
                    if last_blend != Some(blend) {
                        let pipe = match blend {
                            BlendMode::Alpha => &self.pipe_alpha,
                            BlendMode::Additive => &self.pipe_add,
                            BlendMode::Multiply => &self.pipe_mul,
                        };
                        rp.set_pipeline(pipe);
                        last_blend = Some(blend);
                    }
                    let bg = match tex {
                        TexHandle::White => &self.white_bg,
                        TexHandle::FontAtlas => &self.font_bg,
                        TexHandle::PlaneCapture => &self.plane_capture_bg,
                        TexHandle::Cached(id) => match self.textures_by_id.get(&id) {
                            Some(ct) => &ct.bind_group,
                            None => &self.white_bg,
                        },
                        TexHandle::Movie(id) => match self.movie_surfaces.get(&id) {
                            Some(ms) => &ms.sprite_bg,
                            None => &self.white_bg,
                        },
                    };
                    rp.set_bind_group(1, bg, &[]);
                    rp.draw_indexed(start..start + count, 0, 0..1);
                }
            }
        }

        // --- PASS 3: Present final_tex into platform swapchain Surface in the SAME single GPU submit. ---
        if let Some(ref frame) = acquired_frame {
            self.encode_present_pass(&mut encoder, frame);
        }
        self.queue.submit(Some(encoder.finish()));
        if let Some(frame) = acquired_frame {
            frame.present();
        }
    }

    fn encode_present_pass(&self, encoder: &mut wgpu::CommandEncoder, frame: &wgpu::SurfaceTexture) {
        let Some((fmt, pipe)) = &self.present_pipe else {
            return;
        };
        let surf_view = frame.texture.create_view(&Default::default());
        let vp = self.letterbox_viewport();
        let present_data = PostUniform {
            is_srgb_target: u32::from(fmt.is_srgb()),
            viewport: vp,
            zoom_center_rot: [0.5, 0.5, 0.0, 1.0],
            ..PostUniform::default()
        };
        self.queue.write_buffer(&self.present_ubo, 0, bytemuck::bytes_of(&present_data));

        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("present-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &surf_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        rp.set_pipeline(pipe);
        rp.set_bind_group(0, &self.present_bg, &[]);
        rp.draw(0..3, 0..1);
    }

    /// Read back the last rendered `final_tex` as RGBA8 pixels (`virtual_w x virtual_h`).
    pub fn readback_final_rgba(&self) -> Vec<u8> {
        let w = self.virtual_w;
        let h = self.virtual_h;
        let bytes_per_row = (w * 4 + 255) & !255;
        let buf_size = (bytes_per_row * h) as u64;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback-staging"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.final_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::Maintain::Wait);
        if rx.recv().ok().and_then(Result::ok).is_none() {
            return vec![0u8; (w * h * 4) as usize];
        }
        let mapped = slice.get_mapped_range();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h {
            let off = (row * bytes_per_row) as usize;
            out.extend_from_slice(&mapped[off..off + (w * 4) as usize]);
        }
        drop(mapped);
        staging.unmap();
        out
    }

    fn flush_batch_to_target(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        use_ui_mesh: bool,
        target_ptr: *const wgpu::TextureView,
        clear: Option<wgpu::Color>,
    ) {
        let target_view = unsafe { &*target_ptr };
        if self.batch.vertices.is_empty() || self.batch.indices.is_empty() {
            if let Some(c) = clear {
                let _rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear-only"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(c),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            }
            return;
        }

        if use_ui_mesh {
            self.ui_mesh.upload(&self.device, &self.queue, "ui-mesh", &self.batch.vertices, &self.batch.indices);
        } else {
            self.scene_mesh.upload(&self.device, &self.queue, "scene-mesh", &self.batch.vertices, &self.batch.indices);
        }
        let mesh = if use_ui_mesh { &self.ui_mesh } else { &self.scene_mesh };
        let v_bytes = (self.batch.vertices.len() * std::mem::size_of::<QuadVertex>()) as u64;
        let i_bytes = (self.batch.indices.len() * std::mem::size_of::<u32>()) as u64;

        let load_op = match clear {
            Some(c) => wgpu::LoadOp::Clear(c),
            None => wgpu::LoadOp::Load,
        };

        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("batch-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: load_op,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        rp.set_bind_group(0, &self.screen_bg, &[]);
        rp.set_vertex_buffer(0, mesh.vbuf.slice(0..v_bytes));
        rp.set_index_buffer(mesh.ibuf.slice(0..i_bytes), wgpu::IndexFormat::Uint32);

        let mut last_blend = None;
        for &(tex, blend, start, count) in &self.batch.runs {
            if last_blend != Some(blend) {
                let pipe = match blend {
                    BlendMode::Alpha => &self.pipe_alpha,
                    BlendMode::Additive => &self.pipe_add,
                    BlendMode::Multiply => &self.pipe_mul,
                };
                rp.set_pipeline(pipe);
                last_blend = Some(blend);
            }
            let bg = match tex {
                TexHandle::White => &self.white_bg,
                TexHandle::FontAtlas => &self.font_bg,
                TexHandle::PlaneCapture => &self.plane_capture_bg,
                TexHandle::Cached(id) => match self.textures_by_id.get(&id) {
                    Some(ct) => &ct.bind_group,
                    None => &self.white_bg,
                },
                TexHandle::Movie(id) => match self.movie_surfaces.get(&id) {
                    Some(ms) => &ms.sprite_bg,
                    None => &self.white_bg,
                },
            };
            rp.set_bind_group(1, bg, &[]);
            rp.draw_indexed(start..start + count, 0, 0..1);
        }
    }

    /// Flush the current draw batch using a transient vertex/index buffer so multiple
    /// render passes in the same CommandEncoder never overwrite each other's geometry.
    fn flush_batch_transient(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target_ptr: *const wgpu::TextureView,
        clear: Option<wgpu::Color>,
    ) {
        let target_view = unsafe { &*target_ptr };
        if self.batch.vertices.is_empty() || self.batch.indices.is_empty() {
            if let Some(c) = clear {
                let _rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear-only-transient"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(c),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            }
            return;
        }

        let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("transient-vbuf"),
            contents: bytemuck::cast_slice(&self.batch.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("transient-ibuf"),
            contents: bytemuck::cast_slice(&self.batch.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        let load_op = match clear {
            Some(c) => wgpu::LoadOp::Clear(c),
            None => wgpu::LoadOp::Load,
        };

        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("transient-batch-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: load_op,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        rp.set_bind_group(0, &self.screen_bg, &[]);
        rp.set_vertex_buffer(0, vbuf.slice(..));
        rp.set_index_buffer(ibuf.slice(..), wgpu::IndexFormat::Uint32);

        let mut last_blend = None;
        for &(tex, blend, start, count) in &self.batch.runs {
            if last_blend != Some(blend) {
                let pipe = match blend {
                    BlendMode::Alpha => &self.pipe_alpha,
                    BlendMode::Additive => &self.pipe_add,
                    BlendMode::Multiply => &self.pipe_mul,
                };
                rp.set_pipeline(pipe);
                last_blend = Some(blend);
            }
            let bg = match tex {
                TexHandle::White => &self.white_bg,
                TexHandle::FontAtlas => &self.font_bg,
                TexHandle::PlaneCapture => &self.plane_capture_bg,
                TexHandle::Cached(id) => match self.textures_by_id.get(&id) {
                    Some(ct) => &ct.bind_group,
                    None => &self.white_bg,
                },
                TexHandle::Movie(id) => match self.movie_surfaces.get(&id) {
                    Some(ms) => &ms.sprite_bg,
                    None => &self.white_bg,
                },
            };
            rp.set_bind_group(1, bg, &[]);
            rp.draw_indexed(start..start + count, 0, 0..1);
        }
    }

    // -------------------------------------------------------------------------
    // World Pass Builder (Planes, BG Objects, Stands, Top Objects, Particles)
    // -------------------------------------------------------------------------

    fn filter_to_shader(filter: i32, r: i32, g: i32, b: i32) -> ([f32; 3], [f32; 4], bool, bool) {
        let base_filt = filter & 0xFFFF;
        let mirror = (filter & FILTER_MIRROR) != 0;
        let flip = (filter & FILTER_FLIP) != 0;
        let mut tint = [
            (r as f32 / 100.0).clamp(0.0, 2.0),
            (g as f32 / 100.0).clamp(0.0, 2.0),
            (b as f32 / 100.0).clamp(0.0, 2.0),
        ];
        let params = match base_filt {
            FILTER_SEPIA | FILTER_SEPIAALPHA => [0.0, 1.0, 1.0, 0.0],
            FILTER_MONO => [0.0, 2.0, 1.0, 0.0],
            FILTER_NEGATIVE => [0.0, 3.0, 1.0, 0.0],
            _ => {
                if base_filt == 0 {
                    tint = [1.0, 1.0, 1.0];
                }
                [0.0, 0.0, 0.0, 0.0]
            }
        };
        (tint, params, mirror, flip)
    }

    fn draw_plane_visual(
        &mut self,
        plane_id: i32,
        plane: &PlaneState,
        scroll_x: f32,
        scroll_y: f32,
        has_mask_plane: bool,
    ) {
        let a = (plane.fade_param.value() / 100.0).clamp(0.0, 1.0);
        if a <= 0.002 {
            return;
        }
        if plane.captured_screen {
            let vw = self.virtual_w as f32;
            let vh = self.virtual_h as f32;
            if plane.captured_black {
                self.batch.push_solid(0.0, 0.0, vw, vh, [0.0, 0.0, 0.0, a]);
            } else {
                self.batch.push_rect(
                    TexHandle::PlaneCapture,
                    BlendMode::Alpha,
                    0.0,
                    0.0,
                    vw,
                    vh,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    [1.0, 1.0, 1.0, a],
                    [0.0; 4],
                );
            }
            return;
        }
        if plane.base_file.is_empty() {
            return;
        }
        let (ftint, fparams, mirror, flip) =
            Self::filter_to_shader(plane.filter, plane.filter_r, plane.filter_g, plane.filter_b);
        let tint = [
            ftint[0] * (plane.visual_r as f32 / 255.0).clamp(0.0, 1.5),
            ftint[1] * (plane.visual_g as f32 / 255.0).clamp(0.0, 1.5),
            ftint[2] * (plane.visual_b as f32 / 255.0).clamp(0.0, 1.5),
            a,
        ];
        let srx = plane.move_rate_x as f32 / 100.0;
        let sry = plane.move_rate_y as f32 / 100.0;
        let px = plane.visual_scroll_x + plane.move_x.value() + plane.plane_x.value() - scroll_x * srx;
        let py = plane.visual_scroll_y + plane.move_y.value() + plane.plane_y.value() - scroll_y * sry;
        let zx = (plane.zoom_x.value() / 100.0).max(0.01);
        let zy = (plane.zoom_y.value() / 100.0).max(0.01);

        let mut base_draw_x = px + plane.zoom_cx * (1.0 - zx);
        let mut base_draw_y = py + plane.zoom_cy * (1.0 - zy);
        if let Some((tex, tw, th)) = self.get_or_load_visual_composite(
            &plane.base_file,
            &plane.parts_file,
            plane.parts_x,
            plane.parts_y,
        ) {
            let w = tw as f32 * zx;
            let h = th as f32 * zy;
            let vw = self.virtual_w as f32;
            let vh = self.virtual_h as f32;
            // Keep zoomed/scrolled full-screen plane 0 backgrounds inside the viewport
            // without affecting split-screen masked panels.
            if plane_id == 0
                && !has_mask_plane
                && plane.plane_x.value().abs() < 0.5
                && plane.plane_y.value().abs() < 0.5
            {
                if w >= vw {
                    base_draw_x = base_draw_x.clamp(vw - w, 0.0);
                }
                if h >= vh {
                    base_draw_y = base_draw_y.clamp(vh - h, 0.0);
                }
            }
            let (u0, u1) = if mirror { (1.0, 0.0) } else { (0.0, 1.0) };
            let (v0, v1) = if flip { (1.0, 0.0) } else { (0.0, 1.0) };
            self.batch.push_rect(
                tex,
                BlendMode::Alpha,
                base_draw_x,
                base_draw_y,
                w,
                h,
                u0,
                v0,
                u1,
                v1,
                tint,
                fparams,
            );
        }
    }

    fn draw_plane_linked_content(
        &mut self,
        vm: &NexasVm,
        font: &mut FontSystem,
        plane_id: i32,
        plane: &PlaneState,
        has_any_mask: bool,
    ) {
        let scroll_x = plane.scroll_x.value();
        let scroll_y = plane.scroll_y.value();
        let pl_x = plane.plane_x.value();
        let pl_y = plane.plane_y.value();

        self.draw_plane_visual(plane_id, plane, scroll_x, scroll_y, has_any_mask);

        let bg_objs: Vec<&SceneObject> = vm
            .objects
            .values()
            .filter(|o| {
                !o.hidden
                    && o.plane_id == plane_id
                    && (o.attr
                        & (OBJATTR_TOP
                            | OBJATTR_WINDOW
                            | OBJATTR_NOFADE
                            | OBJATTR_MASK
                            | OBJATTR_NOLINKPLANE))
                        == 0
            })
            .collect();
        for obj in bg_objs {
            self.draw_scene_object_ex(vm, obj, font, scroll_x, scroll_y, pl_x, pl_y, false);
        }
        for grp in vm.object_groups.values() {
            if grp.plane_id == plane_id
                && (grp.attr
                    & (OBJATTR_TOP | OBJATTR_WINDOW | OBJATTR_NOFADE | OBJATTR_NOLINKPLANE))
                    == 0
            {
                self.draw_object_group_ex(grp, scroll_x, scroll_y, pl_x, pl_y);
            }
        }
        let stands: Vec<&StandState> = vm
            .stands
            .values()
            .filter(|s| s.plane_id == plane_id)
            .collect();
        for st in stands {
            self.draw_stand(vm, st, scroll_x, scroll_y, pl_x, pl_y);
        }
        let top_objs: Vec<&SceneObject> = vm
            .objects
            .values()
            .filter(|o| {
                !o.hidden
                    && o.plane_id == plane_id
                    && (o.attr & OBJATTR_TOP) != 0
                    && (o.attr
                        & (OBJATTR_WINDOW | OBJATTR_NOFADE | OBJATTR_MASK | OBJATTR_NOLINKPLANE))
                        == 0
            })
            .collect();
        for obj in top_objs {
            self.draw_scene_object_ex(vm, obj, font, scroll_x, scroll_y, pl_x, pl_y, false);
        }
        for grp in vm.object_groups.values() {
            if grp.plane_id == plane_id
                && (grp.attr & OBJATTR_TOP) != 0
                && (grp.attr & (OBJATTR_WINDOW | OBJATTR_NOFADE | OBJATTR_NOLINKPLANE)) == 0
            {
                self.draw_object_group_ex(grp, scroll_x, scroll_y, pl_x, pl_y);
            }
        }
    }

    fn draw_unlinked_objects_for_planes<F>(
        &mut self,
        vm: &NexasVm,
        font: &mut FontSystem,
        plane_pred: F,
    ) where
        F: Fn(i32) -> bool,
    {
        for want_top in [false, true] {
            let objs: Vec<&SceneObject> = vm
                .objects
                .values()
                .filter(|o| {
                    !o.hidden
                        && plane_pred(o.plane_id)
                        && vm.planes.get(&o.plane_id).is_some_and(|p| p.visible)
                        && (o.attr & OBJATTR_NOLINKPLANE) != 0
                        && ((o.attr & OBJATTR_TOP) != 0) == want_top
                        && (o.attr & (OBJATTR_WINDOW | OBJATTR_NOFADE | OBJATTR_MASK)) == 0
                })
                .collect();
            for obj in objs {
                let (sx, sy) = vm
                    .planes
                    .get(&obj.plane_id)
                    .map(|p| (p.scroll_x.value(), p.scroll_y.value()))
                    .unwrap_or((0.0, 0.0));
                self.draw_scene_object_ex(vm, obj, font, sx, sy, 0.0, 0.0, false);
            }
            for grp in vm.object_groups.values() {
                if plane_pred(grp.plane_id)
                    && vm.planes.get(&grp.plane_id).is_some_and(|p| p.visible)
                    && (grp.attr & OBJATTR_NOLINKPLANE) != 0
                    && ((grp.attr & OBJATTR_TOP) != 0) == want_top
                    && (grp.attr & (OBJATTR_WINDOW | OBJATTR_NOFADE)) == 0
                {
                    let (sx, sy) = vm
                        .planes
                        .get(&grp.plane_id)
                        .map(|p| (p.scroll_x.value(), p.scroll_y.value()))
                        .unwrap_or((0.0, 0.0));
                    self.draw_object_group_ex(grp, sx, sy, 0.0, 0.0);
                }
            }
        }
    }

    fn render_single_plane_masked(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        vm: &NexasVm,
        font: &mut FontSystem,
        bg_color: wgpu::Color,
        first_scene_pass: &mut bool,
        plane_id: i32,
        plane: &PlaneState,
    ) {
        let scroll_x = plane.scroll_x.value();
        let scroll_y = plane.scroll_y.value();
        let pl_x = plane.plane_x.value();
        let pl_y = plane.plane_y.value();

        let plane_is_masked = vm.objects.values().any(|o| {
            !o.hidden
                && o.plane_id == plane_id
                && (o.attr & OBJATTR_MASK) != 0
                && (o.attr & (OBJATTR_WINDOW | OBJATTR_NOFADE)) == 0
        });

        if !plane_is_masked {
            self.batch.clear();
            self.draw_plane_linked_content(vm, font, plane_id, plane, true);
            self.sync_font_atlas(font);
            let clear = if *first_scene_pass { Some(bg_color) } else { None };
            *first_scene_pass = false;
            self.flush_batch_transient(encoder, &self.scene_view as *const _, clear);
        } else {
            if *first_scene_pass {
                self.batch.clear();
                self.flush_batch_transient(encoder, &self.scene_view as *const _, Some(bg_color));
                *first_scene_pass = false;
            }

            // 1. Render plane's OBJATTR_MASK objects in ID order into plane_mask_view.
            self.batch.clear();
            let mask_objs: Vec<&SceneObject> = vm
                .objects
                .values()
                .filter(|o| {
                    !o.hidden
                        && o.plane_id == plane_id
                        && (o.attr & OBJATTR_MASK) != 0
                        && (o.attr & (OBJATTR_WINDOW | OBJATTR_NOFADE)) == 0
                })
                .collect();
            for obj in mask_objs {
                self.draw_scene_object_ex(vm, obj, font, scroll_x, scroll_y, pl_x, pl_y, true);
            }
            self.sync_font_atlas(font);
            self.flush_batch_transient(
                encoder,
                &self.plane_mask_view as *const _,
                Some(wgpu::Color::TRANSPARENT),
            );

            // 2. Render plane's masked linked content into plane_content_view.
            self.batch.clear();
            self.draw_plane_linked_content(vm, font, plane_id, plane, true);
            self.sync_font_atlas(font);
            self.flush_batch_transient(
                encoder,
                &self.plane_content_view as *const _,
                Some(wgpu::Color::TRANSPARENT),
            );

            // 3. Composite plane_content * plane_mask onto scene_view.
            {
                let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("plane-mask-composite"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.scene_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                rp.set_pipeline(&self.mask_pipe);
                rp.set_bind_group(0, &self.mask_bg, &[]);
                rp.draw(0..3, 0..1);
            }
        }
    }

    fn render_masked_world_passes(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        vm: &NexasVm,
        font: &mut FontSystem,
        bg_color: wgpu::Color,
    ) {
        let mut first_scene_pass = true;

        // Group A: Regular scene planes (< 100) in ascending plane_id order.
        for (&plane_id, plane) in vm.planes.iter() {
            if !plane.visible || plane_id >= 100 {
                continue;
            }
            self.render_single_plane_masked(
                encoder,
                vm,
                font,
                bg_color,
                &mut first_scene_pass,
                plane_id,
                plane,
            );
        }

        // Group B: Unlinked (OBJATTR_NOLINKPLANE) objects/groups from regular planes (< 100)
        // drawn ABOVE all regular planes (e.g. PlanePattern comic panel divider borders on Plane 0).
        self.batch.clear();
        self.draw_unlinked_objects_for_planes(vm, font, |pid| pid < 100);
        if !self.batch.vertices.is_empty() {
            self.sync_font_atlas(font);
            let clear = if first_scene_pass { Some(bg_color) } else { None };
            first_scene_pass = false;
            self.flush_batch_transient(encoder, &self.scene_view as *const _, clear);
        }

        // Group C: Overlay capture / transition planes (>= 100, e.g. Plane 100 ScreenCapture).
        for (&plane_id, plane) in vm.planes.iter() {
            if !plane.visible || plane_id < 100 {
                continue;
            }
            self.render_single_plane_masked(
                encoder,
                vm,
                font,
                bg_color,
                &mut first_scene_pass,
                plane_id,
                plane,
            );
            self.batch.clear();
            self.draw_unlinked_objects_for_planes(vm, font, |pid| pid == plane_id);
            if !self.batch.vertices.is_empty() {
                self.sync_font_atlas(font);
                self.flush_batch_transient(encoder, &self.scene_view as *const _, None);
            }
        }

        if first_scene_pass {
            self.batch.clear();
            self.flush_batch_transient(encoder, &self.scene_view as *const _, Some(bg_color));
        }
    }

    fn build_world_batch(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        // Group A: Regular scene planes (< 100) in ascending plane_id order.
        for (&plane_id, plane) in vm.planes.iter() {
            if !plane.visible || plane_id >= 100 {
                continue;
            }
            self.draw_plane_linked_content(vm, font, plane_id, plane, false);
        }

        // Group B: Unlinked (OBJATTR_NOLINKPLANE) objects/groups from regular planes (< 100).
        self.draw_unlinked_objects_for_planes(vm, font, |pid| pid < 100);

        // Group C: Overlay planes (>= 100) on top of regular planes & borders.
        for (&plane_id, plane) in vm.planes.iter() {
            if !plane.visible || plane_id < 100 {
                continue;
            }
            self.draw_plane_linked_content(vm, font, plane_id, plane, false);
            self.draw_unlinked_objects_for_planes(vm, font, |pid| pid == plane_id);
        }
    }

    /// Render a `SetObjectGroup` particle emitter (supports both `.spm` animations like `Sakura.spm`
    /// and plain image files, respecting `OBJATTR_NOSCROLL`, `OBJATTR_NOLINKPLANE`, `ClipObjectGroup`, and blend modes).
    pub fn draw_object_group(&mut self, grp: &ObjectGroup, scroll_x: f32, scroll_y: f32) {
        self.draw_object_group_ex(grp, scroll_x, scroll_y, 0.0, 0.0);
    }

    fn draw_object_group_ex(
        &mut self,
        grp: &ObjectGroup,
        scroll_x: f32,
        scroll_y: f32,
        pl_x: f32,
        pl_y: f32,
    ) {
        let ga = (grp.fade_param.value() / 100.0).clamp(0.0, 1.0);
        if ga <= 0.002 || grp.particles.is_empty() || grp.file.is_empty() {
            return;
        }
        let blend = match grp.fade_type {
            FADE_ADD | FADE_ALPHAADD => BlendMode::Additive,
            FADE_MUL => BlendMode::Multiply,
            _ => BlendMode::Alpha,
        };
        let force_b = if blend == BlendMode::Alpha { None } else { Some(blend) };
        let no_scroll = (grp.attr & OBJATTR_NOSCROLL) != 0;
        let no_link = (grp.attr & OBJATTR_NOLINKPLANE) != 0;
        let sx_off = if no_scroll { 0.0 } else { scroll_x };
        let sy_off = if no_scroll { 0.0 } else { scroll_y };
        let lx_off = if no_link { 0.0 } else { pl_x };
        let ly_off = if no_link { 0.0 } else { pl_y };

        if self.get_spm(&grp.file).is_some() {
            for p in &grp.particles {
                let px = p.x + lx_off - sx_off;
                let py = p.y + ly_off - sy_off;
                if grp.has_clip
                    && (px < grp.clip_rect[0] - 80.0
                        || px > grp.clip_rect[2] + 80.0
                        || py < grp.clip_rect[1] - 80.0
                        || py > grp.clip_rect[3] + 80.0)
                {
                    continue;
                }
                let zx = (p.zoom / 100.0).max(0.05);
                let zy = (p.zoom_y / 100.0).max(0.05);
                self.draw_spm(
                    &grp.file,
                    p.anim_no,
                    -1,
                    p.elapsed_ms as i64,
                    true,
                    px,
                    py,
                    zx,
                    zy,
                    p.rot,
                    0.0,
                    0.0,
                    [1.0, 1.0, 1.0, ga * p.alpha],
                    [0.0; 4],
                    force_b,
                    false,
                    false,
                );
            }
            return;
        }

        let Some((tex, tw, th)) = self.get_or_load_texture(&grp.file) else {
            return;
        };
        for p in &grp.particles {
            let px = p.x + lx_off - sx_off;
            let py = p.y + ly_off - sy_off;
            if grp.has_clip
                && (px < grp.clip_rect[0] - 80.0
                    || px > grp.clip_rect[2] + 80.0
                    || py < grp.clip_rect[1] - 80.0
                    || py > grp.clip_rect[3] + 80.0)
            {
                continue;
            }
            let zx = (p.zoom / 100.0).max(0.05);
            let zy = (p.zoom_y / 100.0).max(0.05);
            let hw = tw as f32 * 0.5 * zx;
            let hh = th as f32 * 0.5 * zy;
            let (sr, cr) = p.rot.to_radians().sin_cos();
            let xf = |dx: f32, dy: f32| [px + dx * cr - dy * sr, py + dx * sr + dy * cr];
            self.batch.push_quad(
                tex,
                blend,
                xf(-hw, -hh),
                xf(hw, -hh),
                xf(hw, hh),
                xf(-hw, hh),
                0.0,
                0.0,
                1.0,
                1.0,
                [1.0, 1.0, 1.0, ga * p.alpha],
                [0.0; 4],
            );
        }
    }

    fn draw_stand(
        &mut self,
        vm: &NexasVm,
        st: &StandState,
        scroll_x: f32,
        scroll_y: f32,
        pl_x: f32,
        pl_y: f32,
    ) {
        let mut a = (st.fade_param.value() / 100.0).clamp(0.0, 1.0);
        if st.blink.active {
            a *= (st.blink.value() / 100.0).clamp(0.0, 1.0);
        }
        if a <= 0.002 || st.spm_file.is_empty() {
            return;
        }
        let (ftint, fparams, mirror, flip) =
            Self::filter_to_shader(st.filter, st.filter_r, st.filter_g, st.filter_b);
        let x = st.base_x + st.move_x.value() + st.add_x.value() + st.shake.offset_x + pl_x - scroll_x;
        let y = st.base_y + st.move_y.value() + st.add_y.value() + st.shake.offset_y + pl_y - scroll_y;
        let base_zx = if st.zoom_cycle_x.active { st.zoom_cycle_x.value() } else { st.zoom_x.value() };
        let base_zy = if st.zoom_cycle_y.active { st.zoom_cycle_y.value() } else { st.zoom_y.value() };
        let tx_cos = st.turn_x.value().to_radians().cos();
        let ty_cos = st.turn_y.value().to_radians().cos();
        let sx = (base_zx / 100.0).max(0.01) * tx_cos;
        let sy = (base_zy / 100.0).max(0.01) * ty_cos;
        let rot = if st.rot_cycle.active { st.rot_cycle.value() } else { st.rotate.value() };
        let piv_y = vm.db.stand_zoom_center_y as f32;
        let elapsed = if vm.is_stand_eye_blink_enabled() {
            st.elapsed_ms as i64
        } else {
            0
        };
        self.draw_spm_raster(
            &st.spm_file,
            st.anim_no,
            st.pat_no,
            elapsed,
            true,
            x,
            y,
            sx,
            sy,
            rot,
            0.0,
            piv_y,
            [ftint[0], ftint[1], ftint[2], a],
            fparams,
            None,
            mirror,
            flip,
            &st.raster_x,
            &st.raster_y,
        );
    }

    pub fn draw_scene_object(
        &mut self,
        vm: &NexasVm,
        obj: &SceneObject,
        font: &mut FontSystem,
        scroll_x: f32,
        scroll_y: f32,
    ) {
        self.draw_scene_object_ex(vm, obj, font, scroll_x, scroll_y, 0.0, 0.0, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_scene_object_ex(
        &mut self,
        vm: &NexasVm,
        obj: &SceneObject,
        font: &mut FontSystem,
        scroll_x: f32,
        scroll_y: f32,
        pl_x: f32,
        pl_y: f32,
        allow_mask: bool,
    ) {
        if !allow_mask && (obj.attr & OBJATTR_MASK) != 0 {
            return;
        }
        let raw_fp = (obj.fade_param.value() / 100.0).clamp(0.0, 1.0);
        let (mut tint_rgb, mut alpha, mut blend, mut fparams) = match obj.fade_type {
            FADE_FADE => ([raw_fp, raw_fp, raw_fp], 1.0, BlendMode::Alpha, [0.0, 0.0, 0.0, 0.0]),
            FADE_FLASH => ([1.0, 1.0, 1.0], 1.0, BlendMode::Alpha, [0.0, 4.0, raw_fp, 0.0]),
            FADE_ADD | FADE_ALPHAADD => {
                ([1.0, 1.0, 1.0], raw_fp, BlendMode::Additive, [0.0, 0.0, 0.0, 0.0])
            }
            FADE_MUL => ([1.0, 1.0, 1.0], raw_fp, BlendMode::Multiply, [0.0, 0.0, 0.0, 0.0]),
            FADE_ALPHA => ([1.0, 1.0, 1.0], raw_fp, BlendMode::Alpha, [0.0, 0.0, 0.0, 0.0]),
            _ => ([1.0, 1.0, 1.0], raw_fp, BlendMode::Alpha, [0.0, 0.0, 0.0, 0.0]),
        };
        if obj.blink.active {
            alpha *= (obj.blink.value() / 100.0).clamp(0.0, 1.0);
        }
        if alpha <= 0.002 {
            return;
        }
        let (ftint, flt_p, fm, ff) =
            Self::filter_to_shader(obj.filter, obj.filter_r, obj.filter_g, obj.filter_b);
        tint_rgb[0] *= ftint[0];
        tint_rgb[1] *= ftint[1];
        tint_rgb[2] *= ftint[2];
        if flt_p[1] > 0.0 {
            fparams = flt_p;
        }
        let tint = [tint_rgb[0], tint_rgb[1], tint_rgb[2], alpha];
        let mx = obj.mirror_x ^ fm;
        let my = obj.mirror_y ^ ff;

        let no_scroll = (obj.attr & OBJATTR_NOSCROLL) != 0;
        let no_link = (obj.attr & OBJATTR_NOLINKPLANE) != 0;
        let _no_shake = (obj.attr & OBJATTR_NOSHAKE) != 0;
        let ox = obj.act_x()
            + obj.origin_x
            + if no_link { 0.0 } else { pl_x }
            - if no_scroll { 0.0 } else { scroll_x };
        let oy = obj.act_y()
            + obj.origin_y
            + if no_link { 0.0 } else { pl_y }
            - if no_scroll { 0.0 } else { scroll_y };
        let base_zx = if obj.zoom_cycle_x.active { obj.zoom_cycle_x.value() } else { obj.zoom_x.value() };
        let base_zy = if obj.zoom_cycle_y.active { obj.zoom_cycle_y.value() } else { obj.zoom_y.value() };
        let tx_cos = obj.turn_x.value().to_radians().cos();
        let ty_cos = obj.turn_y.value().to_radians().cos();
        let zx = (base_zx / 100.0).max(0.01) * tx_cos;
        let zy = (base_zy / 100.0).max(0.01) * ty_cos;
        let rot = if obj.rot_cycle.active { obj.rot_cycle.value() } else { obj.rotate.value() };

        match &obj.kind {
            ObjectKind::Image { file } => {
                if let Some((tex, tw, th)) = self.get_or_load_texture(file) {
                    let w = tw as f32;
                    let h = th as f32;
                    let cx = if obj.has_custom_zoom_center { obj.zoom_cx } else { w * 0.5 };
                    let cy = if obj.has_custom_zoom_center { obj.zoom_cy } else { h * 0.5 };
                    let (mut lx0, mut ly0, mut lx1, mut ly1) = (0.0f32, 0.0f32, w, h);
                    if let Some([cl, ct, cr, cb]) = obj.clip_rect {
                        let (cl_l, ct_l, cr_l, cb_l) = if obj.clip_relative {
                            (cl, ct, cr, cb)
                        } else {
                            (cl - ox, ct - oy, cr - ox, cb - oy)
                        };
                        lx0 = lx0.max(cl_l);
                        ly0 = ly0.max(ct_l);
                        lx1 = lx1.min(cr_l);
                        ly1 = ly1.min(cb_l);
                        if lx1 <= lx0 || ly1 <= ly0 {
                            return;
                        }
                    }
                    let (sr, cr) = rot.to_radians().sin_cos();
                    let xf = |px: f32, py: f32| {
                        let dx = (px - cx) * zx;
                        let dy = (py - cy) * zy;
                        [dx * cr - dy * sr + cx + ox, dx * sr + dy * cr + cy + oy]
                    };
                    let mut u0 = lx0 / w.max(1.0);
                    let mut u1 = lx1 / w.max(1.0);
                    let mut v0 = ly0 / h.max(1.0);
                    let mut v1 = ly1 / h.max(1.0);
                    if mx { std::mem::swap(&mut u0, &mut u1); }
                    if my { std::mem::swap(&mut v0, &mut v1); }
                    if obj.raster_x.active && obj.raster_x.current_amp() > 0.05 {
                        let ax = obj.raster_x.current_amp();
                        let wl = obj.raster_x.wavelength.max(4.0);
                        let ph = obj.raster_x.phase();
                        let strips = (((ly1 - ly0).abs() / 2.5).ceil() as usize).clamp(4, 96);
                        for s in 0..strips {
                            let t0 = s as f32 / strips as f32;
                            let t1 = (s + 1) as f32 / strips as f32;
                            let sy0 = ly0 + (ly1 - ly0) * t0;
                            let sy1 = ly0 + (ly1 - ly0) * t1;
                            let sv0 = v0 + (v1 - v0) * t0;
                            let sv1 = v0 + (v1 - v0) * t1;
                            let dx0 = ax * ((sy0 / wl) * std::f32::consts::TAU + ph).sin();
                            let dx1 = ax * ((sy1 / wl) * std::f32::consts::TAU + ph).sin();
                            self.batch.push_quad(
                                tex,
                                blend,
                                xf(lx0 + dx0, sy0),
                                xf(lx1 + dx0, sy0),
                                xf(lx1 + dx1, sy1),
                                xf(lx0 + dx1, sy1),
                                u0,
                                sv0,
                                u1,
                                sv1,
                                tint,
                                fparams,
                            );
                        }
                    } else if (obj.tile_x != 0 || obj.tile_y != 0) && rot.abs() < 0.01 && obj.clip_rect.is_none() {
                        let sw = (w * zx).max(1.0);
                        let sh = (h * zy).max(1.0);
                        let vw = self.virtual_w as f32;
                        let vh = self.virtual_h as f32;
                        let base_x = ox + cx * (1.0 - zx);
                        let base_y = oy + cy * (1.0 - zy);
                        let start_x = if obj.tile_x != 0 {
                            let m = base_x.rem_euclid(sw);
                            if m > 0.0 { m - sw } else { m }
                        } else {
                            base_x
                        };
                        let start_y = if obj.tile_y != 0 {
                            let m = base_y.rem_euclid(sh);
                            if m > 0.0 { m - sh } else { m }
                        } else {
                            base_y
                        };
                        let mut ty = start_y;
                        let mut yc = 0;
                        while yc < 64 && (obj.tile_y == 0 && yc == 0 || ty < vh) {
                            let mut tx = start_x;
                            let mut xc = 0;
                            while xc < 64 && (obj.tile_x == 0 && xc == 0 || tx < vw) {
                                self.batch.push_rect(
                                    tex,
                                    blend,
                                    tx,
                                    ty,
                                    sw,
                                    sh,
                                    u0,
                                    v0,
                                    u1,
                                    v1,
                                    tint,
                                    fparams,
                                );
                                tx += sw;
                                xc += 1;
                            }
                            ty += sh;
                            yc += 1;
                        }
                    } else {
                        self.batch.push_quad(
                            tex,
                            blend,
                            xf(lx0, ly0),
                            xf(lx1, ly0),
                            xf(lx1, ly1),
                            xf(lx0, ly1),
                            u0,
                            v0,
                            u1,
                            v1,
                            tint,
                            fparams,
                        );
                    }
                }
            }
            ObjectKind::Anime {
                spm,
                anim_no,
                pat_override,
                elapsed_ms,
                looping,
                ..
            } => {
                // In Windows NeXAS, SPM anime objects always zoom/rotate around their SPM local origin (0, 0)
                // unless SetObjectZoomCenter / SetObjectRotateCenter was called. Using bounds.center()
                // breaks multi-layer SPMs with off-screen guide layers (e.g. Seifuku title_button EXTRA.).
                let cx = if obj.has_custom_zoom_center { obj.zoom_cx } else { 0.0 };
                let cy = if obj.has_custom_zoom_center { obj.zoom_cy } else { 0.0 };
                let force_b = if blend == BlendMode::Alpha { None } else { Some(blend) };
                if let Some([cl, ct, cr, cb]) = obj.clip_rect {
                    let clip = if obj.clip_relative {
                        [ox + cl, oy + ct, ox + cr, oy + cb]
                    } else {
                        [cl, ct, cr, cb]
                    };
                    if rot.abs() < 0.01 {
                        self.draw_spm_clipped_ex(
                            spm,
                            *anim_no,
                            *pat_override,
                            *elapsed_ms as i64,
                            *looping,
                            ox,
                            oy,
                            zx,
                            zy,
                            cx,
                            cy,
                            tint,
                            fparams,
                            force_b,
                            mx,
                            my,
                            clip,
                        );
                    } else {
                        self.draw_spm(
                            spm,
                            *anim_no,
                            *pat_override,
                            *elapsed_ms as i64,
                            *looping,
                            ox,
                            oy,
                            zx,
                            zy,
                            rot,
                            cx,
                            cy,
                            tint,
                            fparams,
                            force_b,
                            mx,
                            my,
                        );
                    }
                } else {
                    self.draw_spm_raster(
                        spm,
                        *anim_no,
                        *pat_override,
                        *elapsed_ms as i64,
                        *looping,
                        ox,
                        oy,
                        zx,
                        zy,
                        rot,
                        cx,
                        cy,
                        tint,
                        fparams,
                        force_b,
                        mx,
                        my,
                        &obj.raster_x,
                        &obj.raster_y,
                    );
                }
            }
            ObjectKind::FillRect {
                width,
                height,
                r,
                g,
                b,
            } => {
                let mut rx0 = ox;
                let mut ry0 = oy;
                let mut rx1 = ox + *width as f32 * zx;
                let mut ry1 = oy + *height as f32 * zy;
                if let Some([cl, ct, cr, cb]) = obj.clip_rect {
                    let (cx0, cy0, cx1, cy1) = if obj.clip_relative {
                        (ox + cl, oy + ct, ox + cr, oy + cb)
                    } else {
                        (cl, ct, cr, cb)
                    };
                    rx0 = rx0.max(cx0);
                    ry0 = ry0.max(cy0);
                    rx1 = rx1.min(cx1);
                    ry1 = ry1.min(cy1);
                }
                if rx1 > rx0 && ry1 > ry0 {
                    self.batch.push_solid(
                        rx0,
                        ry0,
                        rx1 - rx0,
                        ry1 - ry0,
                        [
                            *r as f32 / 255.0 * tint[0],
                            *g as f32 / 255.0 * tint[1],
                            *b as f32 / 255.0 * tint[2],
                            tint[3],
                        ],
                    );
                }
            }
            ObjectKind::Text {
                text,
                font_size,
                r,
                g,
                b,
                bold,
                outline,
            } => {
                let col = [
                    *r as f32 / 255.0 * tint[0],
                    *g as f32 / 255.0 * tint[1],
                    *b as f32 / 255.0 * tint[2],
                    tint[3],
                ];
                let px = (*font_size as f32) * zy;
                let clip_opt = obj.clip_rect.map(|[cl, ct, cr, cb]| {
                    if obj.clip_relative {
                        [ox + cl, oy + ct, ox + cr, oy + cb]
                    } else {
                        [cl, ct, cr, cb]
                    }
                });
                self.draw_text_clipped(
                    font,
                    text,
                    ox,
                    oy,
                    px,
                    0.5,
                    col,
                    if *outline { Some([0.0, 0.0, 0.0, 0.85]) } else { None },
                    if *outline { 1 } else { 0 },
                    0,
                    if *bold { 1 } else { 0 },
                    clip_opt,
                );
            }
            ObjectKind::Visual { visual_no } => {
                if let Some(v) = vm.db.visuals.get(*visual_no as usize) {
                    let (u0, u1) = if mx { (1.0, 0.0) } else { (0.0, 1.0) };
                    let (v0, v1) = if my { (1.0, 0.0) } else { (0.0, 1.0) };
                    if let Some((tex, tw, th)) = self.get_or_load_visual_composite(
                        &v.base_file,
                        &v.parts_file,
                        v.parts_x,
                        v.parts_y,
                    ) {
                        let base_tw = tw as f32;
                        let base_th = th as f32;
                        let cx = if obj.has_custom_zoom_center {
                            obj.zoom_cx
                        } else if obj.has_custom_rotate_center {
                            obj.rotate_cx
                        } else {
                            base_tw * 0.5
                        };
                        let cy = if obj.has_custom_zoom_center {
                            obj.zoom_cy
                        } else if obj.has_custom_rotate_center {
                            obj.rotate_cy
                        } else {
                            base_th * 0.5
                        };
                        let bx = ox - v.scroll_x as f32;
                        let by = oy - v.scroll_y as f32;
                        let (sr, cr) = rot.to_radians().sin_cos();
                        let xf = |px: f32, py: f32| {
                            let dx = (px - cx) * zx;
                            let dy = (py - cy) * zy;
                            [dx * cr - dy * sr + cx + bx, dx * sr + dy * cr + cy + by]
                        };
                        let vtint = [
                            tint[0] * (v.r as f32 / 255.0).clamp(0.0, 1.5),
                            tint[1] * (v.g as f32 / 255.0).clamp(0.0, 1.5),
                            tint[2] * (v.b as f32 / 255.0).clamp(0.0, 1.5),
                            tint[3],
                        ];
                        self.batch.push_quad(
                            tex,
                            blend,
                            xf(0.0, 0.0),
                            xf(base_tw, 0.0),
                            xf(base_tw, base_th),
                            xf(0.0, base_th),
                            u0,
                            v0,
                            u1,
                            v1,
                            vtint,
                            fparams,
                        );
                    }
                }
            }
            ObjectKind::Stand { stand_no } => {
                if let Some(st) = vm.db.stands.get(*stand_no as usize) {
                    self.draw_spm(
                        &st.spm_file,
                        st.anim_no,
                        st.pat_no,
                        vm.clock_ms as i64,
                        true,
                        ox,
                        oy,
                        zx,
                        zy,
                        rot,
                        0.0,
                        0.0,
                        tint,
                        fparams,
                        None,
                        mx,
                        my,
                    );
                }
            }
            ObjectKind::Movie { .. } => {
                let vk = video_key(obj.plane_id, obj.id);
                if let Some(surf) = self.movie_surfaces.get(&vk) {
                    let w = surf.width as f32;
                    let h = surf.height as f32;
                    let cx = if obj.has_custom_zoom_center { obj.zoom_cx } else { w * 0.5 };
                    let cy = if obj.has_custom_zoom_center { obj.zoom_cy } else { h * 0.5 };
                    let (sr, cr) = rot.to_radians().sin_cos();
                    let xf = |px: f32, py: f32| {
                        let dx = (px - cx) * zx;
                        let dy = (py - cy) * zy;
                        [dx * cr - dy * sr + cx + ox, dx * sr + dy * cr + cy + oy]
                    };
                    let (u0, u1) = if mx { (1.0, 0.0) } else { (0.0, 1.0) };
                    let (v0, v1) = if my { (1.0, 0.0) } else { (0.0, 1.0) };
                    self.batch.push_quad(
                        TexHandle::Movie(vk),
                        blend,
                        xf(0.0, 0.0),
                        xf(w, 0.0),
                        xf(w, h),
                        xf(0.0, h),
                        u0,
                        v0,
                        u1,
                        v1,
                        tint,
                        fparams,
                    );
                }
            }
        }
        let _ = (&mut alpha, &mut blend);
    }
}

impl AssetMetrics for WgpuRenderer {
    fn image_size(&mut self, name: &str) -> (i32, i32) {
        self.get_or_load_texture(name)
            .map(|(_, w, h)| (w as i32, h as i32))
            .unwrap_or((0, 0))
    }

    fn image_alpha_at(&mut self, name: &str, x: i32, y: i32) -> u8 {
        let Some((TexHandle::Cached(id), w, h)) = self.get_or_load_texture(name) else {
            return 255;
        };
        if x < 0 || y < 0 || x as u32 >= w || y as u32 >= h {
            return 0;
        }
        // Lazily populate alpha_mask only on textures actually queried for pixel-accurate hit testing.
        let needs_mask = self
            .textures_by_id
            .get(&id)
            .is_some_and(|ct| ct.alpha_mask.is_none());
        if needs_mask {
            let mask = self
                .vfs
                .read_image(name)
                .and_then(|nb| image::load_from_memory(&nb.data).ok())
                .map(|img| {
                    let rgba = img.to_rgba8();
                    let mut m = Vec::with_capacity((rgba.width() * rgba.height()) as usize);
                    for chunk in rgba.as_raw().chunks_exact(4) {
                        m.push(chunk[3]);
                    }
                    m
                })
                .unwrap_or_default();
            if let Some(ct) = self.textures_by_id.get_mut(&id) {
                ct.alpha_mask = Some(mask);
            }
        }
        self.textures_by_id
            .get(&id)
            .and_then(|ct| {
                ct.alpha_mask
                    .as_ref()
                    .and_then(|m| {
                        if m.is_empty() {
                            Some(255)
                        } else {
                            m.get((y as u32 * w + x as u32) as usize).copied()
                        }
                    })
            })
            .unwrap_or(255)
    }

    fn spm_bounds(&mut self, spm_name: &str, anim_no: i32, pat_override: i32) -> SpmBounds {
        self.get_spm(spm_name)
            .map(|m| m.get_bounds(anim_no, pat_override))
            .unwrap_or_default()
    }

    fn spm_layer_rects(&mut self, spm_name: &str, anim_no: i32, pat_override: i32) -> Vec<SpmBounds> {
        self.get_spm(spm_name)
            .map(|m| m.get_layer_rects(anim_no, pat_override))
            .unwrap_or_default()
    }

    fn spm_anim_count(&mut self, spm_name: &str) -> i32 {
        self.get_spm(spm_name)
            .map(|m| m.anims.len() as i32)
            .unwrap_or(0)
    }

    fn spm_anim_finished(&mut self, spm_name: &str, anim_no: i32, elapsed_ms: i64) -> bool {
        self.get_spm(spm_name)
            .map(|m| m.is_animation_finished(anim_no, elapsed_ms))
            .unwrap_or(true)
    }
}
