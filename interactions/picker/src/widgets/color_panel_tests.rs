use aimer_attribute::BoxConstraint;
use aimer_events::pointer::PointerInfo;
use aimer_widget::EventDispatcher;
use aimer_widget::base::WindowHandle;

use super::*;
use crate::SwatchId;

fn context(scale: f32) -> BuildContext<'static> {
    let canvas = aimer_canvas::FrameCanvas::new(Box::leak(Box::new(aimer_canvas::InnerCanvas::new())));
    let size = ResolvedSize {
        width: 600.0,
        height: 600.0,
    };
    let mut ctx = BuildContext::new(
        canvas,
        size,
        scale,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), f64::from(scale)),
        tokio::runtime::Handle::current(),
    );
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: size.width,
        max_height: size.height,
    };
    ctx
}

/// The core of a panel, and every color it said.
fn core(panel: ColorPanel) -> (Rc<PanelCore>, Rc<RefCell<Vec<Color>>>) {
    let said = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&said);
    let panel = panel.on_change(move |color| seen.borrow_mut().push(color));
    let state = ColorPanelState::create(panel);
    let layout = PanelLayout {
        width: state.model.width,
        alpha: state.model.alpha,
        swatches: state.model.swatches.len(),
    };
    let core = PanelCore {
        layout,
        runtime: state.runtime,
        model: state.model,
        tokens: ThemeTokens::light(),
    };
    (Rc::new(core), said)
}

fn text(core: &PanelCore) -> String {
    core.runtime.text.value().text().to_string()
}

#[test]
fn the_corners_of_the_area_are_white_the_hue_and_black_and_a_drag_past_them_stays_there() {
    let (core, said) = core(ColorPanel::new().color(Color::Rgb(0, 128, 0)));
    let area = core.layout.area();
    core.drag_to(PanelPart::Area, area.x - 50.0, area.y - 50.0);
    core.drag_to(PanelPart::Area, area.x + area.width + 50.0, area.y);
    core.drag_to(PanelPart::Area, area.x + area.width, area.y + area.height + 50.0);
    assert_eq!(*said.borrow(), [Color::WHITE, Color::GREEN, Color::BLACK]);
    // Black has no hue, and the panel still knows the one it came from.
    core.drag_to(PanelPart::Area, area.x + area.width, area.y);
    assert_eq!(said.borrow().last(), Some(&Color::GREEN));
    assert_eq!(text(&core), "#00ff00");
}

#[test]
fn the_same_place_twice_is_said_once() {
    let (core, said) = core(ColorPanel::new().color(Color::RED));
    let bar = core.layout.alpha().unwrap();
    core.drag_to(PanelPart::Alpha, bar.x, bar.y);
    core.drag_to(PanelPart::Alpha, bar.x - 5.0, bar.y);
    assert_eq!(*said.borrow(), [Color::RED.with_opacity(0)]);
}

#[test]
fn a_color_is_taken_as_it_is_typed_and_the_text_is_left_alone() {
    let (core, said) = core(ColorPanel::new());
    core.runtime.text.set_text("hsl(0 100% 50%");
    core.typed("hsl(0 100% 50%");
    assert!(said.borrow().is_empty(), "it is half typed");
    core.runtime.text.set_text("hsl(0 100% 50%)");
    core.typed("hsl(0 100% 50%)");
    assert_eq!(*said.borrow(), [Color::RED]);
    assert_eq!(text(&core), "hsl(0 100% 50%)");
}

#[test]
fn a_panel_without_alpha_has_no_bar_for_it_and_makes_what_is_typed_opaque() {
    let (core, said) = core(ColorPanel::new().alpha(false));
    assert!(core.layout.alpha().is_none());
    core.typed("#ff000080");
    assert_eq!(*said.borrow(), [Color::RED]);
}

#[test]
fn the_arrows_move_the_part_that_tab_went_to() {
    let (core, _) = core(ColorPanel::new().color(Hsva::try_new(10, 50, 50, 50).unwrap()));
    let (plain, shift) = (
        Modifiers::default(),
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    );
    core.key(&NamedKey::ArrowRight, &plain);
    core.key(&NamedKey::ArrowDown, &shift);
    assert_eq!(core.runtime.color.get(), Hsva::try_new(10, 51, 40, 50).unwrap());
    core.key(&NamedKey::Tab, &plain);
    core.key(&NamedKey::ArrowLeft, &plain);
    core.key(&NamedKey::Tab, &plain);
    core.key(&NamedKey::End, &plain);
    assert_eq!(core.runtime.color.get(), Hsva::try_new(9, 51, 40, 100).unwrap());
}

#[test]
fn a_new_color_from_outside_is_taken_over_and_the_same_one_leaves_what_was_picked() {
    let mut state = ColorPanelState::create(ColorPanel::new().color(Color::RED));
    state.runtime.color.set(Hsva::from_color(Color::BLUE));
    state.adopt_config_from(ColorPanelState::create(ColorPanel::new().color(Color::RED)));
    assert_eq!(state.runtime.color.get().to_color(), Color::BLUE);
    state.adopt_config_from(ColorPanelState::create(ColorPanel::new().color(Color::GREEN)));
    assert_eq!(state.runtime.color.get().to_color(), Color::GREEN);
}

#[test]
fn the_swatches_go_on_in_a_new_row_and_the_panel_is_as_tall_as_they_are() {
    let layout = |swatches| PanelLayout {
        width: ColorPanel::DEFAULT_WIDTH,
        alpha: true,
        swatches,
    };
    let one_row = layout(1).swatches_in_row();
    assert!(layout(0).height() < layout(1).height());
    assert_eq!(layout(1).height(), layout(one_row).height());
    assert!(layout(one_row).height() < layout(one_row + 1).height());
    assert!(
        layout(one_row).swatch(one_row - 1).x + PanelLayout::SWATCH <= ColorPanel::DEFAULT_WIDTH - PanelLayout::PADDING
    );
}

