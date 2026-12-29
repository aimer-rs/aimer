//! Draws a shape, or a blend of two shapes, from baked signed distance fields.
//!
//! This is a built-in pipeline written like an effect: one `.aimer` shader,
//! translated for whichever backend renders it. It differs from an effect in what
//! it binds: the distance field of each of the two shapes, as one-channel
//! textures it uploads once per shape and keeps while the shape is drawn.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use aimer_cupid_gpu::*;
use aimer_pipeline_core::{AntiAlias, CommandContext, CustomPipelineGeneric, RenderContextGeneric, multisample_state};
use aimer_shape::{SDF_SPREAD, ShapePathId, ShapeSdf};
use aimer_transpiler::resolve::Program;

use crate::header::{HEADER_SIZE, Header};
use crate::pipeline::{uniform_buffer, uniform_stride};
use crate::source::module_source;
use crate::stdlib::StdLib;

/// The name a draw command addresses the SDF pipeline by.
pub const SDF_PIPELINE_NAME: &str = "aimer.sdf";

const SOURCE: &str = include_str!("../shaders-src/sdf_morph.aimer");

/// More shape draws than this in one frame are dropped.
const MAX_REQUESTS_PER_FRAME: usize = 1024;

/// Bytes of one encoded [`SdfDraw`].
pub const SDF_PAYLOAD_SIZE: usize = 96;

/// Bytes of the shader's own fields after the frame header: five `vec4`s.
const PARAMS_SIZE: usize = 80;

/// Frames a shape's texture, or a pair's bind group, may go unused before it is
/// dropped. A shape that comes back is uploaded again.
const IDLE_FRAMES: u64 = 300;

/// What one draw of a morphing shape says, before the renderer places it.
///
/// Colours are sRGB with straight alpha. `outline` and `glow` are [`SdfLook`]
/// values, and `softness` too, in units of the shape's side.
///
/// [`SdfLook`]: https://docs.rs/aimer_animation
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfDraw {
    /// The unit square's box, `[x, y, width, height]` in the recording element's
    /// local space. The quad that is drawn reaches [`SDF_SPREAD`] past it.
    pub shape_box: [f32; 4],
    /// The outline being left, by the id of its path.
    pub from: ShapePathId,
    /// The outline being approached.
    pub to: ShapePathId,
    /// Where between them, not clamped.
    pub mix: f32,
    /// How far the edge fades, in sides.
    pub softness: f32,
    /// The width of the outline ring, in sides.
    pub outline: f32,
    /// How far the halo reaches, in sides.
    pub glow: f32,
    /// The fill colour.
    pub fill: [f32; 4],
    /// The outline ring's colour.
    pub outline_color: [f32; 4],
    /// The halo's colour.
    pub glow_color: [f32; 4],
}

