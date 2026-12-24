use std::cell::Cell;
use std::rc::Rc;

use super::*;
use aimer_events::element::{KeyAction, Modifiers, NamedKey};
use aimer_shortcut::global::GlobalShortcutId;
use aimer_shortcut::menu::{AppMenu, Menu, MenuEntry, set_app_menu};
use aimer_shortcut::{ChordMods, Key, KeyChord};
use aimer_widget::Shortcuts;

struct Blank;
impl Widget for Blank {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        BlankElement.boxed()
    }
}
struct BlankElement;
impl Drawable for BlankElement {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for BlankElement {
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        Some((Vec2d::default(), Vec2d { x: 100.0, y: 100.0 }))
    }
}
impl Rebuildable for BlankElement {}
impl VisitorElement for BlankElement {}

impl Element for BlankElement {
    fn name(&self) -> &'static str {
        "BlankElement"
    }
}
impl EventElement for BlankElement {}

fn ctrl_k() -> KeyChord {
    KeyChord::new(ChordMods::CTRL, Key::Char('k'))
}

fn press_ctrl<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, letter: &str) {
    let modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    app.send_user_event(AimerNativePlatformEvent::NativeInput {
        event: ElementEvent::KeyInput {
            key: NamedKey::Other(letter.into()),
            action: KeyAction::Pressed,
            modifiers: modifiers.clone(),
        },
        modifiers,
    });
}

#[test]
fn a_window_shortcut_runs_from_a_key_press_that_reaches_the_app() {
    let hits = Rc::new(Cell::new(0));
    let seen = Rc::clone(&hits);
    let mut app = AimerApp::start_headless(
        Shortcuts::new()
            .window(true)
            .bind(ctrl_k(), move || seen.set(seen.get() + 1))
            .child(Blank),
    );
    app.render_frame();

    press_ctrl(&mut app, "k");
    press_ctrl(&mut app, "j");

    assert_eq!(hits.get(), 1, "only the bound chord runs the action");
}

#[test]
fn a_double_tap_shortcut_runs_when_the_window_reports_the_double_tap() {
    let hits = Rc::new(Cell::new(0));
    let seen = Rc::clone(&hits);
    let mut app = AimerApp::start_headless(
        Shortcuts::new()
            .window(true)
            .bind_str("DoubleShift", move || seen.set(seen.get() + 1))
            .child(Blank),
    );
    app.render_frame();

    // What the window's event loop sends once the detector has seen two taps: the key named for the gesture, with nothing
    // held, since the tap that finished it is let go.
    let double_tap = |name: &str| AimerNativePlatformEvent::NativeInput {
        event: ElementEvent::KeyInput {
            key: NamedKey::Other(name.into()),
            action: KeyAction::Pressed,
            modifiers: Modifiers::default(),
        },
        modifiers: Modifiers::default(),
    };
    app.send_user_event(double_tap("DoubleShift"));
    app.send_user_event(double_tap("DoubleCtrl"));

    assert_eq!(hits.get(), 1, "only the bound double tap runs the action");
}

#[test]
fn a_double_tap_made_with_a_modifier_held_runs_its_own_shortcut() {
    let (plain, held) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (seen_plain, seen_held) = (Rc::clone(&plain), Rc::clone(&held));
    let mut app = AimerApp::start_headless(
        Shortcuts::new()
            .window(true)
            .bind_str("DoubleShift", move || seen_plain.set(seen_plain.get() + 1))
            .bind_str("Cmd+DoubleShift", move || seen_held.set(seen_held.get() + 1))
            .child(Blank),
    );
    app.render_frame();

    // The tap that finished it is let go, and the modifier held through it is not.
    let double_tap = |meta: bool| {
        let modifiers = Modifiers {
            meta,
            ..Modifiers::default()
        };
        AimerNativePlatformEvent::NativeInput {
            event: ElementEvent::KeyInput {
                key: NamedKey::Other("DoubleShift".into()),
                action: KeyAction::Pressed,
                modifiers: modifiers.clone(),
            },
            modifiers,
        }
    };
    app.send_user_event(double_tap(true));
    assert_eq!((plain.get(), held.get()), (0, 1), "Cmd held runs only the Cmd shortcut");
    app.send_user_event(double_tap(false));
    assert_eq!(
        (plain.get(), held.get()),
        (1, 1),
        "nothing held runs only the plain one"
    );
}

#[test]
fn a_menu_item_chosen_in_the_native_menu_runs_in_the_app() {
    let hits = Rc::new(Cell::new(0));
    let seen = Rc::clone(&hits);
    let menu = Menu::new("File").item_with("Save", Some(ctrl_k()), move || seen.set(seen.get() + 1));
    let MenuEntry::Item(item) = &menu.entries()[0] else {
        panic!("an item")
    };
    let id = item.id();
    set_app_menu(AppMenu::new().menu(menu));
    let mut app = AimerApp::start_headless(Blank);
    app.render_frame();

    app.send_user_event(AimerNativePlatformEvent::MenuItem(id));
    assert_eq!(hits.get(), 1);

    // With no native menu bar the same item answers its chord.
    press_ctrl(&mut app, "k");
    assert_eq!(hits.get(), 2);
}

#[test]
fn a_global_shortcut_that_nobody_holds_is_ignored() {
    let mut app = AimerApp::start_headless(Blank);
    app.render_frame();

    app.send_user_event(AimerNativePlatformEvent::GlobalShortcut(GlobalShortcutId::from_raw(7)));
}

#[test]
fn a_tray_event_runs_its_handler_in_the_app_until_it_is_unsubscribed() {
    use aimer_platform::tray::{self, TrayButton, TrayEvent, TrayItemId};

    let seen = Rc::new(Cell::new(None));
    let sink = Rc::clone(&seen);
    let subscription = tray::subscribe(move |event| sink.set(Some(event)));
    let id = subscription.id();
    let mut app = AimerApp::start_headless(Blank);
    app.render_frame();

    app.send_user_event(AimerNativePlatformEvent::Tray {
        id,
        event: TrayEvent::MenuItem(TrayItemId(3)),
    });
    assert_eq!(seen.get(), Some(TrayEvent::MenuItem(TrayItemId(3))));

    drop(subscription);
    seen.set(None);
    app.send_user_event(AimerNativePlatformEvent::Tray {
        id,
        event: TrayEvent::Click(TrayButton::Left),
    });
    assert_eq!(seen.get(), None, "a tray nobody holds is ignored");
}

#[test]
fn a_watcher_of_the_modifiers_hears_them_wherever_the_pointer_is() {
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = Rc::clone(&seen);
    let mut app = AimerApp::start_headless(
        Shortcuts::new()
            .window(true)
            .on_modifiers(move |held| log.borrow_mut().push(held))
            .child(Blank),
    );
    app.render_frame();

    let changed = |modifiers: Modifiers| AimerNativePlatformEvent::NativeInput {
        event: ElementEvent::ModifiersChanged(modifiers),
        modifiers,
    };
    app.send_user_event(changed(Modifiers {
        shift: true,
        ..Modifiers::default()
    }));
    app.send_user_event(changed(Modifiers::default()));

    assert_eq!(&*seen.borrow(), &[ChordMods::SHIFT, ChordMods::NONE]);
}
