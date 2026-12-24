//! A text field that scrolls carries the widgets embedded in it and its caret along. They only
//! change place, so their render nodes are moved where they are, and the render tree is not
//! synchronized for them.
//!
//! The oracle of the simulation is the synchronization that is left out: a second application does
//! the same and collects the whole tree every time, and what is on screen and the hit areas of the
//! two must agree after every frame.

use super::*;

use std::time::Duration;

use aimer_cupid::draw_cmd::RenderOp;
use aimer_input::TextButton;
use aimer_input::input::{TextEmbed, TextEmbedder};
use aimer_text::Text;
use aimer_utils::FrozenClock;
use winit::event::{ElementState, Ime, MouseButton};

/// One frame of a 60 Hz display, on the scroll clock.
const FRAME: Duration = Duration::from_nanos(16_666_667);
const SIZE: (u32, u32) = (420, 400);

/// 120 lines, each eighth of which (`@3`) is shown as a widget.
fn text() -> String {
    (0..120)
        .map(|line| {
            if line % 8 == 3 {
                format!("@{line}\n")
            } else {
                format!("line {line} of the text\n")
            }
        })
        .collect()
}

/// Shows each line that starts with `@` as a small panel, unless the cursor is in it.
fn panels() -> TextEmbedder {
    TextEmbedder::new(|text, context| {
        let mut start = 0;
        let mut embeds = Vec::new();
        for line in text.split_inclusive('\n') {
            let range = start..start + line.trim_end_matches('\n').len();
            start += line.len();
            let Some(number) = line
                .trim_end()
                .strip_prefix('@')
                .and_then(|number| number.parse::<u64>().ok())
            else {
                continue;
            };
            if context.is_active(&range) {
                continue;
            }
            embeds.push(
                TextEmbed::new(range, number + 1, move || {
                    Column::new().children([
                        Text::new(format!("panel {number}")).boxed(),
                        TextButton::new(format!("press {number}")).boxed(),
                        SizedBox::new().height(20.0).box_child(Text::new("below")).boxed(),
                    ])
                })
                .fixed_height(70.0),
            );
        }
        embeds
    })
}

struct Editor<W: Widget + 'static> {
    app: HeadlessAimerApp<W>,
    clock: FrozenClock,
    controller: TextEditingController,
}

/// `always_collect` makes the reference: see [`WindowRenderTree::always_collect`].
///
/// [`WindowRenderTree::always_collect`]: crate::handler::WindowRenderTree
fn editor(scale: f64, always_collect: bool) -> Editor<impl Widget + 'static> {
    let clock = FrozenClock::install();
    let controller = TextEditingController::with_text(&text());
    let mut app = AimerApp::start_headless_with(
        SizedBox::new().width(400.0).height(360.0).box_child(
            TextArea::new()
                .controller(controller.clone())
                .expand(true)
                .embedder(panels()),
        ),
        HeadlessOptions {
            size: PhysicalSize::new((SIZE.0 as f64 * scale) as u32, (SIZE.1 as f64 * scale) as u32),
            scale_factor: scale,
        },
    );
    app.app.render_tree.always_collect = always_collect;
    app.pump_frames(4);
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(300.0 * scale, 200.0 * scale),
    });
    app.pump_frames(4);
    Editor { app, clock, controller }
}

impl<W: Widget + 'static> Editor<W> {
    fn wheel(&mut self, by: f64) {
        self.app.send_window_event(WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, by)),
            phase: TouchPhase::Moved,
        });
    }

    fn click(&mut self) {
        for state in [ElementState::Pressed, ElementState::Released] {
            self.app.send_window_event(WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state,
                button: MouseButton::Left,
            });
        }
    }

    /// Where the first part of each panel in view is.
    fn embed_origins(&self) -> Vec<(f32, f32)> {
        self.app
            .render_ops()
            .iter()
            .filter_map(|operation| match operation {
                RenderOp::Draw(item) => {
                    let is_panel = item.snapshot().commands.iter().any(
                        |command| matches!(command, aimer_cupid::draw_cmd::DrawCommand::DrawText { text, .. } if text.starts_with("panel")),
                    );
                    is_panel.then_some(item.origin)
                }
                _ => None,
            })
            .collect()
    }

    fn frame(&mut self) {
        self.clock.advance(FRAME);
        self.app.render_frame();
    }
}

