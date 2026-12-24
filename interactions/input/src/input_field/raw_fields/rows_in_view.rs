use super::layout::LocalFieldLayout;
use super::*;

// The rows of a field that are on screen.
//
// A long text is laid out a window at a time, and the window holds many more rows than are in view.
// The margin and the bars beside the lines draw something for each row in view, and both need the line
// it is of, so the rows are found once for both, and by where they are, not by looking at them all.

/// A row that may be in view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowInView {
    /// Which row of the laid-out lines it is.
    pub(super) row: usize,
    /// The line of the text it is of, counted from zero.
    pub(super) line: usize,
    /// Whether it is the first row of the line.
    pub(super) starts_line: bool,
}

#[cfg(test)]
thread_local! {
    /// Answers with every row, so that a test can hold what is drawn against it.
    static EVERY_ROW: Cell<bool> = const { Cell::new(false) };
}

impl RawTextField {
    /// The rows that may be in view, from top to bottom: every one that is, and a few on either side,
    /// since what is drawn beside a row can be taller than it. Empty for a field that has nothing to
    /// draw beside its rows, or no text.
    pub(super) fn rows_in_view(&self, layout: &LocalFieldLayout) -> Vec<RowInView> {
        if self.line_numbers.is_none() && self.line_bars.is_none() {
            return Vec::new();
        }
        let geometry = &layout.geometry;
        let Some(interaction) = geometry.interaction.as_ref() else {
            return Vec::new();
        };
        let count = geometry.visual_lines.len().min(interaction.lines.len());
        let lines = &interaction.lines[..count];

        let window_top = geometry.window.as_ref().map_or(0.0, |window| window.y_base);
        let text_top = layout.outline_top + layout.padding_top + layout.base_y - layout.scroll_y + window_top;
        let (clip_top, clip_height) = self.clip_rows(layout);
        // More than a number is taller than its row.
        let reach = layout.line_height + 4.0 * self.scaled_font_size(&self.text_style);
        let (top, bottom) = (clip_top - text_top - reach, clip_top + clip_height - text_top + reach);
        // Rows are stacked, so both ends of them only grow.
        let rows = lines.partition_point(|line| line.baseline - line.descent + line.line_gap * 0.5 < top)
            ..lines.partition_point(|line| line.baseline - line.ascent - line.line_gap * 0.5 < bottom);
        #[cfg(test)]
        let rows = if EVERY_ROW.get() { 0..count } else { rows };

        let value = self.controller.value();
        let text = value.snapshot();
        // The line of the row before, and its bytes: most rows are of it or of the next.
        let mut line = 0;
        let mut bytes = 0..0;
        let mut found = Vec::with_capacity(rows.len());
        for row in rows {
            let start = geometry.visual_lines[row].byte_start.min(text.len());
            if !bytes.contains(&start) {
                let next = if bytes.is_empty() {
                    None
                } else {
                    Some((line + 1, text.line_range(line + 1)))
                };
                (line, bytes) = next.filter(|(_, bytes)| bytes.contains(&start)).unwrap_or_else(|| {
                    // The first row, one past lines that are not shown, or the empty line at the end.
                    let line = text.byte_to_line(start);
                    (line, text.line_range(line))
                });
            }
            found.push(RowInView {
                row,
                line,
                starts_line: bytes.start == geometry.visual_lines[row].byte_start,
            });
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use aimer_cupid::draw_cmd::{DrawCommand, Rect as DrawRect, RenderTree};

    use super::super::embed_tests::Probe;
    use super::super::test_support::{dummy_build_context, field_config};
    use super::*;

    fn drawn(field: &RawTextField, ctx: &BuildContext<'_>) -> String {
        let tree = RenderTree::new();
        let root = tree.add_root(DrawRect::new(0.0, 0.0, 300.0, 400.0)).expect("a root");
        let node_context = tree.context(root).expect("the root's context");
        ctx.with_local_v2_paint_context(node_context, |ctx| {
            assert!(field.can_paint(ctx));
            field.paint(ctx);
        });
        let commands: Vec<DrawCommand> = tree.draw_list_snapshot(root).expect("drawn").commands.to_vec();
        format!("{commands:#?}")
    }

    /// A small generator (SplitMix64), so one seed is always one run.
    struct Random(u64);

    impl Random {
        fn below(&mut self, end: u64) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (z ^ (z >> 31)) % end
        }
    }

    /// Lines that wrap, short and empty ones, and blocks of lines shown as one tall widget.
    fn field(random: &mut Random) -> RawTextField {
        let mut text = String::new();
        for line in 0..120 + random.below(80) {
            match random.below(8) {
                0 => {}
                1 => text.push_str(&"many words that wrap ".repeat(1 + random.below(6) as usize)),
                // One, two or three lines that are not shown, after the one the widget stands on.
                2 => text.push_str(&format!(
                    "@{line} of\n{}@@ of lines",
                    "@@ a block\n".repeat(random.below(3) as usize)
                )),
                _ => text.push_str(&format!("line {line}")),
            }
            text.push('\n');
        }
        if random.below(2) == 0 {
            text.push_str("no line feed after this");
        }
        let mut config = field_config(TextEditingController::with_text(&text));
        config.max_lines = Some(6 + random.below(8) as usize);
        config.min_lines = Some(3);
        config.line_numbers = Some(LineNumbers::new());
        config.line_bars = Some(LineBars::new(2, |line, _| {
            Some(LineBar::new(Color::Rgba(line as u8, 1, 2, 255), 4))
        }));
        config.embedder = Some(TextEmbedder::new(|text, _| {
            let mut embeds = Vec::new();
            for (at, _) in text
                .match_indices('@')
                .filter(|(at, _)| text[..*at].ends_with('\n') && !text[*at..].starts_with("@@"))
            {
                let end = text[at..]
                    .find("of lines")
                    .map_or(text.len(), |found| at + found + "of lines".len());
                let height = 30.0 + (at % 7) as f32 * 20.0;
                embeds.push(TextEmbed::new(at..end, at as u64 + 1, move || {
                    Probe::new(height, Rc::default())
                }));
            }
            embeds
        }));
        let mut field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
        field.window_threshold = if random.below(2) == 0 { 1 } else { usize::MAX };
        field
    }

    /// Wherever a text is scrolled to, looking only at the rows in view draws what looking at every
    /// row does.
    #[test]
    fn the_rows_in_view_are_all_that_there_is_to_draw() {
        let ctx = dummy_build_context(300.0, 400.0);
        let mut left_out = 0;
        for seed in [1, 2, 3, 5, 8, 13] {
            let mut random = Random(seed);
            let field = field(&mut random);
            for _ in 0..2 {
                assert!(field.sync_paint_state(&ctx));
            }
            for step in 0..25 {
                if step > 0 {
                    field.scroll_vertical(random.below(900) as f32 - 450.0);
                }
                assert!(field.sync_paint_state(&ctx));
                let layout = field.local_v2_layout(&ctx).expect("laid out");
                let rows = field.rows_in_view(&layout);
                let text = field.controller.value().snapshot();
                for row in &rows {
                    let start = layout.geometry.visual_lines[row.row].byte_start;
                    let line = text.byte_to_line(start.min(text.len()));
                    let should = RowInView {
                        row: row.row,
                        line,
                        starts_line: text.line_to_byte(line) == start,
                    };
                    assert_eq!(*row, should, "seed {seed}, step {step}");
                }
                left_out += layout.geometry.visual_lines.len() - rows.len();

                let is = drawn(&field, &ctx);
                EVERY_ROW.set(true);
                let should = drawn(&field, &ctx);
                EVERY_ROW.set(false);
                assert!(
                    is == should,
                    "seed {seed}, step {step}: something in view was not drawn"
                );
            }
        }
        assert!(
            left_out > 5_000,
            "premise: most rows are out of view, {left_out} were left out"
        );
    }
}