#[tokio::test]
async fn a_drag_is_followed_out_of_the_panel_on_a_dense_screen_and_ends_with_the_release() {
    let said = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&said);
    let swatch = Swatch::new(SwatchId::new(1), Hsva::from_color(Color::BLUE), false);
    let ctx = context(2.0);
    let element = ColorPanel::new()
        .color(Color::RED)
        .swatches([swatch])
        .on_change(move |color| seen.borrow_mut().push(color))
        .to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);
    let commands = aimer_widget::testing::record_retained_paint(element.as_ref(), &ctx);
    assert!(!aimer_widget::testing::all_commands(&commands).is_empty());

    let mut dispatcher = EventDispatcher::new();
    let mut send = |x: f32, y: f32, event: fn(PointerInfo) -> ElementEvent| {
        let info = PointerInfo::mouse(Vec2d { x, y }, PointerButton::Primary);
        let _ = dispatcher.dispatch(element.as_ref(), info.pos, &event(info));
    };
    send(20.0, 20.0, ElementEvent::PointerDown);
    send(-40.0, 500.0, ElementEvent::PointerMove);
    assert_eq!(said.borrow().last(), Some(&Color::BLACK));
    send(-40.0, 500.0, ElementEvent::PointerUp);
    let before = said.borrow().len();
    send(100.0, 40.0, ElementEvent::PointerMove);
    assert_eq!(said.borrow().len(), before, "it was let go");
}

#[tokio::test]
async fn only_the_text_is_moved_in_the_panel_and_not_the_panel_in_what_builds_it() {
    let mut ctx = context(2.0);
    ctx.set_parent_pos(Vec2d { x: 100.0, y: 50.0 });
    let (core, _) = core(ColorPanel::new());
    let field = PanelCore::field(&core).to_element(&ctx);
    let panel = ColorPanelElement {
        core,
        field,
        bounds: InteractionBounds::new(),
    };
    let rect = panel.core.layout.field();
    let (geometry, _) = panel
        .child_geometry_at(&ctx, panel.field.as_ref(), 0)
        .expect("the text has a place");
    assert_eq!((geometry.x, geometry.y), (rect.x, rect.y));
    let inside = panel
        .child_context_at(&ctx, panel.field.as_ref(), 0)
        .expect("the text has a place");
    assert_eq!(
        (inside.parent_pos().x, inside.parent_pos().y),
        (100.0 + rect.x, 50.0 + rect.y)
    );
    // What builds the panel asks it for the place of the panel too.
    assert!(panel.child_geometry_at(&ctx, &panel, 0).is_none());
    assert!(panel.child_context_at(&ctx, &panel, 0).is_none());
}

/// A click leaves no ring behind, and the area never has one: its thumb shows where the arrows are.
#[tokio::test]
async fn only_a_bar_the_keyboard_is_on_has_a_ring() {
    use aimer_cupid::draw_cmd::DrawCommand;

    let ctx = context(1.0);
    let element = ColorPanel::new().color(Color::Rgb(90, 103, 143)).to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);
    let (red, green, blue, alpha) = ThemeTokens::light().colors.primary.to_rgba();
    let rings = || {
        element.update(&ctx);
        let lists = aimer_widget::testing::record_retained_paint(element.as_ref(), &ctx);
        aimer_widget::testing::all_commands(&lists)
            .iter()
            .filter(|command| {
                matches!(command, DrawCommand::FillRect { border_color, border_width, .. }
                    if border_width[0] > 0.0 && border_color.to_rgba8().0 == [red, green, blue, alpha])
            })
            .count()
    };
    let layout = PanelLayout {
        width: ColorPanel::DEFAULT_WIDTH,
        alpha: true,
        swatches: 0,
    };
    let mut dispatcher = EventDispatcher::new();
    let mut send = |at: Vec2d, event: ElementEvent| {
        let _ = dispatcher.dispatch(element.as_ref(), at, &event);
    };
    let mut click = |rect: Rect, send: &mut dyn FnMut(Vec2d, ElementEvent)| {
        let at = Vec2d {
            x: rect.x + rect.width / 3.0,
            y: rect.y + rect.height / 2.0,
        };
        let info = PointerInfo::mouse(at, PointerButton::Primary);
        send(at, ElementEvent::PointerDown(info));
        send(at, ElementEvent::PointerUp(info));
    };
    let key = |key: NamedKey| ElementEvent::KeyInput {
        key,
        action: KeyAction::Pressed,
        modifiers: Modifiers::default(),
    };

    assert_eq!(rings(), 0, "it has just opened");
    click(layout.area(), &mut send);
    assert_eq!(rings(), 0, "the area was clicked");
    click(layout.hue(), &mut send);
    assert_eq!(rings(), 0, "the hue was clicked");
    send(Vec2d::default(), key(NamedKey::ArrowRight));
    assert_eq!(rings(), 1, "the arrows move the hue");
    click(layout.hue(), &mut send);
    assert_eq!(rings(), 0, "the mouse is back");
    click(layout.area(), &mut send);
    send(Vec2d::default(), key(NamedKey::ArrowRight));
    assert_eq!(rings(), 0, "the arrows move the area");
    send(Vec2d::default(), key(NamedKey::Tab));
    assert_eq!(rings(), 1, "Tab went on to the hue");
}
