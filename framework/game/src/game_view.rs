use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aimer_animation::TickerController;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::ResolvedSize;
use aimer_canvas::Canvas;
use aimer_events::element::ElementEvent;
use aimer_events::pointer::{PointerInfo, PointerSource};
use aimer_utils::AnimInstant;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, CreatedAt, Drawable, Element, EventDispatchContext, EventElement, EventResult, EventTreeRole,
    FocusNode, InteractionBounds, LayoutElement, PointerKey, Rebuildable, State, StateView, StatefulElement,
    VisitorElement, Widget,
};

use crate::{Input, InputEvent, Key};

/// A game that a [`GameView`] runs.
///
/// See the [crate documentation](crate) for an example.
pub trait Game: 'static {
    /// Moves the game on by one tick, which comes once a frame.
    ///
    /// The first tick has a [`dt`](GameFrame::dt) of zero, as does the first after a pause.
    fn update(&mut self, input: &Input, frame: GameFrame);

    /// Draws the game into a view of `size` logical pixels, after every tick, and when the view changes
    /// its size while the game is paused.
    fn draw(&mut self, canvas: &Canvas, size: ResolvedSize);
}

/// What a tick has to know about its frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameFrame {
    /// The seconds since the last tick, limited and scaled by the [`TickerController`].
    pub dt: f32,
    /// The time the game has run, which is all of `dt` so far.
    pub elapsed: Duration,
    /// The view, in logical pixels.
    pub size: ResolvedSize,
}

/// The game slot of a [`GameView`] that has not been given one yet.
///
/// It is not a game; finish the builder with [`GameView::game`].
pub struct RequiredGame;

type Create<G> = Box<dyn FnOnce() -> G>;

/// Runs a [`Game`]: one tick and one drawing for every frame of the window.
///
/// The view fills the space it is offered. It asks for the keyboard when it appears and when it is
/// pressed, and keeps Tab for the game. A pointer pressed on it belongs to it until it is let go, also
/// outside of it. What is in front of it, a menu in a `Stack` say, gets its events first.
///
/// The game lives as long as the view stays in the tree. Building the widget again does not begin a new
/// one; give the view another key for that.
///
/// # Examples
///
/// A view that a pause button can stop:
///
/// ```
/// use aimer_attribute::size::ResolvedSize;
/// use aimer_canvas::Canvas;
/// use aimer_game::{Game, GameFrame, GameView, Input, TickerController};
///
/// struct Pong;
///
/// impl Game for Pong {
///     fn update(&mut self, _input: &Input, _frame: GameFrame) {}
///     fn draw(&mut self, _canvas: &Canvas, _size: ResolvedSize) {}
/// }
///
/// let time = TickerController::running();
/// let view = GameView::new().controller(time.clone()).game(|| Pong);
///
/// time.pause();
/// ```
pub struct GameView<G = RequiredGame> {
    controller: Option<TickerController>,
    create: Option<Create<G>>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl GameView {
    /// Creates a builder for a view whose game runs at once.
    ///
    /// Finish the builder with [`GameView::game`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            controller: None,
            create: None,
            created_at: CreatedAt::here(),
        }
    }

    /// Attaches the required game and completes this builder.
    ///
    /// `create` is called once, before the first tick or drawing, and not when the widget is built again.
    #[inline]
    pub fn game<G: Game>(self, create: impl FnOnce() -> G + 'static) -> GameView<G> {
        GameView {
            controller: self.controller,
            create: Some(Box::new(create)),
            created_at: self.created_at,
        }
    }
}

impl Default for GameView {
    #[inline]
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl<G> GameView<G> {
    /// Attaches a controller that pauses the game, scales its time and limits how long a tick may be.
    ///
    /// Without one the game always runs, and a tick covers 100 ms at most.
    #[inline]
    pub fn controller(mut self, controller: TickerController) -> Self {
        self.controller = Some(controller);
        self
    }
}

impl<G: Game> Widget for GameView<G> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, GameViewState<G>>(self, ctx, "GameView", None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "GameView"
    }
}

/// Keeps the running game while the widget is built again.
#[doc(hidden)]
pub struct GameViewState<G> {
    /// The controller the widget was given, if it was.
    controller: Option<TickerController>,
    runtime: Rc<Runtime<G>>,
}

