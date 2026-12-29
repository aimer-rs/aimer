//! Browser tests of the shaders an application supplies at run time: the real
//! effect and sprite pipelines on a real WebGL2 context, and the pixels they
//! leave behind.

use std::sync::Arc;

use aimer_cupid_gpu::glsl_package;
use aimer_effect_pipeline::{
    EffectCommand, EffectPipeline, ParamWriter, SdfDraw, SdfPipeline, ShaderEffect, Sprite, SpriteBatch, SpriteFilter,
    SpritePipeline, SpriteSheet, register, registered,
};
use aimer_pipeline_core::{AntiAlias, CommandContext, CustomPipelineGeneric, RenderContextGeneric};
use aimer_shape::{ShapePreset, ShapeSdf};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext as Gl};

use crate::backend::*;
use crate::pipeline::framebuffer_for_view;
use crate::{WebGl2Backend, WebGl2Texture, WebGl2TextureFormat, WebGl2TextureView};

wasm_bindgen_test_configure!(run_in_browser);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;
const FORMAT: WebGl2TextureFormat = WebGl2TextureFormat::Rgba8Unorm;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

struct Solid([f32; 4]);

impl ShaderEffect for Solid {
    const NAME: &'static str = "webgl-solid";
    const SOURCE: &'static str = include_str!("../../../pipelines/effect/tests/shaders/solid.aimer");

    fn write_params(&self, params: &mut ParamWriter) {
        params.vec4(self.0);
    }
}

/// Samples the frame behind it; with no amplitude nothing is displaced.
struct Water;

impl ShaderEffect for Water {
    const NAME: &'static str = "webgl-water";
    const SOURCE: &'static str = include_str!("../../../pipelines/effect/tests/shaders/water.aimer");
    const SAMPLES_BACKDROP: bool = true;

    fn write_params(&self, params: &mut ParamWriter) {
        params.f32(0.0).f32(0.0).f32(0.0).pad(4);
    }
}

/// A canvas-backed backend. The browser these tests need has WebGL2, so its
/// absence is a failure and not a reason to pass.
fn backend() -> WebGl2Backend {
    let canvas: HtmlCanvasElement = web_sys::window()
        .expect("a window")
        .document()
        .expect("a document")
        .create_element("canvas")
        .expect("a canvas")
        .dyn_into()
        .expect("a canvas element");
    canvas.set_width(WIDTH);
    canvas.set_height(HEIGHT);
    WebGl2Backend::new(canvas).expect("this browser has WebGL2")
}

fn texture(backend: &WebGl2Backend, usage: Vec<TextureUsage>) -> (WebGl2Texture, WebGl2TextureView) {
    let texture = backend.create_texture(&TextureDescriptor {
        label: None,
        size: (WIDTH, HEIGHT, 1),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage,
    });
    let view = backend.create_texture_view(&texture, "test");
    (texture, view)
}

/// What the renderer draws a frame into.
fn target(backend: &WebGl2Backend) -> (WebGl2Texture, WebGl2TextureView) {
    texture(
        backend,
        vec![
            TextureUsage::RenderAttachment,
            TextureUsage::TextureBinding,
            TextureUsage::CopySrc,
            TextureUsage::CopyDst,
        ],
    )
}

/// The texel stored at row `row`, counted from the first row uploaded.
fn stored(backend: &WebGl2Backend, view: &WebGl2TextureView, x: u32, row: u32) -> [u8; 4] {
    let gl = &backend.shared.gl;
    let framebuffer = framebuffer_for_view(&backend.shared, view, Gl::COLOR_ATTACHMENT0)
        .expect("a framebuffer")
        .expect("a texture view");
    gl.bind_framebuffer(Gl::FRAMEBUFFER, Some(&framebuffer));
    let mut pixel = [0; 4];
    gl.read_pixels_with_opt_u8_array(x as i32, row as i32, 1, 1, Gl::RGBA, Gl::UNSIGNED_BYTE, Some(&mut pixel))
        .expect("read_pixels");
    gl.bind_framebuffer(Gl::FRAMEBUFFER, None);
    pixel
}

/// The pixel a viewer sees at (`x`, `y`) from the top left of a drawn target.
fn seen(backend: &WebGl2Backend, view: &WebGl2TextureView, x: u32, y: u32) -> [u8; 4] {
    stored(backend, view, x, HEIGHT - 1 - y)
}

fn near(actual: [u8; 4], expected: [u8; 4], what: &str) {
    let close = actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 4);
    assert!(close, "{what}: got {actual:?}, expected {expected:?}");
}

fn effect<E: ShaderEffect>() -> EffectPipeline<WebGl2Backend> {
    register::<E>().expect("the shader is accepted");
    let spec = registered()
        .into_iter()
        .find(|spec| spec.name() == E::NAME)
        .expect("registered");
    EffectPipeline::new(spec, AntiAlias::Analytic)
}

