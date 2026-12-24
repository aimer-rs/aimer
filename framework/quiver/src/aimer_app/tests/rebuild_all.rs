//! `rebuild_all_widgets` runs every build again and keeps every state.

use super::*;

use aimer_widget::StateUpdater;

/// What a widget under test did, shared with the test.
#[derive(Default)]
struct Journal {
    creates: Cell<usize>,
    builds: Cell<usize>,
    /// The count the last build showed.
    shown: Cell<i32>,
    updater: RefCell<Option<StateUpdater<CounterState>>>,
}

impl Journal {
    fn add(&self, amount: i32) {
        let updater = self.updater.borrow().expect("the counter was built");
        updater.set_state(move |state| state.count += amount);
    }
}

/// Reads nothing but its own state, so no resize or theme change rebuilds it.
struct Counter {
    journal: Rc<Journal>,
    /// A counter below this one.
    inner: Option<Rc<Journal>>,
}

struct CounterState {
    journal: Rc<Journal>,
    inner: Option<Rc<Journal>>,
    count: i32,
}

impl State<Counter> for CounterState {
    fn create(widget: Counter) -> Self {
        widget.journal.creates.set(widget.journal.creates.get() + 1);
        CounterState {
            journal: widget.journal,
            inner: widget.inner,
            count: 0,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.journal.updater.borrow_mut() = Some(this.updater());
        this.journal.builds.set(this.journal.builds.get() + 1);
        this.journal.shown.set(this.count);
        match &this.inner {
            Some(inner) => Counter {
                journal: inner.clone(),
                inner: None,
            }
            .boxed(),
            None => SizedBox::new()
                .width(Dimension::Px(40.0))
                .height(Dimension::Px(40.0))
                .boxed(),
        }
    }
}

impl Widget for Counter {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, CounterState>(self, ctx, "RebuildAllCounter", None)
            .0
            .boxed()
    }
}

fn open(journal: &Rc<Journal>, inner: Option<&Rc<Journal>>) -> HeadlessAimerApp<impl Widget + 'static + use<>> {
    let mut app = AimerApp::start_headless_with(
        Counter {
            journal: journal.clone(),
            inner: inner.cloned(),
        },
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(8);
    app
}

#[test]
fn every_widget_builds_again_and_keeps_its_state() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (outer, inner) = (Rc::new(Journal::default()), Rc::new(Journal::default()));
    let mut app = open(&outer, Some(&inner));
    outer.add(3);
    inner.add(5);
    app.pump_frames(8);
    let (outer_builds, inner_builds) = (outer.builds.get(), inner.builds.get());

    crate::rebuild_all_widgets();
    app.pump_frames(8);

    assert!(outer.builds.get() > outer_builds, "the root was not built again");
    assert!(inner.builds.get() > inner_builds, "the widget below it was not built again");
    assert_eq!((outer.shown.get(), inner.shown.get()), (3, 5), "state was lost");
    assert_eq!(outer.creates.get(), 1, "the root's state was made again");

    // The updaters the last builds handed out still reach the mounted states.
    outer.add(1);
    inner.add(1);
    app.pump_frames(8);
    assert_eq!((outer.shown.get(), inner.shown.get()), (4, 6));
}

#[test]
fn requests_made_before_a_frame_share_one_rebuild() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let journal = Rc::new(Journal::default());
    let mut app = open(&journal, None);
    let builds = journal.builds.get();

    crate::rebuild_all_widgets();
    crate::rebuild_all_widgets();
    app.pump_frames(8);
    assert_eq!(journal.builds.get(), builds + 1);

    app.render_frame();
    app.render_frame();
    assert_eq!(journal.builds.get(), builds + 1, "a request was answered twice");
    assert!(!app.take_redraw_request(), "the application kept asking for frames");
}

#[test]
fn every_window_of_the_thread_is_asked_and_rebuilt() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (first, second) = (Rc::new(Journal::default()), Rc::new(Journal::default()));
    let mut a = open(&first, None);
    let mut b = open(&second, None);
    let builds = (first.builds.get(), second.builds.get());

    crate::rebuild_all_widgets();
    a.pump_frames(8);
    b.pump_frames(8);

    assert_eq!((first.builds.get(), second.builds.get()), (builds.0 + 1, builds.1 + 1));
}

#[test]
fn a_request_without_a_window_is_harmless_and_not_kept_for_a_later_one() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    crate::rebuild_all_widgets();
    let journal = Rc::new(Journal::default());

    let mut app = open(&journal, None);
    app.render_frame();

    assert_eq!(journal.builds.get(), 1, "a tree made after the request was rebuilt for it");
}