impl<G: Game> State<GameView<G>> for GameViewState<G> {
    fn create(widget: GameView<G>) -> Self {
        let controller = widget.controller.clone().unwrap_or_else(TickerController::running);
        Self {
            controller: widget.controller,
            runtime: Rc::new(Runtime::new(
                widget.create.expect("only `GameView::game` makes a view of a game"),
                controller,
            )),
        }
    }

    // The new state has not made its game yet, so nothing is lost with it.
    fn adopt_config_from(&mut self, new: Self) {
        if let Some(controller) = new.controller {
            self.runtime.controller.replace(controller.clone());
            self.controller = Some(controller);
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        RawGameView {
            runtime: Rc::clone(&this.runtime),
            bounds: InteractionBounds::new(),
        }
    }
}

/// What a drawing was made of; another key means it is out of date.
#[derive(Clone, Copy, PartialEq)]
struct DrawKey {
    tick: u64,
    size: ResolvedSize,
    scale: f32,
}

/// The game and what belongs to it, apart from the element it is shown by.
struct Runtime<G> {
    /// Makes the game, until it is made.
    create: Cell<Option<Create<G>>>,
    game: RefCell<Option<G>>,
    input: RefCell<Input>,
    controller: RefCell<TickerController>,
    focus: FocusNode,
    /// The frame of the last tick: a frame may visit the element more than once.
    ticked_at: Cell<Option<AnimInstant>>,
    ticks: Cell<u64>,
    /// Made with the first tick, because it begins to look for gamepads.
    #[cfg(feature = "gamepad")]
    gamepads: RefCell<Option<aimer_gamepad::Gamepads>>,
    drawn: Cell<Option<DrawKey>>,
}

impl<G: Game> Runtime<G> {
    fn new(create: Create<G>, controller: TickerController) -> Self {
        let focus = FocusNode::new();
        // Shift is a key like another in a game, so Shift+Tab must not leave it either.
        focus.set_holds_tab(true);
        Self {
            create: Cell::new(Some(create)),
            game: RefCell::new(None),
            input: RefCell::new(Input::new()),
            controller: RefCell::new(controller),
            focus,
            ticked_at: Cell::new(None),
            ticks: Cell::new(0),
            #[cfg(feature = "gamepad")]
            gamepads: RefCell::new(None),
            drawn: Cell::new(None),
        }
    }

    fn is_running(&self) -> bool {
        self.controller.borrow().is_running()
    }

    fn with_game(&self, run: impl FnOnce(&mut G)) {
        let mut game = self.game.borrow_mut();
        run(game.get_or_insert_with(|| {
            let create = self.create.take().expect("a game is made once");
            create()
        }));
    }

    /// Ticks once for the frame that began at `now`.
    fn tick(&self, now: AnimInstant, size: ResolvedSize) {
        if self.ticked_at.get() == Some(now) {
            return;
        }
        // The game may pause itself, so nothing of the controller stays borrowed.
        let Some(time) = self.controller.borrow().tick(now) else {
            return;
        };
        self.ticked_at.set(Some(now));
        self.ticks.set(self.ticks.get() + 1);
        let frame = GameFrame {
            dt: time.dt_secs(),
            elapsed: time.elapsed,
            size,
        };
        #[cfg(feature = "gamepad")]
        self.look_at_gamepads();
        self.with_game(|game| game.update(&self.input.borrow(), frame));
        #[cfg(feature = "gamepad")]
        self.rumble();
        self.input.borrow_mut().next_tick();
        self.note_pause();
    }

    /// A gamepad belongs to whoever has the keyboard. Some systems tell of it in every window.
    #[cfg(feature = "gamepad")]
    fn look_at_gamepads(&self) {
        let input = &mut *self.input.borrow_mut();
        if !input.focused() {
            return;
        }
        #[cfg(test)]
        if let Some(pads) = tests::GAMEPADS.with_borrow(Clone::clone) {
            return input.update_gamepads(&pads);
        }
        input.update_gamepads(self.gamepads.borrow_mut().get_or_insert_default().poll());
    }

    /// Passes on what the game asked of the motors in its tick.
    #[cfg(feature = "gamepad")]
    fn rumble(&self) {
        let input = &mut *self.input.borrow_mut();
        let asked = input.pads.take_asked();
        if asked.stop {
            self.still();
        }
        // The gamepads are not looked at then, so nobody would end it either.
        if !input.focused() {
            return;
        }
        #[cfg(test)]
        tests::MOTORS.with_borrow_mut(|motors| motors.extend(asked.rumbles.iter().copied().map(Some)));
        if let Some(gamepads) = &mut *self.gamepads.borrow_mut() {
            for (id, rumble) in asked.rumbles {
                gamepads.rumble(id, rumble);
            }
        }
    }

