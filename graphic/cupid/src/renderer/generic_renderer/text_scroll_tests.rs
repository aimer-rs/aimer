//! What a scrolling frame may skip about its text, and what it may not.
//!
//! A scroll viewport draws several screens of lines around the one it shows. Text
//! far from the view is not made into a request at all, a frame that moved keeps
//! no copy of itself, and a span's layout keys are built once. None of that may
//! change a pixel.

use super::*;
use crate::backend::metal::MetalBackend;
use crate::backend::*;
use crate::damage_region::DamageSet;
use crate::draw_cmd::{RichTextSegment, Vec2d};
use crate::font::{FontFamily, FontStyle};
use crate::frame::Frame;
use crate::text_layout::TextWritingMode;
use crate::utilities::Color;
use std::sync::Arc;

const WIDTH: u32 = 320;
const HEIGHT: u32 = 200;
const LINE_HEIGHT: f32 = 20.0;
const WHITE: Color = Color::rgba8(255, 255, 255, 255);

struct Rig {
    backend: MetalBackend,
    renderer: Renderer<MetalBackend>,
    target: <MetalBackend as GpuBackend>::Texture,
    view: <MetalBackend as GpuBackend>::TextureView,
    generation: u64,
}

impl Rig {
    fn new() -> Self {
        let backend = MetalBackend::new().expect("native GPU regression requires Metal");
        let format = <MetalBackend as GpuBackend>::rgba8_unorm_format();
        let target = backend.create_texture(&TextureDescriptor {
            label: None,
            size: (WIDTH, HEIGHT, 1),
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: vec![TextureUsage::RenderAttachment, TextureUsage::CopySrc],
        });
        let view = backend.create_texture_view(&target, "text scroll pixels");
        let renderer = Renderer::new(&backend, format);
        Self {
            backend,
            renderer,
            target,
            view,
            generation: 0,
        }
    }

    fn render(&mut self, draw: DrawList) {
        self.generation += 1;
        let generation = self.generation;
        let packet = FramePacket::new(
            Frame::new(draw, WIDTH, HEIGHT),
            FrameRenderMetadata::new(
                1.0,
                generation,
                generation,
                generation,
                generation,
                DamageSet::full(WIDTH, HEIGHT),
            ),
        );
        self.renderer.render_packet(&self.backend, &self.view, &packet, false);
    }

    fn pixels(&self) -> Vec<u8> {
        let row = WIDTH * 4;
        assert_eq!(row % 256, 0, "a copied row must be aligned");
        let bytes = u64::from(row) * u64::from(HEIGHT);
        let readback = self.backend.create_buffer(&BufferDescriptor {
            label: None,
            size: bytes,
            usage: vec![BufferUsage::CopyDst, BufferUsage::MapRead],
        });
        let mut encoder = self.backend.create_command_encoder("text scroll readback");
        self.backend.copy_texture_to_buffer(
            &mut encoder,
            &TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &TexelCopyBufferInfo {
                buffer: &readback,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(HEIGHT),
                },
            },
            Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
        );
        self.backend.submit(encoder);
        self.backend.read_buffer(&readback, bytes)
    }
}

fn lit(pixels: &[u8]) -> usize {
    pixels.chunks(4).filter(|pixel| pixel[0] > 40).count()
}

fn lines(count: usize, scroll: f32) -> DrawList {
    let mut draw = DrawList::new();
    for index in 0..count {
        draw.draw_text(
            Vec2d {
                x: 8.0,
                y: index as f32 * LINE_HEIGHT - scroll,
            },
            Arc::from(format!("line {index}").as_str()),
            14.0,
            WHITE,
            400,
        );
    }
    draw
}

#[test]
fn text_far_from_the_view_never_becomes_a_request() {
    let mut rig = Rig::new();
    // 200 lines are twenty screens; the view is in the middle of them.
    rig.render(lines(200, 2000.0));

    let requests = rig.renderer.text_requests.len();
    // The screen, and a screen on either side of it, with a line or two of slack.
    let screen = (HEIGHT as f32 / LINE_HEIGHT) as usize;
    assert!(
        (screen * 3..=screen * 3 + 6).contains(&requests),
        "a frame of {screen} visible lines made {requests} requests"
    );
}

#[test]
fn a_clip_smaller_than_the_frame_bounds_what_is_near_it() {
    let mut rig = Rig::new();
    let mut draw = DrawList::new();
    draw.push_clip(Rect::new(0.0, 0.0, WIDTH as f32, 40.0));
    for command in lines(200, 2000.0).commands() {
        if let DrawCommand::DrawText { position, text, .. } = command {
            draw.draw_text(*position, text.clone(), 14.0, WHITE, 400);
        }
    }
    draw.pop_clip();
    rig.render(draw);

    let requests = rig.renderer.text_requests.len();
    let near = ((HEIGHT as f32 * 2.0 + 40.0) / LINE_HEIGHT) as usize;
    assert!(
        (near..=near + 6).contains(&requests),
        "a 40 px clip made {requests} requests, {near} lines are near it"
    );
}

