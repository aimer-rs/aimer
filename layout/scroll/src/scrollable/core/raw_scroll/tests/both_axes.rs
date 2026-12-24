//! A scrollable whose axis is [`ScrollAxis::Both`]: layout, wheel, touch, keys
//! and the two scroll bars each do their job along both axes at once.

use aimer_attribute::BoxConstraint;
use aimer_events::element::NamedKey;

use super::*;
use crate::ScrollAxis;
use crate::scroll_bar::ScrollBar;

fn context_with(max_width: f32, max_height: f32, parent: ResolvedSize) -> BuildContext<'static> {
    let mut ctx = drawing_context(None);
    ctx.parent_size = parent;
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width,
        max_height,
    };
    ctx
}

fn both(child: ResolvedSize) -> RawScrollableContainer<AnyElement> {
    sized_scrollable(ScrollAxis::Both, child)
}

/// A viewport at the window origin with room to scroll 200 px each way.
fn roomy() -> RawScrollableContainer<AnyElement> {
    let scrollable = both(ResolvedSize {
        width: 300.0,
        height: 300.0,
    });
    scrollable.ctrl.cached_max_scroll.set(Vec2d { x: 200.0, y: 200.0 });
    scrollable.ctrl.cached_viewport.set((100.0, 100.0));
    scrollable.bounds.save(0.0, 0.0, 100.0, 100.0);
    scrollable.ctrl.cursor_pos.set(Some(Vec2d { x: 50.0, y: 50.0 }));
    scrollable
}

// ── layout ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn each_bar_takes_its_strip_off_the_axis_it_scrolls() {
    let mut scrollable = both(ResolvedSize {
        width: 300.0,
        height: 400.0,
    });
    scrollable.vertical_bar_width = 10.0;
    scrollable.horizontal_bar_height = 8.0;
    let ctx = context_with(500.0, 600.0, ResolvedSize::default());

    assert_eq!(scrollable.viewport_size(&ctx), (490.0, 592.0));
    assert_eq!(
        scrollable.computed_size(&ctx),
        ResolvedSize {
            width: 500.0,
            height: 600.0
        }
    );
}

#[tokio::test]
async fn an_unbounded_viewport_fills_the_parent_instead_of_wrapping_its_content() {
    let scrollable = both(ResolvedSize {
        width: 300.0,
        height: 120.0,
    });
    let ctx = context_with(
        f32::MAX,
        f32::MAX,
        ResolvedSize {
            width: 500.0,
            height: 600.0,
        },
    );

    assert_eq!(
        scrollable.computed_size(&ctx),
        ResolvedSize {
            width: 500.0,
            height: 600.0
        },
        "with both extents scrolling there is no cross axis left to wrap"
    );
}

/// Reports the constraint it was measured under.
struct ConstraintProbe {
    seen: Rc<Cell<Option<BoxConstraint>>>,
}

impl VisitorElement for ConstraintProbe {}
impl Element for ConstraintProbe {
    fn name(&self) -> &'static str {
        "ConstraintProbe"
    }
}
impl EventElement for ConstraintProbe {}
impl LayoutElement for ConstraintProbe {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.seen.set(Some(ctx.box_constraint));
        ResolvedSize {
            width: 300.0,
            height: 300.0,
        }
    }
}
impl Drawable for ConstraintProbe {
    fn update(&self, _ctx: &BuildContext) {}
}
impl Rebuildable for ConstraintProbe {}

#[tokio::test]
async fn the_content_is_measured_without_a_limit_in_either_direction() {
    let seen = Rc::new(Cell::new(None));
    let mut scrollable = both(ResolvedSize::default());
    scrollable.child = ConstraintProbe { seen: seen.clone() }.boxed();
    let ctx = context_with(100.0, 100.0, ResolvedSize::default());

    let content = scrollable.content_size(&ctx);

    let constraint = seen.get().expect("the content was measured");
    assert_eq!((constraint.max_width, constraint.max_height), (f32::MAX, f32::MAX));
    assert_eq!(
        content,
        ResolvedSize {
            width: 300.0,
            height: 300.0
        }
    );
}

