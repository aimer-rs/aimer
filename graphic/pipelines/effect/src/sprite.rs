//! Draws batches of sprites cut from one sheet.
//!
//! This is a built-in pipeline written like an effect: one `.aimer` shader,
//! translated for whichever backend renders it. A batch is one instanced draw,
//! however many sprites it holds, and the GPU applies the batch's transform, so
//! the renderer only copies the sprites into its instance buffer.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use aimer_cupid_gpu::*;
use aimer_pipeline_core::{AntiAlias, CommandContext, CustomPipelineGeneric, RenderContextGeneric, multisample_state};
use aimer_transpiler::resolve::Program;
use bytemuck::{Pod, Zeroable};

use crate::header::{HEADER_SIZE, Header};
use crate::pipeline::{uniform_buffer, uniform_stride};
use crate::source::module_source;
use crate::stdlib::StdLib;

/// The name a draw command addresses the sprite pipeline by.
pub const SPRITE_PIPELINE_NAME: &str = "aimer.sprite";

const SOURCE: &str = include_str!("../shaders-src/sprite.aimer");

/// More batches than this in one frame are dropped.
const MAX_BATCHES_PER_FRAME: usize = 4096;

/// Bytes of the shader's own fields after the frame header: two `vec4`s.
const PARAMS_SIZE: usize = 32;

/// Bytes in front of the instances in a payload: the sheet's id.
const PAYLOAD_HEADER: usize = 8;

/// Frames a sheet's texture may go undrawn before it is dropped. A sheet that
/// comes back is uploaded again.
const IDLE_FRAMES: u64 = 300;

/// How a sheet is sampled when a sprite is not drawn at its own size.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SpriteFilter {
    /// Hard texel edges, for pixel art.
    #[default]
    Nearest,
    /// Smooth interpolation.
    Linear,
}

/// Why a [`SpriteSheet`] could not be made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpriteSheetError {
    /// The width or the height is zero.
    Empty,
    /// The pixels are not `width * height * 4` bytes.
    WrongLength { expected: usize, found: usize },
}

impl fmt::Display for SpriteSheetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a sprite sheet needs a width and a height"),
            Self::WrongLength { expected, found } => {
                write!(
                    f,
                    "a sprite sheet of this size needs {expected} bytes of RGBA, not {found}"
                )
            }
        }
    }
}

impl std::error::Error for SpriteSheetError {}

fn registry() -> &'static Mutex<HashMap<u64, Weak<SpriteSheet>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<u64, Weak<SpriteSheet>>>> = OnceLock::new();
    REGISTRY.get_or_init(Mutex::default)
}

/// An image that sprites are cut from.
///
/// Keep the `Arc` for as long as the sheet is drawn: a batch names its sheet
/// without holding it, and one whose sheet is gone draws nothing.
pub struct SpriteSheet {
    id: u64,
    width: u32,
    height: u32,
    filter: SpriteFilter,
    /// sRGB premultiplied by alpha, so that filtering cannot fringe.
    pixels: Vec<u8>,
}

impl SpriteSheet {
    /// Makes a sheet from decoded sRGB pixels with straight alpha, four bytes
    /// each, in rows from the top.
    ///
    /// # Errors
    ///
    /// Returns an error when the size is empty or does not match `rgba`.
    pub fn from_rgba(
        width: u32,
        height: u32,
        mut rgba: Vec<u8>,
        filter: SpriteFilter,
    ) -> Result<Arc<Self>, SpriteSheetError> {
        if width == 0 || height == 0 {
            return Err(SpriteSheetError::Empty);
        }
        let expected = width as usize * height as usize * 4;
        if rgba.len() != expected {
            return Err(SpriteSheetError::WrongLength {
                expected,
                found: rgba.len(),
            });
        }
        for texel in rgba.chunks_exact_mut(4) {
            let alpha = u32::from(texel[3]);
            for channel in &mut texel[..3] {
                *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let sheet = Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            filter,
            pixels: rgba,
        });
        registry()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(sheet.id, Arc::downgrade(&sheet));
        Ok(sheet)
    }

    /// Width in texels.
    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in texels.
    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    fn lookup(id: u64) -> Option<Arc<Self>> {
        registry()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .and_then(Weak::upgrade)
    }
}

