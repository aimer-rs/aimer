//! Which of a draw list's text is worth handing to the text pipeline.
//!
//! A windowed list or a text field draws several screens of lines around the one
//! that shows, so that scrolling does not have to draw them again. Each line that
//! reaches the pipeline costs it a request, a layout lookup and a visibility test
//! on every frame, whether or not it is anywhere near the view. The ones that are
//! not are dropped here, before they become a request.

use aimer_text_pipeline::{TextOverflowMode, TextShadowRequest, text_is_near_view};

/// How far outside the view text is still prepared, in heights of the frame.
///
/// One screen: a scroll reaches a line some frames after it was prepared. Only a
/// jump further than this finds a line that was not, and that line is prepared by
/// the frame that shows it.
const MARGIN_SCREENS: f32 = 1.0;

/// How tall one line of text can be, in font sizes, when nobody said.
const SINGLE_LINE_EMS: f32 = 2.0;

/// The part of a frame that text shows in.
pub(super) struct TextView {
    surface: (f32, f32),
    /// The clip the text is drawn under; a width of zero or less is no clip.
    clip: [f32; 4],
    #[cfg(test)]
    keeps_all: bool,
}

impl TextView {
    #[inline]
    pub(super) fn new(frame_size: (u32, u32), clip: [f32; 4]) -> Self {
        Self {
            surface: (frame_size.0 as f32, frame_size.1 as f32),
            clip,
            #[cfg(test)]
            keeps_all: false,
        }
    }

    /// Takes all text to be near and to reach the end of the frame, if `keeps_all`.
    #[cfg(test)]
    pub(super) fn keeping_all(self, keeps_all: bool) -> Self {
        Self { keeps_all, ..self }
    }

    /// The height of text at `y` that did not declare one, `rest` being what is
    /// left of the frame below it.
    ///
    /// Text may have any number of lines, so it is taken to reach the end of the
    /// frame. That makes every line above the view reach into it, so for those it
    /// is worth looking: text that does not wrap and has no line break is one line.
    #[inline]
    pub(super) fn undeclared_height(
        &self,
        y: f32,
        text: &str,
        font_size: f32,
        overflow: TextOverflowMode,
        rest: f32,
    ) -> f32 {
        #[cfg(test)]
        if self.keeps_all {
            return rest;
        }
        let one_line = font_size * SINGLE_LINE_EMS;
        let top = if self.clip[2] > 0.0 { self.clip[1].max(0.0) } else { 0.0 };
        if y + one_line < top
            && overflow != TextOverflowMode::Wrap
            && !text.as_bytes().contains(&b'\n')
        {
            one_line
        } else {
            rest
        }
    }

    /// Whether text in `rect` shows in this frame, or is close enough to that to be
    /// prepared by it.
    #[inline]
    pub(super) fn is_near(
        &self,
        rect: [f32; 4],
        font_size: f32,
        shadow: Option<TextShadowRequest>,
    ) -> bool {
        #[cfg(test)]
        if self.keeps_all {
            return true;
        }
        let margin = self.surface.1 * MARGIN_SCREENS;
        text_is_near_view(rect, font_size, shadow, self.clip, self.surface, margin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: f32 = 700.0;

    fn height(view: &TextView, y: f32, text: &str, overflow: TextOverflowMode) -> f32 {
        view.undeclared_height(y, text, 10.0, overflow, REST)
    }

    #[test]
    fn only_a_single_line_above_the_view_is_one_line_tall() {
        let view = TextView::new((400, 300), [0.0, 0.0, -1.0, 0.0]);
        assert_eq!(height(&view, -50.0, "one", TextOverflowMode::Clip), 20.0);
        assert_eq!(height(&view, -50.0, "one", TextOverflowMode::Ellipsis), 20.0);
        assert_eq!(height(&view, -50.0, "one\ntwo", TextOverflowMode::Clip), REST);
        assert_eq!(height(&view, -50.0, "wraps", TextOverflowMode::Wrap), REST);
        // It touches the view, so nothing is gained by guessing.
        assert_eq!(height(&view, -5.0, "one", TextOverflowMode::Clip), REST);
        assert_eq!(height(&view, 50.0, "one", TextOverflowMode::Clip), REST);
    }

    #[test]
    fn a_clip_moves_the_top_of_the_view_down_and_never_above_the_frame() {
        let below = TextView::new((400, 300), [0.0, 100.0, 400.0, 100.0]);
        assert_eq!(height(&below, 50.0, "one", TextOverflowMode::Clip), 20.0);
        let above = TextView::new((400, 300), [0.0, -500.0, 400.0, 800.0]);
        assert_eq!(height(&above, -50.0, "one", TextOverflowMode::Clip), 20.0);
    }
}