impl SdfDraw {
    /// The payload for `draw_custom` addressed to [`SDF_PIPELINE_NAME`].
    pub fn encode(&self) -> Arc<[u8]> {
        fn push(bytes: &mut Vec<u8>, values: &[f32]) {
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        let mut bytes = Vec::with_capacity(SDF_PAYLOAD_SIZE);
        push(&mut bytes, &self.shape_box);
        // The two ids sit between the box and the look, eight bytes each.
        bytes.extend_from_slice(&self.from.0.to_le_bytes());
        bytes.extend_from_slice(&self.to.0.to_le_bytes());
        push(&mut bytes, &[self.mix, self.softness, self.outline, self.glow]);
        push(&mut bytes, &self.fill);
        push(&mut bytes, &self.outline_color);
        push(&mut bytes, &self.glow_color);
        debug_assert_eq!(bytes.len(), SDF_PAYLOAD_SIZE);
        bytes.into()
    }

    /// Reads a payload back; `None` for anything [`encode`](Self::encode) cannot
    /// have made, or one holding a value that is not finite.
    pub fn decode(payload: &[u8]) -> Option<Self> {
        if payload.len() != SDF_PAYLOAD_SIZE {
            return None;
        }
        let float =
            |index: usize| f32::from_le_bytes(payload[index * 4..index * 4 + 4].try_into().expect("four bytes"));
        let id = |offset: usize| {
            ShapePathId(u64::from_le_bytes(
                payload[offset..offset + 8].try_into().expect("eight bytes"),
            ))
        };
        let quad = |first: usize| [float(first), float(first + 1), float(first + 2), float(first + 3)];
        let draw = Self {
            shape_box: quad(0),
            from: id(16),
            to: id(24),
            mix: float(8),
            softness: float(9),
            outline: float(10),
            glow: float(11),
            fill: quad(12),
            outline_color: quad(16),
            glow_color: quad(20),
        };
        let finite = [draw.mix, draw.softness, draw.outline, draw.glow]
            .into_iter()
            .chain(draw.shape_box)
            .chain(draw.fill)
            .chain(draw.outline_color)
            .chain(draw.glow_color)
            .all(f32::is_finite);
        finite.then_some(draw)
    }
}

/// The quad that covers a shape's whole field: its box and the margin the field
/// keeps past it, `[x, y, width, height]` in target pixels.
pub(crate) fn field_quad(shape_box: [f32; 4]) -> [f32; 4] {
    let (mx, my) = (shape_box[2] * SDF_SPREAD, shape_box[3] * SDF_SPREAD);
    [
        shape_box[0] - mx,
        shape_box[1] - my,
        shape_box[2] + 2.0 * mx,
        shape_box[3] + 2.0 * my,
    ]
}

/// The shader, checked and ready to translate.
fn program() -> Result<Program, String> {
    aimer_transpiler::load_program(SOURCE, "sdf_morph", &StdLib).map_err(|error| error.to_string())
}

/// One draw, resolved to target pixels when the renderer reached it.
struct Request {
    quad: [f32; 4],
    clip_rect: [f32; 4],
    clip_radii: [f32; 4],
    opacity: f32,
    /// `shape_box`, `look`, `fill`, `outline_color`, `glow_color`.
    params: [f32; PARAMS_SIZE / 4],
    from: Arc<ShapeSdf>,
    to: Arc<ShapeSdf>,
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
    field_layout: B::BindGroupLayout,
    sampler: B::Sampler,
}

/// A shape's field on the GPU.
struct Field<B: GpuBackend> {
    /// Held so the view stays valid.
    _texture: B::Texture,
    view: B::TextureView,
    last_used: u64,
}

/// The bind group that reads two fields.
struct Pair<B: GpuBackend> {
    group: B::BindGroup,
    last_used: u64,
}

/// Draws morphing shapes for a renderer.
///
/// Nothing is compiled until the first shape is drawn.
pub struct SdfPipeline<B: GpuBackend> {
    antialiasing: AntiAlias,
    state: State<B>,
    requests: Vec<Request>,
    fields: HashMap<ShapePathId, Field<B>>,
    pairs: HashMap<(ShapePathId, ShapePathId), Pair<B>>,
    upload: Vec<u8>,
    stride: u64,
    frame: u64,
}

impl<B: GpuBackend> SdfPipeline<B> {
    /// Creates the pipeline. No GPU resource exists until it draws.
    pub fn new(antialiasing: AntiAlias) -> Self {
        Self {
            antialiasing,
            state: State::Unbuilt,
            requests: Vec::new(),
            fields: HashMap::new(),
            pairs: HashMap::new(),
            upload: Vec::new(),
            stride: 0,
            frame: 0,
        }
    }

    fn fail(&mut self, message: &str) {
        aimer_utils::error!("aimer sdf shapes: {message}; shapes will not draw");
        self.state = State::Failed;
    }

