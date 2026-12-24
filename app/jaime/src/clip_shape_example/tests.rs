use std::cell::RefCell;
use std::rc::Rc;

use aimer::quiver::winit::dpi::PhysicalSize;
use aimer::quiver::{AimerApp, HeadlessOptions};
use aimer::{
    AnyElement, BuildContext, Drawable, Element, EventElement, LayoutElement, Rebuildable,
    VisitorElement,
};
use aimer_cupid::draw_cmd::{DrawCommand, FADE_MASK_PIPELINE_NAME};
use aimer_widget::testing::RecordedPaint;

use super::*;

/// Wraps the page and records what every retained element paints.
struct Captured(
    Rc<RefCell<Vec<RecordedPaint>>>,
    Rc<RefCell<Vec<(f32, f32)>>>,
);

impl Widget for Captured {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        CapturedElement {
            child: clip_shape_example().to_element(ctx),
            paints: self.0,
            tiles: self.1,
        }
        .boxed()
    }
}

struct CapturedElement {
    child: AnyElement,
    paints: Rc<RefCell<Vec<RecordedPaint>>>,
    /// Logical size of every container as wide as a tile.
    tiles: Rc<RefCell<Vec<(f32, f32)>>>,
}

/// Collects the logical size of every `Container` as wide as a catalogue tile.
fn collect_tiles(element: &dyn Element, ctx: &BuildContext, tiles: &mut Vec<(f32, f32)>) {
    if element.name() == "Container" {
        let size = element.computed_size(ctx);
        let (width, height) = (size.width, size.height);
        if (width - TILE_WIDTH).abs() < 0.5 {
            tiles.push((width, height));
        }
    }
    element.visit_children(&mut |child| collect_tiles(child, ctx, tiles));
}

impl VisitorElement for CapturedElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}
impl Element for CapturedElement {
    fn name(&self) -> &'static str {
        "CapturedClipShape"
    }
}
impl EventElement for CapturedElement {}
impl Rebuildable for CapturedElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child
            .rebuild_if_dirty(ctx);
    }
}
impl LayoutElement for CapturedElement {
    fn computed_size(&self, ctx: &BuildContext) -> aimer::ResolvedSize {
        self.child
            .computed_size(ctx)
    }
    fn content_size(&self, ctx: &BuildContext) -> aimer::ResolvedSize {
        self.child
            .content_size(ctx)
    }
}
impl Drawable for CapturedElement {
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }
    fn paint(&self, ctx: &BuildContext) {
        aimer::canvas::Canvas::of(ctx).finish();
    }
    fn update(&self, ctx: &BuildContext) {
        self.child
            .update(ctx);
        self.paints
            .replace(aimer_widget::testing::record_retained_paint(
                self.child.as_ref(),
                ctx,
            ));
        let mut tiles = Vec::new();
        collect_tiles(self.child.as_ref(), ctx, &mut tiles);
        self.tiles
            .replace(tiles);
    }
}

#[test]
fn every_preset_has_exactly_one_tile_with_its_own_name() {
    let labels = tile_labels();
    assert_eq!(labels.len(), ShapePreset::COUNT);
    for preset in ShapePreset::ALL {
        assert_eq!(
            labels
                .iter()
                .filter(|label| **label == preset.name())
                .count(),
            1,
            "{preset:?}"
        );
    }
}

/// Every clip on the page is either a fade marker followed by one shape, or, for
/// the circle and square tiles, which sit in square boxes, a rounded clip that
/// paints nothing; and nothing about it upsets the renderer's bookkeeping.
#[test]
fn the_page_clips_a_tile_for_every_preset_plus_the_fit_and_path_samples() {
    for scale in [1.0, 2.0] {
        let paints: Rc<RefCell<Vec<RecordedPaint>>> = Rc::default();
        let tiles: Rc<RefCell<Vec<(f32, f32)>>> = Rc::default();
        let mut app = AimerApp::start_headless_with(
            theme::provide(Captured(paints.clone(), tiles.clone())),
            HeadlessOptions {
                // Tall enough that no tile is scrolled out of the painted window.
                size: PhysicalSize::new((900.0 * scale) as u32, (2600.0 * scale) as u32),
                scale_factor: scale,
            },
        );
        app.pump_frames(3);

        let paints = paints.borrow();
        let clips: Vec<_> = paints
            .iter()
            .filter(|paint| paint.element == "ClipShape")
            .collect();
        assert_eq!(
            clips.len(),
            ShapePreset::COUNT + EXTRA_CLIPS,
            "scale {scale}"
        );
        let (rounded, masked): (Vec<_>, Vec<_>) = clips
            .into_iter()
            .partition(|clip| {
                clip.commands
                    .is_empty()
            });
        assert_eq!(
            rounded.len(),
            2,
            "the circle and the square tile, scale {scale}"
        );
        assert_eq!(
            masked.len(),
            ShapePreset::COUNT + EXTRA_CLIPS - 2,
            "every other clip is a mask, scale {scale}"
        );
        for clip in masked {
            assert!(
                matches!(&clip.commands[..], [DrawCommand::DrawCustom { pipeline_name, .. }, DrawCommand::Svg { .. }]
                    if pipeline_name.as_ref() == FADE_MASK_PIPELINE_NAME),
                "scale {scale}: marker then shape, got {:?}",
                clip.commands
            );
        }

        // A container with a width and no height fills the height it is offered,
        // which in a wrapping row makes every line as tall as the page. Each
        // tile must hug its shape and caption instead.
        let tiles = tiles.borrow();
        assert_eq!(
            tiles.len(),
            ShapePreset::COUNT + 1,
            "tiles and the path sample, scale {scale}"
        );
        for &(_, height) in tiles.iter() {
            assert!(
                height > TILE_SIZE as f32 && height < 2.0 * TILE_SIZE as f32,
                "a tile is {height} px tall at scale {scale}"
            );
        }

        let census = app
            .paint_source_census()
            .unwrap();
        assert!(
            census
                .declined_paint
                .is_empty()
        );
        assert!(
            census
                .drawn_unmapped
                .is_empty()
        );
        assert!(
            census
                .invalid_bounds
                .is_empty()
        );
        assert!(
            census
                .sync_error
                .is_none()
        );
    }
}