    /// Ends all rumble. Without a tick nobody would end it in time.
    #[cfg(feature = "gamepad")]
    fn still(&self) {
        #[cfg(test)]
        tests::MOTORS.with_borrow_mut(|motors| motors.push(None));
        if let Some(gamepads) = &mut *self.gamepads.borrow_mut() {
            gamepads.stop_rumble();
        }
    }

    /// What is pressed on a gamepad in a pause is not looked at, and is over when the game goes on.
    fn note_pause(&self) {
        #[cfg(feature = "gamepad")]
        if !self.is_running() {
            self.input.borrow_mut().pads.resume();
            self.still();
        }
    }

    /// Takes in an event that happened at `at`, in the coordinates of the window. `bounds` says where the
    /// view is in them.
    fn event(&self, event: &ElementEvent, at: Vec2d, bounds: &InteractionBounds) -> EventResult {
        let result = self.take_in(event, at, bounds);
        #[cfg(feature = "gamepad")]
        if matches!(event, ElementEvent::FocusLost) {
            self.still();
        }
        if !self.is_running() {
            // Nobody will ask what was pressed during a pause. What is held then still counts after it.
            self.input.borrow_mut().next_tick();
            self.note_pause();
        }
        result
    }

    fn take_in(&self, event: &ElementEvent, at: Vec2d, bounds: &InteractionBounds) -> EventResult {
        let input = &mut *self.input.borrow_mut();
        let inside = |pos: Vec2d| bounds.is_inside(pos.x, pos.y);
        let local = |info: &PointerInfo| {
            let (x, y) = bounds.get_bounds().map_or((0.0, 0.0), |bounds| (bounds.x, bounds.y));
            info.at(Vec2d {
                x: info.pos.x - x,
                y: info.pos.y - y,
            })
        };
        match event {
            ElementEvent::PointerDown(info)
                if inside(info.pos) || input.holds_pointer(info.source, info.id) =>
            {
                let pointer = PointerKey::new(info.source, info.id);
                input.push(InputEvent::PointerPressed(local(info)));
                self.focus.request_focus();
                // Nothing around the view takes a drag in it for a scroll.
                aimer_widget::claim_pointer(pointer);
                EventResult::consumed().with_pointer_capture(pointer)
            }
            ElementEvent::PointerMove(info)
                if inside(info.pos) || input.holds_pointer(info.source, info.id) =>
            {
                input.push(InputEvent::PointerMoved(local(info)));
                EventResult::consumed()
            }
            ElementEvent::PointerMove(info) => {
                if info.source == PointerSource::Mouse {
                    input.pointer_left();
                }
                EventResult::ignored()
            }
            ElementEvent::PointerUp(info) if input.holds(info) => {
                input.push(InputEvent::PointerReleased(local(info)));
                if input.holds_pointer(info.source, info.id) {
                    EventResult::consumed()
                } else {
                    EventResult::consumed().with_pointer_release(PointerKey::new(info.source, info.id))
                }
            }
            ElementEvent::PointerExited(source, id) => {
                if *source == PointerSource::Mouse && !input.holds_pointer(*source, *id) {
                    input.pointer_left();
                }
                EventResult::ignored()
            }
            ElementEvent::Scroll { delta, kind, .. } if inside(at) => {
                input.scrolled(*delta, *kind);
                EventResult::consumed()
            }
            ElementEvent::CharInput { ch, action, .. } => {
                input.key(Key::typing(*ch), action);
                EventResult::consumed()
            }
            ElementEvent::KeyInput { key, action, modifiers } => match Key::named(key) {
                Some(key) => {
                    input.key(key, action);
                    // A chord may be a shortcut of the application as well.
                    (!modifiers.ctrl && !modifiers.meta).into()
                }
                None => EventResult::ignored(),
            },
            ElementEvent::FocusGained => {
                input.set_focused(true);
                EventResult::ignored()
            }
            // What is let go in another window is never reported.
            ElementEvent::FocusLost => {
                input.set_focused(false);
                input.push(InputEvent::Cancelled);
                EventResult::ignored()
            }
            ElementEvent::Cancel => {
                input.push(InputEvent::Cancelled);
                EventResult::ignored()
            }
            _ => EventResult::ignored(),
        }
    }
}

struct RawGameView<G> {
    runtime: Rc<Runtime<G>>,
    bounds: InteractionBounds,
}

impl<G: Game> Widget for RawGameView<G> {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        // Else it has the keyboard only after the first press, and a gamepad has no such press.
        self.runtime.focus.announce_autofocus();
        Element::boxed(self)
    }

