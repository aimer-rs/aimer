use super::layout::LocalFieldLayout;
use super::*;

// Remembering the layout of a field, and the geometry of its text.
//
// A frame asks for it several times: whether the field can paint, where its caret and embeds go, how
// far it paints outside its box, and to paint it. Nothing changes from one to the next.
//
// Presses and keys are answered by the geometry that was asked for last, so what is remembered counts
// only while it is that one: asked for again after another, it is found again, which makes it the last.

/// Everything a layout or a geometry is made of that can change while the element lives. The rest of what the element
/// was configured with cannot, and an element that is rebuilt remembers nothing.
#[derive(Clone, Debug, PartialEq)]
struct LayoutKey {
    /// What text measures for: another once fonts or anything else changes how it is laid out.
    text_epoch: u64,
    scale: u32,
    constraint: [u32; 4],
    parent: [u32; 2],
    visible: Option<[u32; 4]>,
    revision: u64,
    cursor: usize,
    anchor: Option<usize>,
    /// While the button is held, what is embedded is decided by where the press landed.
    drag: Option<usize>,
    language: Option<aimer_cupid::font::TextLanguage>,
    composing: bool,
    /// Each chooses a decoration, and focus also whether the cursor counts as being anywhere.
    hovered: bool,
    focused: bool,
    scroll: [u32; 2],
    reveal_caret: bool,
    /// The lines a windowed text is laid out for, and the version of the heights they are placed by.
    window: Option<((usize, usize), u64)>,
    /// Who styles the text, embeds widgets in it, and labels it: zero for no one.
    decorators: [u64; 3],
    /// Which embedded widgets there are, whose heights the text is laid out around.
    embeds: u64,
}

/// A layout and what it was made of.
pub(super) struct LayoutMemo {
    key: LayoutKey,
    layout: Rc<LocalFieldLayout>,
}

/// A geometry of the text, the width it was found for, and what it was made of.
pub(super) struct GeometryMemo {
    key: LayoutKey,
    width: u32,
    geometry: Rc<EditableGeometry>,
}

#[cfg(test)]
thread_local! {
    /// How many layouts were made, so that a test can tell one that was remembered.
    static LAYOUTS: Cell<usize> = const { Cell::new(0) };
    /// The same for the geometry of the text.
    static GEOMETRIES: Cell<usize> = const { Cell::new(0) };
}

impl RawTextField {
    fn layout_key(&self, ctx: &BuildContext) -> LayoutKey {
        let constraint = ctx.box_constraint;
        LayoutKey {
            text_epoch: aimer_widget::text_layout_epoch(),
            scale: ctx.device_scale.to_bits(),
            constraint: [
                constraint.min_width,
                constraint.min_height,
                constraint.max_width,
                constraint.max_height,
            ]
            .map(f32::to_bits),
            parent: [ctx.parent_size.width.to_bits(), ctx.parent_size.height.to_bits()],
            visible: ctx
                .visible_rect()
                .map(|(x, y, width, height)| [x, y, width, height].map(f32::to_bits)),
            revision: self.controller.revision(),
            cursor: self.cursor.offset(),
            anchor: self.cursor.selection_anchor(),
            drag: self.drag_key(),
            language: self.controller.input_language(),
            composing: self.is_composing(),
            hovered: self.is_hovered(),
            focused: self.is_focused(),
            scroll: [self.scroll_x.get().to_bits(), self.scroll_y.get().to_bits()],
            reveal_caret: self.reveal_caret.get(),
            window: self.window_signature(),
            decorators: [
                highlighter_id(self.effective_highlighter()),
                embedder_id(self.effective_embedder()),
                self.inlay_signature(),
            ],
            embeds: self.embeds.heights_version(),
        }
    }

    /// Where every line and character of the text is, in a content box `content_width` wide. Found once
    /// for as long as nothing it depends on changes, so `ctx` is the field's own for everyone who asks.
    pub(super) fn editable_geometry(&self, ctx: &BuildContext, content_width: f32) -> Rc<EditableGeometry> {
        let width = content_width.to_bits();
        let key = self.layout_key(ctx);
        if let Some(memo) = self.geometry_memo.borrow().as_ref()
            && memo.width == width
            && memo.key == key
            && self.geometry_cache.is_latest(&memo.geometry)
        {
            return Rc::clone(&memo.geometry);
        }
        #[cfg(test)]
        GEOMETRIES.set(GEOMETRIES.get() + 1);
        let geometry = self.compute_editable_geometry(ctx, content_width);
        // As for a layout: finding it can move the scroll and choose the lines of the window.
        let key = self.layout_key(ctx);
        *self.geometry_memo.borrow_mut() = Some(GeometryMemo {
            key,
            width,
            geometry: Rc::clone(&geometry),
        });
        geometry
    }