#[test]
fn a_single_line_above_the_view_does_not_claim_to_reach_into_it() {
    let mut rig = Rig::new();
    rig.render(lines(1, 100.0));

    let request = &rig.renderer.text_requests[0];
    assert!(
        request.y + request.bounds_height < 0.0,
        "one line at {} said it is {} tall",
        request.y,
        request.bounds_height
    );
}

#[test]
fn a_tall_paragraph_that_starts_far_above_the_view_is_still_drawn() {
    let mut rig = Rig::new();
    let paragraph = vec!["paragraph"; 80].join("\n");
    let mut draw = DrawList::new();
    draw.draw_text(
        Vec2d { x: 8.0, y: -700.0 },
        Arc::from(paragraph.as_str()),
        14.0,
        WHITE,
        400,
    );
    rig.render(draw);

    assert!(lit(&rig.pixels()) > 200, "the paragraph reaches the view and must show");
}

/// Something drawn at `y` of a document.
struct Item {
    y: f32,
    kind: Kind,
}

enum Kind {
    Line(Arc<str>, f32),
    Lines(Arc<str>),
    Wrapped(Arc<str>),
    Rich(Arc<str>, Arc<str>),
    Shadow(Arc<str>),
}

/// One of every way text is drawn, over and over down a long document.
fn document() -> Vec<Item> {
    let mut y = 0.0;
    (0..160)
        .map(|index| {
            let kind = match index % 8 {
                0 => Kind::Lines(Arc::from(vec![format!("p{index}"); 30].join("\n"))),
                1 => Kind::Wrapped(Arc::from(format!("wrap{index} ").repeat(12))),
                2 => Kind::Rich(Arc::from(format!("rich{index}")), Arc::from(" and big")),
                3 => Kind::Shadow(Arc::from(format!("shade{index}"))),
                4 => Kind::Line(Arc::from(format!("Huge{index}")), 90.0),
                _ => Kind::Line(Arc::from(format!("line {index}")), 14.0),
            };
            let item = Item { y, kind };
            y += 34.0;
            item
        })
        .collect()
}

fn draw_item(draw: &mut DrawList, item: &Item, scroll: f32) {
    let position = Vec2d {
        x: 8.0,
        y: item.y - scroll,
    };
    let (family, style) = (FontFamily::SANS_SERIF, FontStyle::Normal);
    match &item.kind {
        Kind::Line(text, size) => draw.draw_text(position, text.clone(), *size, WHITE, 400),
        Kind::Lines(text) => draw.draw_text(position, text.clone(), 14.0, WHITE, 400),
        Kind::Wrapped(text) => draw.draw_text_with_overflow(
            position,
            text.clone(),
            14.0,
            WHITE,
            Some(150.0),
            None,
            TextOverflowMode::Wrap,
            family,
            style,
            400,
        ),
        Kind::Rich(first, second) => draw.draw_rich_text(
            position,
            vec![
                RichTextSegment {
                    text: first.clone(),
                    font_size: None,
                    color: None,
                    font_weight: None,
                    italic: None,
                },
                RichTextSegment {
                    text: second.clone(),
                    font_size: Some(30.0),
                    color: None,
                    font_weight: None,
                    italic: Some(true),
                },
            ],
            14.0,
            WHITE,
        ),
        // The shadow lands more than a whole screen below the text that casts it.
        Kind::Shadow(text) => draw.draw_text_shadow_styled(
            position,
            text.clone(),
            14.0,
            WHITE,
            family,
            style,
            400,
            aimer_text_pipeline::TextShadowRequest {
                offset_x: 4.0,
                offset_y: 260.0,
                blur: 0.0,
                color: crate::utilities::Rgba8::new(255, 255, 255, 255),
            },
        ),
    }
}