    fn name(&self) -> &'static str {
        "RawGameView"
    }
}

impl<G: Game> RawGameView<G> {
    fn draw_key(&self, ctx: &BuildContext) -> DrawKey {
        DrawKey {
            tick: self.runtime.ticks.get(),
            size: self.computed_size(ctx),
            scale: ctx.device_scale,
        }
    }

    fn measure(&self, ctx: &BuildContext) {
        let size = self.computed_size(ctx);
        self.bounds.measure(&ctx.canvas, size.width, size.height);
    }

    /// The work of one frame, before the drawing. The next frame is asked for here, because the window
    /// sleeps when nobody does.
    fn advance(&self, ctx: &BuildContext) {
        self.measure(ctx);
        self.runtime.note_pause();
        // Without a place to be drawn the game waits. A change of the layout visits the view again.
        if self.can_paint(ctx) && self.runtime.is_running() {
            self.runtime
                .tick(aimer_widget::frame_instant(), self.computed_size(ctx));
            if self.runtime.is_running() {
                aimer_widget::request_isolated_animation_frame(ctx);
            }
        }
    }
}

impl<G: Game> Drawable for RawGameView<G> {
    fn update(&self, ctx: &BuildContext) {
        self.advance(ctx);
    }

    // The tick comes before the drawing of its frame, so what it changed is seen at once.
    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.advance(ctx);
        true
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.measure(ctx);
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        let size = self.computed_size(ctx);
        let usable = |length: f32| length.is_finite() && length > 0.0;
        usable(size.width) && usable(size.height) && usable(ctx.device_scale)
    }

    fn paint(&self, ctx: &BuildContext) {
        let key = self.draw_key(ctx);
        let canvas = Canvas::of(ctx);
        self.runtime.with_game(|game| game.draw(&canvas, key.size));
        canvas.finish();
        self.runtime.drawn.set(Some(key));
    }

    fn paint_needs_recording(&self, ctx: &BuildContext) -> bool {
        self.runtime.drawn.get() != Some(self.draw_key(ctx))
    }

    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.computed_size(ctx))
    }

    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.bounds.adopt(source);
    }

    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("RawGameView")
    }
}

impl<G: Game> EventElement for RawGameView<G> {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }

    fn focus_node(&self) -> Option<&FocusNode> {
        Some(&self.runtime.focus)
    }

    fn autofocus(&self) -> bool {
        true
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        // Only a scroll does not say where it is, and it then goes to where the pointer was seen last.
        let at = self.runtime.input.borrow().pointer();
        let origin = self.bounds.get_bounds().map_or((0.0, 0.0), |bounds| (bounds.x, bounds.y));
        let at = at.map_or(Vec2d { x: f32::NAN, y: f32::NAN }, |at| Vec2d {
            x: at.x + origin.0,
            y: at.y + origin.1,
        });
        self.runtime.event(event, at, &self.bounds)
    }

    fn on_event_with_context(&self, event: &ElementEvent, context: &mut EventDispatchContext<'_, '_>) -> EventResult {
        self.runtime.event(event, context.position(), &self.bounds)
    }
}

impl<G: Game> VisitorElement for RawGameView<G> {}
impl<G: Game> Rebuildable for RawGameView<G> {}

impl<G: Game> Element for RawGameView<G> {
    fn name(&self) -> &'static str {
        "RawGameView"
    }
}

impl<G: Game> LayoutElement for RawGameView<G> {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ctx.parent_size
    }

    // Asked for with each event, because the view can move without a new layout.
    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        None
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

#[cfg(test)]
mod tests {
    use aimer_container::Padding;
    use aimer_events::element::{KeyAction, Modifiers, NamedKey, ScrollDeltaKind, TouchPhase};
    use aimer_events::pointer::PointerButton;
    use aimer_quiver::AimerApp;
    use aimer_quiver::aimer_app::AimerNativePlatformEvent;
    use aimer_style::LayoutSpacing;
    use aimer_utils::FrozenClock;
    use aimer_widget::StateUpdater;

