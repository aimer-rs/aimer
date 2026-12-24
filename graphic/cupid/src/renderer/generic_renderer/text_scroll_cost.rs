//! What one frame of a scrolling code editor costs the renderer.
//!
//! The draw list has the shape a live editor's was measured to have: one text
//! command per token, about eight screens of lines of which one is on screen, and
//! no command says how tall it is. Every frame moves all of them.
//!
//! Ignored: it measures and asserts nothing about time. Run it alone, once per
//! round, alternating the builds to compare:
//!
//! ```text
//! cargo nextest run -p aimer_cupid scrolling_editor_cost --run-ignored only --no-capture
//! ```
//!
//! `control` is a frame of rectangles, which no change to text can reach.

use super::*;
use crate::backend::metal::MetalBackend;
use crate::backend::*;
use crate::damage_region::DamageSet;
use crate::draw_cmd::Vec2d;
use crate::frame::Frame;
use crate::utilities::Color;
use objc2_metal::MTLPixelFormat;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FORMAT: MTLPixelFormat = MTLPixelFormat::RGBA8Unorm;
const WIDTH: u32 = 1600;
const HEIGHT: u32 = 1200;
const LINE_HEIGHT: f32 = 20.0;
const LINES: usize = 480;
const TOKENS: usize = 7;
const FRAMES: usize = 150;

fn tokens() -> Vec<Vec<Arc<str>>> {
    (0..LINES)
        .map(|line| {
            (0..TOKENS)
                .map(|token| Arc::from(format!("t{}_{}", token, line * 7 % 311).as_str()))
                .collect()
        })
        .collect()
}

fn editor(tokens: &[Vec<Arc<str>>], scroll: f32) -> DrawList {
    let mut draw = DrawList::new();
    for (line, tokens) in tokens.iter().enumerate() {
        for (column, token) in tokens.iter().enumerate() {
            draw.draw_text(
                Vec2d {
                    x: 60.0 + column as f32 * 120.0,
                    y: line as f32 * LINE_HEIGHT - scroll,
                },
                token.clone(),
                14.0,
                Color::rgba8(255, 255, 255, 255),
                400,
            );
        }
    }
    draw
}

fn rectangles(shift: f32) -> DrawList {
    let mut draw = DrawList::new();
    for index in 0..3000 {
        draw.fill_rect(
            Rect::new(
                (index % 60) as f32 * 26.0 + shift,
                (index / 60) as f32 * 23.0,
                20.0,
                18.0,
            ),
            Color::rgba8(40, 90, 160, 255),
            [0.0; 4],
            [0.0; 4],
            Color::rgba8(0, 0, 0, 0),
        );
    }
    draw
}

#[test]
#[ignore = "measures; run it alone"]
fn scrolling_editor_cost() {
    let backend = MetalBackend::new().expect("native GPU measurement requires Metal");
    let mut renderer = Renderer::new(&backend, FORMAT);
    let texture = backend.create_texture(&TextureDescriptor {
        label: None,
        size: (WIDTH, HEIGHT, 1),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: vec![TextureUsage::RenderAttachment],
    });
    let view = backend.create_texture_view(&texture, "scroll cost");
    let tokens = tokens();
    let mut generation = 0;
    let mut render = |draw: DrawList| -> Duration {
        generation += 1;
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
        let started = Instant::now();
        renderer.render_packet(&backend, &view, &packet, false);
        started.elapsed()
    };

    // The control goes first, before any text was drawn: between the frames of the
    // scroll it would find the processor's caches as the text left them, and move
    // with what it is the control for.
    for step in 0..60 {
        render(rectangles(step as f32));
    }
    let mut control = Duration::ZERO;
    for frame in 0..FRAMES {
        control += render(rectangles((frame % 16) as f32));
    }

    // The middle of the window, so there are lines above and below the view.
    let middle = LINES as f32 * LINE_HEIGHT * 0.5 - HEIGHT as f32 * 0.5;
    for step in 0..60 {
        render(editor(&tokens, middle + step as f32));
    }

    let mut scroll = Duration::ZERO;
    for frame in 0..FRAMES {
        scroll += render(editor(&tokens, middle + frame as f32 * 3.0));
    }
    let mean = |total: Duration| total.as_secs_f64() * 1e6 / FRAMES as f64;
    println!("COST control_us={:.1} scroll_us={:.1}", mean(control), mean(scroll));
}

/// What the frame that shows text nobody prepared costs: a jump of three screens,
/// with text prepared a screen ahead, and with all of it prepared as it once was.
#[test]
#[ignore = "measures; run it alone"]
fn jumping_editor_cost() {
    let backend = MetalBackend::new().expect("native GPU measurement requires Metal");
    let texture = backend.create_texture(&TextureDescriptor {
        label: None,
        size: (WIDTH, HEIGHT, 1),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: vec![TextureUsage::RenderAttachment],
    });
    let view = backend.create_texture_view(&texture, "jump cost");
    // Every line has words of its own, so none is ready because another one was.
    let tokens: Vec<Vec<Arc<str>>> = (0..LINES)
        .map(|line| {
            (0..TOKENS)
                .map(|token| Arc::from(format!("j{token}_{line}").as_str()))
                .collect()
        })
        .collect();
    for keeps_far_text in [false, true] {
        let mut renderer = Renderer::new(&backend, FORMAT);
        renderer.keeps_far_text = keeps_far_text;
        let mut generation = 0;
        let mut render = |scroll: f32| -> Duration {
            generation += 1;
            let packet = FramePacket::new(
                Frame::new(editor(&tokens, scroll), WIDTH, HEIGHT),
                FrameRenderMetadata::new(
                    1.0,
                    generation,
                    generation,
                    generation,
                    generation,
                    DamageSet::full(WIDTH, HEIGHT),
                ),
            );
            let started = Instant::now();
            renderer.render_packet(&backend, &view, &packet, false);
            started.elapsed()
        };
        for step in 0..60 {
            render(step as f32);
        }
        let jump = render(HEIGHT as f32 * 4.0);
        let after = render(HEIGHT as f32 * 4.0 + 1.0);
        println!("JUMP all_prepared={keeps_far_text} jump={jump:?} next={after:?}");
    }
}
