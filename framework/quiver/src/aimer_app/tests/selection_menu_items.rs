//! Rows an app adds to the menu of a selection, and texts kept out of a selection.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use super::*;

use aimer_input::gesture::gesture_detector::GestureDetector;
use aimer_text::{SelectionArea, SelectionExclusion, Text};
use aimer_widget::{State, StateUpdater, StateView, StatefulElement};
use winit::event::{ElementState, MouseButton};

type Heard = Rc<RefCell<Vec<String>>>;

fn start(root: impl Widget + 'static) -> HeadlessAimerApp<impl Widget + 'static> {
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(400, 400),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    app
}

fn move_to(app: &mut HeadlessAimerApp<impl Widget + 'static>, x: f64, y: f64) {
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    });
    app.pump_frames(1);
}

fn button(app: &mut HeadlessAimerApp<impl Widget + 'static>, state: ElementState, button: MouseButton) {
    app.send_window_event(WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button,
    });
    app.pump_frames(1);
}

fn click(app: &mut HeadlessAimerApp<impl Widget + 'static>, x: f64, y: f64, which: MouseButton) {
    move_to(app, x, y);
    button(app, ElementState::Pressed, which);
    button(app, ElementState::Released, which);
}

/// Right-clicks at `(x, y)` and chooses the first row of the menu that opens there.
fn choose_first(app: &mut HeadlessAimerApp<impl Widget + 'static>, x: f64, y: f64) {
    click(app, x, y, MouseButton::Right);
    std::thread::sleep(Duration::from_millis(400));
    app.pump_frames(3);
    click(app, x + 24.0, y + 18.0, MouseButton::Left);
}

fn line(text: &'static str) -> aimer_widget::AnyWidget {
    SizedBox::new().width(300.0).height(40.0).child(Text::new(text)).boxed()
}

fn area(heard: &Heard) -> SelectionArea {
    let heard = heard.clone();
    SelectionArea::new().menu_item("Quote", move |text| heard.borrow_mut().push(text.to_owned()))
}

#[test]
fn a_row_of_the_app_leads_the_menu_and_is_given_the_selected_text() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let heard = Heard::default();
    let mut app = start(area(&heard).child(line("words")));
    choose_first(&mut app, 8.0, 8.0);
    assert_eq!(*heard.borrow(), ["words"]);
}

#[test]
fn a_region_inside_the_region_offers_its_rows_too() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let heard = Heard::default();
    let inner = SelectionArea::new().child(line("code"));
    let mut app = start(area(&heard).child(Column::new().children([line("words"), inner.boxed()])));
    choose_first(&mut app, 8.0, 48.0);
    assert_eq!(*heard.borrow(), ["code"]);
}

/// A region that is rebuilt with other rows on demand.
struct Page {
    heard: Heard,
    updater: Rc<RefCell<Option<StateUpdater<PageState>>>>,
}

struct PageState {
    round: usize,
    heard: Heard,
    updater: Rc<RefCell<Option<StateUpdater<PageState>>>>,
}

impl State<Page> for PageState {
    fn create(widget: Page) -> Self {
        Self {
            round: 0,
            heard: widget.heard,
            updater: widget.updater,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater.borrow_mut().get_or_insert(updater);
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let (heard, round) = (this.heard.clone(), this.round);
        SelectionArea::new()
            .menu_item("Quote", move |text| heard.borrow_mut().push(format!("{round}: {text}")))
            .child(line("words"))
    }
}

impl Widget for Page {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, PageState>(self, ctx, "Page", None).0.boxed()
    }
}

/// The texts of a rebuilt region keep their first session, so its old rows could stay
/// with it.
#[test]
fn a_rebuilt_region_does_what_its_rows_say_now() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (heard, updater) = (Heard::default(), Rc::new(RefCell::new(None)));
    let mut app = start(Page {
        heard: heard.clone(),
        updater: updater.clone(),
    });
    for _ in 0..3 {
        let page = updater.borrow();
        page.as_ref().expect("the page is mounted").set_state(|state| state.round += 1);
        app.pump_frames(2);
    }
    choose_first(&mut app, 8.0, 8.0);
    assert_eq!(*heard.borrow(), ["3: words"]);
}

#[test]
fn an_excluded_text_leaves_the_press_to_what_it_is_part_of() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for (excluded, expected) in [(false, 0), (true, 1)] {
        let taps = Rc::new(Cell::new(0));
        let count = taps.clone();
        let card = GestureDetector::new()
            .on_tap(move || count.set(count.get() + 1))
            .child(line("card"));
        let card = if excluded {
            SelectionExclusion::new().child(card).boxed()
        } else {
            card.boxed()
        };
        let mut app = start(SelectionArea::new().child(card));
        click(&mut app, 8.0, 8.0, MouseButton::Left);
        assert_eq!(taps.get(), expected, "excluded: {excluded}");
    }
}

#[test]
fn a_selection_drawn_across_an_excluded_text_leaves_it_out() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let heard = Heard::default();
    let mut app = start(area(&heard).child(Column::new().children([
        line("first"),
        SelectionExclusion::new().child(line("card")).boxed(),
        line("last"),
    ])));
    move_to(&mut app, 1.0, 8.0);
    button(&mut app, ElementState::Pressed, MouseButton::Left);
    for y in [30.0, 60.0, 88.0] {
        move_to(&mut app, 290.0, y);
    }
    button(&mut app, ElementState::Released, MouseButton::Left);
    choose_first(&mut app, 8.0, 8.0);
    assert_eq!(*heard.borrow(), ["first\nlast"]);
}

/// The shadow is drawn round the panel, and what is on the panel stays where it is.
#[test]
fn the_rows_of_a_menu_with_a_shadow_are_on_its_panel() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let heard = Heard::default();
    let shadow = aimer_style::BoxShadow::new().blur(60.0).offset_y(8.0);
    let look = aimer_ctxmenu::ContextMenuStyle::list().panel(aimer_style::BoxDecoration::new().add_shadow(shadow));
    let mut app = start(area(&heard).context_menu_style(look).child(line("words")));
    choose_first(&mut app, 8.0, 8.0);
    assert_eq!(*heard.borrow(), ["words"]);
}
