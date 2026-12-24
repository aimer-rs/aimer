//! Layout is in logical pixels, so a page is laid out the same on every
//! display: only the resolution it is drawn at changes.

use aimer::quiver::winit::dpi::PhysicalSize;
use aimer::quiver::{AimerApp, HeadlessOptions};

use super::*;

/// The logical size every page is given, so only the scale differs.
const WIDTH: f64 = 1000.0;
const HEIGHT: f64 = 720.0;

/// How far two scales may put the same box apart. Glyphs are measured at the
/// size they are drawn and boxes land on whole device pixels, which adds up
/// over a page; a length multiplied by the scale is off by far more.
const TOLERANCE: f32 = 24.0;

/// Past this a length stands for "as much as you like", not for a place.
const UNBOUNDED: f32 = 1.0e6;

/// The bounds and the clip of everything the page draws, in paint order.
fn boxes(example: ExampleId, scale: f64) -> Vec<Vec<[f32; 4]>> {
    let mut app = AimerApp::start_headless_with(
        theme::provide(build_example(example, theme::app_theme())),
        HeadlessOptions {
            size: PhysicalSize::new((WIDTH * scale) as u32, (HEIGHT * scale) as u32),
            scale_factor: scale,
        },
    );
    app.pump_frames(6);
    app.render_plan()
        .iter()
        // What is painted inside a box is in brackets, after where the box is.
        .map(|line| {
            line.split(" [")
                .next()
                .unwrap_or(line)
        })
        .map(|line| {
            line.split("Rect { ")
                .skip(1)
                .map(numbers)
                .collect()
        })
        .collect()
}

/// The numbers of `x: 1.0, y: 2.0, width: 3.0, height: 4.0 } …`.
fn numbers(rect: &str) -> [f32; 4] {
    let mut fields = rect
        .split('}')
        .next()
        .unwrap_or(rect)
        .split(',')
        .map(|field| {
            field
                .rsplit(' ')
                .find(|part| !part.is_empty())
        })
        .map(|number| {
            number
                .and_then(|number| number.parse().ok())
                .expect("a rectangle has four numbers")
        });
    std::array::from_fn(|_| {
        fields
            .next()
            .expect("a rectangle has four numbers")
    })
}

fn assert_laid_out_as_at_one(scale: f64) {
    for example in EXAMPLES {
        let (at_one, scaled) = (boxes(*example, 1.0), boxes(*example, scale));
        let page = example.key();
        assert!(!at_one.is_empty(), "{page} draws nothing");
        assert_eq!(
            at_one.len(),
            scaled.len(),
            "{page} draws as many boxes at {scale}"
        );
        for (index, (one, other)) in at_one
            .iter()
            .zip(&scaled)
            .enumerate()
        {
            assert_eq!(
                one.len(),
                other.len(),
                "{page}, box {index} at {scale}: {one:?} and {other:?}"
            );
            let far = one
                .iter()
                .flatten()
                .zip(
                    other
                        .iter()
                        .flatten(),
                )
                .any(|(one, other)| one.abs() < UNBOUNDED && (one - other).abs() > TOLERANCE);
            assert!(
                !far,
                "{page}, box {index} at {scale}: {one:?} and {other:?}"
            );
        }
    }
}

#[test]
fn every_page_is_laid_out_at_one_and_a_half_as_it_is_at_one() {
    assert_laid_out_as_at_one(1.5);
}

#[test]
fn every_page_is_laid_out_at_two_as_it_is_at_one() {
    assert_laid_out_as_at_one(2.0);
}

#[test]
fn every_page_is_laid_out_at_three_as_it_is_at_one() {
    assert_laid_out_as_at_one(3.0);
}