impl Drop for SpriteSheet {
    fn drop(&mut self) {
        registry()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

impl fmt::Debug for SpriteSheet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpriteSheet")
            .field("id", &self.id)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("filter", &self.filter)
            .finish_non_exhaustive()
    }
}

/// One sprite: a rectangle of a sheet and where it goes.
///
/// A texel `p` of the source lands at
/// `position + rotate(rotation, scale * (p - origin))`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sprite {
    /// `[x, y, width, height]` in texels of the sheet.
    pub source: [f32; 4],
    /// Where the origin lands, in the recording element's logical pixels.
    pub position: [f32; 2],
    /// The point the sprite is placed, turned and scaled about, in texels from
    /// the source's top-left corner.
    pub origin: [f32; 2],
    /// Radians, clockwise on screen.
    pub rotation: f32,
    /// Logical pixels per texel. A negative value mirrors the sprite.
    pub scale: [f32; 2],
    /// Multiplies the sheet's color: sRGB with straight alpha.
    pub tint: [f32; 4],
    /// From `0.0`, drawn over what is behind it, to `1.0`, added to it.
    pub additive: f32,
}

impl Sprite {
    /// The `source` rectangle at the origin, unscaled and untinted.
    #[inline]
    pub const fn new(source: [f32; 4]) -> Self {
        Self {
            source,
            position: [0.0; 2],
            origin: [0.0; 2],
            rotation: 0.0,
            scale: [1.0; 2],
            tint: [1.0; 4],
            additive: 0.0,
        }
    }

    /// Sets where the origin lands.
    #[inline]
    pub const fn position(mut self, x: f32, y: f32) -> Self {
        self.position = [x, y];
        self
    }

    /// Sets the pivot, in texels from the source's top-left corner.
    #[inline]
    pub const fn origin(mut self, x: f32, y: f32) -> Self {
        self.origin = [x, y];
        self
    }

    /// Sets the rotation in radians, clockwise on screen.
    #[inline]
    pub const fn rotation(mut self, radians: f32) -> Self {
        self.rotation = radians;
        self
    }

    /// Sets the scale; negative values mirror.
    #[inline]
    pub const fn scale(mut self, x: f32, y: f32) -> Self {
        self.scale = [x, y];
        self
    }

    /// Sets the color the sheet is multiplied by.
    #[inline]
    pub const fn tint(mut self, rgba: [f32; 4]) -> Self {
        self.tint = rgba;
        self
    }

    /// Sets how far the sprite is added to what is behind it.
    #[inline]
    pub const fn additive(mut self, amount: f32) -> Self {
        self.additive = amount;
        self
    }

    fn instance(&self) -> SpriteInstance {
        let (sin, cos) = if self.rotation == 0.0 {
            (0.0, 1.0)
        } else {
            self.rotation.sin_cos()
        };
        let [sx, sy] = self.scale;
        let (x_axis, y_axis) = ([cos * sx, sin * sx], [-sin * sy, cos * sy]);
        let [ox, oy] = self.origin;
        let [_, _, width, height] = self.source;
        SpriteInstance {
            corner: [
                self.position[0] - x_axis[0] * ox - y_axis[0] * oy,
                self.position[1] - x_axis[1] * ox - y_axis[1] * oy,
            ],
            edge_x: [x_axis[0] * width, x_axis[1] * width],
            edge_y: [y_axis[0] * height, y_axis[1] * height],
            source: self.source,
            tint: self.tint,
            look: [self.additive.clamp(0.0, 1.0), 0.0],
        }
    }
}

/// One sprite as the shader's instance input reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct SpriteInstance {
    corner: [f32; 2],
    edge_x: [f32; 2],
    edge_y: [f32; 2],
    source: [f32; 4],
    tint: [f32; 4],
    look: [f32; 2],
}

const INSTANCE_SIZE: usize = size_of::<SpriteInstance>();

const fn attribute(format: VertexFormat, offset: usize, shader_location: u32) -> VertexAttribute {
    VertexAttribute {
        format,
        offset: offset as u64,
        shader_location,
    }
}