    /// Where the parts of the field are, for painting it into a retained list: `None` when it cannot
    /// be. Made once for as long as nothing it depends on changes.
    pub(super) fn local_v2_layout(&self, ctx: &BuildContext) -> Option<Rc<LocalFieldLayout>> {
        let key = self.layout_key(ctx);
        if let Some(memo) = self.layout_memo.borrow().as_ref()
            && memo.key == key
            && self.geometry_cache.is_latest(&memo.layout.geometry)
        {
            return Some(Rc::clone(&memo.layout));
        }
        #[cfg(test)]
        LAYOUTS.set(LAYOUTS.get() + 1);
        let layout = Rc::new(self.compute_local_v2_layout(ctx)?);
        // Laying a window out can move the scroll, to keep what is on screen where it is, and choose
        // the lines of the window: it is the layout for what those are now.
        let key = self.layout_key(ctx);
        *self.layout_memo.borrow_mut() = Some(LayoutMemo {
            key,
            layout: Rc::clone(&layout),
        });
        Some(layout)
    }
}

#[cfg(test)]
mod tests {
    use super::super::embed_tests::Probe;
    use super::super::test_support::{commit, dummy_build_context, field_config};
    use super::*;

    /// 90 lines, each sixth of which is shown as a widget unless the cursor is in it.
    fn field(windowed: bool, max_lines: Option<usize>) -> RawTextField {
        let text: String = (0..90)
            .map(|line| {
                if line % 6 == 2 {
                    format!("@{line}\n")
                } else {
                    format!("line {line} with words that wrap in a narrow field\n")
                }
            })
            .collect();
        let mut config = field_config(TextEditingController::with_text(&text));
        config.max_lines = max_lines;
        config.min_lines = Some(3);
        config.embedder = Some(TextEmbedder::new(|text, context| {
            let mut start = 0;
            let mut embeds = Vec::new();
            for line in text.split_inclusive('\n') {
                let range = start..start + line.trim_end_matches('\n').len();
                start += line.len();
                if let Some(number) = line
                    .trim_end()
                    .strip_prefix('@')
                    .and_then(|number| number.parse::<u64>().ok())
                    && !context.is_active(&range)
                {
                    embeds.push(TextEmbed::new(range, number + 1, || Probe::new(40.0, Rc::default())));
                }
            }
            embeds
        }));
        let mut field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
        field.window_threshold = if windowed { 1 } else { usize::MAX };
        let _ = field.on_event(&ElementEvent::FocusGained);
        field
    }

    #[test]
    fn a_frame_that_changes_nothing_lays_the_field_out_once() {
        for windowed in [false, true] {
            let field = field(windowed, Some(8));
            let ctx = dummy_build_context(300.0, 400.0);
            for _ in 0..3 {
                assert!(field.sync_paint_state(&ctx));
            }
            assert!(field.scroll_vertical(120.0), "premise: there is somewhere to scroll to");
            let before = LAYOUTS.get();

            assert!(field.can_paint(&ctx));
            assert!(field.sync_paint_state(&ctx));
            assert!(field.can_paint(&ctx));
            let _ = field.paint_outsets(&ctx);

            assert_eq!(LAYOUTS.get() - before, 1, "windowed: {windowed}");
        }
    }

    #[test]
    fn a_frame_that_changes_nothing_finds_the_geometry_once() {
        for windowed in [false, true] {
            let field = field(windowed, Some(8));
            let ctx = dummy_build_context(300.0, 400.0);
            for _ in 0..3 {
                assert!(field.sync_paint_state(&ctx));
            }
            assert!(field.scroll_vertical(120.0), "premise: there is somewhere to scroll to");
            let before = GEOMETRIES.get();

            assert!(field.can_paint(&ctx));
            assert!(field.sync_paint_state(&ctx));
            let _ = field.paint_outsets(&ctx);
            let _ = field.computed_size(&ctx);

            assert_eq!(GEOMETRIES.get() - before, 1, "windowed: {windowed}");
        }
    }

