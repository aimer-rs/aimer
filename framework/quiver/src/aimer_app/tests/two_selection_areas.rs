//! Two `SelectionArea`s on one page: a drag in either selects there, whichever held the
//! selection before.

use std::cell::RefCell;
use std::rc::Rc;

use super::*;

use aimer_text::{SelectionArea, Text};
use aimer_widget::PointerKey;
use aimer_text_selection::selectable::SelectionScope;
use aimer_text_selection::session::SelectionSession;
use winit::event::ElementState;

/// Hands out the session of the area it is in.
struct Spy {
    session: Rc<RefCell<Option<Rc<SelectionSession>>>>,
    text: Text,
}

impl Widget for Spy {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let scope = ctx.get_state::<SelectionScope>().expect("the spy is in a selection area");
        *self.session.borrow_mut() = Some(Rc::clone(&scope.0));
        self.text.to_element(ctx)
    }
}

fn drag(app: &mut HeadlessAimerApp<impl Widget + 'static>, y: f64) {
    let move_to = |app: &mut HeadlessAimerApp<_>, x: f64| {
        app.send_window_event(WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, y),
        });
        app.pump_frames(1);
    };
    let button = |app: &mut HeadlessAimerApp<_>, state| {
        app.send_window_event(WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: winit::event::MouseButton::Left,
        });
        app.pump_frames(1);
    };
    move_to(app, 5.0);
    button(app, ElementState::Pressed);
    for x in [20.0, 40.0, 60.0] {
        move_to(app, x);
    }
    button(app, ElementState::Released);
}

type Sessions = [Rc<RefCell<Option<Rc<SelectionSession>>>>; 2];

fn areas(sessions: &Sessions) -> aimer_widget::AnyWidget {
    Column::new()
        .children(sessions.clone().map(|session| {
            SizedBox::new()
                .width(300.0)
                .height(40.0)
                .child(SelectionArea::new().child(Spy {
                    session,
                    text: Text::new("selectable words"),
                }))
                .boxed()
        }))
        .boxed()
}

/// Drags in each area in turn, starting in the one that has no selection as often as not.
fn drag_in_turn(sessions: &Sessions, root: impl Widget + 'static) {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, 200),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    let selected = |area: usize| {
        let session = sessions[area].borrow();
        session.as_ref().expect("the area was built").selected_text()
    };
    for (step, area) in [0, 0, 1, 1, 0, 1, 0].into_iter().enumerate() {
        drag(&mut app, 8.0 + 40.0 * area as f64);
        assert!(!selected(area).is_empty(), "step {step}: area {area} has no selection");
        let session = sessions[area].borrow().clone().expect("the area was built");
        assert!(
            !session.end(PointerKey::new(aimer_events::pointer::PointerSource::Mouse, 0)),
            "step {step}: area {area} did not hear the release"
        );
        assert_eq!(selected(1 - area), "", "step {step}: the other area kept its selection");
    }
}

#[test]
fn a_drag_selects_in_the_area_it_is_in_whichever_was_selected_before() {
    let sessions = Sessions::default();
    drag_in_turn(&sessions, areas(&sessions));
}

#[test]
fn the_same_in_a_scroll_view() {
    let sessions = Sessions::default();
    drag_in_turn(&sessions, aimer_scroll::Scrollable::new().child(areas(&sessions)));
}

#[test]
fn the_same_under_a_theme() {
    let sessions = Sessions::default();
    let root = aimer_style::AnimatedTheme::new()
        .data(aimer_style::ThemeData::default())
        .child(areas(&sessions));
    drag_in_turn(&sessions, root);
}

#[test]
fn the_same_in_a_scroll_view_under_a_theme() {
    let sessions = Sessions::default();
    let root = aimer_style::AnimatedTheme::new()
        .data(aimer_style::ThemeData::default())
        .child(aimer_scroll::Scrollable::new().child(areas(&sessions)));
    drag_in_turn(&sessions, root);
}