const INSTANCE_ATTRIBUTES: [VertexAttribute; 6] = [
    attribute(VertexFormat::Float32x2, offset_of!(SpriteInstance, corner), 0),
    attribute(VertexFormat::Float32x2, offset_of!(SpriteInstance, edge_x), 1),
    attribute(VertexFormat::Float32x2, offset_of!(SpriteInstance, edge_y), 2),
    attribute(VertexFormat::Float32x4, offset_of!(SpriteInstance, source), 3),
    attribute(VertexFormat::Float32x4, offset_of!(SpriteInstance, tint), 4),
    attribute(VertexFormat::Float32x2, offset_of!(SpriteInstance, look), 5),
];

/// Sprites of one sheet, drawn together in the order they were pushed.
///
/// A batch is one draw call. Reuse it across frames with
/// [`clear`](Self::clear) to keep its allocation.
///
/// # Examples
///
/// ```
/// use aimer_effect_pipeline::{Sprite, SpriteBatch, SpriteFilter, SpriteSheet};
///
/// let sheet = SpriteSheet::from_rgba(2, 1, vec![255; 8], SpriteFilter::Nearest)?;
/// let mut batch = SpriteBatch::new(&sheet);
/// batch.push(&Sprite::new([0.0, 0.0, 1.0, 1.0]).position(40.0, 20.0).scale(8.0, 8.0));
/// assert_eq!(batch.len(), 1);
/// # Ok::<(), aimer_effect_pipeline::SpriteSheetError>(())
/// ```
#[derive(Clone, Debug)]
pub struct SpriteBatch {
    /// The sheet's id, then the instances.
    bytes: Vec<u8>,
    sheet: Arc<SpriteSheet>,
}

impl SpriteBatch {
    /// An empty batch that draws from `sheet`.
    pub fn new(sheet: &Arc<SpriteSheet>) -> Self {
        Self {
            bytes: sheet.id.to_le_bytes().to_vec(),
            sheet: Arc::clone(sheet),
        }
    }

    /// The sheet the sprites are cut from.
    #[inline]
    pub fn sheet(&self) -> &Arc<SpriteSheet> {
        &self.sheet
    }

    /// Adds a sprite on top of the ones before it.
    #[inline]
    pub fn push(&mut self, sprite: &Sprite) {
        self.bytes.extend_from_slice(bytemuck::bytes_of(&sprite.instance()));
    }

    /// How many sprites the batch holds.
    #[inline]
    pub fn len(&self) -> usize {
        (self.bytes.len() - PAYLOAD_HEADER) / INSTANCE_SIZE
    }

    /// Whether the batch holds no sprite.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.bytes.len() == PAYLOAD_HEADER
    }

    /// Removes every sprite and keeps the allocation.
    #[inline]
    pub fn clear(&mut self) {
        self.bytes.truncate(PAYLOAD_HEADER);
    }

    /// The payload for `draw_custom` addressed to [`SPRITE_PIPELINE_NAME`].
    #[inline]
    pub fn encode(&self) -> Arc<[u8]> {
        Arc::from(self.bytes.as_slice())
    }
}

/// Splits a payload into its sheet's id and its instances; `None` for anything
/// [`SpriteBatch::encode`] cannot have made, or a batch of nothing.
fn decode(payload: &[u8]) -> Option<(u64, &[u8])> {
    let (id, instances) = payload.split_first_chunk::<PAYLOAD_HEADER>()?;
    let whole = !instances.is_empty() && instances.len().is_multiple_of(INSTANCE_SIZE);
    whole.then(|| (u64::from_le_bytes(*id), instances))
}

/// The shader, checked and ready to translate.
fn program() -> Result<Program, String> {
    aimer_transpiler::load_program(SOURCE, "sprite", &StdLib).map_err(|error| error.to_string())
}

/// One batch, placed when the renderer reached it.
struct Request {
    sheet: Arc<SpriteSheet>,
    /// Where its instances start in the frame's instance bytes.
    offset: usize,
    count: u32,
    clip_rect: [f32; 4],
    clip_radii: [f32; 4],
    opacity: f32,
    /// `axes`, `placement`.
    params: [f32; PARAMS_SIZE / 4],
}

enum State<B: GpuBackend> {
    Unbuilt,
    Ready(Gpu<B>),
    /// Building failed (reported once); every command is dropped.
    Failed,
}