    /// A press is resolved against the geometry that was asked for last, which has to be the one on
    /// screen even when the field was measured at another width in between.
    #[test]
    fn a_layout_asked_for_again_is_the_one_presses_are_read_against() {
        for windowed in [false, true] {
            let field = field(windowed, Some(8));
            let (ctx, narrow) = (dummy_build_context(300.0, 400.0), dummy_build_context(180.0, 400.0));
            for _ in 0..3 {
                assert!(field.sync_paint_state(&ctx));
            }
            let _ = field.local_v2_layout(&ctx);

            let _ = field.computed_size(&narrow);
            let layout = field.local_v2_layout(&ctx).expect("laid out");

            let latest = field.geometry_cache.latest().expect("found");
            assert!(Rc::ptr_eq(&latest, &layout.geometry), "windowed: {windowed}");
        }
    }

    #[test]
    fn a_widget_that_was_let_go_of_is_laid_out_around_anew() {
        let field = field(false, None);
        let ctx = dummy_build_context(300.0, 4000.0);
        assert!(field.sync_paint_state(&ctx));
        let _ = field.local_v2_layout(&ctx);
        let before = LAYOUTS.get();

        field.embeds.publish(Vec::new());
        field.embeds.sync();
        assert_eq!(field.embeds.len(), 0, "premise: the widgets are gone");
        let _ = field.local_v2_layout(&ctx);

        assert_eq!(LAYOUTS.get() - before, 1);
        assert!(field.embeds.len() > 0, "the widgets that are shown exist");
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

    /// Whatever happens to a field, the layout it remembers is the one it would make.
    #[test]
    fn a_remembered_layout_is_the_one_that_would_be_made() {
        let mut remembered = 0;
        for seed in [1, 2, 3, 5, 8, 13, 21, 34] {
            let mut random = Random(seed);
            let field = field(random.below(2) == 0, [None, Some(8)][random.below(2) as usize]);
            let contexts = [(300.0, 400.0), (180.0, 400.0), (300.0, 200.0)]
                .map(|(width, height)| dummy_build_context(width, height));
            let mut width = 0;
            for step in 0..60 {
                let operation = random.below(10);
                match operation {
                    0..=2 => {
                        field.scroll_vertical(random.below(600) as f32 - 300.0);
                    }
                    3 => {
                        let _ = field.on_event(&commit("x\n"));
                    }
                    4 => {
                        let at = random.below(field.controller.value().len() as u64) as usize;
                        field.controller.select_bytes(at, at);
                    }
                    5 => field.set_hovered(random.below(2) == 0),
                    6 => {
                        let event = if field.is_focused() {
                            ElementEvent::FocusLost
                        } else {
                            ElementEvent::FocusGained
                        };
                        let _ = field.on_event(&event);
                    }
                    7 => width = random.below(3) as usize,
                    // Measured at another width, by a parent that then settles on this one.
                    8 => {
                        let _ = field.computed_size(&contexts[random.below(3) as usize]);
                    }
                    // A frame with nothing new.
                    _ => {}
                }
                let ctx = &contexts[width];
                for ask in 0..3 {
                    let before = LAYOUTS.get();
                    let is = field.local_v2_layout(ctx);
                    remembered += usize::from(LAYOUTS.get() == before);
                    if let Some(is) = &is {
                        let fresh = field.compute_editable_geometry(ctx, is.content_width);
                        assert!(
                            Rc::ptr_eq(&fresh, &is.geometry),
                            "seed {seed}, step {step} (operation {operation}), ask {ask}: a geometry out of date"
                        );
                    }
                    let should = field.compute_local_v2_layout(ctx);
                    let same = match (&is, &should) {
                        (Some(is), Some(should)) => is.is_same_as(should),
                        (is, should) => is.is_none() && should.is_none(),
                    };
                    assert!(
                        same,
                        "seed {seed}, step {step} (operation {operation}), ask {ask}: a layout out of date"
                    );
                    if ask == 1 {
                        field.sync_paint_state(ctx);
                    }
                }
            }
        }
        assert!(
            remembered > 400,
            "premise: most asks are answered from memory, {remembered} were"
        );
    }
}