#[test]
fn a_field_that_scrolls_its_embeds_and_caret_does_not_synchronize_the_render_tree() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut editor = editor(2.0, false);
    editor.click();
    for _ in 0..20 {
        editor.frame();
    }
    // The caret blinks by rebuilding itself, which is synchronized. The scroll begins right after it
    // did, and is over before it does again.
    let settled = editor.app.sync_counts();
    let blinked = (0..60).any(|_| {
        editor.frame();
        editor.app.sync_counts() != settled
    });
    assert!(blinked, "premise: the caret of the field that was pressed blinks");
    let before = editor.app.sync_counts();

    // Up, since the text opens at its end; not so far that the caret leaves the view and is taken away.
    editor.wheel(60.0);
    let mut moved = 0;
    for _ in 0..5 {
        let origins = editor.embed_origins();
        editor.frame();
        moved += usize::from(editor.embed_origins() != origins);
    }

    assert!(moved >= 3, "premise: the embedded widgets moved, in {moved} frames");
    assert_eq!(editor.app.sync_counts(), before, "(full, scoped) synchronizations");
}

/// A small generator (SplitMix64), so one seed is always one run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, end: u64) -> u64 {
        self.next() % end
    }
}

/// Where everything is after one frame, in logical pixels.
struct Shown {
    at: String,
    /// The box, the origin and the clip of each node, in paint order.
    nodes: Vec<(RenderNodeId, [Rect; 3])>,
    hit_areas: Vec<(&'static str, Option<[f32; 4]>)>,
}

impl Shown {
    fn of<W: Widget + 'static>(app: &HeadlessAimerApp<W>, at: String) -> Self {
        let nowhere = Rect::new(0.0, 0.0, 0.0, 0.0);
        let nodes = app
            .render_ops()
            .iter()
            .filter_map(|operation| match operation {
                RenderOp::Draw(item) => Some((
                    item.element,
                    [
                        item.bounds,
                        Rect::new(item.origin.0, item.origin.1, 0.0, 0.0),
                        item.clip.unwrap_or(nowhere),
                    ],
                )),
                _ => None,
            })
            .collect();
        Self {
            at,
            nodes,
            hit_areas: app.interaction_rects(),
        }
    }
}

/// Whether two boxes are the same. A text that is left to its own size is a fraction of a pixel
/// smaller or larger by how often it was measured, and the reference measures more often; what is
/// drawn where the text was before it scrolled is many pixels off.
fn same_box(left: [f32; 4], right: [f32; 4]) -> bool {
    left.iter().zip(&right).all(|(left, right)| (left - right).abs() <= 1.0)
}

/// Whether no more than a pixel of a node shows at the edge of its clip, where the fraction that
/// [`same_box`] allows decides whether it is drawn at all.
fn is_sliver([bounds, _, clip]: &[Rect; 3]) -> bool {
    let width = (bounds.x + bounds.width).min(clip.x + clip.width) - bounds.x.max(clip.x);
    let height = (bounds.y + bounds.height).min(clip.y + clip.height) - bounds.y.max(clip.y);
    width.min(height) <= 1.0
}