struct Gpu<B: GpuBackend> {
    format: B::TextureFormat,
    pipeline: B::RenderPipeline,
    uniform_group_layout: B::BindGroupLayout,
    uniform_group: B::BindGroup,
    uniform_buffer: B::Buffer,
    uniform_capacity: usize,
    instance_buffer: B::Buffer,
    /// In bytes.
    instance_capacity: usize,
    sheet_layout: B::BindGroupLayout,
    nearest: B::Sampler,
    linear: B::Sampler,
}

/// A sheet on the GPU.
struct Uploaded<B: GpuBackend> {
    /// Held so the view the group reads stays valid.
    _texture: B::Texture,
    _view: B::TextureView,
    group: B::BindGroup,
    last_used: u64,
}

/// Draws sprite batches for a renderer.
///
/// Nothing is compiled until the first batch is drawn.
pub struct SpritePipeline<B: GpuBackend> {
    antialiasing: AntiAlias,
    state: State<B>,
    requests: Vec<Request>,
    /// The instances of every request this frame, back to back.
    instances: Vec<u8>,
    sheets: HashMap<u64, Uploaded<B>>,
    /// Sheets already reported as too large for the GPU.
    oversized: HashSet<u64>,
    uniforms: Vec<u8>,
    stride: u64,
    frame: u64,
}

impl<B: GpuBackend> SpritePipeline<B> {
    /// Creates the pipeline. No GPU resource exists until it draws.
    pub fn new(antialiasing: AntiAlias) -> Self {
        Self {
            antialiasing,
            state: State::Unbuilt,
            requests: Vec::new(),
            instances: Vec::new(),
            sheets: HashMap::new(),
            oversized: HashSet::new(),
            uniforms: Vec::new(),
            stride: 0,
            frame: 0,
        }
    }

    fn build(&self, ctx: &RenderContextGeneric<'_, B>) -> Result<Gpu<B>, String> {
        let backend = ctx.backend;
        let language = backend
            .runtime_shader_language()
            .ok_or("this backend does not take shaders supplied at run time")?;
        let source = module_source(&program()?, language)?;
        let module = backend
            .try_create_shader_module(&source, "sprite")
            .map_err(|error| error.to_string())?;

        let uniform_group_layout = backend.create_bind_group_layout(&[BindGroupLayoutEntry {
            binding: 0,
            visibility: vec![ShaderStage::Vertex, ShaderStage::Fragment],
            ty: BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            count: None,
        }]);
        let sheet_layout = backend.create_bind_group_layout(&[
            BindGroupLayoutEntry {
                binding: 0,
                visibility: vec![ShaderStage::Fragment],
                ty: BindingType::Texture {
                    multisampled: false,
                    view_dimension: TextureViewDimension::D2,
                    sample_type: TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            BindGroupLayoutEntry {
                binding: 1,
                visibility: vec![ShaderStage::Fragment],
                ty: BindingType::Sampler(SamplerBindingType::Filtering),
                count: None,
            },
        ]);
        let pipeline_layout = backend.create_pipeline_layout(&[&uniform_group_layout, &sheet_layout]);
        let pipeline = backend
            .try_create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("sprite".to_owned()),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &module,
                    entry_point: "vs_main",
                    buffers: &[Some(VertexBufferLayout {
                        array_stride: INSTANCE_SIZE as u64,
                        step_mode: VertexStepMode::Instance,
                        attributes: &INSTANCE_ATTRIBUTES,
                    })],
                },
                fragment: Some(FragmentState {
                    module: &module,
                    entry_point: "fs_main",
                    targets: &[Some(ColorTargetState {
                        format: ctx.format,
                        blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: ColorWriteMask::ALL,
                    })],
                }),
                primitive: PrimitiveState::default(),
                depth_stencil: None,
                multisample: multisample_state(self.antialiasing),
            })
            .map_err(|error| error.to_string())?;

