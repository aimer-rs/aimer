//! Widgets embedded in the lines of a field: the box reserved for each one, where
//! its widget is placed, and when it comes and goes.

use std::cell::Cell;
use std::rc::Rc;

use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_events::element::ElementEvent;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, Drawable, Element, EventDispatcher, EventElement, FocusNode, LayoutElement, RawFocusable, Rebuildable,
    VisitorElement, Widget,
};

use super::test_support::{commit, dummy_build_context, field_config};
use super::{RawTextField, RawTextFieldHost};
use crate::TextEditingController;
use crate::input_field::caret::CaretBlink;
use crate::input_field::embed::{TextEmbed, TextEmbedder};
use crate::input_field::highlight::HighlightContext;

/// An embedded widget that is `height` tall at any width, notes the size it is
/// updated at, and counts the presses it receives.
#[derive(Clone)]
pub(super) struct Probe {
    height: f32,
    updated_at: Rc<Cell<(f32, f32)>>,
    presses: Rc<Cell<u32>>,
    /// Whether the widget consumes a press, as a button does, or only watches it
    /// and acts on the tap, as a gesture recogniser does.
    consumes: bool,
    /// Whether the widget consumes a release, as a button does when it completes
    /// a tap.
    consumes_release: bool,
    /// Whether it was pressed and not yet released: a button completes the tap it began, and has
    /// nothing to do with a release that ends a press made elsewhere.
    armed: Rc<Cell<bool>>,
    /// Pointer events above this height, in the field's space, are not for the widget: a widget is
    /// only given the events over it, which a probe that has no bounds of its own cannot tell.
    only_below: Rc<Cell<f32>>,
}

impl Probe {
    pub(super) fn new(height: f32, updated_at: Rc<Cell<(f32, f32)>>) -> Self {
        Self {
            height,
            updated_at,
            presses: Rc::default(),
            consumes: true,
            consumes_release: false,
            armed: Rc::default(),
            only_below: Rc::default(),
        }
    }
}

impl Widget for Probe {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        ProbeElement {
            height: self.height,
            updated_at: self.updated_at,
            presses: self.presses,
            consumes: self.consumes,
            consumes_release: self.consumes_release,
            armed: self.armed,
            only_below: self.only_below,
        }
        .boxed()
    }
}

struct ProbeElement {
    height: f32,
    updated_at: Rc<Cell<(f32, f32)>>,
    presses: Rc<Cell<u32>>,
    consumes: bool,
    consumes_release: bool,
    armed: Rc<Cell<bool>>,
    only_below: Rc<Cell<f32>>,
}

impl Drawable for ProbeElement {
    fn update(&self, ctx: &BuildContext) {
        self.updated_at.set((ctx.parent_size.width, ctx.parent_size.height));
    }
}

impl VisitorElement for ProbeElement {}

impl Element for ProbeElement {
    fn name(&self) -> &'static str {
        "ProbeEmbed"
    }
}

impl EventElement for ProbeElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedTarget
    }

    fn on_event(&self, event: &aimer_events::element::ElementEvent) -> aimer_widget::EventResult {
        if let aimer_events::element::ElementEvent::PointerDown(info)
        | aimer_events::element::ElementEvent::PointerUp(info) = event
            && info.pos.y < self.only_below.get()
        {
            return aimer_widget::EventResult::ignored();
        }
        if matches!(event, aimer_events::element::ElementEvent::PointerDown(_)) {
            self.presses.set(self.presses.get() + 1);
            self.armed.set(true);
            if self.consumes {
                return aimer_widget::EventResult::consumed();
            }
        }
        if self.consumes_release
            && matches!(event, aimer_events::element::ElementEvent::PointerUp(_))
            && self.armed.replace(false)
        {
            return aimer_widget::EventResult::consumed();
        }
        aimer_widget::EventResult::ignored()
    }
}
impl Rebuildable for ProbeElement {}

impl LayoutElement for ProbeElement {
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.computed_size(ctx)
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize {
            width: ctx.box_constraint.max_width,
            height: self.height,
        }
    }
}

const TEXT: &str = "title\n```\ncode\n```\nafter";
const BLOCK: std::ops::Range<usize> = 6..18;

/// Embeds the fenced block while the cursor is not in it.
fn block_embedder(height: f32, updated_at: Rc<Cell<(f32, f32)>>) -> TextEmbedder {
    TextEmbedder::new(move |text, context| {
        assert_eq!(&text[BLOCK], "```\ncode\n```");
        if context.is_active(&BLOCK) {
            return Vec::new();
        }
        let probe = Probe::new(height, Rc::clone(&updated_at));
        vec![TextEmbed::new(BLOCK, 7, move || probe.clone())]
    })
}

/// The stand-in for the caret's element that a host is made with.
pub(super) fn caret_stub() -> AnyElement {
    ProbeElement {
        height: 1.0,
        updated_at: Rc::default(),
        presses: Rc::default(),
        consumes: true,
        consumes_release: false,
        armed: Rc::default(),
        only_below: Rc::default(),
    }
    .boxed()
}

fn host(
    embedder: Option<TextEmbedder>,
    controller: TextEditingController,
) -> (RawTextFieldHost, BuildContext<'static>) {
    let mut config = field_config(controller);
    config.embedder = embedder;
    let field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
    // The cursor only counts as being somewhere in a field that has focus.
    let _ = field.on_event(&aimer_events::element::ElementEvent::FocusGained);
    let context = dummy_build_context(400.0, 600.0);
    let caret = ProbeElement {
        height: 1.0,
        updated_at: Rc::default(),
        presses: Rc::default(),
        consumes: true,
        consumes_release: false,
        armed: Rc::default(),
        only_below: Rc::default(),
    }
    .boxed();
    (RawTextFieldHost::new(field, caret), context)
}

fn unbounded(mut context: BuildContext<'static>) -> BuildContext<'static> {
    context.box_constraint.max_height = 1_000_000.0;
    context
}

#[test]
fn an_embed_reserves_a_full_width_box_as_tall_as_its_widget() {
    let (plain, context) = host(None, TextEditingController::with_text(TEXT));
    let (embedded, _) = host(
        Some(block_embedder(60.0, Rc::default())),
        TextEditingController::with_text(TEXT),
    );
    let context = unbounded(context);

    let plain_height = plain.computed_size(&context).height;
    let embedded_height = embedded.computed_size(&context).height;

    // Three source lines become one 60 px line. The box stands on its baseline, so
    // the line also keeps the descent of the text under it, a few pixels of
    // margin below the widget.
    let line = (plain_height - 8.0) / 5.0;
    let expected = 8.0 + 2.0 * line + 60.0;
    assert!(
        embedded_height >= expected - 1.0 && embedded_height <= expected + 6.0,
        "{embedded_height} vs {expected}"
    );
    assert_eq!(embedded.field.controller.text(), TEXT, "the text itself is untouched");
}

#[test]
fn the_widget_is_placed_over_its_box_and_updated_at_its_size() {
    let updated_at = Rc::new(Cell::new((0.0, 0.0)));
    let (host, context) = host(
        Some(block_embedder(60.0, Rc::clone(&updated_at))),
        TextEditingController::with_text(TEXT),
    );
    let context = unbounded(context);
    assert!(host.sync_paint_state(&context));

    let (offset, size) = host.field.embeds.placement_of(7).expect("the embedded widget exists");

    assert!(
        (size.height - 60.0).abs() < 0.5 && (size.width - 392.0).abs() < 0.5,
        "{size:?}"
    );
    assert!(
        (offset.x - 4.0).abs() < 0.5,
        "it starts at the content's left edge: {offset:?}"
    );
    assert!(
        offset.y > 4.0 + 10.0 && offset.y < 4.0 + 40.0,
        "below the title line: {offset:?}"
    );
    host.update(&context);
    let seen = updated_at.get();
    assert!(
        (seen.0 - 392.0).abs() < 0.5 && (seen.1 - 60.0).abs() < 0.5,
        "updated at {seen:?}"
    );
}

#[test]
fn the_embed_is_a_child_of_the_host() {
    let (host, context) = host(
        Some(block_embedder(60.0, Rc::default())),
        TextEditingController::with_text(TEXT),
    );
    let context = unbounded(context);
    assert!(host.sync_paint_state(&context));

    let mut children = 0;
    host.visit_children(&mut |_| children += 1);
    let mut hit_targets = 0;
    host.hit_test_children(&mut |_| hit_targets += 1);

    assert_eq!(children, 2, "the caret and the embed");
    assert_eq!(hit_targets, 1, "and only the embed is a target");
}

/// A widget that notes, in `log`, that it was updated or visited, under `name`: what tells which of two
/// widgets is drawn first, and so which is drawn over the other.
#[derive(Clone)]
struct Logged {
    name: &'static str,
    log: Rc<std::cell::RefCell<Vec<&'static str>>>,
}

impl Widget for Logged {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        LoggedElement {
            name: self.name,
            log: self.log,
        }
        .boxed()
    }
}