#[tokio::test]
async fn a_single_axis_still_limits_the_other_direction() {
    let seen = Rc::new(Cell::new(None));
    let mut scrollable = sized_scrollable(ScrollAxis::Vertical, ResolvedSize::default());
    scrollable.child = ConstraintProbe { seen: seen.clone() }.boxed();
    let ctx = context_with(100.0, 100.0, ResolvedSize::default());

    let _ = scrollable.content_size(&ctx);

    let constraint = seen.get().expect("the content was measured");
    assert_eq!((constraint.max_width, constraint.max_height), (100.0, f32::MAX));
}

#[tokio::test]
async fn drawing_hands_the_child_a_window_wider_than_the_viewport_on_both_axes() {
    struct WindowProbe {
        seen: Rc<Cell<Option<(f32, f32, f32, f32)>>>,
    }
    impl VisitorElement for WindowProbe {}
    impl Element for WindowProbe {
        fn name(&self) -> &'static str {
            "WindowProbe"
        }
    }
    impl EventElement for WindowProbe {}
    impl LayoutElement for WindowProbe {
        fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
            ResolvedSize {
                width: 1000.0,
                height: 1000.0,
            }
        }
    }
    impl Drawable for WindowProbe {
        fn update(&self, ctx: &BuildContext) {
            self.seen.set(ctx.visible_rect());
        }
    }
    impl Rebuildable for WindowProbe {}

    let seen = Rc::new(Cell::new(None));
    let mut scrollable = both(ResolvedSize::default());
    scrollable.child = WindowProbe { seen: seen.clone() }.boxed();
    let ctx = context_with(100.0, 100.0, ResolvedSize::default());

    scrollable.update(&ctx);

    let (x, y, width, height) = seen.get().expect("the child was drawn with a window");
    assert!(width > 100.0 && x < 0.0, "horizontal window {x}..{}", x + width);
    assert!(height > 100.0 && y < 0.0, "vertical window {y}..{}", y + height);
}

// ── wheel and trackpad ───────────────────────────────────────────────────

fn scroll(delta: Vec2d) -> ElementEvent {
    ElementEvent::Scroll {
        delta,
        phase: TouchPhase::Moved,
        kind: ScrollDeltaKind::Pixel,
        is_direct_manipulation: false,
    }
}

#[test]
fn a_diagonal_frame_moves_the_content_along_both_axes() {
    let scrollable = roomy();

    let result = scrollable.on_event(&scroll(Vec2d { x: -30.0, y: -45.0 }));

    assert!(result.is_consumed());
    assert_eq!(scrollable.ctrl.scroll_offset.get(), Vec2d { x: -30.0, y: -45.0 });
}

#[test]
fn a_frame_along_one_direction_is_not_dropped_for_being_lopsided() {
    // A vertical scroller refuses a mostly sideways frame; this one takes it.
    let scrollable = roomy();

    let result = scrollable.on_event(&scroll(Vec2d { x: -40.0, y: 1.0 }));

    assert!(result.is_consumed());
    assert_eq!(scrollable.ctrl.scroll_offset.get().x, -40.0);
}

#[test]
fn a_scrollable_stuck_at_its_corner_hands_the_frame_to_its_parent() {
    let mut scrollable = roomy();
    // A bouncy edge would stretch, which is movement; this one is hard.
    Rc::get_mut(&mut scrollable.ctrl)
        .expect("the test state is not shared yet")
        .scroll_behavior
        .bouncy = false;
    scrollable.ctrl.cached_max_scroll.set(Vec2d::ZERO);

    let result = scrollable.on_event(&scroll(Vec2d { x: -30.0, y: -45.0 }));

    assert!(!result.is_consumed(), "nothing moved, so nothing was used");
}