    fn build(&self, ctx: &RenderContextGeneric<'_, B>) -> Result<Gpu<B>, String> {
        let backend = ctx.backend;
        let language = backend
            .runtime_shader_language()
            .ok_or("this backend does not take shaders supplied at run time")?;
        let source = module_source(&program()?, language)?;
        let module = backend
            .try_create_shader_module(&source, "sdf morph")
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
        let field_entry = |binding| BindGroupLayoutEntry {
            binding,
            visibility: vec![ShaderStage::Fragment],
            ty: BindingType::Texture {
                multisampled: false,
                view_dimension: TextureViewDimension::D2,
                sample_type: TextureSampleType::Float { filterable: true },
            },
            count: None,
        };
        let field_layout = backend.create_bind_group_layout(&[
            field_entry(0),
            field_entry(1),
            BindGroupLayoutEntry {
                binding: 2,
                visibility: vec![ShaderStage::Fragment],
                ty: BindingType::Sampler(SamplerBindingType::Filtering),
                count: None,
            },
        ]);
        let pipeline_layout = backend.create_pipeline_layout(&[&uniform_group_layout, &field_layout]);
        let pipeline = backend
            .try_create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("sdf morph".to_owned()),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &module,
                    entry_point: "vs_main",
                    buffers: &[],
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

        let sampler = backend.create_sampler(&SamplerDescriptor {
            label: Some("sdf field sampler".to_owned()),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: FilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: f32::MAX,
            compare: None,
            max_anisotropy: 1,
        });
        let stride = uniform_stride(PARAMS_SIZE, backend.limits().min_uniform_buffer_offset_alignment);
        let uniform_capacity = 16;
        let uniform_buffer = uniform_buffer(backend, stride, uniform_capacity);
        let uniform_group = uniform_group(backend, &uniform_group_layout, &uniform_buffer, stride);
        Ok(Gpu {
            format: ctx.format,
            pipeline,
            uniform_group_layout,
            uniform_group,
            uniform_buffer,
            uniform_capacity,
            field_layout,
            sampler,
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

/// Uploads a shape's field as a one-channel texture.
fn upload_field<B: GpuBackend>(backend: &B, sdf: &ShapeSdf, frame: u64) -> Field<B> {
    let side = sdf.resolution();
    let texture = backend.create_texture(&TextureDescriptor {
        label: Some("sdf field".to_owned()),
        size: (side, side, 1),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: B::r8_unorm_format(),
        usage: vec![TextureUsage::TextureBinding, TextureUsage::CopyDst],
    });
    backend.write_texture(&WriteTextureDescriptor {
        texture: &texture,
        mip_level: 0,
        origin: Origin3d::ZERO,
        aspect: TextureAspect::All,
        data: sdf.texels(),
        buffer_layout: TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side),
            rows_per_image: Some(side),
        },
        extent: Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
    });
    let view = backend.create_texture_view(&texture, "sdf field view");
    Field {
        _texture: texture,
        view,
        last_used: frame,
    }
}

impl<B: GpuBackend> CustomPipelineGeneric<B> for SdfPipeline<B> {
    fn name(&self) -> &str {
        SDF_PIPELINE_NAME
    }

    fn begin_frame(&mut self) {
        self.requests.clear();
    }

    fn prepare_command_in(&mut self, data: &(dyn Any + Send), context: &CommandContext) -> Option<usize> {
        if matches!(self.state, State::Failed) || self.requests.len() >= MAX_REQUESTS_PER_FRAME {
            return None;
        }
        let draw = SdfDraw::decode(
            data.downcast_ref::<Arc<[u8]>>()
                .map(|bytes| &bytes[..])
                .or_else(|| data.downcast_ref::<Vec<u8>>().map(Vec::as_slice))?,
        )?;
        // A shape nobody holds any more has no field to draw.
        let from = ShapeSdf::lookup(draw.from)?;
        let to = ShapeSdf::lookup(draw.to)?;
        let shape_box = context.map_rect(draw.shape_box);
        if shape_box[2] <= 0.0 || shape_box[3] <= 0.0 {
            return None;
        }
        let (clip_rect, clip_radii) = context.clip.unwrap_or(([0.0, 0.0, -1.0, 0.0], [0.0; 4]));
        let mut params = [0.0; PARAMS_SIZE / 4];
        for (slot, value) in params.iter_mut().zip(
            shape_box
                .into_iter()
                .chain([draw.mix, draw.softness, draw.outline, draw.glow])
                .chain(draw.fill)
                .chain(draw.outline_color)
                .chain(draw.glow_color),
        ) {
            *slot = value;
        }
        self.requests.push(Request {
            quad: field_quad(shape_box),
            clip_rect,
            clip_radii,
            opacity: context.alpha,
            params,
            from,
            to,
        });
        Some(self.requests.len() - 1)
    }

    fn prepare_command(&mut self, _data: &(dyn Any + Send)) -> Option<usize> {
        // A shape is meaningless without its placement.
        None
    }

    fn prepare(&mut self, ctx: &RenderContextGeneric<'_, B>) {
        if self.requests.is_empty() {
            return;
        }
        self.frame += 1;
        let rebuild = match &self.state {
            State::Failed => return,
            State::Unbuilt => true,
            State::Ready(gpu) => gpu.format != ctx.format,
        };
        if rebuild {
            match self.build(ctx) {
                Ok(gpu) => {
                    self.stride = uniform_stride(PARAMS_SIZE, ctx.backend.limits().min_uniform_buffer_offset_alignment);
                    // The old groups were laid out for the old pipeline.
                    self.pairs.clear();
                    self.state = State::Ready(gpu);
                }
                Err(message) => return self.fail(&message),
            }
        }
        let State::Ready(gpu) = &mut self.state else { return };
        let backend = ctx.backend;
        let (frame, stride) = (self.frame, self.stride);

        if self.requests.len() > gpu.uniform_capacity {
            gpu.uniform_capacity = self.requests.len().next_power_of_two().min(MAX_REQUESTS_PER_FRAME);
            gpu.uniform_buffer = uniform_buffer(backend, stride, gpu.uniform_capacity);
            gpu.uniform_group = uniform_group(backend, &gpu.uniform_group_layout, &gpu.uniform_buffer, stride);
        }

        for request in &self.requests {
            for sdf in [&request.from, &request.to] {
                let field = self
                    .fields
                    .entry(sdf.path_id())
                    .or_insert_with(|| upload_field(backend, sdf, frame));
                field.last_used = frame;
            }
            let key = (request.from.path_id(), request.to.path_id());
            if let Some(pair) = self.pairs.get_mut(&key) {
                pair.last_used = frame;
                continue;
            }
            let (Some(from), Some(to)) = (self.fields.get(&key.0), self.fields.get(&key.1)) else {
                continue;
            };
            let group = backend.create_bind_group(
                &gpu.field_layout,
                &[
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::TextureView(&from.view),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::TextureView(&to.view),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::Sampler(&gpu.sampler),
                    },
                ],
            );
            self.pairs.insert(
                key,
                Pair {
                    group,
                    last_used: frame,
                },
            );
        }

        let stride = stride as usize;
        self.upload.clear();
        self.upload.resize(stride * self.requests.len(), 0);
        for (index, request) in self.requests.iter().enumerate() {
            let slot = &mut self.upload[index * stride..(index + 1) * stride];
            Header {
                target_size: [ctx.width as f32, ctx.height as f32],
                surface_is_srgb: if ctx.is_srgb { 1.0 } else { 0.0 },
                opacity: request.opacity,
                rect: request.quad,
                clip_rect: request.clip_rect,
                clip_radii: request.clip_radii,
            }
            .write_to(slot);
            for (chunk, value) in slot[HEADER_SIZE..HEADER_SIZE + PARAMS_SIZE]
                .chunks_exact_mut(4)
                .zip(request.params)
            {
                chunk.copy_from_slice(&value.to_le_bytes());
            }
        }
        backend.write_buffer(&gpu.uniform_buffer, 0, &self.upload);

        if frame % 60 == 0 {
            self.pairs.retain(|_, pair| frame - pair.last_used < IDLE_FRAMES);
            self.fields.retain(|_, field| frame - field.last_used < IDLE_FRAMES);
        }
    }

    fn render<'pass>(&'pass self, _pass: &mut B::RenderPass<'pass>) {}

    fn render_command<'pass>(&'pass self, command_index: Option<usize>, pass: &mut B::RenderPass<'pass>) {
        let State::Ready(gpu) = &self.state else { return };
        let Some(request) = command_index.and_then(|index| self.requests.get(index)) else {
            return;
        };
        let Some(pair) = self.pairs.get(&(request.from.path_id(), request.to.path_id())) else {
            return;
        };
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(
            0,
            &gpu.uniform_group,
            &[(command_index.unwrap_or(0) as u64 * self.stride) as u32],
        );
        pass.set_bind_group(1, &pair.group, &[]);
        pass.draw(0..6, 0..1);
    }