fn payload<E: ShaderEffect>(effect: &E, rect: [f32; 4]) -> Vec<u8> {
    EffectCommand::new(effect, rect).expect("the parameters fit").payload.to_vec()
}

/// Draws `commands` in one pass over `target`, as the renderer does: prepare,
/// take the backdrops, then draw.
fn draw(
    backend: &WebGl2Backend,
    pipeline: &mut dyn CustomPipelineGeneric<WebGl2Backend>,
    commands: &[Vec<u8>],
    (texture, view): (&WebGl2Texture, &WebGl2TextureView),
    load: LoadOp<[f64; 4]>,
) {
    pipeline.begin_frame();
    let indices: Vec<_> = commands
        .iter()
        .map(|command| pipeline.prepare_command_in(command, &CommandContext::IDENTITY))
        .collect();
    assert!(indices.iter().all(Option::is_some), "every command is taken");
    pipeline.prepare(&RenderContextGeneric {
        backend,
        width: WIDTH,
        height: HEIGHT,
        is_srgb: false,
        format: FORMAT,
        sample_count: 1,
        source_texture: Some(texture),
    });
    let mut encoder = backend.create_command_encoder("test");
    for index in &indices {
        if pipeline.needs_backdrop(*index) {
            pipeline.capture_backdrop_command(*index, backend, &mut encoder, texture, (0, 0), WIDTH, HEIGHT);
        }
    }
    {
        let mut pass = backend.begin_render_pass(
            &mut encoder,
            &RenderPassDescriptor {
                label: None,
                color_attachments: &[RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: Operations {
                        load,
                        store: StoreOp::Store,
                    },
                }],
                depth_stencil_attachment: None,
            },
        );
        for index in &indices {
            pipeline.render_command(*index, &mut pass);
        }
    }
    backend.submit(encoder);
    assert_eq!(backend.shared.gl.get_error(), Gl::NO_ERROR, "WebGL accepted every call");
}

/// Red in the upper half and blue in the lower half, drawn by an effect.
fn halves(backend: &WebGl2Backend) -> (WebGl2Texture, WebGl2TextureView) {
    let (texture, view) = target(backend);
    let half = HEIGHT as f32 / 2.0;
    draw(
        backend,
        &mut effect::<Solid>(),
        &[
            payload(&Solid([1.0, 0.0, 0.0, 1.0]), [0.0, 0.0, WIDTH as f32, half]),
            payload(&Solid([0.0, 0.0, 1.0, 1.0]), [0.0, half, WIDTH as f32, half]),
        ],
        (&texture, &view),
        LoadOp::Clear([0.0; 4]),
    );
    (texture, view)
}

#[wasm_bindgen_test]
fn an_effect_draws_each_command_in_its_own_place() {
    let backend = backend();
    let (texture, view) = target(&backend);
    draw(
        &backend,
        &mut effect::<Solid>(),
        &[
            payload(&Solid([1.0, 0.0, 0.0, 1.0]), [4.0, 4.0, 16.0, 8.0]),
            payload(&Solid([0.0, 0.0, 1.0, 1.0]), [40.0, 30.0, 16.0, 8.0]),
        ],
        (&texture, &view),
        LoadOp::Clear([0.0; 4]),
    );
    near(seen(&backend, &view, 10, 8), RED, "the first, near the top left");
    near(seen(&backend, &view, 48, 34), BLUE, "the second, with its own parameters");
    near(seen(&backend, &view, 10, 34), CLEAR, "nothing below the first");
}

#[wasm_bindgen_test]
fn an_effect_reads_the_frame_behind_it_the_right_way_up() {
    let backend = backend();
    let (texture, view) = halves(&backend);
    draw(
        &backend,
        &mut effect::<Water>(),
        &[payload(&Water, [8.0, 0.0, 32.0, HEIGHT as f32])],
        (&texture, &view),
        LoadOp::Load,
    );
    // The shader's tint, (0.05, 0.30, 0.55), over the backdrop at 35%.
    near(seen(&backend, &view, 20, 6), [170, 27, 49, 255], "red behind the upper half");
    near(seen(&backend, &view, 20, 42), [4, 27, 215, 255], "blue behind the lower half");
    near(seen(&backend, &view, 50, 6), RED, "beside the effect");
}

