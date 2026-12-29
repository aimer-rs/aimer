//! With a handler for it, a panic while a frame is drawn costs that frame only.

use super::*;

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::frame_panic::on_frame_panic;
use aimer_container::SizedBox;

/// Where the element under test panics.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bad {
    Nowhere,
    Update,
    Layout,
    CanPaint,
    Paint,
}

const PLACES: [Bad; 4] = [Bad::Update, Bad::Layout, Bad::CanPaint, Bad::Paint];

struct Shared {
    bad: Cell<Bad>,
    painted: Cell<u32>,
}

impl Shared {
    fn new(bad: Bad) -> Rc<Shared> {
        Rc::new(Shared {
            bad: Cell::new(bad),
            painted: Cell::new(0),
        })
    }

    fn at(&self, place: Bad) {
        assert!(self.bad.get() != place, "a bug in {place:?}")
    }
}

struct Picture(Rc<Shared>);

impl Widget for Picture {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        Element::boxed(self)
    }
}
impl VisitorElement for Picture {}
impl Rebuildable for Picture {}
impl EventElement for Picture {}
impl Element for Picture {
    fn name(&self) -> &'static str {
        "Picture"
    }
}
impl LayoutElement for Picture {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        self.0.at(Bad::Layout);
        ResolvedSize {
            width: 40.0,
            height: 30.0,
        }
    }
}
impl Drawable for Picture {
    fn update(&self, _ctx: &BuildContext) {
        self.0.at(Bad::Update);
        // As a game does, so that every frame draws it.
        aimer_events::window::request_animation_frame();
    }
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        self.0.at(Bad::CanPaint);
        true
    }
    fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
        true
    }
    fn paint(&self, ctx: &BuildContext) {
        let canvas = aimer_canvas::Canvas::of(ctx);
        canvas.set_alpha(0.5);
        self.0.at(Bad::Paint);
        canvas.restore_alpha();
        canvas.finish();
        self.0.painted.set(self.0.painted.get() + 1);
    }
}

aimer_tls::thread_local! {
    static SAID: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}

/// Handles panics until it is dropped.
struct Handled;
impl Handled {
    fn new() -> Handled {
        SAID.take();
        on_frame_panic(Some(|message| SAID.with_borrow_mut(|s| s.push(message.to_owned()))));
        Handled
    }
}
impl Drop for Handled {
    fn drop(&mut self) {
        on_frame_panic(None)
    }
}

/// The picture is nested, so that the panic leaves the walk of several elements.
fn open(shared: &Rc<Shared>) -> HeadlessAimerApp<impl Widget + 'static + use<>> {
    AimerApp::start_headless_with(
        Column::new().children([
            SizedBox::new().width(20.0).height(20.0).boxed(),
            SizedBox::new().child(Picture(shared.clone())).boxed(),
            SizedBox::new().width(20.0).height(20.0).boxed(),
        ]),
        HeadlessOptions {
            size: PhysicalSize::new(200, 100),
            scale_factor: 1.0,
        },
    )
}

#[test]
fn a_frame_that_panics_is_given_up_and_the_next_one_drawn() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _handled = Handled::new();
    for place in PLACES {
        let shared = Shared::new(Bad::Nowhere);
        let mut app = open(&shared);
        app.pump_frames(3);
        assert!(shared.painted.get() > 0, "{place:?}: the picture is not drawn");
        let nodes = app.render_ops().len();

        shared.bad.set(place);
        // Layout is asked for again only after a change of size. That draws a frame at once.
        app.send_window_event(WindowEvent::Resized(PhysicalSize::new(210, 100)));
        let said = SAID.take();
        assert_eq!(said.len(), 1, "{place:?}: {said:?}");
        assert!(said[0].contains(&format!("a bug in {place:?}")), "{said:?}");
        assert!(said[0].contains("frame_panics.rs"), "no source line: {said:?}");

        shared.bad.set(Bad::Nowhere);
        let painted = shared.painted.get();
        aimer_events::window::request_animation_frame();
        app.render_frame();
        assert!(shared.painted.get() > painted, "{place:?}: not drawn again");
        assert_eq!(app.render_ops().len(), nodes, "{place:?}: the tree is not whole");
        let (_, damage) = app.last_frame_result.as_ref().expect("a frame was drawn");
        assert!(damage.is_full(), "{place:?}: the lost frame is not made up for");
        assert!(SAID.take().is_empty(), "{place:?}");
    }
}

#[test]
fn the_very_first_frame_may_panic() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _handled = Handled::new();
    for place in PLACES {
        let shared = Shared::new(place);
        let mut app = open(&shared);
        app.render_frame();
        assert_eq!(SAID.take().len(), 1, "{place:?}");
        shared.bad.set(Bad::Nowhere);
        app.render_frame();
        app.render_frame();
        assert!(shared.painted.get() > 0, "{place:?}: not drawn");
    }
}

#[test]
fn without_a_handler_the_panic_goes_on() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    drop(Handled::new());
    let shared = Shared::new(Bad::Paint);
    let mut app = open(&shared);
    assert!(catch_unwind(AssertUnwindSafe(|| app.render_frame())).is_err());
    assert!(SAID.take().is_empty());
}