    fn has_work(&self) -> bool {
        !self.requests.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use aimer_cupid_gpu::glsl_package::{self, GlslResource};

    use super::*;

    fn draw() -> SdfDraw {
        SdfDraw {
            shape_box: [10.0, 20.0, 100.0, 80.0],
            from: ShapePathId(0x0123_4567_89ab_cdef),
            to: ShapePathId(0xfedc_ba98_7654_3210),
            mix: 1.25,
            softness: 0.01,
            outline: 0.02,
            glow: 0.05,
            fill: [0.1, 0.2, 0.3, 0.4],
            outline_color: [0.5, 0.6, 0.7, 0.8],
            glow_color: [0.9, 1.0, 0.0, 0.5],
        }
    }

    #[test]
    fn a_draw_survives_the_payload() {
        let payload = draw().encode();
        assert_eq!(payload.len(), SDF_PAYLOAD_SIZE);
        assert_eq!(SdfDraw::decode(&payload), Some(draw()));
    }

    #[test]
    fn a_payload_that_is_the_wrong_size_or_not_finite_is_refused() {
        let payload = draw().encode();
        assert_eq!(SdfDraw::decode(&payload[..SDF_PAYLOAD_SIZE - 4]), None);
        assert_eq!(SdfDraw::decode(&[]), None);
        let mut broken = draw();
        broken.mix = f32::NAN;
        assert_eq!(SdfDraw::decode(&broken.encode()), None);
        let mut broken = draw();
        broken.shape_box[2] = f32::INFINITY;
        assert_eq!(SdfDraw::decode(&broken.encode()), None);
    }

    #[test]
    fn the_quad_reaches_the_spread_past_the_box_on_every_side() {
        let quad = field_quad([100.0, 200.0, 80.0, 40.0]);
        assert_eq!(quad[0], 100.0 - 80.0 * SDF_SPREAD);
        assert_eq!(quad[1], 200.0 - 40.0 * SDF_SPREAD);
        assert_eq!(quad[2], 80.0 * (1.0 + 2.0 * SDF_SPREAD));
        assert_eq!(quad[3], 40.0 * (1.0 + 2.0 * SDF_SPREAD));
    }

    #[test]
    fn the_params_are_five_vec4s_after_the_header() {
        assert_eq!(PARAMS_SIZE, 5 * 16);
        let program = program().expect("the shader is valid");
        let size = aimer_transpiler::layout::uniform_size(&program.globals, "Frame").expect("a sized uniform");
        assert_eq!(size as usize, HEADER_SIZE + PARAMS_SIZE);
    }

    fn translated(language: ShaderLanguage) -> String {
        String::from_utf8(module_source(&program().expect("valid"), language).expect("translates")).expect("text")
    }

    #[test]
    fn the_shader_translates_for_every_language() {
        let wgsl = translated(ShaderLanguage::Wgsl);
        assert!(wgsl.contains("fn vs_main") && wgsl.contains("fn fs_main"));
        let msl = translated(ShaderLanguage::Msl);
        assert!(msl.contains("vertex VertexOutput vs_main") && msl.contains("fragment float4 fs_main"));
        let hlsl = translated(ShaderLanguage::Hlsl);
        assert!(hlsl.contains("vs_main") && hlsl.contains("fs_main"));
        for (language, version) in [
            (ShaderLanguage::Glsl, "#version 330 core"),
            (ShaderLanguage::GlslEs, "#version 300 es"),
        ] {
            let package = translated(language);
            let package = glsl_package::parse(&package).expect("a GLSL package");
            assert!(package.vertex.starts_with(version) && package.fragment.starts_with(version));
            assert!(
                package.resources.iter().any(|resource| matches!(
                    resource,
                    GlslResource::Sampler {
                        texture_group: 1,
                        texture_binding: 0,
                        sampler_group: 1,
                        sampler_binding: 2,
                        ..
                    }
                )),
                "{language:?}: {:?}",
                package.resources
            );
            assert!(
                package.resources.iter().any(|resource| matches!(
                    resource,
                    GlslResource::Sampler {
                        texture_group: 1,
                        texture_binding: 1,
                        sampler_group: 1,
                        sampler_binding: 2,
                        ..
                    }
                )),
                "{language:?}: {:?}",
                package.resources
            );
        }
    }
}