// ── touch ────────────────────────────────────────────────────────────────

#[test]
fn a_touch_drag_scrolls_diagonally() {
    let scrollable = roomy();
    let finger = |x: f32, y: f32| PointerInfo::touch(Vec2d { x, y }, 11);

    let _ = scrollable.on_event(&ElementEvent::PointerDown(finger(60.0, 60.0)));
    let _ = scrollable.on_event(&ElementEvent::PointerMove(finger(40.0, 40.0)));
    let _ = scrollable.on_event(&ElementEvent::PointerMove(finger(30.0, 25.0)));

    let offset = scrollable.ctrl.scroll_offset.get();
    assert!(offset.x < 0.0 && offset.y < 0.0, "dragged up and left, got {offset:?}");
    let _ = scrollable.on_event(&ElementEvent::PointerUp(finger(30.0, 25.0)));
    aimer_widget::release_pointer(PointerKey::new(PointerSource::Touch, 11));
}

#[test]
fn a_sideways_touch_drag_starts_a_scroll() {
    // A vertical scroller waits for a mostly vertical drag; this one does not.
    let scrollable = roomy();
    let finger = |x: f32| PointerInfo::touch(Vec2d { x, y: 60.0 }, 12);

    let _ = scrollable.on_event(&ElementEvent::PointerDown(finger(80.0)));
    let _ = scrollable.on_event(&ElementEvent::PointerMove(finger(60.0)));
    let _ = scrollable.on_event(&ElementEvent::PointerMove(finger(45.0)));

    let offset = scrollable.ctrl.scroll_offset.get();
    assert!(offset.x < 0.0, "dragged left, got {offset:?}");
    assert_eq!(offset.y, 0.0);
    let _ = scrollable.on_event(&ElementEvent::PointerUp(finger(45.0)));
    aimer_widget::release_pointer(PointerKey::new(PointerSource::Touch, 12));
}

// ── keyboard ─────────────────────────────────────────────────────────────

fn key(key: NamedKey) -> ElementEvent {
    ElementEvent::KeyInput {
        key,
        action: aimer_events::element::KeyAction::Pressed,
        modifiers: Default::default(),
    }
}

#[test]
fn the_arrow_keys_glide_along_their_own_direction() {
    for (named, expected_sign) in [
        (NamedKey::ArrowDown, (0.0, -1.0)),
        (NamedKey::ArrowUp, (0.0, 1.0)),
        (NamedKey::ArrowRight, (-1.0, 0.0)),
        (NamedKey::ArrowLeft, (1.0, 0.0)),
    ] {
        let scrollable = roomy();

        let result = scrollable.on_event(&key(named.clone()));

        assert!(result.is_consumed(), "{named:?} was not used");
        let launch = scrollable.ctrl.pointer_velocity.get();
        let sign = |value: f32| if value == 0.0 { 0.0 } else { value.signum() };
        assert_eq!(
            (sign(launch.x), sign(launch.y)),
            expected_sign,
            "{named:?} launched {launch:?}"
        );
    }
}

#[test]
fn end_goes_to_the_bottom_and_keeps_the_sideways_position() {
    let scrollable = roomy();
    scrollable.ctrl.scroll_offset.set(Vec2d { x: -70.0, y: -10.0 });

    let _ = scrollable.on_event(&key(NamedKey::End));

    assert_eq!(scrollable.ctrl.fling.target_offset.get(), Vec2d { x: -70.0, y: -200.0 });
}

#[test]
fn home_goes_to_the_top_and_keeps_the_sideways_position() {
    let scrollable = roomy();
    scrollable.ctrl.scroll_offset.set(Vec2d { x: -70.0, y: -150.0 });

    let _ = scrollable.on_event(&key(NamedKey::Home));

    assert_eq!(scrollable.ctrl.fling.target_offset.get(), Vec2d { x: -70.0, y: 0.0 });
}