        let sampler = |filter: FilterMode| {
            backend.create_sampler(&SamplerDescriptor {
                label: Some("sprite sampler".to_owned()),
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                address_mode_w: AddressMode::ClampToEdge,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter: FilterMode::Nearest,
                lod_min_clamp: 0.0,
                lod_max_clamp: f32::MAX,
                compare: None,
                max_anisotropy: 1,
            })
        };
        let stride = uniform_stride(PARAMS_SIZE, backend.limits().min_uniform_buffer_offset_alignment);
        let uniform_capacity = 16;
        let uniform_buffer = uniform_buffer(backend, stride, uniform_capacity);
        let uniform_group = uniform_group(backend, &uniform_group_layout, &uniform_buffer, stride);
        let instance_capacity = 256 * INSTANCE_SIZE;
        Ok(Gpu {
            format: ctx.format,
            pipeline,
            uniform_group_layout,
            uniform_group,
            uniform_buffer,
            uniform_capacity,
            instance_buffer: instance_buffer(backend, instance_capacity),
            instance_capacity,
            sheet_layout,
            nearest: sampler(FilterMode::Nearest),
            linear: sampler(FilterMode::Linear),
        })
    }
}

fn uniform_group<B: GpuBackend>(
    backend: &B,
    layout: &B::BindGroupLayout,
    buffer: &B::Buffer,
    stride: u64,
) -> B::BindGroup {
    backend.create_bind_group(
        layout,
        &[BindGroupEntry {
            binding: 0,
            resource: BindingResource::BufferRange(buffer, 0, stride),
        }],
    )
}

fn instance_buffer<B: GpuBackend>(backend: &B, bytes: usize) -> B::Buffer {
    backend.create_buffer(&BufferDescriptor {
        label: Some("sprite instance buffer".to_owned()),
        size: bytes as u64,
        usage: vec![BufferUsage::Vertex, BufferUsage::CopyDst],
    })
}

fn upload_sheet<B: GpuBackend>(backend: &B, gpu: &Gpu<B>, sheet: &SpriteSheet, frame: u64) -> Uploaded<B> {
    let texture = backend.create_texture(&TextureDescriptor {
        label: Some("sprite sheet".to_owned()),
        size: (sheet.width, sheet.height, 1),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: B::rgba8_unorm_format(),
        usage: vec![TextureUsage::TextureBinding, TextureUsage::CopyDst],
    });
    backend.write_texture(&WriteTextureDescriptor {
        texture: &texture,
        mip_level: 0,
        origin: Origin3d::ZERO,
        aspect: TextureAspect::All,
        data: &sheet.pixels,
        buffer_layout: TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(sheet.width * 4),
            rows_per_image: Some(sheet.height),
        },
        extent: Extent3d {
            width: sheet.width,
            height: sheet.height,
            depth_or_array_layers: 1,
        },
    });
    let view = backend.create_texture_view(&texture, "sprite sheet view");
    let group = backend.create_bind_group(
        &gpu.sheet_layout,
        &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(match sheet.filter {
                    SpriteFilter::Nearest => &gpu.nearest,
                    SpriteFilter::Linear => &gpu.linear,
                }),
            },
        ],
    );
    Uploaded {
        _texture: texture,
        _view: view,
        group,
        last_used: frame,
    }
}

impl<B: GpuBackend> CustomPipelineGeneric<B> for SpritePipeline<B> {
    fn name(&self) -> &str {
        SPRITE_PIPELINE_NAME
    }

    fn begin_frame(&mut self) {
        self.requests.clear();
        self.instances.clear();
    }

    fn prepare_command_in(&mut self, data: &(dyn Any + Send), context: &CommandContext) -> Option<usize> {
        if matches!(self.state, State::Failed) || self.requests.len() >= MAX_BATCHES_PER_FRAME {
            return None;
        }
        let (id, instances) = decode(
            data.downcast_ref::<Arc<[u8]>>()
                .map(|bytes| &bytes[..])
                .or_else(|| data.downcast_ref::<Vec<u8>>().map(Vec::as_slice))?,
        )?;
        // A sheet nobody holds any more has no pixels to draw.
        let sheet = SpriteSheet::lookup(id)?;
        let (clip_rect, clip_radii) = context.clip.unwrap_or(([0.0, 0.0, -1.0, 0.0], [0.0; 4]));
        let m = &context.transform;
        self.requests.push(Request {
            offset: self.instances.len(),
            count: (instances.len() / INSTANCE_SIZE) as u32,
            clip_rect,
            clip_radii,
            opacity: context.alpha,
            params: [
                m[0],
                m[1],
                m[3],
                m[4],
                m[6],
                m[7],
                sheet.width as f32,
                sheet.height as f32,
            ],
            sheet,
        });
        self.instances.extend_from_slice(instances);
        Some(self.requests.len() - 1)
    }

