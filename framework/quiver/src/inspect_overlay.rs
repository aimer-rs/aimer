//! The box an inspector asks to see around one element, with its name and size.
//!
//! One retained node, recorded only when the box moves or changes, and absent
//! while there is none.

use aimer_cupid::draw_cmd::{Color, DrawCommand, Rect, RenderTree, RenderTreeError, Vec2d};
use aimer_cupid::font::{FontFamily, FontStyle};
use aimer_cupid::text_pipeline::TextOverflowMode;
use aimer_cupid::text_pipeline::text_layout::TextHorizontalAlign;

use crate::attach_overlay::Retained;

/// The inspector badge's dark pink, so the box says whose it is.
const COLOR: (u8, u8, u8) = (173, 20, 87);
const EDGE: (u8, u8, u8) = (233, 30, 99);
const BORDER: f32 = 1.5;
const FONT_SIZE: f32 = 12.0;
const LABEL_HEIGHT: f32 = 18.0;
const LABEL_PADDING: f32 = 5.0;
/// About how wide a character of the label is. There is nothing to measure with
/// here, and the pill only has to hold the text.
const CHAR_WIDTH: f32 = 6.4;

/// What is to be boxed: a name, and where it is in window logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub(crate) name: String,
    pub(crate) bounds: Rect,
}

/// The box, owned by the UI thread.
#[derive(Default)]
pub(crate) struct InspectOverlay {
    node: Retained,
    /// What is recorded now, and for which window.
    drawn: Option<(Target, Rect)>,
}

impl InspectOverlay {
    /// Whether a box is on show, and so has to be taken away if unwanted.
    pub(crate) fn is_drawn(&self) -> bool {
        self.drawn.is_some()
    }

    /// Records the box around `target` into `tree`, or takes it away.
    ///
    /// # Errors
    ///
    /// Returns the render tree's error when the node cannot be updated.
    pub(crate) fn prepare(
        &mut self,
        tree: &RenderTree,
        window: Rect,
        target: Option<Target>,
    ) -> Result<(), RenderTreeError> {
        let Some(target) = target else {
            self.drawn = None;
            return self.node.release(tree);
        };
        if self
            .drawn
            .as_ref()
            .is_some_and(|(drawn, at)| *drawn == target && *at == window)
        {
            return Ok(());
        }
        let text = format!(
            "{}  {:.0} × {:.0}",
            target.name, target.bounds.width, target.bounds.height
        );
        let width = text.chars().count() as f32 * CHAR_WIDTH + 2.0 * LABEL_PADDING;
        let bounds = target.bounds;
        // Above the box, or inside its top where there is no room above.
        let top = if bounds.y >= LABEL_HEIGHT {
            bounds.y - LABEL_HEIGHT
        } else {
            bounds.y.max(0.0)
        };
        let label = Rect::new(bounds.x.min(window.width - width).max(0.0), top, width, LABEL_HEIGHT);
        let area = bounds.union(label);
        let local = |rect: Rect| Rect::new(rect.x - area.x, rect.y - area.y, rect.width, rect.height);
        let fill = |(r, g, b): (u8, u8, u8), alpha: u8| Color::rgba8(r, g, b, alpha);
        let rect = |rect: Rect, color: Color, border: f32| DrawCommand::FillRect {
            rect,
            color,
            border_radius: [0.0; 4],
            border_width: [border; 4],
            border_color: if border > 0.0 {
                fill(EDGE, 255)
            } else {
                Color::transparent()
            },
            outline_width: [0.0; 4],
            outline_color: Color::transparent(),
        };
        let commands = vec![
            rect(local(bounds), fill(COLOR, 56), BORDER),
            rect(local(label), fill(COLOR, 255), 0.0),
            DrawCommand::DrawText {
                position: Vec2d {
                    x: label.x - area.x + LABEL_PADDING,
                    y: label.y - area.y + FONT_SIZE + 1.0,
                },
                text: text.into(),
                font_size: FONT_SIZE,
                color: Color::rgba8(255, 255, 255, 255),
                bounds_width: None,
                bounds_height: None,
                overflow: TextOverflowMode::Clip,
                horizontal_align: TextHorizontalAlign::Left,
                font_family: FontFamily::default(),
                font_style: FontStyle::Normal,
                font_weight: 500,
                shadow: None,
                draw_glyphs: true,
                cell_width: None,
            },
        ];
        let node = self.node.node(tree, area, window)?;
        tree.context(node)?.begin_recording()?.commit(commands)?;
        self.node.painted = true;
        self.drawn = Some((target, window));
        Ok(())
    }
}