#[wasm_bindgen_test]
fn a_part_of_a_frame_is_copied_from_where_a_viewer_sees_it() {
    let backend = backend();
    let (source, _) = halves(&backend);
    let drawn = target(&backend);
    let plain = texture(&backend, vec![TextureUsage::TextureBinding, TextureUsage::CopyDst]);
    let info = |texture| TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: Origin3d { x: 0, y: 20, z: 0 },
        aspect: TextureAspect::All,
    };
    let mut encoder = backend.create_command_encoder("copy");
    // The seam at 24 lies inside the rows 20..36.
    let extent = Extent3d {
        width: WIDTH,
        height: 16,
        depth_or_array_layers: 1,
    };
    // A scissor left by a pass must not cut the copy.
    backend.shared.gl.enable(Gl::SCISSOR_TEST);
    backend.shared.gl.scissor(0, 0, 1, 1);
    backend.copy_texture_to_texture(&mut encoder, &info(&source), &info(&drawn.0), extent);
    backend.copy_texture_to_texture(&mut encoder, &info(&source), &info(&plain.0), extent);
    backend.submit(encoder);

    for (y, color) in [(21, RED), (23, RED), (24, BLUE), (34, BLUE)] {
        near(seen(&backend, &drawn.1, 30, y), color, "a frame copied to a frame");
        near(stored(&backend, &plain.1, 30, y), color, "a frame copied to an image");
    }
}

#[wasm_bindgen_test]
fn sprites_are_cut_from_their_sheet() {
    let backend = backend();
    let (texture, view) = target(&backend);
    // Two rows of 8 x 8 cells: red above blue.
    let pixels: Vec<u8> = [RED, BLUE].iter().flat_map(|color| color.repeat(8 * 8)).collect();
    let sheet: Arc<SpriteSheet> = SpriteSheet::from_rgba(8, 16, pixels, SpriteFilter::Nearest).expect("a sheet");
    let mut upper = SpriteBatch::new(&sheet);
    upper.push(&Sprite::new([0.0, 0.0, 8.0, 8.0]).position(4.0, 4.0));
    upper.push(&Sprite::new([0.0, 8.0, 8.0, 8.0]).position(20.0, 4.0));
    let mut lower = SpriteBatch::new(&sheet);
    lower.push(&Sprite::new([0.0, 0.0, 8.0, 16.0]).position(40.0, 24.0));

    draw(
        &backend,
        &mut SpritePipeline::new(AntiAlias::Analytic),
        &[upper.encode().to_vec(), lower.encode().to_vec()],
        (&texture, &view),
        LoadOp::Clear([0.0; 4]),
    );
    near(seen(&backend, &view, 8, 8), RED, "the upper cell");
    near(seen(&backend, &view, 24, 8), BLUE, "the lower cell");
    near(seen(&backend, &view, 44, 28), RED, "the second batch starts at its own instances");
    near(seen(&backend, &view, 44, 36), BLUE, "and is the right way up");
    near(seen(&backend, &view, 16, 8), CLEAR, "between the sprites");
}

#[wasm_bindgen_test]
fn a_shape_is_drawn_from_its_distance_field() {
    let backend = backend();
    let (texture, view) = target(&backend);
    let (circle, square) = (ShapeSdf::preset(ShapePreset::Circle), ShapeSdf::preset(ShapePreset::Square));
    let shape = |x: f32, mix: f32| {
        let draw = SdfDraw {
            shape_box: [x, 4.0, 24.0, 24.0],
            from: circle.path_id(),
            to: square.path_id(),
            mix,
            softness: 0.0,
            outline: 0.0,
            glow: 0.0,
            fill: [1.0, 0.0, 0.0, 1.0],
            outline_color: [0.0; 4],
            glow_color: [0.0; 4],
        };
        draw.encode().to_vec()
    };
    draw(
        &backend,
        &mut SdfPipeline::new(AntiAlias::Analytic),
        &[shape(4.0, 0.0), shape(36.0, 1.0)],
        (&texture, &view),
        LoadOp::Clear([0.0; 4]),
    );
    near(seen(&backend, &view, 16, 16), RED, "the centre of the circle");
    near(seen(&backend, &view, 48, 16), RED, "the centre of the square");
    near(seen(&backend, &view, 6, 6), CLEAR, "a circle leaves its corners empty");
    near(seen(&backend, &view, 39, 7), RED, "a square reaches into them");
    near(seen(&backend, &view, 16, 40), CLEAR, "below the shapes");
}

/// The page has no standard error, so a broken effect must say so on the console.
#[wasm_bindgen_test]
fn an_effect_that_cannot_draw_says_so_on_the_console() {
    use js_sys::{Array, Function, Reflect};

    let console = Reflect::get(&js_sys::global(), &"console".into()).expect("a console");
    let original = Reflect::get(&console, &"error".into()).expect("console.error");
    let heard = Array::new();
    let listen = Function::new_with_args("heard", "return message => heard.push(message)")
        .call1(&console, &heard)
        .expect("a listener");
    Reflect::set(&console, &"error".into(), &listen).expect("console.error is replaced");

    let mut pipeline = effect::<Solid>();
    // The shader declares sixteen parameter bytes and gets none, twice.
    let broken = payload(&Solid([0.0; 4]), [0.0, 0.0, 8.0, 8.0])[..16].to_vec();
    for _ in 0..2 {
        assert_eq!(pipeline.prepare_command_in(&broken, &CommandContext::IDENTITY), None);
    }
    Reflect::set(&console, &"error".into(), &original).expect("console.error is back");

    let heard: Vec<String> = heard.iter().filter_map(|message| message.as_string()).collect();
    assert_eq!(heard.len(), 1, "said once: {heard:?}");
    assert!(heard[0].contains("`webgl-solid`") && heard[0].contains("will not draw"), "{heard:?}");
}