    fn prepare_command(&mut self, _data: &(dyn Any + Send)) -> Option<usize> {
        // A batch is meaningless without its placement.
        None
    }

    fn prepare(&mut self, ctx: &RenderContextGeneric<'_, B>) {
        if self.requests.is_empty() {
            return;
        }
        self.frame += 1;
        let backend = ctx.backend;
        let rebuild = match &self.state {
            State::Failed => return,
            State::Unbuilt => true,
            State::Ready(gpu) => gpu.format != ctx.format,
        };
        if rebuild {
            match self.build(ctx) {
                Ok(gpu) => {
                    self.stride = uniform_stride(PARAMS_SIZE, backend.limits().min_uniform_buffer_offset_alignment);
                    // The old groups were laid out for the old pipeline.
                    self.sheets.clear();
                    self.state = State::Ready(gpu);
                }
                Err(message) => {
                    aimer_utils::error!("aimer sprites: {message}; sprites will not draw");
                    self.state = State::Failed;
                    return;
                }
            }
        }
        let State::Ready(gpu) = &mut self.state else { return };
        let (frame, stride) = (self.frame, self.stride);

        if self.requests.len() > gpu.uniform_capacity {
            gpu.uniform_capacity = self.requests.len().next_power_of_two();
            gpu.uniform_buffer = uniform_buffer(backend, stride, gpu.uniform_capacity);
            gpu.uniform_group = uniform_group(backend, &gpu.uniform_group_layout, &gpu.uniform_buffer, stride);
        }
        if self.instances.len() > gpu.instance_capacity {
            gpu.instance_capacity = self.instances.len().next_power_of_two();
            gpu.instance_buffer = instance_buffer(backend, gpu.instance_capacity);
        }

        let max_side = backend.limits().max_texture_dimension_2d;
        for request in &self.requests {
            let sheet = &request.sheet;
            if sheet.width > max_side || sheet.height > max_side {
                if self.oversized.insert(sheet.id) {
                    aimer_utils::error!(
                        "aimer sprites: {sheet:?} is larger than this GPU's {max_side} texels; it will not draw"
                    );
                }
                continue;
            }
            self.sheets
                .entry(sheet.id)
                .or_insert_with(|| upload_sheet(backend, gpu, sheet, frame))
                .last_used = frame;
        }

        let stride = stride as usize;
        self.uniforms.clear();
        self.uniforms.resize(stride * self.requests.len(), 0);
        for (slot, request) in self.uniforms.chunks_exact_mut(stride).zip(&self.requests) {
            Header {
                target_size: [ctx.width as f32, ctx.height as f32],
                surface_is_srgb: if ctx.is_srgb { 1.0 } else { 0.0 },
                opacity: request.opacity,
                // A batch has no rectangle of its own.
                rect: [0.0; 4],
                clip_rect: request.clip_rect,
                clip_radii: request.clip_radii,
            }
            .write_to(slot);
            slot[HEADER_SIZE..HEADER_SIZE + PARAMS_SIZE].copy_from_slice(bytemuck::bytes_of(&request.params));
        }
        backend.write_buffer(&gpu.uniform_buffer, 0, &self.uniforms);
        backend.write_buffer(&gpu.instance_buffer, 0, &self.instances);

        if frame.is_multiple_of(60) {
            self.sheets.retain(|_, sheet| frame - sheet.last_used < IDLE_FRAMES);
        }
    }

    fn render<'pass>(&'pass self, _pass: &mut B::RenderPass<'pass>) {}