    use super::*;

    #[cfg(feature = "gamepad")]
    thread_local! {
        /// Stands in for what is plugged into the computer the test runs on.
        pub(super) static GAMEPADS: RefCell<Option<Vec<aimer_gamepad::Gamepad>>> = const { RefCell::new(None) };
        /// What the motors were asked to do, `None` being a stop.
        pub(super) static MOTORS: RefCell<Vec<Option<(aimer_gamepad::GamepadId, aimer_gamepad::Rumble)>>> =
            const { RefCell::new(Vec::new()) };
    }

    const FRAME: Duration = Duration::from_millis(16);

    /// What a game was called with.
    #[derive(Default)]
    struct Log {
        made: usize,
        frames: Vec<GameFrame>,
        draws: usize,
        events: Vec<InputEvent>,
        input: Input,
    }

    struct Recorder(Rc<RefCell<Log>>);

    impl Game for Recorder {
        fn update(&mut self, input: &Input, frame: GameFrame) {
            let mut log = self.0.borrow_mut();
            log.frames.push(frame);
            log.events.extend(input.events());
            log.input = input.clone();
        }

        fn draw(&mut self, canvas: &Canvas, size: ResolvedSize) {
            self.0.borrow_mut().draws += 1;
            canvas.fill_rect(aimer_canvas::Rect::new(0.0, 0.0, size.width, size.height), [9, 9, 9, 255]);
        }
    }

    fn view(log: &Rc<RefCell<Log>>, controller: &TickerController) -> GameView<Recorder> {
        let log = Rc::clone(log);
        GameView::new().controller(controller.clone()).game(move || {
            log.borrow_mut().made += 1;
            Recorder(log)
        })
    }

    fn native(event: ElementEvent) -> AimerNativePlatformEvent {
        AimerNativePlatformEvent::NativeInput {
            event,
            modifiers: Modifiers::default(),
        }
    }

    fn key(key: NamedKey, action: KeyAction) -> AimerNativePlatformEvent {
        native(ElementEvent::KeyInput {
            key,
            action,
            modifiers: Modifiers::default(),
        })
    }

    fn mouse(x: f32, y: f32) -> PointerInfo {
        PointerInfo::mouse(Vec2d { x, y }, PointerButton::Primary)
    }

    #[test]
    fn a_frame_is_one_tick_and_one_drawing_and_asks_for_the_next() {
        let clock = FrozenClock::install();
        let (log, time) = (Rc::default(), TickerController::running());
        let mut app = AimerApp::start_headless(view(&log, &time));
        app.render_frame();
        for _ in 0..3 {
            clock.advance(FRAME);
            assert_eq!(app.pump_frames(1), 1, "the game asked for a frame");
        }

        let log = log.borrow();
        assert_eq!((log.made, log.frames.len(), log.draws), (1, 4, 4));
        let steps: Vec<f32> = log.frames.iter().map(|frame| frame.dt).collect();
        assert_eq!(steps, [0.0, 0.016, 0.016, 0.016]);
        assert_eq!(log.frames[3].elapsed, FRAME * 3);
        assert_eq!(log.frames[3].size, app.logical_size());
    }

    #[test]
    fn a_long_frame_counts_as_a_short_one() {
        let clock = FrozenClock::install();
        let (log, time) = (Rc::<RefCell<Log>>::default(), TickerController::running());
        time.set_max_dt(Duration::from_millis(50));
        let mut app = AimerApp::start_headless(view(&log, &time));
        app.render_frame();
        clock.advance(Duration::from_secs(60));
        app.render_frame();
        assert_eq!(log.borrow().frames[1].dt, 0.05);
    }

