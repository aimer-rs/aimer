//! Whether the text of a frame moved since the frame before it.
//!
//! An identical next frame is answered from a copy of this one's inputs, and the
//! copy costs the whole request list. While content scrolls no frame is like the
//! one before it, so every copy is dropped unread. This says which frames those
//! are, from a few positions instead of all of them.
//!
//! Only a hint about whether the copy is worth making. Reusing a frame still
//! compares every field of every request, so a wrong answer costs one frame that
//! could have been skipped, or one copy, and never a wrong picture.

use crate::TextDrawRequest;

/// How many requests are looked at. Spread over the list, so a view that scrolls
/// beside others that stand still is among them.
const SAMPLES: usize = 16;

/// The sampled positions of the last frame seen.
pub(crate) struct FrameMotion {
    positions: [(u32, u32); SAMPLES],
    /// How many requests that frame had; `None` before the first one.
    requests: Option<usize>,
}

impl FrameMotion {
    pub(crate) fn new() -> Self {
        Self {
            positions: [(0, 0); SAMPLES],
            requests: None,
        }
    }

    /// Takes `requests` as the current frame and returns whether they moved since
    /// the last one. The first frame did not: there is nothing it moved from.
    pub(crate) fn observe(&mut self, requests: &[TextDrawRequest]) -> bool {
        let stride = requests.len().div_ceil(SAMPLES).max(1);
        let mut positions = [(0, 0); SAMPLES];
        for (position, request) in positions.iter_mut().zip(requests.iter().step_by(stride)) {
            *position = (request.x.to_bits(), request.y.to_bits());
        }
        let previous = self.requests.replace(requests.len());
        let moved = previous.is_some_and(|count| count != requests.len() || self.positions != positions);
        self.positions = positions;
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rgba8, TextHorizontalAlign, TextOverflowMode, TextWritingMode};

    fn line(y: f32) -> TextDrawRequest {
        TextDrawRequest {
            x: 8.0,
            y,
            text: "line".into(),
            font_size: 16.0,
            color: Rgba8::new(0, 0, 0, 255),
            bounds_width: 240.0,
            bounds_height: 20.0,
            overflow: TextOverflowMode::Clip,
            horizontal_align: TextHorizontalAlign::Left,
            writing_mode: TextWritingMode::HorizontalTb,
            line_height: None,
            shadow: None,
            draw_glyphs: true,
            cell_width: None,
            font_family: crate::font::FontFamily::SANS_SERIF,
            font_style: crate::font::FontStyle::Normal,
            font_weight: None,
            language: None,
            italic: false,
            clip_rect: [0.0, 0.0, -1.0, 0.0],
            clip_border_radius: [0.0; 4],
            spans: Vec::new(),
            alpha_ramp: None,
        }
    }

    fn frame(count: usize, scroll: f32) -> Vec<TextDrawRequest> {
        (0..count).map(|index| line(index as f32 * 20.0 - scroll)).collect()
    }

    #[test]
    fn the_first_frame_did_not_move() {
        assert!(!FrameMotion::new().observe(&frame(3, 0.0)));
    }

    #[test]
    fn a_frame_like_the_last_one_did_not_move() {
        let mut motion = FrameMotion::new();
        motion.observe(&frame(100, 5.0));
        assert!(!motion.observe(&frame(100, 5.0)));
    }

    #[test]
    fn every_step_of_a_scroll_moved_and_the_frame_after_it_did_not() {
        let mut motion = FrameMotion::new();
        motion.observe(&frame(100, 0.0));
        for step in 1..5 {
            assert!(motion.observe(&frame(100, step as f32)), "step {step}");
        }
        assert!(!motion.observe(&frame(100, 4.0)));
    }

    #[test]
    fn a_frame_with_more_or_less_text_moved() {
        let mut motion = FrameMotion::new();
        motion.observe(&frame(5, 0.0));
        assert!(motion.observe(&frame(6, 0.0)));
        assert!(motion.observe(&frame(5, 0.0)));
    }

    #[test]
    fn frames_without_text_stand_still() {
        let mut motion = FrameMotion::new();
        motion.observe(&[]);
        assert!(!motion.observe(&[]));
    }

    #[test]
    fn a_view_that_scrolls_beside_one_that_does_not_is_seen() {
        let mut motion = FrameMotion::new();
        let beside = |scroll| {
            let mut requests = frame(300, 0.0);
            requests.extend(frame(100, scroll));
            requests
        };
        motion.observe(&beside(0.0));
        assert!(motion.observe(&beside(1.0)));
    }
}
