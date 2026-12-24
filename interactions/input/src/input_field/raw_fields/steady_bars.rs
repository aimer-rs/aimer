use std::collections::HashMap;

use super::*;

// The bars of a line that follow from the text and the caret alone (`LineBars::steady`), kept from one
// drawing to the next: a scroll draws the same lines again and again, a little further up.

/// The bars that lines answered with.
#[derive(Default)]
pub(super) struct SteadyBars {
    /// The revision of the text and the selection, and where the caret was, that they were asked for.
    asked_for: (u64, HighlightContext),
    /// The bars of every line, one after the other, and which of them are of which line.
    bars: Vec<LineBar>,
    lines: HashMap<usize, Range<usize>, aimer_cupid::utilities::IdBuildHasher>,
}

impl SteadyBars {
    /// The most lines that are kept. A text is scrolled through a screen or two at a time, and one that
    /// is read from end to end is not kept whole.
    const MOST_LINES: usize = 4096;

    /// Forgets what was kept for another text or another caret.
    pub(super) fn keep_for(&mut self, revision: u64, context: &HighlightContext) {
        if self.asked_for.0 != revision || self.asked_for.1 != *context {
            self.asked_for = (revision, context.clone());
            self.forget();
        }
    }

    /// Puts the bars of `line` at the end of `list`, which `ask` does if they are not known.
    pub(super) fn extend_with(&mut self, line: usize, list: &mut Vec<LineBar>, ask: impl FnOnce(&mut Vec<LineBar>)) {
        if let Some(known) = self.lines.get(&line) {
            list.extend_from_slice(&self.bars[known.clone()]);
            return;
        }
        let before = list.len();
        ask(list);
        if self.lines.len() >= Self::MOST_LINES {
            self.forget();
        }
        let start = self.bars.len();
        self.bars.extend_from_slice(&list[before.min(list.len())..]);
        self.lines.insert(line, start..self.bars.len());
    }

    fn forget(&mut self) {
        self.bars.clear();
        self.lines.clear();
    }
}

#[cfg(test)]
mod tests {
    use aimer_cupid::draw_cmd::{DrawCommand, Rect as DrawRect, RenderTree};

    use super::super::test_support::{commit, dummy_build_context, field_config};
    use super::*;

    fn text() -> String {
        (0..200)
            .map(|line| format!("{}line {line}\n", "    ".repeat(line % 5)))
            .collect()
    }

    fn field(controller: &TextEditingController, bars: LineBars) -> RawTextField {
        let mut config = field_config(controller.clone());
        config.max_lines = Some(8);
        config.min_lines = Some(3);
        config.line_bars = Some(bars);
        let field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
        let _ = field.on_event(&ElementEvent::FocusGained);
        field
    }

    /// One frame of the field: every fill it draws, as text.
    fn drawn(field: &RawTextField, ctx: &BuildContext<'_>) -> Vec<String> {
        assert!(field.sync_paint_state(ctx));
        let tree = RenderTree::new();
        let root = tree.add_root(DrawRect::new(0.0, 0.0, 300.0, 400.0)).expect("a root");
        let node_context = tree.context(root).expect("the root's context");
        ctx.with_local_v2_paint_context(node_context, |ctx| {
            assert!(field.can_paint(ctx));
            field.paint(ctx);
        });
        let commands: Vec<DrawCommand> = tree.draw_list_snapshot(root).expect("drawn").commands.to_vec();
        commands.iter().map(|command| format!("{command:?}")).collect()
    }