    #[test]
    fn a_pause_stops_the_game_and_lets_the_window_sleep() {
        let clock = FrozenClock::install();
        let (log, time) = (Rc::<RefCell<Log>>::default(), TickerController::running());
        let mut app = AimerApp::start_headless(view(&log, &time));
        app.pump_frames(3);
        clock.advance(FRAME);
        app.pump_frames(1);

        time.pause();
        for _ in 0..5 {
            clock.advance(FRAME);
            app.pump_frames(1);
        }
        assert!(!app.take_redraw_request(), "a paused game asks for no frames");
        let (ticks, draws) = (log.borrow().frames.len(), log.borrow().draws);

        // A press during the pause is over when the game goes on, and what is held is not.
        app.send_user_event(key(NamedKey::Enter, KeyAction::Pressed));
        app.send_user_event(key(NamedKey::Enter, KeyAction::Released));
        app.send_user_event(key(NamedKey::ArrowLeft, KeyAction::Pressed));
        app.pump_frames(1);
        assert_eq!((log.borrow().frames.len(), log.borrow().draws), (ticks, draws));

        time.resume();
        clock.advance(FRAME);
        assert_eq!(app.pump_frames(1), 1, "resuming asks for a frame");
        let log = log.borrow();
        assert_eq!(log.frames.len(), ticks + 1);
        assert_eq!(log.frames[ticks].dt, 0.0);
        assert!(log.input.events().is_empty() && log.input.held(Key::Left));
    }

    #[test]
    fn the_keyboard_is_the_games_until_the_window_loses_it() {
        let clock = FrozenClock::install();
        let (log, time) = (Rc::<RefCell<Log>>::default(), TickerController::running());
        let mut app = AimerApp::start_headless(view(&log, &time));
        app.render_frame();
        let mut frame = |app: &mut aimer_quiver::HeadlessAimerApp<_>| {
            clock.advance(FRAME);
            app.render_frame();
        };

        app.send_user_event(key(NamedKey::Tab, KeyAction::Pressed));
        app.send_user_event(AimerNativePlatformEvent::InsertText("D".into()));
        frame(&mut app);
        assert!(log.borrow().input.focused());
        assert!(log.borrow().input.pressed(Key::Tab) && log.borrow().input.pressed(Key::Char('d')));

        frame(&mut app);
        assert!(log.borrow().input.held(Key::Char('d')) && !log.borrow().input.pressed(Key::Char('d')));

        app.send_window_event(aimer_quiver::winit::event::WindowEvent::Focused(false));
        frame(&mut app);
        assert!(!log.borrow().input.focused() && !log.borrow().input.held(Key::Char('d')));
        assert_eq!(log.borrow().input.events(), [InputEvent::Cancelled]);
    }

    #[test]
    fn a_pointer_is_in_the_views_places_and_stays_with_it_outside() {
        let clock = FrozenClock::install();
        let (log, time) = (Rc::<RefCell<Log>>::default(), TickerController::running());
        let page = Padding::new().padding(LayoutSpacing::all(100)).child(view(&log, &time));
        let mut app = AimerApp::start_headless(page);
        app.render_frame();

        app.send_user_event(native(ElementEvent::PointerMove(mouse(20.0, 20.0))));
        app.send_user_event(native(ElementEvent::PointerDown(mouse(20.0, 20.0))));
        app.send_user_event(native(ElementEvent::PointerUp(mouse(20.0, 20.0))));
        clock.advance(FRAME);
        app.render_frame();
        assert!(log.borrow().events.is_empty(), "the press was beside the view");
        assert_eq!(log.borrow().input.pointer(), None);

        app.send_user_event(native(ElementEvent::PointerMove(mouse(130.0, 150.0))));
        app.send_user_event(native(ElementEvent::PointerDown(mouse(130.0, 150.0))));
        app.send_user_event(native(ElementEvent::PointerMove(mouse(20.0, 30.0))));
        clock.advance(FRAME);
        app.render_frame();
        assert!(log.borrow().input.button_held(PointerButton::Primary));

        app.send_user_event(native(ElementEvent::PointerUp(mouse(20.0, 30.0))));
        app.send_user_event(native(ElementEvent::PointerMove(mouse(10.0, 10.0))));
        clock.advance(FRAME);
        app.render_frame();
        assert_eq!(
            log.borrow().events,
            [
                InputEvent::PointerMoved(mouse(30.0, 50.0)),
                InputEvent::PointerPressed(mouse(30.0, 50.0)),
                InputEvent::PointerMoved(mouse(-80.0, -70.0)),
                InputEvent::PointerReleased(mouse(-80.0, -70.0)),
            ]
        );
        assert_eq!(log.borrow().input.pointer(), None);
    }