struct LoggedElement {
    name: &'static str,
    log: Rc<std::cell::RefCell<Vec<&'static str>>>,
}

impl Drawable for LoggedElement {
    fn update(&self, _ctx: &BuildContext) {
        self.log.borrow_mut().push(self.name);
    }
}

impl VisitorElement for LoggedElement {}
impl EventElement for LoggedElement {}
impl Rebuildable for LoggedElement {}

impl Element for LoggedElement {
    fn name(&self) -> &'static str {
        self.name
    }
}

impl LayoutElement for LoggedElement {
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.computed_size(ctx)
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize {
            width: ctx.box_constraint.max_width,
            height: 60.0,
        }
    }
}

#[test]
fn the_caret_is_drawn_over_the_embeds_so_what_hangs_from_it_is_not_covered_by_one() {
    // A completion menu hangs from the caret and reaches down over the lines below it, which may be a
    // rendered block: the widget of a block drawn after the caret would be on top of the menu.
    let log: Rc<std::cell::RefCell<Vec<&'static str>>> = Rc::default();
    let embedded = Logged {
        name: "embed",
        log: Rc::clone(&log),
    };
    let embedder = TextEmbedder::new(move |_, _| {
        let embedded = embedded.clone();
        vec![TextEmbed::new(BLOCK, 7, move || embedded.clone())]
    });
    let mut config = field_config(TextEditingController::with_text(TEXT));
    config.embedder = Some(embedder);
    let field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
    let caret = Logged {
        name: "caret",
        log: Rc::clone(&log),
    }
    .to_element(&dummy_build_context(400.0, 600.0));
    let host = RawTextFieldHost::new(field, caret);
    let context = unbounded(dummy_build_context(400.0, 600.0));
    assert!(host.sync_paint_state(&context));

    host.update(&context);
    let mut visited = Vec::new();
    host.visit_children(&mut |child| visited.push(child.name()));
    let mut structure = Vec::new();
    host.structural_children(&mut |child| structure.push(child.name()));

    assert_eq!(
        *log.borrow(),
        ["embed", "caret"],
        "the order they are updated in is the order they are drawn in"
    );
    // Each is held in a placement wrapper of its own, which is what the host has as a child.
    assert_eq!(visited, ["TextFieldEmbedPlacement", "TextFieldCaretPlacement"]);
    assert_eq!(
        structure.last().copied(),
        Some("TextFieldCaretPlacement"),
        "{structure:?}"
    );
}

#[test]
fn an_embed_goes_when_the_cursor_enters_its_block_and_returns_when_it_leaves() {
    let (host, context) = host(
        Some(block_embedder(60.0, Rc::default())),
        TextEditingController::with_text(TEXT),
    );
    let context = unbounded(context);
    assert!(host.sync_paint_state(&context));
    assert_eq!(host.field.embeds.len(), 1);

    let generation = aimer_widget::live_children_generation();
    host.field.cursor.set_offset(10);
    assert!(host.sync_paint_state(&context));
    assert_eq!(
        host.field.embeds.len(),
        0,
        "the block shows its source under the cursor"
    );
    assert!(
        aimer_widget::live_children_generation() > generation,
        "and the tree is told its children changed"
    );
    let source_height = host.field.computed_size(&context).height;

    host.field.cursor.set_offset(0);
    assert!(host.sync_paint_state(&context));
    assert_eq!(host.field.embeds.len(), 1, "it comes back with the cursor elsewhere");
    assert!(host.field.computed_size(&context).height < source_height + 30.0);
}

/// A field that does not wrap, whose first line is far wider than the field, and a fenced block after it.
fn wide_host(updated_at: Rc<Cell<(f32, f32)>>) -> (RawTextFieldHost, BuildContext<'static>) {
    let text = format!("{}\n```\ncode\n```\nafter", "x".repeat(300));
    let block = 301..313;
    assert_eq!(&text[block.clone()], "```\ncode\n```");
    let embedder = TextEmbedder::new(move |_, _| {
        let probe = Probe::new(60.0, Rc::clone(&updated_at));
        vec![TextEmbed::new(block.clone(), 7, move || probe.clone())]
    });
    let mut config = field_config(TextEditingController::with_text(text));
    config.embedder = Some(embedder);
    config.wrap = false;
    let field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
    let _ = field.on_event(&aimer_events::element::ElementEvent::FocusGained);
    let context = unbounded(dummy_build_context(400.0, 600.0));
    (RawTextFieldHost::new(field, caret_stub()), context)
}

#[test]
fn an_embed_moves_with_the_text_when_the_field_scrolls_sideways() {
    let (host, context) = wide_host(Rc::default());
    assert!(host.sync_paint_state(&context));
    let (still, _) = host.field.embeds.placement_of(7).expect("the embedded widget exists");
    assert!(
        (still.x - 4.0).abs() < 0.5,
        "unscrolled, it starts at the content's left edge: {still:?}"
    );
    let widest = host.field.geometry_cache.latest().expect("laid out").text_width;
    assert!(
        widest > 392.0 + 50.0,
        "the first line is wider than the field: {widest}"
    );

    host.field.scroll_x.set(50.0);
    assert!(host.sync_paint_state(&context));
    let (scrolled, size) = host.field.embeds.placement_of(7).expect("the embedded widget exists");

    assert!(
        (scrolled.x - (4.0 - 50.0)).abs() < 0.5,
        "it goes left with the text: {scrolled:?}"
    );
    assert!((scrolled.y - still.y).abs() < 0.5, "and stays on its line");
    assert!((size.width - 392.0).abs() < 0.5, "at the same width: {size:?}");
}

#[test]
fn an_embed_is_clipped_to_the_text_so_it_does_not_cover_what_is_beside_it() {
    let (host, context) = wide_host(Rc::default());
    host.field.scroll_x.set(50.0);
    assert!(host.sync_paint_state(&context));

    let (x, _, width, _) = host.field.embeds.clip_of(7).expect("the embedded widget exists");

    // The text's own box: the field's padding in from the left, as wide as the content.
    assert!(
        (x - 4.0).abs() < 0.5 && (width - 392.0).abs() < 0.5,
        "x {x}, width {width}"
    );
}

#[test]
fn a_press_beside_the_text_does_not_reach_an_embed_that_has_scrolled_under_it() {
    let (host, context) = wide_host(Rc::default());
    host.field.scroll_x.set(50.0);
    assert!(host.sync_paint_state(&context));
    let (offset, size) = host.field.embeds.placement_of(7).expect("the embedded widget exists");
    let middle = offset.y + size.height / 2.0;

    // The box starts 46 px left of the field, so it spans the 4 px padding on the left, which is
    // where a margin of line numbers would be: not part of the text, and not the embed's.
    assert!(!host.field.embeds.published_contains(2.0, middle), "in the margin");
    assert!(host.field.embeds.published_contains(10.0, middle), "in the text");
}

#[test]
fn a_field_without_focus_shows_every_embed() {
    let (host, context) = host(
        Some(block_embedder(60.0, Rc::default())),
        TextEditingController::with_text(TEXT),
    );
    let context = unbounded(context);
    host.field.cursor.set_offset(10);
    host.field.set_focused(false);

    assert!(host.sync_paint_state(&context));

    assert_eq!(host.field.embeds.len(), 1);
}

