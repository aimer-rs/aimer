//! `rebuild_all_widgets` runs every build again and keeps every state.

use super::*;

use aimer_widget::{Key, StateUpdater};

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
    assert!(
        inner.builds.get() > inner_builds,
        "the widget below it was not built again"
    );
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

    assert_eq!(
        journal.builds.get(),
        1,
        "a tree made after the request was rebuilt for it"
    );
}

/// Counts, and panics above a limit that a hot reload can lift.
struct Fragile {
    shared: Rc<Limit>,
    /// Handed down by the parent.
    label: i32,
    key: Option<Key>,
}

struct Limit {
    highest: Cell<i32>,
    /// Whether it is the queued update that panics, and not the build.
    in_update: Cell<bool>,
    /// Whether taking over the parent's configuration panics.
    in_adopt: Cell<bool>,
    key: Option<Key>,
    builds: Cell<usize>,
    shown: Cell<Option<(i32, i32)>>,
    updater: Cell<Option<StateUpdater<FragileState>>>,
    parent: Cell<Option<StateUpdater<FragileParentState>>>,
}

struct FragileState {
    widget: Fragile,
    count: i32,
}

impl State<Fragile> for FragileState {
    fn create(widget: Fragile) -> Self {
        FragileState { widget, count: 0 }
    }

    fn adopt_config_from(&mut self, new: Self) {
        assert!(!new.widget.shared.in_adopt.get(), "bad configuration");
        self.widget = new.widget
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let shared = this.widget.shared.clone();
        shared.updater.set(Some(this.updater()));
        shared.builds.set(shared.builds.get() + 1);
        shared.shown.set(None);
        assert!(this.count <= shared.highest.get(), "{} is too many", this.count);
        shared.shown.set(Some((this.widget.label, this.count)));
        SizedBox::new().width(Dimension::Px(40.0)).height(Dimension::Px(40.0))
    }
}

impl Widget for Fragile {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let key = self.key.clone();
        StatefulElement::from_widget::<Self, FragileState>(self, ctx, "Fragile", key)
    }
}

struct FragileParent(Rc<Limit>);
struct FragileParentState {
    shared: Rc<Limit>,
    label: i32,
}

impl State<FragileParent> for FragileParentState {
    fn create(widget: FragileParent) -> Self {
        FragileParentState {
            shared: widget.0,
            label: 0,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        this.shared.parent.set(Some(this.updater()));
        Fragile {
            shared: this.shared.clone(),
            label: this.label,
            key: this.shared.key.clone(),
        }
    }
}

impl Widget for FragileParent {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, FragileParentState>(self, ctx, "FragileParent", None)
    }
}

impl Limit {
    fn new(key: Option<Key>) -> Rc<Limit> {
        Rc::new(Limit {
            highest: Cell::new(2),
            in_update: Cell::new(false),
            in_adopt: Cell::new(false),
            key,
            builds: Cell::new(0),
            shown: Cell::new(None),
            updater: Cell::new(None),
            parent: Cell::new(None),
        })
    }

    fn add(self: &Rc<Self>, amount: i32) {
        let shared = self.clone();
        self.updater.get().expect("it was built").set_state(move |state| {
            state.count += amount;
            assert!(!shared.in_update.get(), "a bad update")
        })
    }
}

fn open_fragile(limit: &Rc<Limit>) -> HeadlessAimerApp<impl Widget + 'static + use<>> {
    let mut app = AimerApp::start_headless_with(
        FragileParent(limit.clone()),
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(8);
    assert_eq!(limit.shown.get(), Some((0, 0)));
    app
}

#[test]
fn a_panicked_widget_comes_back_with_its_state() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for key in [None, Some(Key::from("fragile"))] {
        let limit = Limit::new(key);
        let mut app = open_fragile(&limit);
        limit.add(3);
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), None, "it did not panic");

        limit.highest.set(10);
        crate::rebuild_all_widgets();
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), Some((0, 3)));

        limit.add(1);
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), Some((0, 4)), "it does not take updates again");
    }
}

#[test]
fn a_parent_that_builds_again_does_not_take_the_state_of_a_panicked_widget() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for key in [None, Some(Key::from("fragile"))] {
        let limit = Limit::new(key);
        let mut app = open_fragile(&limit);
        limit.add(3);
        app.pump_frames(8);
        for _ in 0..2 {
            limit.parent.get().unwrap().set_state(|state| state.label += 1);
            app.pump_frames(8);
        }

        limit.highest.set(10);
        crate::rebuild_all_widgets();
        app.pump_frames(8);
        assert_eq!(
            limit.shown.get(),
            Some((2, 3)),
            "the parent's newest label and the old count"
        );
    }
}

#[test]
fn a_widget_that_panics_again_waits_for_the_next_request() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for key in [None, Some(Key::from("fragile"))] {
        let limit = Limit::new(key);
        let mut app = open_fragile(&limit);
        limit.add(3);
        app.pump_frames(8);
        let builds = limit.builds.get();
        app.render_frame();
        limit.parent.get().unwrap().set_state(|state| state.label += 1);
        app.pump_frames(8);
        assert_eq!(limit.builds.get(), builds, "nothing new could make it work");

        crate::rebuild_all_widgets();
        app.pump_frames(8);
        assert_eq!((limit.builds.get(), limit.shown.get()), (builds + 1, None));

        limit.highest.set(10);
        crate::rebuild_all_widgets();
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), Some((1, 3)));
    }
}

#[test]
fn a_widget_comes_back_after_an_update_that_panicked() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for key in [None, Some(Key::from("fragile"))] {
        let limit = Limit::new(key);
        let mut app = open_fragile(&limit);
        limit.in_update.set(true);
        limit.add(1);
        app.pump_frames(8);

        limit.in_update.set(false);
        crate::rebuild_all_widgets();
        app.pump_frames(8);
        limit.add(1);
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), Some((0, 2)));
    }
}

#[test]
fn a_widget_that_lost_its_state_starts_over() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for key in [None, Some(Key::from("fragile"))] {
        let limit = Limit::new(key);
        let mut app = open_fragile(&limit);
        limit.add(1);
        limit.in_adopt.set(true);
        limit.shown.set(None);
        limit.parent.get().unwrap().set_state(|state| state.label += 1);
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), None, "it did not panic");

        limit.in_adopt.set(false);
        crate::rebuild_all_widgets();
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), Some((1, 0)));

        limit.add(1);
        app.pump_frames(8);
        assert_eq!(limit.shown.get(), Some((1, 1)));
    }
}