    fn render_command<'pass>(&'pass self, command_index: Option<usize>, pass: &mut B::RenderPass<'pass>) {
        let State::Ready(gpu) = &self.state else { return };
        let Some((index, request)) = command_index.and_then(|index| Some((index, self.requests.get(index)?))) else {
            return;
        };
        let Some(sheet) = self.sheets.get(&request.sheet.id) else {
            return;
        };
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(0, &gpu.uniform_group, &[(index as u64 * self.stride) as u32]);
        pass.set_bind_group(1, &sheet.group, &[]);
        pass.set_vertex_buffer(0, &gpu.instance_buffer, request.offset as u64);
        pass.draw(0..6, 0..request.count);
    }

    fn has_work(&self) -> bool {
        !self.requests.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use aimer_cupid_gpu::glsl_package;

    use super::*;

    fn sheet() -> Arc<SpriteSheet> {
        SpriteSheet::from_rgba(2, 1, vec![200, 100, 50, 255, 200, 100, 50, 0], SpriteFilter::Nearest).unwrap()
    }

    fn close(found: [f32; 2], expected: [f32; 2]) {
        assert!(
            (found[0] - expected[0]).abs() < 1e-4 && (found[1] - expected[1]).abs() < 1e-4,
            "{found:?} is not {expected:?}"
        );
    }

    #[test]
    fn a_sheet_premultiplies_and_refuses_a_size_that_does_not_match() {
        assert_eq!(sheet().pixels, [200, 100, 50, 255, 0, 0, 0, 0]);
        assert_eq!(
            SpriteSheet::from_rgba(0, 1, vec![], SpriteFilter::Nearest).unwrap_err(),
            SpriteSheetError::Empty
        );
        assert_eq!(
            SpriteSheet::from_rgba(2, 1, vec![0; 7], SpriteFilter::Nearest).unwrap_err(),
            SpriteSheetError::WrongLength { expected: 8, found: 7 }
        );
    }

    #[test]
    fn a_sheet_is_found_only_while_it_is_held() {
        let sheet = sheet();
        let id = sheet.id;
        assert!(SpriteSheet::lookup(id).is_some());
        drop(sheet);
        assert!(SpriteSheet::lookup(id).is_none());
    }

    #[test]
    fn a_sprite_turns_clockwise_about_its_origin() {
        let instance = Sprite::new([0.0, 0.0, 10.0, 4.0])
            .position(100.0, 50.0)
            .origin(0.0, 2.0)
            .rotation(std::f32::consts::FRAC_PI_2)
            .scale(2.0, 2.0)
            .instance();
        close(instance.corner, [104.0, 50.0]);
        close(instance.edge_x, [0.0, 20.0]);
        close(instance.edge_y, [-8.0, 0.0]);
    }

    #[test]
    fn a_batch_survives_the_payload_and_a_broken_one_is_refused() {
        let sheet = sheet();
        let mut batch = SpriteBatch::new(&sheet);
        assert!(batch.is_empty() && decode(&batch.encode()).is_none(), "nothing to draw");
        batch.push(&Sprite::new([0.0, 0.0, 1.0, 1.0]));
        batch.push(&Sprite::new([1.0, 0.0, 1.0, 1.0]));
        assert_eq!(batch.len(), 2);
        let payload = batch.encode();
        let (id, instances) = decode(&payload).unwrap();
        assert_eq!((id, instances.len()), (sheet.id, 2 * INSTANCE_SIZE));
        assert!(decode(&payload[..payload.len() - 1]).is_none());
        assert!(decode(&payload[..4]).is_none());
        batch.clear();
        assert!(batch.is_empty());
    }

    #[test]
    fn the_shader_agrees_with_the_layouts_written_here() {
        assert_eq!(INSTANCE_SIZE, 64);
        let program = program().expect("the shader is valid");
        let size = aimer_transpiler::layout::uniform_size(&program.globals, "Frame").expect("a sized uniform");
        assert_eq!(size as usize, HEADER_SIZE + PARAMS_SIZE);
    }

    #[test]
    fn the_shader_translates_for_every_language() {
        for language in [
            ShaderLanguage::Wgsl,
            ShaderLanguage::Msl,
            ShaderLanguage::Hlsl,
            ShaderLanguage::Glsl,
            ShaderLanguage::GlslEs,
        ] {
            let source = module_source(&program().unwrap(), language).expect("translates");
            let text = String::from_utf8(source).expect("text");
            if matches!(language, ShaderLanguage::Glsl | ShaderLanguage::GlslEs) {
                glsl_package::parse(&text).expect("a GLSL package");
            } else {
                assert!(text.contains("vs_main") && text.contains("fs_main"), "{language:?}");
            }
        }
    }
}