// ── the two scroll bars ──────────────────────────────────────────────────

/// A viewport 100 x 100 over 400 x 400 of content with a real bar on each
/// side, each already painted once so its thumb is published.
fn with_both_bars() -> (RawScrollableContainer<AnyElement>, Rc<ScrollState>) {
    use aimer_widget::Widget as _;

    let mut state = ScrollState::for_test_at(Vec2d::ZERO);
    state.axis = ScrollAxis::Both;
    let ctrl = Rc::new(state);
    ctrl.cached_viewport.set((100.0, 100.0));
    ctrl.cached_content_size.set(ResolvedSize {
        width: 400.0,
        height: 400.0,
    });
    ctrl.cached_max_scroll.set(Vec2d { x: 300.0, y: 300.0 });
    ctrl.set_bar_corner(Vec2d { x: 300.0, y: 300.0 }, 10.0, 10.0);

    let ctx = drawing_context(None);
    let vertical = ScrollBar::default()
        .for_scrollable(ctrl.clone(), ScrollAxis::Vertical)
        .to_element(&ctx);
    let horizontal = ScrollBar::default()
        .for_scrollable(ctrl.clone(), ScrollAxis::Horizontal)
        .to_element(&ctx);

    let mut bar_ctx = drawing_context(None);
    bar_ctx.box_constraint.max_width = 10.0;
    bar_ctx.parent_size = ResolvedSize {
        width: 10.0,
        height: 90.0,
    };
    bar_ctx.canvas.save();
    bar_ctx.canvas.translate(Vec2d { x: 90.0, y: 0.0 });
    vertical.update(&bar_ctx);
    bar_ctx.canvas.restore();

    let mut bar_ctx = drawing_context(None);
    bar_ctx.box_constraint.max_height = 10.0;
    bar_ctx.parent_size = ResolvedSize {
        width: 90.0,
        height: 10.0,
    };
    bar_ctx.canvas.save();
    bar_ctx.canvas.translate(Vec2d { x: 0.0, y: 90.0 });
    horizontal.update(&bar_ctx);
    bar_ctx.canvas.restore();

    let bounds = InteractionBounds::new();
    bounds.save(0.0, 0.0, 100.0, 100.0);
    let scrollable = RawScrollableContainer {
        child: FixedSizeChild {
            size: ResolvedSize {
                width: 400.0,
                height: 400.0,
            },
        }
        .boxed(),
        ctrl: ctrl.clone(),
        vertical_scroll_bar: Some(vertical),
        horizontal_scroll_bar: Some(horizontal),
        viewport_w: 100.0,
        viewport_h: 100.0,
        vertical_bar_width: 10.0,
        horizontal_bar_height: 10.0,
        bounds,
        event_dispatcher: RefCell::new(EventDispatcher::new()),
        bar_dispatcher: Default::default(),
        layout_cache: Default::default(),
    };
    (scrollable, ctrl)
}

fn mouse(x: f32, y: f32) -> PointerInfo {
    PointerInfo::mouse(Vec2d { x, y }, PointerButton::Primary)
}

fn centre(thumb: (f32, f32, f32, f32)) -> (f32, f32) {
    (thumb.0 + thumb.2 / 2.0, thumb.1 + thumb.3 / 2.0)
}

#[tokio::test]
async fn both_bars_publish_a_thumb_along_their_own_axis() {
    let (_scrollable, ctrl) = with_both_bars();

    let (_, _, vertical_w, vertical_h) = ctrl.bar.v_thumb_rect.get().expect("the vertical thumb");
    let (_, _, horizontal_w, horizontal_h) = ctrl.bar.h_thumb_rect.get().expect("the horizontal thumb");

    assert!(vertical_h > vertical_w, "the vertical thumb is a tall one");
    assert!(horizontal_w > horizontal_h, "the horizontal thumb is a wide one");
}