#[test]
fn a_fixed_height_needs_no_measuring() {
    let embedder = TextEmbedder::new(|_, context| {
        if context.is_active(&BLOCK) {
            return Vec::new();
        }
        vec![TextEmbed::new(BLOCK, 7, || Probe::new(999.0, Rc::default())).fixed_height(30.0)]
    });
    let (host, context) = host(Some(embedder), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    assert!(host.sync_paint_state(&context));

    let (_, size) = host.field.embeds.placement_of(7).unwrap();

    assert!(
        (size.height - 30.0).abs() < 0.5,
        "the widget says 999 but the embed says 30: {size:?}"
    );
}

#[test]
fn the_measured_height_follows_the_width_of_the_field() {
    let narrow_probe = Rc::new(Cell::new((0.0, 0.0)));
    let (narrow, context) = host(
        Some(block_embedder(60.0, Rc::clone(&narrow_probe))),
        TextEditingController::with_text(TEXT),
    );
    let mut narrow_context = unbounded(context);
    narrow_context.box_constraint.max_width = 200.0;
    narrow_context.parent_size.width = 200.0;

    assert!(narrow.sync_paint_state(&narrow_context));
    let (_, size) = narrow.field.embeds.placement_of(7).unwrap();

    assert!(
        (size.width - 192.0).abs() < 0.5,
        "the embed takes the width the field has: {size:?}"
    );
}

#[test]
fn a_highlighted_range_under_an_embed_is_dropped_and_the_embed_wins() {
    use aimer_text::{InlineBox, SpanStyle, StyledRange};

    use super::{EmbedBox, with_embed_boxes};

    let ranges: Rc<[StyledRange]> = Rc::from(vec![
        StyledRange::new(0..3, SpanStyle::new()),
        StyledRange::new(5..9, SpanStyle::new()),
        StyledRange::new(12..14, SpanStyle::new()),
    ]);
    let boxes = [EmbedBox {
        key: 1,
        range: 4..10,
        width: 100.0,
        height: 40.0,
        descent: 0.0,
    }];

    let merged = with_embed_boxes(Some(ranges), &boxes).unwrap();

    let spans: Vec<_> = merged
        .iter()
        .map(|styled| (styled.range.clone(), styled.style.inline_box.is_some()))
        .collect();
    assert_eq!(spans, [(0..3, false), (12..14, false), (4..10, true)]);
    let inline_box = merged.last().unwrap().style.inline_box.unwrap();
    assert_eq!(inline_box, InlineBox::new(99.99, 40.0));
}

#[test]
fn a_highlighted_range_that_reaches_into_an_embed_keeps_the_parts_outside_it() {
    use aimer_text::{SpanStyle, StyledRange};
    use aimer_widget::base::Color;

    use super::{EmbedBox, with_embed_boxes};

    // Told apart by their colours.
    let style = |shade: u8| SpanStyle::new().color(Color::Rgba(shade, 0, 0, 255));
    let ranges: Rc<[StyledRange]> = Rc::from(vec![
        StyledRange::new(0..6, style(1)),
        StyledRange::new(8..14, style(2)),
        StyledRange::new(1..30, style(3)),
        StyledRange::new(16..18, style(4)),
        StyledRange::new(40..60, style(5)),
    ]);
    let boxes = [
        EmbedBox {
            key: 1,
            range: 4..10,
            width: 100.0,
            height: 40.0,
            descent: 0.0,
        },
        EmbedBox {
            key: 2,
            range: 20..25,
            width: 100.0,
            height: 40.0,
            descent: 0.0,
        },
        EmbedBox {
            key: 3,
            range: 50..55,
            width: 100.0,
            height: 40.0,
            descent: 0.0,
        },
    ];

    let merged = with_embed_boxes(Some(ranges), &boxes).unwrap();

    let pieces: Vec<_> = merged
        .iter()
        .filter(|styled| styled.style.inline_box.is_none())
        .map(|styled| (styled.range.clone(), styled.style.color))
        .collect();
    let colour = |shade: u8| Some(Color::Rgba(shade, 0, 0, 255));
    assert_eq!(
        pieces,
        [
            (0..4, colour(1)),   // the start of a range that ends inside the first embed
            (10..14, colour(2)), // the end of one that starts inside it
            (1..4, colour(3)),   // a range through both: its part before the first embed,
            (10..20, colour(3)), // between the two,
            (25..30, colour(3)), // and after the second
            (16..18, colour(4)), // a range between embeds is whole
            (40..50, colour(5)), // one that holds a third embed is cut in two
            (55..60, colour(5)),
        ]
    );
    let boxes: Vec<_> = merged
        .iter()
        .filter(|styled| styled.style.inline_box.is_some())
        .map(|styled| styled.range.clone())
        .collect();
    assert_eq!(boxes, [4..10, 20..25, 50..55]);
    // Nothing is left that overlaps an embed, so the text is laid out with a box and not through one.
    for piece in merged.iter().filter(|styled| styled.style.inline_box.is_none()) {
        assert!(
            !boxes
                .iter()
                .any(|embed| piece.range.start < embed.end && embed.start < piece.range.end),
            "{:?}",
            piece.range
        );
    }
}

#[test]
fn embeds_that_cut_a_character_or_overlap_are_left_out() {
    let text = "é\nline two\nthree";
    let embedder = TextEmbedder::new(|_, _| {
        vec![
            TextEmbed::new(1..2, 1, || Probe::new(10.0, Rc::default())),
            TextEmbed::new(3..11, 2, || Probe::new(10.0, Rc::default())),
            TextEmbed::new(5..13, 3, || Probe::new(10.0, Rc::default())),
            TextEmbed::new(8..99, 4, || Probe::new(10.0, Rc::default())),
        ]
    });
    let (host, context) = host(Some(embedder), TextEditingController::with_text(text));
    let context = unbounded(context);

    assert!(host.sync_paint_state(&context));

    assert!(host.field.embeds.placement_of(2).is_some(), "the valid one is kept");
    for key in [1, 3, 4] {
        assert!(host.field.embeds.placement_of(key).is_none(), "embed {key} is invalid");
    }
    let _ = (Vec2d::default(), HighlightContext::default());
}

#[test]
fn a_press_on_an_embedded_widget_reaches_it_and_not_the_text() {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::{PointerButton, PointerInfo};

    let presses = Rc::new(Cell::new(0));
    let probe = Probe {
        presses: Rc::clone(&presses),
        ..Probe::new(60.0, Rc::default())
    };
    let embedder = TextEmbedder::new(move |_, context| {
        if context.is_active(&BLOCK) {
            return Vec::new();
        }
        let probe = probe.clone();
        vec![TextEmbed::new(BLOCK, 7, move || probe.clone())]
    });
    let (host, context) = host(Some(embedder), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    let embeds = Rc::clone(&host.field.embeds);
    let field_cursor = host.field.cursor.offset();
    let root = host.boxed();
    root.sync_paint_state(&context);
    root.update(&context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");

    let inside = Vec2d {
        x: offset.x + size.width / 2.0,
        y: offset.y + size.height / 2.0,
    };
    let result = aimer_widget::dispatch_event(
        root.as_ref(),
        inside,
        &ElementEvent::PointerDown(PointerInfo::mouse(inside, PointerButton::Primary)),
    );

    assert_eq!(
        presses.get(),
        1,
        "the press reached the embedded widget (placed at {offset:?} {size:?})"
    );
    assert!(result.is_consumed());
    let _ = field_cursor;
}

/// A copy button acts on the tap and only watches the press. The press itself must
/// not fall through to the text under the widget: it would start a selection and
/// put the cursor in the block, which swaps the widget for its source before the
/// tap completes. What a release does is covered by the click tests below.
#[test]
fn a_press_the_embedded_widget_does_not_consume_still_does_not_reach_the_text() {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::{PointerButton, PointerInfo};

    let presses = Rc::new(Cell::new(0));
    let probe = Probe {
        presses: Rc::clone(&presses),
        consumes: false,
        ..Probe::new(60.0, Rc::default())
    };
    let embedder = TextEmbedder::new(move |_, context| {
        if context.is_active(&BLOCK) {
            return Vec::new();
        }
        let probe = probe.clone();
        vec![TextEmbed::new(BLOCK, 7, move || probe.clone())]
    });
    let (host, context) = host(Some(embedder), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    let embeds = Rc::clone(&host.field.embeds);
    let controller = host.field.controller.clone();
    let root = host.boxed();
    root.sync_paint_state(&context);
    root.update(&context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
    let inside = Vec2d {
        x: offset.x + size.width / 2.0,
        y: offset.y + size.height / 2.0,
    };
    let (_, before_end) = controller.selection_graphemes();

    let result = aimer_widget::dispatch_event(
        root.as_ref(),
        inside,
        &ElementEvent::PointerDown(PointerInfo::mouse(inside, PointerButton::Primary)),
    );
    root.sync_paint_state(&context);

    assert!(
        result.is_consumed(),
        "the host claims it, so nothing above the text sees it"
    );
    assert_eq!(presses.get(), 1, "the widget still got to see the press");
    assert_eq!(
        controller.selection_graphemes().1,
        before_end,
        "the cursor did not move"
    );
    assert_eq!(embeds.len(), 1, "so the widget is still there for the tap");
}

/// Presses and releases at `y` over the embedded widget placed at key 7, as a
/// click does, and returns the cursor offset afterwards.
fn click_embed(
    host: RawTextFieldHost,
    context: &BuildContext<'static>,
    y_fraction: f32,
    release_x_shift: f32,
) -> (usize, usize) {
    click_embed_with(
        host,
        context,
        y_fraction,
        release_x_shift,
        aimer_events::pointer::PointerButton::Primary,
    )
}

/// [`click_embed`] with the button `button`.
fn click_embed_with(
    host: RawTextFieldHost,
    context: &BuildContext<'static>,
    y_fraction: f32,
    release_x_shift: f32,
    button: aimer_events::pointer::PointerButton,
) -> (usize, usize) {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::PointerInfo;

    let embeds = Rc::clone(&host.field.embeds);
    let controller = host.field.controller.clone();
    let root = host.boxed();
    root.sync_paint_state(context);
    root.update(context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
    let down = Vec2d {
        x: offset.x + size.width / 2.0,
        y: offset.y + size.height * y_fraction,
    };
    let up = Vec2d {
        x: down.x + release_x_shift,
        y: down.y,
    };

    let _ = aimer_widget::dispatch_event(
        root.as_ref(),
        down,
        &ElementEvent::PointerDown(PointerInfo::mouse(down, button)),
    );
    let _ = aimer_widget::dispatch_event(
        root.as_ref(),
        up,
        &ElementEvent::PointerUp(PointerInfo::mouse(up, button)),
    );
    root.sync_paint_state(context);
    (controller.selection_graphemes().1, embeds.len())
}

fn clickable_embedder(consumes_release: bool) -> TextEmbedder {
    let probe = Probe {
        consumes: false,
        consumes_release,
        ..Probe::new(60.0, Rc::default())
    };
    TextEmbedder::new(move |_, context| {
        if context.is_active(&BLOCK) {
            return Vec::new();
        }
        let probe = probe.clone();
        vec![TextEmbed::new(BLOCK, 7, move || probe.clone())]
    })
}

/// An embedded widget that takes the pointer cursor while the mouse is over it, as text with a link in it does. It does not
/// consume the move, so the field it is in sees it too. It has no bounds of its own, so it is told the height above which a move is not over it.
struct Pointing(Rc<Cell<f32>>);

impl Widget for Pointing {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        PointingElement(self.0).boxed()
    }
}

struct PointingElement(Rc<Cell<f32>>);

impl Drawable for PointingElement {}
impl VisitorElement for PointingElement {}
impl Rebuildable for PointingElement {}

impl Element for PointingElement {
    fn name(&self) -> &'static str {
        "PointingEmbed"
    }
}

impl EventElement for PointingElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedTarget
    }

    fn on_event(&self, event: &aimer_events::element::ElementEvent) -> aimer_widget::EventResult {
        if let aimer_events::element::ElementEvent::PointerMove(info) = event
            && info.pos.y >= self.0.get()
        {
            aimer_utils::cursor::set_cursor(aimer_utils::cursor::CursorIcon::Pointer);
        }
        aimer_widget::EventResult::ignored()
    }
}

impl LayoutElement for PointingElement {
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.computed_size(ctx)
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize {
            width: ctx.box_constraint.max_width,
            height: 60.0,
        }
    }
}

#[test]
fn the_pointer_cursor_an_embedded_widget_asks_for_is_not_replaced_by_the_text_cursor_of_the_field() {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::{PointerButton, PointerInfo};
    use aimer_utils::cursor::{Cursor, CursorIcon, restore_thread_cursor_handler, set_thread_cursor_handler};

    let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
    let recorded = Rc::clone(&requests);
    let previous = set_thread_cursor_handler(move |cursor| recorded.borrow_mut().push(cursor));

    let top = Rc::new(Cell::new(f32::MAX));
    let shared = Rc::clone(&top);
    let embedder = TextEmbedder::new(move |_, context| {
        if context.is_active(&BLOCK) {
            return Vec::new();
        }
        let top = Rc::clone(&shared);
        vec![TextEmbed::new(BLOCK, 7, move || Pointing(Rc::clone(&top)))]
    });
    let (host, context) = host(Some(embedder), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    let embeds = Rc::clone(&host.field.embeds);
    let root = host.boxed();
    root.sync_paint_state(&context);
    root.update(&context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
    top.set(offset.y);
    let on_embed = Vec2d {
        x: offset.x + size.width / 2.0,
        y: offset.y + size.height / 2.0,
    };
    let on_text = Vec2d { x: 4.0, y: 4.0 };
    let move_to = |at: Vec2d| {
        let _ = aimer_widget::dispatch_event(
            root.as_ref(),
            at,
            &ElementEvent::PointerMove(PointerInfo::mouse(at, PointerButton::Primary)),
        );
    };
    let last = || requests.borrow().last().cloned();

    move_to(on_text);
    assert_eq!(
        last(),
        Some(Cursor::Icon(CursorIcon::Text)),
        "over the text, the text cursor"
    );
    move_to(on_embed);
    assert_eq!(
        last(),
        Some(Cursor::Icon(CursorIcon::Pointer)),
        "over a widget that points, the pointer is the last word"
    );
    move_to(on_text);
    assert_eq!(
        last(),
        Some(Cursor::Icon(CursorIcon::Text)),
        "and the text cursor again off it"
    );

    restore_thread_cursor_handler(previous);
}

/// The widget has nothing to do with a click on its plain area, so the click is
/// the user asking to edit what it shows: the cursor goes to the source line that
/// matches where they clicked, and the widget gives way to the source.
#[test]
fn a_click_the_embedded_widget_does_not_handle_enters_its_source_at_the_line_clicked() {
    let block_lines = [6, 10, 15];
    for (fraction, expected) in [(0.1, block_lines[0]), (0.5, block_lines[1]), (0.9, block_lines[2])] {
        let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
        let context = unbounded(context);

        let (cursor, embeds) = click_embed(host, &context, fraction, 0.0);

        assert_eq!(cursor, expected, "a click {fraction} of the way down");
        assert_eq!(embeds, 0, "the source is shown under the cursor");
    }
}

#[test]
fn a_tap_the_embedded_widget_handles_does_not_enter_its_source() {
    let (host, context) = host(Some(clickable_embedder(true)), TextEditingController::with_text(TEXT));
    let context = unbounded(context);

    let (cursor, embeds) = click_embed(host, &context, 0.5, 0.0);

    assert_eq!(cursor, TEXT.chars().count(), "the cursor stayed where it was");
    assert_eq!(embeds, 1, "and the widget is still there");
}

/// A secondary click asks for a menu and a middle click for something of its own: neither asks to edit what the widget
/// shows, and moving the cursor there would scroll the text to the start of the block.
#[test]
fn only_a_primary_click_enters_the_source_of_an_embed() {
    use aimer_events::pointer::PointerButton;

    for button in [PointerButton::Secondary, PointerButton::Middle] {
        let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
        let context = unbounded(context);

        let (cursor, embeds) = click_embed_with(host, &context, 0.5, 0.0, button);

        assert_eq!(
            cursor,
            TEXT.chars().count(),
            "{button:?}: the cursor stayed where it was"
        );
        assert_eq!(embeds, 1, "{button:?}: and the widget is still there");
    }
}

/// Presses `pressed` on the embed `down` of the way down it, then releases the primary button `up` of the way down it,
/// `drift` to the side, and returns where the cursor is.
fn release_after(pressed: aimer_events::pointer::PointerButton, down: f32, up: f32, drift: f32) -> usize {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::{PointerButton, PointerInfo};

    let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    let embeds = Rc::clone(&host.field.embeds);
    let controller = host.field.controller.clone();
    let root = host.boxed();
    root.sync_paint_state(&context);
    root.update(&context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
    let at = |fraction: f32, shift: f32| Vec2d {
        x: offset.x + size.width / 2.0 + shift,
        y: offset.y + size.height * fraction,
    };
    let (down, up) = (at(down, 0.0), at(up, drift));

    let _ = aimer_widget::dispatch_event(
        root.as_ref(),
        down,
        &ElementEvent::PointerDown(PointerInfo::mouse(down, pressed)),
    );
    let _ = aimer_widget::dispatch_event(
        root.as_ref(),
        up,
        &ElementEvent::PointerUp(PointerInfo::mouse(up, PointerButton::Primary)),
    );
    controller.selection_graphemes().1
}

/// A menu that a right press opens takes the release of it, and the press of the click that closes it: the field is
/// left with the first press and the last release, which are not a click on anything.
#[test]
fn a_release_whose_own_press_went_to_a_menu_does_not_enter_an_embed() {
    use aimer_events::pointer::PointerButton;

    let untouched = TEXT.chars().count();
    assert_eq!(
        release_after(PointerButton::Secondary, 0.5, 0.5, 0.0),
        untouched,
        "after a right press, in the same place"
    );
    assert_eq!(
        release_after(PointerButton::Secondary, 0.2, 0.8, 0.0),
        untouched,
        "after a right press, elsewhere"
    );
    // A finger that rests opens the menu too, and the tap that closes it is somewhere else.
    assert_eq!(
        release_after(PointerButton::Primary, 0.2, 0.8, 0.0),
        untouched,
        "after a press that was held for a menu"
    );
}

#[test]
fn a_click_that_drifts_a_little_still_enters_an_embed() {
    use aimer_events::pointer::PointerButton;

    assert_ne!(
        release_after(PointerButton::Primary, 0.5, 0.5, 3.0),
        TEXT.chars().count()
    );
}

#[test]
fn a_press_that_is_released_elsewhere_is_not_a_click() {
    let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
    let context = unbounded(context);

    let (cursor, embeds) = click_embed(host, &context, 0.5, 5000.0);

    assert_eq!(cursor, TEXT.chars().count());
    assert_eq!(embeds, 1);
}

/// A press that landed on the text and is let go over an embedded widget belongs
/// to the text: the field must see the release, or it keeps believing the button is
/// down and extends a selection to wherever the pointer goes next.
#[test]
fn a_release_over_an_embed_ends_a_drag_that_began_on_the_text() {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::{PointerButton, PointerInfo};
    use aimer_widget::CaptureRequest;

    let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    let embeds = Rc::clone(&host.field.embeds);
    let root = host.boxed();
    root.sync_paint_state(&context);
    root.update(&context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
    let on_text = Vec2d { x: 4.0, y: 4.0 };
    let over_embed = Vec2d {
        x: offset.x + size.width / 2.0,
        y: offset.y + size.height / 2.0,
    };

    let down = aimer_widget::dispatch_event(
        root.as_ref(),
        on_text,
        &ElementEvent::PointerDown(PointerInfo::mouse(on_text, PointerButton::Primary)),
    );
    let CaptureRequest::Capture(pointer) = down.capture_request() else {
        panic!("the press on the text starts a drag: {:?}", down.capture_request());
    };
    let up = aimer_widget::dispatch_event(
        root.as_ref(),
        over_embed,
        &ElementEvent::PointerUp(PointerInfo::mouse(over_embed, PointerButton::Primary)),
    );

    assert_eq!(
        up.capture_request(),
        CaptureRequest::Release(pointer),
        "the release ended the drag"
    );
}

/// A widget that acts on its tap, such as a button, consumes the release, so the host never sees the
/// release that ends the press it noted. That note must not outlive the press: the next click on the
/// text would have its own release taken for the widget's, the field would never see it, and would
/// believe the button still down and extend a selection to wherever the pointer goes next.
#[test]
fn a_tap_the_widget_handles_does_not_leave_the_next_click_on_the_text_without_its_release() {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::{PointerButton, PointerInfo};
    use aimer_widget::CaptureRequest;

    let only_below = Rc::new(Cell::new(0.0));
    let probe = Probe {
        consumes: false,
        consumes_release: true,
        only_below: Rc::clone(&only_below),
        ..Probe::new(60.0, Rc::default())
    };
    let embedder = TextEmbedder::new(move |_, context| {
        if context.is_active(&BLOCK) {
            return Vec::new();
        }
        let probe = probe.clone();
        vec![TextEmbed::new(BLOCK, 7, move || probe.clone())]
    });
    let (host, context) = host(Some(embedder), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    let embeds = Rc::clone(&host.field.embeds);
    let root = host.boxed();
    root.sync_paint_state(&context);
    root.update(&context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
    only_below.set(offset.y);
    let on_embed = Vec2d {
        x: offset.x + size.width / 2.0,
        y: offset.y + size.height / 2.0,
    };
    let on_text = Vec2d { x: 4.0, y: 4.0 };
    let dispatch = |at: Vec2d, event: ElementEvent| aimer_widget::dispatch_event(root.as_ref(), at, &event);

    // The tap on the widget, which handles it.
    let _ = dispatch(
        on_embed,
        ElementEvent::PointerDown(PointerInfo::mouse(on_embed, PointerButton::Primary)),
    );
    let _ = dispatch(
        on_embed,
        ElementEvent::PointerUp(PointerInfo::mouse(on_embed, PointerButton::Primary)),
    );
    root.sync_paint_state(&context);
    assert_eq!(
        embeds.len(),
        1,
        "the widget is still there: it was a tap and not an edit"
    );

    // A click on the text after it.
    let down = dispatch(
        on_text,
        ElementEvent::PointerDown(PointerInfo::mouse(on_text, PointerButton::Primary)),
    );
    let CaptureRequest::Capture(pointer) = down.capture_request() else {
        panic!("the press on the text starts a drag: {:?}", down.capture_request());
    };
    let up = dispatch(
        on_text,
        ElementEvent::PointerUp(PointerInfo::mouse(on_text, PointerButton::Primary)),
    );

    assert_eq!(
        up.capture_request(),
        CaptureRequest::Release(pointer),
        "the field saw the release and the drag ended"
    );
}

/// Dragging a selection across an embedded widget points the head at the widget's
/// box, which must resolve to an edge of the source it stands for, like any other
/// character does. A box that resolves to nothing sends the head to the end of the
/// text, so the selection runs from where it began to the end of the note.
#[test]
fn a_point_inside_an_embed_box_resolves_to_the_edge_of_its_source() {
    let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    host.sync_paint_state(&context);
    host.update(&context);
    let geometry = host.field.geometry_cache.latest().expect("the field laid its text out");
    let rect = geometry
        .embed_rects()
        .into_iter()
        .find(|rect| rect.key == 7)
        .expect("the embed has a box");
    let (first, last) = (BLOCK.start, BLOCK.end);

    for (fx, fy) in [(0.5, 0.1), (0.5, 0.5), (0.5, 0.9), (0.95, 0.5), (0.05, 0.5)] {
        let (x, y) = (rect.x + rect.width * fx, rect.top + rect.height * fy);
        let offset = geometry.hit_test(x, y);
        assert!(
            offset.is_some_and(|offset| (first..=last).contains(&offset)),
            "({fx}, {fy}) of the box resolved to {offset:?}, not an edge of {first}..{last}"
        );
    }
}

/// While the button is held the head of a drag sweeps over whatever is under the
/// pointer. If an embed gave way to its source the moment the head entered it, the
/// layout would change under the pointer, the head would resolve somewhere else, the
/// embed would come back, and the selection would run back and forth for as long as
/// the button stays down. So a drag decides what shows by where it began, and the
/// embeds it passes over change when it is let go.
#[test]
fn a_drag_over_an_embed_does_not_swap_it_for_its_source_until_it_is_let_go() {
    use aimer_widget::PointerKey;

    let (host, context) = host(
        Some(block_embedder(60.0, Rc::default())),
        TextEditingController::with_text(TEXT),
    );
    let context = unbounded(context);
    assert!(host.sync_paint_state(&context));
    assert_eq!(host.field.embeds.len(), 1);
    let end = TEXT.chars().count();

    // The press began on the last line and the head is now inside the block.
    host.field
        .mouse_held
        .set(Some(PointerKey::new(aimer_events::pointer::PointerSource::Mouse, 0)));
    host.field.cursor.set_selection_anchor(Some(end));
    host.field.cursor.set_offset(10);
    host.sync_paint_state(&context);
    assert_eq!(host.field.embeds.len(), 1, "the widget stays while the button is held");

    host.field.mouse_held.set(None);
    host.sync_paint_state(&context);
    assert_eq!(host.field.embeds.len(), 0, "and gives way once the selection is made");
}

/// The text-selection area reports a drag as an ordered range, so for a drag that
/// goes up from the last line the cursor's anchor ends up at the head, which is
/// inside the embed, and its offset at the press. What shows must still be decided
/// by where the press was, or the embed gives way to its source mid-drag, the
/// layout moves under the pointer, and the field flips between the two states.
#[test]
fn a_drag_decides_what_shows_by_the_press_even_when_the_area_swaps_anchor_and_head() {
    use aimer_widget::PointerKey;

    let (host, context) = host(
        Some(block_embedder(60.0, Rc::default())),
        TextEditingController::with_text(TEXT),
    );
    let context = unbounded(context);
    assert!(host.sync_paint_state(&context));
    assert_eq!(host.field.embeds.len(), 1);
    let end = TEXT.chars().count();

    host.field
        .mouse_held
        .set(Some(PointerKey::new(aimer_events::pointer::PointerSource::Mouse, 0)));
    host.field.drag_origin.set(Some(end));
    host.field.cursor.set_selection_anchor(Some(10));
    host.field.cursor.set_offset(end);
    host.sync_paint_state(&context);

    assert_eq!(
        host.field.embeds.len(),
        1,
        "the press was on the last line, so the widget stays"
    );
}

/// Positions are resolved to offsets when a frame draws, so a press and the moves
/// that follow it can arrive before any frame has. The press is where the drag
/// began and must stay the anchor, whatever the pointer has done since.
#[test]
fn moves_that_arrive_before_the_press_is_drawn_do_not_replace_it() {
    use aimer_events::element::ElementEvent;
    use aimer_events::pointer::{PointerButton, PointerInfo};

    let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
    let context = unbounded(context);
    let embeds = Rc::clone(&host.field.embeds);
    let controller = host.field.controller.clone();
    let root = host.boxed();
    root.sync_paint_state(&context);
    root.update(&context);
    let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
    // On the last line ("after", graphemes 19..24), then up in the title line.
    let press = Vec2d {
        x: 4.0,
        y: offset.y + size.height + 8.0,
    };
    let title = Vec2d { x: 4.0, y: 4.0 };
    let past = Vec2d { x: 30.0, y: 2.0 };

    let _ = aimer_widget::dispatch_event(
        root.as_ref(),
        press,
        &ElementEvent::PointerDown(PointerInfo::mouse(press, PointerButton::Primary)),
    );
    let _ = aimer_widget::dispatch_event(
        root.as_ref(),
        title,
        &ElementEvent::PointerMove(PointerInfo::mouse(title, PointerButton::Primary)),
    );
    let _ = aimer_widget::dispatch_event(
        root.as_ref(),
        past,
        &ElementEvent::PointerMove(PointerInfo::mouse(past, PointerButton::Primary)),
    );
    root.sync_paint_state(&context);
    root.update(&context);

    let (anchor, focus) = controller.selection_graphemes();
    assert!(
        anchor >= 19,
        "the drag began on the last line, but is anchored at {anchor} (head {focus})"
    );
    assert!(focus < 6, "and its head followed the pointer up to the title: {focus}");
}

/// Where each embed's box goes is where a search from the first cluster for the cluster at the start of
/// its range finds it: the bisection that finds it among the many clusters of a long text gives the same
/// boxes, including for a range that starts in a cluster and for one that no cluster starts.
#[test]
fn the_boxes_of_many_embeds_are_where_a_search_for_the_cluster_of_each_puts_them() {
    // A fenced block every other line, and between them lines of code.
    let mut text = String::new();
    let mut blocks = Vec::new();
    for n in 0..40 {
        text.push_str(&format!("code {n} caf\u{e9} \u{4f60}\u{597d}\n"));
        if n % 4 == 0 {
            let start = text.len();
            text.push_str("```\nbody\n```\n");
            blocks.push(start..start + "```\nbody\n```".len());
        }
    }
    let embedded = blocks.clone();
    let embedder = TextEmbedder::new(move |_, _| {
        embedded
            .iter()
            .enumerate()
            .map(|(index, range)| {
                let probe = Probe::new(30.0, Rc::default());
                TextEmbed::new(range.clone(), index as u64 + 1, move || probe.clone())
            })
            .collect()
    });
    let (host, context) = host(Some(embedder), TextEditingController::with_text(&text));
    let context = unbounded(context);
    host.sync_paint_state(&context);
    host.update(&context);
    let geometry = host.field.geometry_cache.latest().expect("the field laid its text out");
    let rects = geometry.embed_rects();
    assert_eq!(rects.len(), blocks.len(), "a box for each embed");
    let layout = geometry.interaction.as_ref().expect("an interaction layout");
    let y_base = geometry.window.as_ref().map_or(0.0, |window| window.y_base);
    for (index, range) in blocks.iter().enumerate() {
        // The reference is the search from the front.
        let cluster = layout
            .clusters
            .iter()
            .find(|cluster| cluster.text_range.start == range.start)
            .expect("a cluster starts the block");
        let rect = rects
            .iter()
            .find(|rect| rect.key == index as u64 + 1)
            .expect("the embed has a box");
        assert_eq!(rect.x, cluster.start_x.min(cluster.end_x), "block {index}");
        // The row it stands on: the embeds above make each a row of their lines, so it is found by its baseline.
        let line = layout
            .lines
            .iter()
            .find(|line| (line.baseline - cluster.start_y).abs() < 0.01)
            .expect("the row of the box");
        assert!(
            (rect.top + rect.height - (cluster.start_y - line.descent + y_base)).abs() < 0.01,
            "block {index}"
        );
    }
    assert!(
        rects.windows(2).all(|pair| pair[0].top < pair[1].top),
        "boxes go down the text in the order of the embeds"
    );
}

/// A widget stands for whole rows, so what is drawn beside a row (a bar, a background of the field) and the
/// widget's own background must end where one another do: the row is as tall as the widget, with no room left
/// under it for the descent of the text the box stands among.
#[test]
fn the_row_of_an_embed_is_as_tall_as_its_widget() {
    // Followed by a line, at the end of the text, and at the start of it.
    for (text, range) in [
        ("title\nblock\nafter", 6..11),
        ("title\nblock", 6..11),
        ("block\nafter", 0..5),
    ] {
        let embedded = range.clone();
        let embedder = TextEmbedder::new(move |_, _| {
            let probe = Probe::new(60.0, Rc::default());
            vec![TextEmbed::new(embedded.clone(), 7, move || probe.clone())]
        });
        let (host, context) = host(Some(embedder), TextEditingController::with_text(text));
        let context = unbounded(context);
        host.sync_paint_state(&context);
        host.update(&context);

        let geometry = host.field.geometry_cache.latest().expect("the field laid its text out");
        let rect = geometry.embed_rects()[0];
        let layout = geometry.interaction.as_ref().expect("an interaction layout");
        let line = &layout.lines[text[..range.start].matches('\n').count()];
        let top = line.baseline - line.ascent - line.line_gap * 0.5;
        let height = line.ascent - line.descent + line.line_gap;

        assert!(
            (rect.top - top).abs() < 0.01,
            "{text:?}: the widget starts its row: {rect:?}, {top}"
        );
        assert!(
            (rect.height - height).abs() < 0.01,
            "{text:?}: the row is {height} tall, the widget {rect:?}"
        );
    }
}

/// What moves when a field scrolls under its embedded widgets, or its caret moves, is where its own children
/// are, not which children it has: no element was added, dropped or replaced. Saying so as a change of
/// the structure has the window's render tree collected again from its root on every frame of a scroll,
/// and every cached element address given up; saying that this subtree changed in place has the render
/// tree revisit it alone.
mod placement {
    use aimer_widget::{
        element_tree_generation, live_children_generation, retained_render_structure_generation, scoped_rebuild_cursor,
        scoped_rebuilds_since, unscoped_element_tree_generation,
    };

    use super::*;

    fn generations() -> (u64, u64, u64, u64) {
        (
            retained_render_structure_generation(),
            live_children_generation(),
            element_tree_generation(),
            unscoped_element_tree_generation(),
        )
    }

    /// The fenced block, wherever it is in the text.
    fn fenced_embedder() -> TextEmbedder {
        TextEmbedder::new(|text, _| {
            let Some(start) = text.find("```") else {
                return Vec::new();
            };
            let end = start + text[start..].find("```\n").map_or(text.len() - start, |at| at + 3);
            let probe = Probe::new(60.0, Rc::default());
            vec![TextEmbed::new(start..end, 7, move || probe.clone())]
        })
    }

    #[test]
    fn an_embed_that_moves_with_the_text_is_a_change_of_the_host_in_place_and_not_of_the_structure() {
        let controller = TextEditingController::with_text("title\n```\ncode\n```\nafter");
        let (host, context) = host(Some(fenced_embedder()), controller.clone());
        let context = unbounded(context);
        let embeds = Rc::clone(&host.field.embeds);
        // Erased, as the framework walks it, so that the walk can say whose it is.
        let root = host.boxed();
        root.sync_paint_state(&context);
        root.update(&context);
        let (before_at, _) = embeds.placement_of(7).expect("the embedded widget exists");
        let (before, cursor) = (generations(), scoped_rebuild_cursor());

        // Two lines more above the block: it goes down with the text, and nothing else changes.
        controller.replace_range(0..0, "a\nb\n");
        root.sync_paint_state(&context);
        root.update(&context);

        let (after_at, _) = embeds.placement_of(7).expect("the embedded widget exists");
        assert!(
            after_at.y > before_at.y + 1.0,
            "premise: it moved down: {before_at:?} to {after_at:?}"
        );
        assert_eq!(generations(), before, "no element was added, dropped or replaced");
        let logged = scoped_rebuilds_since(cursor).expect("the log reaches back");
        assert!(!logged.is_empty(), "the host said that it changed in place");
        assert!(
            logged.iter().all(|logged| *logged == root.id()),
            "and it named itself: {logged:?}"
        );
    }

    #[test]
    fn a_still_field_logs_nothing() {
        let (host, context) = wide_host(Rc::default());
        assert!(host.sync_paint_state(&context));
        host.sync_paint_state(&context);
        let (before, cursor) = (generations(), scoped_rebuild_cursor());

        host.sync_paint_state(&context);

        assert_eq!(generations(), before);
        assert_eq!(
            scoped_rebuilds_since(cursor),
            Some(Vec::new()),
            "nothing moved, so nothing is said"
        );
    }

    #[test]
    fn an_embed_that_goes_is_still_a_change_of_the_structure() {
        let (host, context) = host(Some(clickable_embedder(false)), TextEditingController::with_text(TEXT));
        let context = unbounded(context);
        assert!(host.sync_paint_state(&context));
        assert_eq!(host.field.embeds.len(), 1, "premise");
        let before = generations();

        // The cursor goes into the block, which then gives way to its source.
        host.field.cursor.set_offset(10);
        host.sync_paint_state(&context);

        assert_eq!(host.field.embeds.len(), 0, "premise: the embed is gone");
        assert_ne!(
            live_children_generation(),
            before.1,
            "the children of the field changed, and it was said"
        );
    }
}

/// What the field asks of its embeds many times a frame: the height of each, for the geometry it is about to
/// look up. A timing harness, to run by itself in the debug build
/// (`cargo test -p aimer_input embed_height_timing -- --ignored --nocapture`).
#[test]
#[ignore = "a timing harness: run by itself, in the debug build"]
fn embed_height_timing() {
    const EMBEDS: usize = 25;
    const ASKS: usize = 40;
    const FRAMES: usize = 400;
    let store = super::EmbedStore::default();
    let context = unbounded(dummy_build_context(400.0, 600.0));
    let embeds: Vec<TextEmbed> = (0..EMBEDS)
        .map(|n| {
            let probe = Probe::new(60.0, Rc::default());
            TextEmbed::new(n * 20..n * 20 + 10, n as u64 + 1, move || probe.clone())
        })
        .collect();
    // The first asks build and measure them.
    let mut total = 0.0;
    for embed in &embeds {
        total += store.height(embed, 392.0, &context);
    }
    let started = std::time::Instant::now();
    for _ in 0..FRAMES {
        for _ in 0..ASKS {
            for embed in &embeds {
                total += store.height(embed, 392.0, &context);
            }
        }
    }
    let per_ask = started.elapsed() / (FRAMES * ASKS * EMBEDS) as u32;
    println!(
        "EmbedStore::height: {per_ask:?} per ask ({EMBEDS} embeds, {} asks per frame) [{total}]",
        ASKS * EMBEDS
    );
}

/// A text field embedded in a field, wrapped in a focusable region as a mounted one is.
#[derive(Clone)]
struct NestedField {
    node: FocusNode,
    controller: TextEditingController,
}

impl Widget for NestedField {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        let mut config = field_config(self.controller);
        config.auto_focus = false;
        let field = RawTextField::new(config, CaretBlink::new(), self.node.clone());
        RawFocusable::new(self.node, RawTextFieldHost::new(field, caret_stub()).boxed()).boxed()
    }
}

/// A field with another embedded in it, pressed through one dispatcher as an application presses them.
struct Nesting {
    root: AnyElement,
    context: BuildContext<'static>,
    dispatcher: EventDispatcher,
    outer: FocusNode,
    inner: FocusNode,
    outer_text: TextEditingController,
    inner_text: TextEditingController,
    /// A point on the text of the outer field, and one on the embedded field.
    on_outer: Vec2d,
    on_inner: Vec2d,
}

impl Nesting {
    fn new() -> Self {
        let (outer, inner) = (FocusNode::new(), FocusNode::new());
        let (outer_text, inner_text) = (
            TextEditingController::with_text(TEXT),
            TextEditingController::with_text("inside"),
        );
        let nested = NestedField {
            node: inner.clone(),
            controller: inner_text.clone(),
        };
        let mut config = field_config(outer_text.clone());
        config.auto_focus = false;
        config.embedder = Some(TextEmbedder::new(move |_, _| {
            let nested = nested.clone();
            vec![TextEmbed::new(BLOCK, 7, move || nested.clone())]
        }));
        let field = RawTextField::new(config, CaretBlink::new(), outer.clone());
        let embeds = Rc::clone(&field.embeds);
        let root = RawFocusable::new(outer.clone(), RawTextFieldHost::new(field, caret_stub()).boxed()).boxed();
        let context = unbounded(dummy_build_context(400.0, 600.0));
        root.sync_paint_state(&context);
        root.update(&context);
        let (offset, size) = embeds.placement_of(7).expect("the embed is placed");
        Self {
            root,
            context,
            dispatcher: EventDispatcher::new(),
            outer,
            inner,
            outer_text,
            inner_text,
            on_outer: Vec2d { x: 4.0, y: 4.0 },
            on_inner: Vec2d {
                x: offset.x + 4.0,
                y: offset.y + size.height / 2.0,
            },
        }
    }

    fn click(&mut self, at: Vec2d) {
        use aimer_events::pointer::{PointerButton, PointerInfo};

        for event in [
            ElementEvent::PointerDown(PointerInfo::mouse(at, PointerButton::Primary)),
            ElementEvent::PointerUp(PointerInfo::mouse(at, PointerButton::Primary)),
        ] {
            let _ = self.dispatcher.dispatch(self.root.as_ref(), at, &event);
            self.root.sync_paint_state(&self.context);
            self.root.update(&self.context);
        }
    }

    /// Which of the two has the keyboard.
    fn focused(&self) -> (bool, bool) {
        (self.outer.has_focus(), self.inner.has_focus())
    }

    /// Types, and says which of the two took what was typed.
    fn typed(&mut self) -> (bool, bool) {
        let before = (self.outer_text.text(), self.inner_text.text());
        let _ = self
            .dispatcher
            .dispatch(self.root.as_ref(), Vec2d::default(), &commit("z"));
        self.root.sync_paint_state(&self.context);
        self.root.update(&self.context);
        (self.outer_text.text() != before.0, self.inner_text.text() != before.1)
    }
}

#[test]
fn a_press_on_the_text_gives_the_field_the_keyboard_and_not_the_field_embedded_in_it() {
    let mut nesting = Nesting::new();

    nesting.click(nesting.on_outer);

    assert_eq!(nesting.focused(), (true, false));
    assert_eq!(nesting.typed(), (true, false));
}

#[test]
fn the_keyboard_moves_to_an_embedded_field_that_is_pressed_and_back() {
    let mut nesting = Nesting::new();
    nesting.click(nesting.on_outer);

    nesting.click(nesting.on_inner);
    assert_eq!(nesting.focused(), (false, true), "the embedded field is pressed");
    assert_eq!(nesting.typed(), (false, true));

    // Whatever has the dispatcher look at who may be focused again, such as a rebuild or a request elsewhere.
    FocusNode::new().request_focus();
    let _ = nesting
        .dispatcher
        .dispatch(nesting.root.as_ref(), Vec2d::default(), &ElementEvent::Cancel);
    assert_eq!(nesting.focused(), (false, true), "it keeps the keyboard");
    assert_eq!(nesting.typed(), (false, true));

    nesting.click(nesting.on_outer);
    assert_eq!(nesting.focused(), (true, false), "the text is pressed again");
    assert_eq!(nesting.typed(), (true, false), "and is what is typed into");
}

/// What a widget was last told it can be seen of, in its own space, as `(x, y, width, height)`.
type Seen = Rc<Cell<Option<(f32, f32, f32, f32)>>>;

/// An embedded widget far taller than any field, which notes what it is told is seen of it. A text field in an embed
/// lays out only the lines that are seen, so one that is told nothing never draws those past the first screens.
#[derive(Clone)]
struct Tall(Seen);

struct TallElement(Seen);

impl Widget for Tall {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        TallElement(self.0).boxed()
    }
}

impl Drawable for TallElement {
    fn update(&self, ctx: &BuildContext) {
        self.0.set(ctx.visible_rect());
    }
}

impl VisitorElement for TallElement {}

impl Element for TallElement {
    fn name(&self) -> &'static str {
        "TallEmbed"
    }
}

impl EventElement for TallElement {}

impl Rebuildable for TallElement {}

impl LayoutElement for TallElement {
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.computed_size(ctx)
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize {
            width: ctx.box_constraint.max_width,
            height: 2000.0,
        }
    }
}

/// A field with a [`Tall`] widget in place of its fenced block, and the cursor at its start.
fn tall_host(expand: crate::input_field::raw_fields::ExpandDirection) -> (RawTextFieldHost, Seen) {
    let seen: Seen = Rc::default();
    let tall = Tall(Rc::clone(&seen));
    let controller = TextEditingController::with_text(TEXT);
    controller.select(0, 0);
    let mut config = field_config(controller);
    config.embedder = Some(TextEmbedder::new(move |_, _| {
        let tall = tall.clone();
        vec![TextEmbed::new(BLOCK, 7, move || tall.clone())]
    }));
    config.expand = expand;
    let field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
    (RawTextFieldHost::new(field, caret_stub()), seen)
}

/// What the widget should be told when the box `(x, y, width, height)` of the field is seen.
fn in_the_widget(host: &RawTextFieldHost, (x, y, width, height): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (offset, _) = host.field.embeds.placement_of(7).expect("the embedded widget exists");
    (x - offset.x, y - offset.y, width, height)
}

#[test]
fn an_embed_in_a_field_that_scrolls_itself_is_told_what_part_of_it_is_seen() {
    let (host, seen) = tall_host(crate::input_field::raw_fields::ExpandDirection::Vertical);
    let context = dummy_build_context(400.0, 600.0);

    for scroll in [0.0, 500.0] {
        host.field.scroll_y.set(scroll);
        assert!(host.sync_paint_state(&context));
        host.update(&context);

        let text_box = host.field.embeds.clip_of(7).expect("the embedded widget exists");
        let told = seen
            .get()
            .expect("the field is all that says what is seen of its widgets");
        assert_eq!(told, in_the_widget(&host, text_box), "scrolled by {scroll}");
        assert!(told.3 <= 600.0, "no more than the field shows: {told:?}");
    }
    assert!(
        seen.get().is_some_and(|told| told.1 > 400.0),
        "the part scrolled past is not seen: {:?}",
        seen.get()
    );
}

#[test]
fn an_embed_is_told_the_part_that_both_the_field_and_what_scrolls_it_show() {
    let (host, seen) = tall_host(Default::default());
    let mut context = unbounded(dummy_build_context(400.0, 600.0));
    context.set_visible_rect(Some((0.0, 300.0, 400.0, 200.0)));

    assert!(host.sync_paint_state(&context));
    host.update(&context);

    let (x, _, width, _) = host.field.embeds.clip_of(7).expect("the embedded widget exists");
    assert_eq!(seen.get(), Some(in_the_widget(&host, (x, 300.0, width, 200.0))));
}

/// A caret on the lines a widget is shown in place of is on text that is not drawn. Drawn there it would stand beside
/// the widget, as tall as it.
#[test]
fn no_caret_is_drawn_on_the_lines_an_embed_is_shown_in_place_of() {
    // With and without the line break that ends the last of the lines: the place after it is the start of the line below.
    for block in [BLOCK, BLOCK.start..BLOCK.end + 1] {
        // Short enough that the line below it is on the field too, and shown wherever the cursor is.
        let mut config = field_config(TextEditingController::with_text(TEXT));
        let covered = block.clone();
        config.embedder = Some(TextEmbedder::new(move |_, _| {
            let probe = Probe::new(60.0, Rc::default());
            vec![TextEmbed::new(covered.clone(), 7, move || probe.clone())]
        }));
        let field = RawTextField::new(config, CaretBlink::new(), FocusNode::new());
        let _ = field.on_event(&aimer_events::element::ElementEvent::FocusGained);
        let host = RawTextFieldHost::new(field, caret_stub());
        let context = unbounded(dummy_build_context(400.0, 600.0));
        let drawn_at = |offset: usize| {
            host.field.cursor.set_offset(offset);
            host.update(&context);
            let _ = host.sync_paint_state(&context);
            host.field.caret_context().is_available()
        };

        assert!(drawn_at(2), "on the line above {block:?}");
        for (offset, what) in [(BLOCK.start, "at the start"), (BLOCK.start + 5, "inside")] {
            assert!(!drawn_at(offset), "{what} of the embedded lines {block:?}");
        }
        // Where the widget stands in for the line break too, a place just before it is taken for the one after it.
        if block == BLOCK {
            assert!(
                !drawn_at(BLOCK.end),
                "at the end of the last line of the embedded lines"
            );
        }
        assert!(drawn_at(BLOCK.end + 1), "on the line below {block:?}");
    }
}