    #[test]
    fn a_scroll_only_counts_over_the_view() {
        let runtime = Runtime::new(
            Box::new(|| Recorder(Rc::default())),
            TickerController::running(),
        );
        let bounds = InteractionBounds::new();
        bounds.save(100.0, 100.0, 50.0, 50.0);
        let scroll = ElementEvent::Scroll {
            delta: Vec2d { x: 0.0, y: 1.0 },
            phase: TouchPhase::Moved,
            kind: ScrollDeltaKind::Line,
            is_direct_manipulation: false,
        };
        assert!(!runtime.event(&scroll, Vec2d { x: 10.0, y: 10.0 }, &bounds).is_consumed());
        assert!(runtime.event(&scroll, Vec2d { x: 110.0, y: 110.0 }, &bounds).is_consumed());
        assert_eq!(runtime.input.borrow().scroll().y, 1.0);
    }

    #[cfg(feature = "gamepad")]
    #[test]
    fn a_gamepad_is_the_games_like_the_keyboard() {
        use aimer_gamepad::{Gamepad, GamepadButton, GamepadId};

        let clock = FrozenClock::install();
        let (log, time) = (Rc::<RefCell<Log>>::default(), TickerController::running());
        let mut app = AimerApp::start_headless(view(&log, &time));
        let pad = Gamepad::new(GamepadId(1));
        let mut frame = |app: &mut aimer_quiver::HeadlessAimerApp<_>, pad| {
            GAMEPADS.set(Some(vec![pad]));
            clock.advance(FRAME);
            app.render_frame();
        };
        frame(&mut app, pad);
        frame(&mut app, pad);
        frame(&mut app, pad.press(GamepadButton::South));
        assert!(log.borrow().input.gamepad_pressed(GamepadButton::South));

        // Another window is in front, and the gamepad is used there.
        app.send_window_event(aimer_quiver::winit::event::WindowEvent::Focused(false));
        frame(&mut app, pad.press(GamepadButton::East));
        assert_eq!(log.borrow().input.events(), [InputEvent::Cancelled]);
        assert!(!log.borrow().input.gamepad_held(GamepadButton::East));
        app.send_window_event(aimer_quiver::winit::event::WindowEvent::Focused(true));
        frame(&mut app, pad.press(GamepadButton::East));
        assert!(log.borrow().input.gamepad_held(GamepadButton::East));
        assert!(!log.borrow().input.gamepad_pressed(GamepadButton::East));

        // What is pressed in a pause is held after it, but is no press.
        frame(&mut app, pad);
        time.pause();
        frame(&mut app, pad.press(GamepadButton::West));
        time.resume();
        frame(&mut app, pad.press(GamepadButton::West));
        assert!(log.borrow().input.gamepad_held(GamepadButton::West));
        assert!(!log.borrow().input.gamepad_pressed(GamepadButton::West));
        GAMEPADS.set(None);
    }

    #[cfg(feature = "gamepad")]
    #[test]
    fn a_gamepad_shakes_only_while_the_game_goes_on_and_has_the_keyboard() {
        use aimer_gamepad::{Gamepad, GamepadId, Rumble};

        /// Asks for a rumble in every tick.
        struct Shaker;

        impl Game for Shaker {
            fn update(&mut self, input: &Input, _frame: GameFrame) {
                input.rumble(Rumble::new(1.0, 0.5));
            }

            fn draw(&mut self, _canvas: &Canvas, _size: ResolvedSize) {}
        }

        let (clock, time) = (FrozenClock::install(), TickerController::running());
        GAMEPADS.set(Some(vec![Gamepad::new(GamepadId(4))]));
        let shaker = GameView::new().controller(time.clone()).game(|| Shaker);
        let mut app = AimerApp::start_headless(shaker);
        app.render_frame();
        let mut told = |app: &mut aimer_quiver::HeadlessAimerApp<_>| {
            MOTORS.take();
            clock.advance(FRAME);
            app.render_frame();
            MOTORS.take()
        };
        let shakes = [Some((GamepadId(4), Rumble::new(1.0, 0.5)))];
        assert_eq!(told(&mut app), shakes);

        MOTORS.take();
        app.send_window_event(aimer_quiver::winit::event::WindowEvent::Focused(false));
        assert!(MOTORS.take().contains(&None), "the loss of the keyboard ends it at once");
        assert_eq!(told(&mut app), [], "nobody would look when it is over");
        app.send_window_event(aimer_quiver::winit::event::WindowEvent::Focused(true));
        assert_eq!(told(&mut app), shakes);

        time.pause();
        let paused = told(&mut app);
        assert!(!paused.is_empty() && paused.iter().all(Option::is_none), "{paused:?}");
        GAMEPADS.set(None);
    }