/// Any run of scrolls shows what a renderer that leaves no text out shows.
#[test]
fn scrolling_shows_the_same_pixels_as_keeping_all_the_text() {
    for seed in [1_u64, 7, 42, 1234, 987_654_321] {
        let document = document();
        let (mut culled, mut oracle) = (Rig::new(), Rig::new());
        oracle.renderer.keeps_far_text = true;
        let mut dropped = 0;
        let mut state = seed;
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let mut scroll = 1000.0_f32;
        for step in 0..30 {
            match next() % 6 {
                // A pause: the same frame again, which the frame cache answers.
                0 => {}
                // A jump past everything that was prepared ahead.
                1 => scroll = (next() % 5000) as f32,
                // A fling, and small steps either way.
                2 => scroll += 180.0,
                3 => scroll -= 3.0,
                _ => scroll += 1.0 + (next() % 24) as f32,
            }
            let clip = (next() % 3 == 0).then(|| Rect::new(0.0, 50.0, WIDTH as f32, 90.0));
            let frame = || {
                let mut draw = DrawList::new();
                if let Some(clip) = clip {
                    draw.push_clip(clip);
                }
                for item in &document {
                    draw_item(&mut draw, item, scroll);
                }
                if clip.is_some() {
                    draw.pop_clip();
                }
                draw
            };
            culled.render(frame());
            oracle.render(frame());
            dropped += oracle.renderer.text_requests.len() - culled.renderer.text_requests.len();

            let (shown, expected) = (culled.pixels(), oracle.pixels());
            let wrong = shown.chunks(4).zip(expected.chunks(4)).filter(|(a, b)| a != b).count();
            assert_eq!(
                wrong, 0,
                "seed {seed} step {step}: {wrong} pixels differ at scroll {scroll}, clip {clip:?}"
            );
        }
        assert!(dropped > 0, "seed {seed}: nothing was culled, so nothing was compared");
    }
}

fn request(index: usize, scroll: f32) -> TextDrawRequest {
    TextDrawRequest {
        x: 8.0,
        y: index as f32 * LINE_HEIGHT - scroll,
        text: Arc::from(format!("line {index}").as_str()),
        font_size: 14.0,
        color: Rgba8::new(0, 0, 0, 255),
        bounds_width: 200.0,
        bounds_height: LINE_HEIGHT,
        overflow: TextOverflowMode::Clip,
        horizontal_align: TextHorizontalAlign::Left,
        writing_mode: TextWritingMode::HorizontalTb,
        line_height: None,
        shadow: None,
        draw_glyphs: true,
        cell_width: None,
        font_family: FontFamily::SANS_SERIF,
        font_style: FontStyle::Normal,
        font_weight: None,
        language: None,
        italic: false,
        clip_rect: [0.0, 0.0, -1.0, 0.0],
        clip_border_radius: [0.0; 4],
        spans: Vec::new(),
        alpha_ramp: None,
    }
}

struct Pipeline {
    backend: MetalBackend,
    text: TextPipelineV2<MetalBackend>,
}

impl Pipeline {
    fn new() -> Self {
        let backend = MetalBackend::new().expect("native GPU regression requires Metal");
        let format = <MetalBackend as GpuBackend>::rgba8_unorm_format();
        let text = TextPipelineV2::new(&backend, format, crate::AntiAlias::Analytic);
        Self { backend, text }
    }

    /// Prepares lines `0..count`, all of them on screen.
    fn frame(&mut self, count: usize, scroll: f32) -> aimer_text_pipeline::TextPreparationProfile {
        let requests: Vec<_> = (0..count).map(|index| request(index, scroll)).collect();
        self.text
            .prepare_profiled(&self.backend, WIDTH, HEIGHT, false, &requests, &[])
    }
}

#[test]
fn a_moved_frame_builds_the_keys_of_each_visible_span_once() {
    let mut pipeline = Pipeline::new();
    pipeline.frame(8, 0.0);
    pipeline.frame(8, 1.0);

    let profile = pipeline.frame(8, 2.0);
    assert!(!profile.cache_hit);
    assert_eq!(profile.span_keys_built, 8);
}

#[test]
fn a_line_that_arrives_is_drawn_and_found_again_under_one_set_of_keys() {
    let mut pipeline = Pipeline::new();
    pipeline.frame(8, 0.0);

    let arrival = pipeline.frame(9, 1.0);
    assert_eq!(arrival.shaping_jobs, 1);
    assert_eq!(arrival.span_keys_built, 9);

    let settled = pipeline.frame(9, 2.0);
    assert_eq!((settled.shaping_jobs, settled.layout_jobs), (0, 0));
    assert_eq!(
        settled.paint_cache_misses, 0,
        "the line is found under the keys it was drawn by"
    );
    assert_eq!(settled.span_keys_built, 9);
}

#[test]
fn a_moving_frame_is_not_kept_and_the_first_still_one_is() {
    let mut pipeline = Pipeline::new();
    assert!(pipeline.frame(8, 0.0).frame_stored, "a first frame may be repeated");
    assert!(pipeline.frame(8, 0.0).cache_hit);

    for step in 1..4 {
        let moving = pipeline.frame(8, step as f32);
        assert!(
            !moving.cache_hit && !moving.frame_stored,
            "step {step} of a scroll was kept"
        );
    }

    let still = pipeline.frame(8, 3.0);
    assert!(!still.cache_hit && still.frame_stored, "the scroll stopped");
    assert!(pipeline.frame(8, 3.0).cache_hit);
}