/// One texture read through a sampler and also fetched by texel is two GLSL
/// uniforms, and one sampler may serve two textures: each needs its unit bound.
#[wasm_bindgen_test]
fn every_uniform_that_reads_a_texture_is_bound() {
    const VERTEX: &str = "#version 300 es
void main() {
    vec2 at = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    gl_Position = vec4(at * 4.0 - 1.0, 0.0, 1.0);
}";
    const FRAGMENT: &str = "#version 300 es
precision highp float;
precision highp sampler2D;
uniform sampler2D first_sampled;
uniform sampler2D second_sampled;
uniform sampler2D first_fetched;
out vec4 color;
void main() {
    float a = texture(first_sampled, vec2(0.5)).r;
    float b = texture(second_sampled, vec2(0.5)).b;
    float c = texelFetch(first_fetched, ivec2(0), 0).r;
    color = vec4(a, b, c, 1.0);
}";
    const LAYOUT: &str = r#"{ "vertex": {}, "fragment": { "samplers": [
        { "uniform": "first_sampled", "texture": { "group": 0, "binding": 0 }, "sampler": { "group": 0, "binding": 2 } },
        { "uniform": "second_sampled", "texture": { "group": 0, "binding": 1 }, "sampler": { "group": 0, "binding": 2 } },
        { "uniform": "first_fetched", "texture": { "group": 0, "binding": 0 }, "sampler": null }
    ] } }"#;

    let backend = backend();
    let image = |color: [u8; 4]| {
        let (texture, view) = texture(&backend, vec![TextureUsage::TextureBinding, TextureUsage::CopyDst]);
        backend.write_texture(&WriteTextureDescriptor {
            texture: &texture,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
            data: &color.repeat((WIDTH * HEIGHT) as usize),
            buffer_layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 4),
                rows_per_image: Some(HEIGHT),
            },
            extent: Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
        });
        view
    };
    let (first, second) = (image(RED), image(BLUE));
    let sampler = backend.create_sampler(&SamplerDescriptor {
        label: None,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: FilterMode::Nearest,
        lod_min_clamp: 0.0,
        lod_max_clamp: 1.0,
        compare: None,
        max_anisotropy: 1,
    });
    let module = backend
        .try_create_shader_module(
            glsl_package::assemble(Some(VERTEX), Some(FRAGMENT), LAYOUT).as_bytes(),
            "shared texture",
        )
        .expect("the package compiles");
    let texture_entry = |binding| BindGroupLayoutEntry {
        binding,
        visibility: vec![ShaderStage::Fragment],
        ty: BindingType::Texture {
            multisampled: false,
            view_dimension: TextureViewDimension::D2,
            sample_type: TextureSampleType::Float { filterable: true },
        },
        count: None,
    };
    let layout = backend.create_bind_group_layout(&[
        texture_entry(0),
        texture_entry(1),
        BindGroupLayoutEntry {
            binding: 2,
            visibility: vec![ShaderStage::Fragment],
            ty: BindingType::Sampler(SamplerBindingType::Filtering),
            count: None,
        },
    ]);
    let group = backend.create_bind_group(
        &layout,
        &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&first),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&second),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(&sampler),
            },
        ],
    );
    let pipeline_layout = backend.create_pipeline_layout(&[&layout]);
    let pipeline = backend
        .try_create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &module,
                entry_point: "main",
                buffers: &[],
            },
            fragment: Some(FragmentState {
                module: &module,
                entry_point: "main",
                targets: &[Some(ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: ColorWriteMask::ALL,
                })],
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: aimer_pipeline_core::multisample_state(AntiAlias::Analytic),
        })
        .expect("the program links");
    let (_, view) = target(&backend);
    let mut encoder = backend.create_command_encoder("test");
    {
        let mut pass = backend.begin_render_pass(
            &mut encoder,
            &RenderPassDescriptor {
                label: None,
                color_attachments: &[RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear([0.0; 4]),
                        store: StoreOp::Store,
                    },
                }],
                depth_stencil_attachment: None,
            },
        );
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
    backend.submit(encoder);
    near(seen(&backend, &view, 5, 5), [255, 255, 255, 255], "all three uniforms read their texture");
}