    struct Page {
        log: Rc<RefCell<Log>>,
        time: TickerController,
        updater: Rc<Cell<Option<StateUpdater<PageState>>>>,
    }

    struct PageState(Page);

    impl Widget for Page {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::new_with_name::<Self, PageState>(self, ctx, "Page", None)
                .0
                .boxed()
        }

        fn name(&self) -> &'static str {
            "Page"
        }
    }

    impl State<Page> for PageState {
        fn create(widget: Page) -> Self {
            Self(widget)
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.0.updater.set(Some(this.updater()));
            view(&this.0.log, &this.0.time)
        }
    }

    #[test]
    fn building_the_widget_again_goes_on_with_the_game() {
        let clock = FrozenClock::install();
        let (log, time) = (Rc::<RefCell<Log>>::default(), TickerController::running());
        let updater = Rc::new(Cell::new(None));
        let mut app = AimerApp::start_headless(Page {
            log: Rc::clone(&log),
            time,
            updater: Rc::clone(&updater),
        });
        app.render_frame();
        app.send_user_event(key(NamedKey::ArrowRight, KeyAction::Pressed));
        for _ in 0..3 {
            let page = updater.take().expect("the page was built");
            page.set_state(|_| {});
            clock.advance(FRAME);
            app.render_frame();
        }
        assert!(updater.take().is_some(), "the page was built again");
        let log = log.borrow();
        assert_eq!((log.made, log.frames.len()), (1, 4));
        assert!(log.input.held(Key::Right));
    }

    /// Whatever happens in whatever order, the game gets one tick a frame while it runs and none while it
    /// does not, its time only counts those, and the window sleeps exactly when it is paused.
    #[test]
    fn any_order_of_events_keeps_the_game_in_step_with_its_frames() {
        const LONGEST: Duration = Duration::from_millis(50);
        for seed in 1..=12_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut below = |limit: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % limit
            };
            let clock = FrozenClock::install();
            let (log, time) = (Rc::<RefCell<Log>>::default(), TickerController::running());
            time.set_max_dt(LONGEST);
            let updater = Rc::new(Cell::new(None));
            let mut app = AimerApp::start_headless(Page {
                log: Rc::clone(&log),
                time: time.clone(),
                updater: Rc::clone(&updater),
            });
            app.render_frame();
            for step in 0..150 {
                let place = mouse(below(900) as f32, below(700) as f32);
                match below(10) {
                    0 => time.pause(),
                    1 => time.resume(),
                    2 => {
                        if let Some(page) = updater.take() {
                            page.set_state(|_| {});
                        }
                    }
                    3 => app.send_user_event(native(ElementEvent::PointerDown(place))),
                    4 => app.send_user_event(native(ElementEvent::PointerUp(place))),
                    5 => app.send_user_event(native(ElementEvent::PointerMove(place))),
                    6 => app.send_user_event(key(NamedKey::ArrowLeft, KeyAction::Pressed)),
                    7 => app.send_user_event(key(NamedKey::ArrowLeft, KeyAction::Released)),
                    8 => app.send_window_event(aimer_quiver::winit::event::WindowEvent::Focused(below(2) == 0)),
                    _ => clock.advance(Duration::from_millis(below(200))),
                }
                // A frame always begins later than the one before.
                clock.advance(Duration::from_millis(1 + below(20)));
                let before = log.borrow().frames.len();
                let drawn = app.pump_frames(1);
                let at = format!("seed {seed}, step {step}");
                let log = log.borrow();
                assert_eq!(log.made, 1, "{at}");
                if time.is_running() {
                    assert_eq!(drawn, 1, "{at}: a running game has a frame");
                    assert_eq!(log.frames.len(), before + 1, "{at}: one tick a frame");
                } else {
                    assert_eq!(log.frames.len(), before, "{at}: no tick in a pause");
                }
                let run: f32 = log.frames.iter().map(|frame| frame.dt).sum();
                assert!(log.frames.iter().all(|frame| frame.dt <= LONGEST.as_secs_f32()), "{at}");
                let elapsed = log.frames.last().map_or(0.0, |frame| frame.elapsed.as_secs_f32());
                assert!((run - elapsed).abs() < 1e-3, "{at}: {run} s of ticks, {elapsed} s elapsed");
            }
            time.pause();
            app.pump_frames(5);
            assert!(!app.take_redraw_request(), "seed {seed}: the window sleeps in a pause");
        }
    }
}
