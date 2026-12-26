//! A panic in an event handler of a debug build leaves the application running.

use super::*;

use aimer_events::element::{KeyAction, Modifiers, NamedKey};
use aimer_input::button::Button;
use aimer_shortcut::menu::{AppMenu, Menu, clear_app_menu, set_app_menu};
use aimer_shortcut::{ChordMods, Key as ChordKey, KeyChord};
use aimer_utils::callback::VoidCallback;
use aimer_widget::Shortcuts;
use winit::event::{ElementState, MouseButton};

/// A handler that panics on its first `bad` calls and counts the others.
#[derive(Clone, Default)]
struct Calls {
    bad: Rc<Cell<u32>>,
    good: Rc<Cell<u32>>,
}

impl Calls {
    fn new(bad: u32) -> Self {
        let calls = Calls::default();
        calls.bad.set(bad);
        calls
    }

    fn run(&self) {
        if self.bad.get() > 0 {
            self.bad.set(self.bad.get() - 1);
            panic!("a bug in a handler");
        }
        self.good.set(self.good.get() + 1);
    }

    fn callback(&self) -> VoidCallback {
        let calls = self.clone();
        VoidCallback::from(move || calls.run())
    }
}

fn open<W: Widget + 'static>(widget: W) -> HeadlessAimerApp<impl Widget + 'static + use<W>> {
    let mut app = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    app
}

fn button() -> Button<aimer_container::SizedBox> {
    Button::new().child(aimer_container::SizedBox::new().width(100.0).height(40.0))
}

fn mouse<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, state: ElementState) {
    app.send_window_event(WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Left,
    });
    app.pump_frames(2);
}

fn move_to<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, x: f64, y: f64) {
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    });
    app.pump_frames(2);
}

fn click<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, x: f64, y: f64) {
    move_to(app, x, y);
    mouse(app, ElementState::Pressed);
    mouse(app, ElementState::Released);
}

#[test]
fn a_button_works_again_after_its_handler_panicked() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (first, second) = (Calls::new(1), Calls::new(0));
    let mut app = open(Column::new().children([
        button().on_press(first.callback()),
        button().on_press(second.callback()),
    ]));

    click(&mut app, 10.0, 20.0);
    assert_eq!((first.bad.get(), first.good.get()), (0, 0), "the handler did not run");
    click(&mut app, 10.0, 60.0);
    click(&mut app, 10.0, 20.0);

    assert_eq!((first.good.get(), second.good.get()), (1, 1));
    assert!(!app.app.event_dispatcher.has_capture(), "the pointer is still captured");
}

#[test]
fn an_async_handler_may_panic() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    // An async handler is taken by its first press, so another one shows that such work still runs.
    let (first, second) = (Calls::new(1), Calls::new(0));
    let handler = |calls: &Calls| {
        let calls = calls.clone();
        VoidCallback::from_async(move || async move { calls.run() })
    };
    let mut app =
        open(Column::new().children([button().on_press(handler(&first)), button().on_press(handler(&second))]));

    click(&mut app, 10.0, 20.0);
    assert_eq!((first.bad.get(), first.good.get()), (0, 0), "the handler did not run");
    click(&mut app, 10.0, 60.0);

    assert_eq!(second.good.get(), 1);
}

#[test]
fn a_hover_handler_that_panics_runs_once_for_each_crossing() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let calls = Calls::new(1);
    let mut app = open(
        Column::new().children([aimer_input::mouse_region::MouseRegion::new()
            .on_hover_enter(calls.callback())
            .child(aimer_container::SizedBox::new().width(100.0).height(40.0))]),
    );

    move_to(&mut app, 10.0, 20.0);
    move_to(&mut app, 12.0, 20.0);
    assert_eq!((calls.bad.get(), calls.good.get()), (0, 0));
    move_to(&mut app, 300.0, 200.0);
    move_to(&mut app, 10.0, 20.0);

    assert_eq!(calls.good.get(), 1);
}

#[test]
fn a_shortcut_that_panics_keeps_its_chord() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let chord = KeyChord::new(ChordMods::CTRL, ChordKey::Char('k'));
    let (scope, menu) = (Calls::new(1), Calls::new(0));
    let (run, in_menu) = (scope.clone(), menu.clone());
    set_app_menu(AppMenu::new().menu(Menu::new("File").item_with("Again", Some(chord.clone()), move || in_menu.run())));
    let mut app = open(
        Shortcuts::new()
            .window(true)
            .bind(chord, move || run.run())
            .child(button()),
    );

    let modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    for _ in 0..2 {
        app.send_user_event(AimerNativePlatformEvent::NativeInput {
            event: ElementEvent::KeyInput {
                key: NamedKey::Other("k".into()),
                action: KeyAction::Pressed,
                modifiers: modifiers.clone(),
            },
            modifiers: modifiers.clone(),
        });
    }
    clear_app_menu();

    assert_eq!((scope.bad.get(), scope.good.get()), (0, 1));
    assert_eq!(menu.good.get(), 0, "the chord went on to the menu");
}