    /// Guides that follow the text and the caret, as an editor's do.
    fn guides(controller: &TextEditingController) -> impl Fn(usize, &HighlightContext, &mut Vec<LineBar>) + 'static {
        let controller = controller.clone();
        move |line, context, bars| {
            let text = controller.value().snapshot();
            let range = text.line_range(line);
            let held = context.is_active(&range);
            let indent = text.slice(range).bytes().take_while(|&byte| byte == b' ').count();
            for level in 0..indent / 4 {
                bars.push(LineBar::new(
                    Color::Rgba(level as u8, u8::from(held), 7, 255),
                    level as u32 * 9,
                ));
            }
        }
    }

    #[test]
    fn a_scroll_asks_only_the_function_that_is_not_steady_about_a_line_again() {
        let controller = TextEditingController::with_text(&text());
        let (steady, live) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (steady_asked, live_asked) = (Rc::clone(&steady), Rc::clone(&live));
        let bars = LineBars::many(2, move |_, _, _| live_asked.set(live_asked.get() + 1))
            .steady(move |_, _, _| steady_asked.set(steady_asked.get() + 1));
        let field = field(&controller, bars);
        let ctx = dummy_build_context(300.0, 400.0);
        for _ in 0..3 {
            drawn(&field, &ctx);
        }
        let asked = |field: &RawTextField| {
            let before = (steady.get(), live.get());
            drawn(field, &ctx);
            (steady.get() - before.0, live.get() - before.1)
        };

        assert!(field.scroll_vertical(3.0), "premise: there is somewhere to scroll to");
        asked(&field);
        assert!(field.scroll_vertical(-1.0));
        let (steady_again, live_again) = asked(&field);
        assert_eq!(steady_again, 0, "the lines were asked about before");
        assert!(live_again >= 8, "{live_again}");

        controller.select_bytes(5, 5);
        assert!(asked(&field).0 >= 8, "the caret moved");
        let _ = field.on_event(&commit("x"));
        assert!(asked(&field).0 >= 8, "the text changed");
        let _ = field.on_event(&ElementEvent::FocusLost);
        assert!(asked(&field).0 >= 8, "there is no caret without focus");
        assert_eq!(asked(&field).0, 0, "nothing changed");
    }

    #[test]
    fn steady_bars_are_under_the_others_of_their_line() {
        let controller = TextEditingController::with_text("only");
        let bar = |red| LineBar::new(Color::Rgba(red, 0, 0, 255), 0);
        let bars = LineBars::new(2, move |_, _| Some(bar(200))).steady(move |_, _, bars| bars.push(bar(100)));
        let field = field(&controller, bars);
        let ctx = dummy_build_context(300.0, 400.0);
        let kept = drawn(&field, &ctx);
        assert_eq!(
            kept,
            drawn(&field, &ctx),
            "kept bars are drawn as those that were asked for"
        );

        let both = LineBars::many(2, move |_, _, bars| bars.extend([bar(100), bar(200)]));
        assert_eq!(kept, drawn(&self::field(&controller, both), &ctx));
    }

    #[test]
    fn a_text_read_from_end_to_end_is_not_kept_whole() {
        let mut kept = SteadyBars::default();
        for line in 0..SteadyBars::MOST_LINES * 2 + 10 {
            let mut list = Vec::new();
            kept.extend_with(line, &mut list, |list| {
                list.push(LineBar::new(Color::Rgba(1, 2, 3, 4), line as u32))
            });
            assert_eq!(list, [LineBar::new(Color::Rgba(1, 2, 3, 4), line as u32)]);
            assert!(kept.lines.len() <= SteadyBars::MOST_LINES && kept.bars.len() <= SteadyBars::MOST_LINES);
        }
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

    /// Whatever is done to the field, bars that are kept are drawn as bars that are asked for each time.
    #[test]
    fn steady_bars_are_drawn_as_bars_that_are_asked_for_each_time() {
        let ctx = dummy_build_context(300.0, 400.0);
        for seed in [1, 2, 3, 5, 8, 13] {
            let mut random = Random(seed);
            let (one, other) = (
                TextEditingController::with_text(&text()),
                TextEditingController::with_text(&text()),
            );
            let fields = [
                (field(&one, LineBars::many(2, |_, _, _| {}).steady(guides(&one))), one),
                (field(&other, LineBars::many(2, guides(&other))), other),
            ];
            for step in 0..60 {
                let (operation, amount) = (random.below(7), random.below(1000));
                let [is, should] = [0, 1].map(|which| {
                    let (field, controller) = &fields[which];
                    match operation {
                        0..=2 => {
                            field.scroll_vertical(amount as f32 - 500.0);
                        }
                        3 => {
                            let _ = field.on_event(&commit(if amount % 2 == 0 { "\n    " } else { "x" }));
                        }
                        4 => {
                            let at = amount as usize % controller.value().len();
                            controller.select_bytes(at, at);
                        }
                        // The text changed by something else, such as a formatter, which needs no focus.
                        5 => {
                            let line = controller.value().snapshot().line_to_byte(amount as usize % 200);
                            controller.replace_range(line..line, "    ");
                        }
                        _ => {
                            let event = if field.is_focused() {
                                ElementEvent::FocusLost
                            } else {
                                ElementEvent::FocusGained
                            };
                            let _ = field.on_event(&event);
                        }
                    }
                    drawn(field, &ctx)
                });
                assert_eq!(is, should, "seed {seed}, step {step} (operation {operation})");
            }
        }
    }
}