#[tokio::test]
async fn floating_bars_stop_short_of_each_other_at_the_corner() {
    let (_scrollable, ctrl) = with_both_bars();

    let (_, y, _, h) = ctrl.bar.v_thumb_rect.get().expect("the vertical thumb");
    let (x, _, w, _) = ctrl.bar.h_thumb_rect.get().expect("the horizontal thumb");

    assert!(
        y + h <= 90.0 + 0.01,
        "vertical thumb ends at {} past the 90 px track",
        y + h
    );
    assert!(
        x + w <= 90.0 + 0.01,
        "horizontal thumb ends at {} past the 90 px track",
        x + w
    );
}

#[tokio::test]
async fn dragging_the_horizontal_thumb_scrolls_sideways_only() {
    let (scrollable, ctrl) = with_both_bars();
    let (x, y) = centre(ctrl.bar.h_thumb_rect.get().expect("the horizontal thumb"));
    let multiplier = ctrl.h_scroll_multiplier.get();
    assert!(multiplier > 0.0);

    let _ = scrollable.on_event(&ElementEvent::PointerDown(mouse(x, y)));
    for step in 1..=4 {
        let _ = scrollable.on_event(&ElementEvent::PointerMove(mouse(x + 4.0 * step as f32, y)));
    }

    assert_eq!(ctrl.drag_mode.get(), DragMode::HorizontalScrollbar);
    let offset = ctrl.scroll_offset.get();
    assert!(
        (offset.x + 16.0 * multiplier).abs() < 0.01,
        "16 px of thumb is 16 x {multiplier} px of content, got {}",
        offset.x
    );
    assert_eq!(offset.y, 0.0);
    let _ = scrollable.on_event(&ElementEvent::PointerUp(mouse(x + 16.0, y)));
    assert_eq!(ctrl.drag_mode.get(), DragMode::None);
}

#[tokio::test]
async fn dragging_the_vertical_thumb_scrolls_vertically_only() {
    let (scrollable, ctrl) = with_both_bars();
    let (x, y) = centre(ctrl.bar.v_thumb_rect.get().expect("the vertical thumb"));
    let multiplier = ctrl.v_scroll_multiplier.get();
    assert!(multiplier > 0.0);

    let _ = scrollable.on_event(&ElementEvent::PointerDown(mouse(x, y)));
    for step in 1..=4 {
        let _ = scrollable.on_event(&ElementEvent::PointerMove(mouse(x, y + 4.0 * step as f32)));
    }

    assert_eq!(ctrl.drag_mode.get(), DragMode::VerticalScrollbar);
    let offset = ctrl.scroll_offset.get();
    assert!((offset.y + 16.0 * multiplier).abs() < 0.01, "got {}", offset.y);
    assert_eq!(offset.x, 0.0);
    let _ = scrollable.on_event(&ElementEvent::PointerUp(mouse(x, y + 16.0)));
}

#[tokio::test]
async fn clicking_the_horizontal_track_glides_sideways_only() {
    let (scrollable, ctrl) = with_both_bars();
    let (x, y, w, h) = ctrl.bar.h_thumb_rect.get().expect("the horizontal thumb");
    let click = (x + w + 20.0, y + h / 2.0);

    let _ = scrollable.on_event(&ElementEvent::PointerDown(mouse(click.0, click.1)));
    let _ = scrollable.on_event(&ElementEvent::PointerUp(mouse(click.0, click.1)));

    let launch = ctrl.pointer_velocity.get();
    assert!(launch.x < 0.0, "pushed toward the right end, got {launch:?}");
    assert_eq!(launch.y, 0.0);
    assert_eq!(ctrl.drag_mode.get(), DragMode::None);
}