/// Runs the operations of `seed`, and returns every frame with the number of synchronizations.
fn run(seed: u64, steps: u32, always_collect: bool) -> (Vec<Shown>, (u64, u64)) {
    let mut random = Random(seed);
    let scale = [1.0, 1.5, 2.0][random.below(3) as usize];
    let mut editor = editor(scale, always_collect);
    editor.click();
    let mut shown = Vec::new();
    for step in 0..steps {
        let operation = random.below(8);
        match operation {
            0..=3 => editor.wheel(random.below(500) as f64 - 250.0),
            // Not a press: one on the edge between two lines is for either, by the fraction of a
            // pixel that `same_box` allows.
            4 => {
                let at = random.below(editor.controller.value().text().len() as u64) as usize;
                editor.controller.select_bytes(at, at);
            }
            5 => editor
                .app
                .send_window_event(WindowEvent::Ime(Ime::Commit("x\n".into()))),
            6 => {
                let width = SIZE.0 - random.below(120) as u32;
                editor.app.send_window_event(WindowEvent::Resized(PhysicalSize::new(
                    (width as f64 * scale) as u32,
                    (SIZE.1 as f64 * scale) as u32,
                )));
            }
            // A frame with nothing new.
            _ => {}
        }
        for frame in 0..1 + random.below(4) {
            editor.frame();
            shown.push(Shown::of(
                &editor.app,
                format!("seed {seed}, step {step} (operation {operation}), frame {frame}"),
            ));
        }
    }
    (shown, editor.app.sync_counts())
}

fn simulate(seed: u64, steps: u32) {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (shown, counts) = run(seed, steps, false);
    let (reference, collected) = run(seed, steps, true);
    assert!(
        collected.0 > counts.0,
        "seed {seed}: premise: the reference collects the whole tree more often"
    );
    assert_eq!(shown.len(), reference.len(), "seed {seed}: the same frames");
    for (shown, reference) in shown.iter().zip(&reference) {
        let in_both = |nodes: &[(RenderNodeId, [Rect; 3])], others: &[(RenderNodeId, [Rect; 3])]| {
            nodes
                .iter()
                .filter(|(node, boxes)| {
                    let shared = others.iter().any(|(other, _)| other == node);
                    assert!(
                        shared || is_sliver(boxes),
                        "{}: only one of the two draws {node:?} at {boxes:?}",
                        shown.at
                    );
                    shared
                })
                .copied()
                .collect::<Vec<_>>()
        };
        let drawn = in_both(&shown.nodes, &reference.nodes);
        let expected = in_both(&reference.nodes, &shown.nodes);
        for ((node, is), (expected, should)) in drawn.iter().zip(&expected) {
            assert_eq!(node, expected, "{}: the order", shown.at);
            let same = is.iter().zip(should).all(|(is, should)| {
                same_box(
                    [is.x, is.y, is.width, is.height],
                    [should.x, should.y, should.width, should.height],
                )
            });
            assert!(same, "{}: {node:?} is at {is:?} and should be at {should:?}", shown.at);
        }
        assert_eq!(
            shown.hit_areas.len(),
            reference.hit_areas.len(),
            "{}: the number of elements",
            shown.at
        );
        for (is, should) in shown.hit_areas.iter().zip(&reference.hit_areas) {
            // A text that was built this frame learns its hit area when it is next updated or
            // collected, whichever is first, so one of the two may not have it yet.
            let same = match (is.1, should.1) {
                (Some(is), Some(should)) => same_box(is, should),
                _ => true,
            };
            assert!(same, "{}: takes a press at {is:?} and should at {should:?}", shown.at);
        }
    }
    let moved = reference
        .windows(2)
        .filter(|pair| pair[0].nodes != pair[1].nodes)
        .count();
    assert!(
        moved > steps as usize / 4,
        "seed {seed}: premise: the text scrolls, {moved} frames did"
    );
}

#[test]
fn a_scrolled_field_is_where_a_whole_synchronization_puts_it() {
    for seed in [1, 2, 3, 5, 8, 13] {
        simulate(seed, 25);
    }
}

/// `SEED=<n> STEPS=<n>` choose the run.
#[test]
#[ignore = "a longer sweep"]
fn a_scrolled_field_is_where_a_whole_synchronization_puts_it_sweep() {
    let read = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(or)
    };
    let first = read("SEED", 100);
    for seed in first..first + 20 {
        simulate(seed, read("STEPS", 60) as u32);
    }
}