#[tokio::test]
async fn hovering_one_strip_leaves_the_other_unlit() {
    use aimer_input::mouse_region::PointerState;

    let (_scrollable, ctrl) = with_both_bars();
    assert!(!ctrl.scroll_bar_hovered());

    ctrl.bar.horizontal_pointer.set(PointerState::Inside);

    assert!(ctrl.scroll_bar_hovered_on(false));
    assert!(!ctrl.scroll_bar_hovered_on(true), "the vertical strip heard nothing");
    assert!(ctrl.scroll_bar_hovered());
}

#[tokio::test]
async fn one_bar_hiding_does_not_hide_the_other_from_touch() {
    let (_scrollable, ctrl) = with_both_bars();

    ctrl.set_bar_opacity(true, 0.8);
    ctrl.set_bar_opacity(false, 0.0);

    assert_eq!(ctrl.bar.opacity.get(), 0.8);
}

#[tokio::test]
async fn a_bar_for_an_axis_that_does_not_scroll_is_not_there() {
    use aimer_widget::Widget as _;

    let mut state = ScrollState::for_test_at(Vec2d::ZERO);
    state.axis = ScrollAxis::Vertical;
    let ctrl = Rc::new(state);
    ctrl.cached_viewport.set((100.0, 100.0));
    ctrl.cached_content_size.set(ResolvedSize {
        width: 400.0,
        height: 400.0,
    });
    let ctx = drawing_context(None);
    let horizontal = ScrollBar::default()
        .for_scrollable(ctrl.clone(), ScrollAxis::Horizontal)
        .to_element(&ctx);

    horizontal.update(&ctx);

    assert_eq!(ctrl.bar.h_thumb_rect.get(), None);
}

// ── position ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn what_is_inside_is_told_where_it_is_and_not_where_the_viewport_is() {
    use aimer_widget::Widget;

    let mut scrollable = both(ResolvedSize {
        width: 300.0,
        height: 400.0,
    });
    let state = Rc::clone(&scrollable.ctrl);
    let bar = |axis| {
        ScrollBar::default()
            .for_scrollable(Rc::clone(&state), axis)
            .to_element(&drawing_context(None))
    };
    scrollable.vertical_scroll_bar = Some(bar(ScrollAxis::Vertical));
    scrollable.horizontal_scroll_bar = Some(bar(ScrollAxis::Horizontal));
    scrollable.vertical_bar_width = 10.0;
    scrollable.horizontal_bar_height = 8.0;
    scrollable.ctrl.cached_max_scroll.set(Vec2d { x: 200.0, y: 300.0 });
    scrollable.ctrl.scroll_offset.set(Vec2d { x: -30.0, y: -45.0 });
    let mut ctx = context_with(
        100.0,
        100.0,
        ResolvedSize {
            width: 100.0,
            height: 100.0,
        },
    );
    ctx.set_parent_pos(Vec2d { x: 7.0, y: 9.0 });

    let place = |child: &dyn Element| {
        scrollable
            .child_context(&ctx, child)
            .expect("a child of it")
            .parent_pos()
    };
    let across = |viewport, thickness| scrollable.ctrl.scroll_bar_placement.cross_offset(viewport, thickness);
    let (width, height) = scrollable.viewport_size(&ctx);

    assert_eq!(
        place(&scrollable.child),
        Vec2d { x: -23.0, y: -36.0 },
        "moved by the scroll"
    );
    let vertical = scrollable.vertical_scroll_bar.as_ref().unwrap();
    assert_eq!(
        place(vertical),
        Vec2d {
            x: 7.0 + across(width, 10.0),
            y: 9.0
        },
        "at the right edge"
    );
    let horizontal = scrollable.horizontal_scroll_bar.as_ref().unwrap();
    assert_eq!(
        place(horizontal),
        Vec2d {
            x: 7.0,
            y: 9.0 + across(height, 8.0)
        },
        "at the bottom edge"
    );
    assert!(across(width, 10.0) > 0.0 && across(height, 8.0) > 0.0);
}
