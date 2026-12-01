//! The feedback that follows the pointer, painted above everything.
//!
//! A dragged card has to be visible outside the column it came from, outside
//! the scrollable that clips that column, and above any modal on screen. No
//! position in the widget tree satisfies all three, so the feedback is not in
//! the tree at all: it is hosted by the modal host's overlay, above every
//! modal, for exactly as long as the drag lasts.
//!
//! The hosted element never receives an event, which matters because it sits
//! directly under the pointer it is chasing and would otherwise intercept the
//! very moves that drive it. An [`OverlayLayer`] installed alongside it only
//! advances the drag's state each frame.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aimer_animation::{AnimInstant, AnyCurve, Curve, curves};
use aimer_attribute::position::Vec2d;
use aimer_events::window::request_animation_frame;
use aimer_modal::{ModalScope, OverlayContentHandle, OverlayLayer, OverlayLayerHandle};
use aimer_widget::base::BuildContext;
use aimer_widget::{AnyWidget, Widget};

use crate::DragSession;
use crate::target::clear_hover;

/// Inputs passed to a custom return motion on each frame of a refused drag's
/// flight back to its origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragReturnFrame {
    /// Where the feedback's top-left corner was when the drop was refused, in
    /// logical window coordinates.
    pub from: Vec2d,
    /// Where the feedback's top-left corner is returning to, in logical window
    /// coordinates.
    pub to: Vec2d,
    /// Time elapsed since the return flight began.
    pub elapsed: Duration,
}

/// Output of evaluating one frame of a [`DragReturnAnimation`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragReturnStep {
    /// The feedback's top-left corner, in logical window coordinates.
    pub position: Vec2d,
    /// The feedback's opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// The feedback's scale around its center (`1.0` is unscaled).
    pub scale: f32,
}

#[derive(Clone)]
struct TimedReturn {
    min_duration: Duration,
    max_duration: Duration,
    curve: AnyCurve,
    /// Normalized progress `0.0..1.0` at which fade-out begins, or `None` for
    /// no fade-out.
    fade_start: Option<f32>,
    /// Target scale at the end of the return flight (`1.0` = no scaling).
    scale_to: f32,
}

impl Default for TimedReturn {
    #[inline]
    fn default() -> Self {
        Self {
            min_duration: DragReturnAnimation::DEFAULT_DURATION,
            max_duration: DragReturnAnimation::DEFAULT_DURATION,
            curve: curves::EASE_OUT.into_any(),
            fade_start: None,
            scale_to: 1.0,
        }
    }
}

#[derive(Clone)]
enum DragReturnKind {
    Timed(TimedReturn),
    Custom(Rc<dyn Fn(DragReturnFrame) -> Option<Vec2d>>),
}

/// How a dragged feedback animates back to its origin when a drop is refused or
/// cancelled.
///
/// By default the feedback glides back over [`Self::DEFAULT_DURATION`] using
/// [`curves::EASE_OUT`]. Use [`Self::none`] to hide immediately without
/// animating, or [`Self::custom`] to supply an arbitrary motion function.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use aimer_animation::curves;
/// use aimer_dnd::DragReturnAnimation;
///
/// let anim = DragReturnAnimation::new()
///     .duration(Duration::from_millis(220))
///     .curve(curves::EASE_OUT);
/// let _instant = DragReturnAnimation::none();
/// ```
#[derive(Clone)]
pub struct DragReturnAnimation {
    kind: DragReturnKind,
}

impl DragReturnAnimation {
    /// Default time a refused drop takes to travel back to where it came from.
    pub const DEFAULT_DURATION: Duration = Duration::from_millis(180);
    /// Default normalized progress where [`Self::fade_out`] begins dissolving
    /// the feedback, keeping it clearly visible during the first half of flight.
    pub const DEFAULT_FADE_START: f32 = 0.55;
    /// Logical travel distance (px) at which [`Self::duration_range`] reaches
    /// its `max` duration.
    const DISTANCE_REFERENCE: f32 = 600.0;

    /// Creates the default ease-out return animation.
    #[inline]
    pub fn new() -> Self {
        Self {
            kind: DragReturnKind::Timed(TimedReturn::default()),
        }
    }

    /// Disables the return animation so a refused drop hides immediately.
    #[inline]
    pub fn none() -> Self {
        Self {
            kind: DragReturnKind::Timed(TimedReturn {
                min_duration: Duration::ZERO,
                max_duration: Duration::ZERO,
                curve: curves::LINEAR.into_any(),
                fade_start: None,
                scale_to: 1.0,
            }),
        }
    }

    fn into_timed(self) -> TimedReturn {
        match self.kind {
            DragReturnKind::Timed(timed) => timed,
            DragReturnKind::Custom(_) => TimedReturn::default(),
        }
    }

    /// Sets a fixed duration for a timed return animation.
    ///
    /// A zero duration hides immediately on refusal. Calling this on a
    /// [`Self::custom`] animation replaces it with a timed ease-out animation.
    #[inline]
    pub fn duration(self, duration: Duration) -> Self {
        let mut timed = self.into_timed();
        timed.min_duration = duration;
        timed.max_duration = duration;
        Self {
            kind: DragReturnKind::Timed(timed),
        }
    }

    /// Adapts the return duration to the travel distance, interpolating from
    /// `min` for very short drags up to `max` for long drags.
    #[inline]
    pub fn duration_range(self, min: Duration, max: Duration) -> Self {
        let mut timed = self.into_timed();
        timed.min_duration = min;
        timed.max_duration = max.max(min);
        Self {
            kind: DragReturnKind::Timed(timed),
        }
    }

    /// Sets the easing curve of a timed return animation.
    #[inline]
    pub fn curve(self, curve: impl Curve) -> Self {
        let mut timed = self.into_timed();
        timed.curve = curve.into_any();
        Self {
            kind: DragReturnKind::Timed(timed),
        }
    }

    /// Controls whether the feedback fades from opacity `1.0` to `0.0` during
    /// the final portion of its return flight (starting at
    /// [`Self::DEFAULT_FADE_START`]).
    #[inline]
    pub fn fade_out(self, fade_out: bool) -> Self {
        let mut timed = self.into_timed();
        timed.fade_start = fade_out.then_some(Self::DEFAULT_FADE_START);
        Self {
            kind: DragReturnKind::Timed(timed),
        }
    }

    /// Enables fade-out starting at normalized progress `start` (clamped to
    /// `0.0..=0.95`), so `0.0` fades across the whole flight and `0.55` holds
    /// full opacity until the feedback approaches its origin.
    #[inline]
    pub fn fade_out_from(self, start: f32) -> Self {
        let mut timed = self.into_timed();
        let clamped = if start.is_finite() {
            start.clamp(0.0, 0.95)
        } else {
            Self::DEFAULT_FADE_START
        };
        timed.fade_start = Some(clamped);
        Self {
            kind: DragReturnKind::Timed(timed),
        }
    }

    /// Scales the feedback around its center from `1.0` toward `scale` as it
    /// returns (for example `0.92` for a subtle settle-down).
    #[inline]
    pub fn scale_to(self, scale: f32) -> Self {
        let mut timed = self.into_timed();
        timed.scale_to = if scale.is_finite() {
            scale.clamp(0.0, 2.0)
        } else {
            1.0
        };
        Self {
            kind: DragReturnKind::Timed(timed),
        }
    }

    /// Uses `motion` to compute the feedback's logical top-left corner on each
    /// frame of the return flight. Returning `None` ends the animation and
    /// removes the overlay.
    #[inline]
    pub fn custom(motion: impl Fn(DragReturnFrame) -> Option<Vec2d> + 'static) -> Self {
        Self {
            kind: DragReturnKind::Custom(Rc::new(motion)),
        }
    }

    /// Evaluates the feedback's logical top-left corner for `frame`, or `None`
    /// once the return animation has finished.
    #[inline]
    pub fn evaluate(&self, frame: DragReturnFrame) -> Option<Vec2d> {
        self.evaluate_step(frame).map(|step| step.position)
    }

    /// Evaluates the logical position, paint opacity, and center-anchored scale
    /// for `frame`, or `None` once the return animation has finished.
    pub fn evaluate_step(&self, frame: DragReturnFrame) -> Option<DragReturnStep> {
        match &self.kind {
            DragReturnKind::Timed(timed) => {
                let duration = duration_for_distance(
                    timed.min_duration,
                    timed.max_duration,
                    frame.from,
                    frame.to,
                );
                if duration.is_zero() {
                    return None;
                }
                let t = (frame.elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
                if t >= 1.0 {
                    return None;
                }
                let eased = timed.curve.transform(t);
                let opacity = match timed.fade_start {
                    Some(start) if t > start => {
                        let fade_t = ((t - start) / (1.0 - start)).clamp(0.0, 1.0);
                        (1.0 - curves::EASE_IN.transform(fade_t)).clamp(0.0, 1.0)
                    }
                    _ => 1.0,
                };
                let scale = 1.0 + (timed.scale_to - 1.0) * eased;
                Some(DragReturnStep {
                    position: Vec2d {
                        x: frame.from.x + (frame.to.x - frame.from.x) * eased,
                        y: frame.from.y + (frame.to.y - frame.from.y) * eased,
                    },
                    opacity,
                    scale,
                })
            }
            DragReturnKind::Custom(motion) => motion(frame).map(|position| DragReturnStep {
                position,
                opacity: 1.0,
                scale: 1.0,
            }),
        }
    }
}

fn duration_for_distance(min: Duration, max: Duration, from: Vec2d, to: Vec2d) -> Duration {
    if min == max {
        return min;
    }
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let dist = (dx * dx + dy * dy).sqrt();
    let ratio = (dist / DragReturnAnimation::DISTANCE_REFERENCE).clamp(0.0, 1.0);
    let min_secs = min.as_secs_f32();
    let max_secs = max.as_secs_f32();
    Duration::from_secs_f32(min_secs + (max_secs - min_secs) * ratio)
}

impl Default for DragReturnAnimation {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

/// Which way a drag is allowed to move.
///
/// Constraining an axis is what makes a reorderable list feel like a list
/// rather than a free canvas: the card follows the finger along the list and
/// ignores it across.
///
/// # Examples
///
/// ```
/// use aimer_attribute::position::Vec2d;
/// use aimer_dnd::DragAxis;
///
/// let start = Vec2d { x: 10.0, y: 10.0 };
/// let now = Vec2d { x: 40.0, y: 90.0 };
///
/// assert_eq!(DragAxis::Free.constrain(start, now), now);
/// assert_eq!(DragAxis::Vertical.constrain(start, now).x, start.x);
/// assert_eq!(DragAxis::Horizontal.constrain(start, now).y, start.y);
/// ```
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DragAxis {
    /// The feedback follows the pointer in both directions.
    #[default]
    Free,
    /// Only vertical movement is applied; the horizontal position is frozen at
    /// the point the drag started.
    Vertical,
    /// Only horizontal movement is applied.
    Horizontal,
}

impl DragAxis {
    /// Projects `pos` onto the axis, relative to where the drag started.
    #[inline]
    pub fn constrain(self, start: Vec2d, pos: Vec2d) -> Vec2d {
        match self {
            Self::Free => pos,
            Self::Vertical => Vec2d {
                x: start.x,
                y: pos.y,
            },
            Self::Horizontal => Vec2d {
                x: pos.x,
                y: start.y,
            },
        }
    }
}

/// A refused drop travelling back to its origin.
struct SpringBack {
    started: Cell<Option<AnimInstant>>,
    from: Vec2d,
}

/// Everything the painter needs to draw one drag.
struct OverlayState {
    /// Rebuilt lazily, once, on the first frame that paints it: constructing an
    /// element needs a [`BuildContext`], and the drag begins in an event
    /// handler, which has none.
    ///
    /// `None` for a drag with no feedback. The state still exists, because it
    /// is also what settles the drop.
    build: Option<Rc<dyn Fn() -> AnyWidget>>,
    /// What the feedback inherits: the overlay it is built and kept in has no
    /// providers of its own, so it is given those of the card it stands for.
    scope: Option<ModalScope>,
    /// The feedback, once built: hosted by the overlay and taken down with the
    /// drag.
    hosted: Option<OverlayContentHandle>,
    /// The device scale the follower converts the logical position by.
    scale: Rc<Cell<f32>>,
    /// The last position the follower reported, kept for the frame after a
    /// spring-back arrives and the feedback is about to go.
    last_position: Rc<Cell<Vec2d>>,
    /// The last `(opacity, scale)` the follower reported, kept for the final
    /// frame before the overlay is removed.
    last_presentation: Rc<Cell<(f32, f32)>>,
    /// Where inside the feedback the pointer grabbed it, so the card does not
    /// jump to have its corner under the cursor.
    grab_offset: Vec2d,
    /// Where the pointer was when the drag started, and where a refused drop
    /// returns to.
    start: Vec2d,
    axis: DragAxis,
    return_animation: DragReturnAnimation,
    spring: Option<SpringBack>,
    /// Set by the release that asked for a drop, cleared by the frame that
    /// settles it.
    resolving: bool,
    on_completed: Option<Rc<dyn Fn(bool)>>,
    on_finished: Option<Rc<dyn Fn()>>,
}

aimer_tls::thread_local! {
    static OVERLAY: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
    static HANDLE: RefCell<Option<OverlayLayerHandle>> = const { RefCell::new(None) };
}

/// Builder for presenting a [`DragOverlay`] with custom scope, return
/// animation, and lifecycle callbacks.
///
/// Created via [`DragOverlay::builder`] and presented with
/// [`DragOverlayBuilder::show`].
pub struct DragOverlayBuilder {
    scope: Option<ModalScope>,
    build: Option<Rc<dyn Fn() -> AnyWidget>>,
    grab_offset: Vec2d,
    start: Vec2d,
    axis: DragAxis,
    return_animation: DragReturnAnimation,
    on_finished: Option<Rc<dyn Fn()>>,
}

impl Default for DragOverlayBuilder {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl DragOverlayBuilder {
    /// Creates a new builder with default free-axis motion and the default
    /// ease-out return animation.
    #[inline]
    pub fn new() -> Self {
        Self {
            scope: None,
            build: None,
            grab_offset: Vec2d { x: 0.0, y: 0.0 },
            start: Vec2d { x: 0.0, y: 0.0 },
            axis: DragAxis::Free,
            return_animation: DragReturnAnimation::new(),
            on_finished: None,
        }
    }

    /// Attaches `scope` so the feedback reads providers from the place the drag
    /// originated.
    #[inline]
    pub fn scope(mut self, scope: ModalScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Sets the widget builder painted as the floating drag feedback.
    #[inline]
    pub fn feedback(mut self, build: impl Fn() -> AnyWidget + 'static) -> Self {
        self.build = Some(Rc::new(build));
        self
    }

    /// Sets an optional pre-wrapped feedback builder.
    #[inline]
    pub fn feedback_rc(mut self, build: Option<Rc<dyn Fn() -> AnyWidget>>) -> Self {
        self.build = build;
        self
    }

    /// Sets the vector from the feedback's top-left corner to the pointer.
    #[inline]
    pub fn grab_offset(mut self, grab_offset: Vec2d) -> Self {
        self.grab_offset = grab_offset;
        self
    }

    /// Sets where the pointer was when the drag began—the point a refused drop
    /// returns to.
    #[inline]
    pub fn start(mut self, start: Vec2d) -> Self {
        self.start = start;
        self
    }

    /// Constrains the feedback's movement along an axis.
    #[inline]
    pub fn axis(mut self, axis: DragAxis) -> Self {
        self.axis = axis;
        self
    }

    /// Configures how the feedback animates back when a drop is refused or
    /// cancelled.
    #[inline]
    pub fn return_animation(mut self, animation: DragReturnAnimation) -> Self {
        self.return_animation = animation;
        self
    }

    /// Registers a callback fired once the overlay actually disappears—either
    /// immediately on an accepted drop, after the return animation finishes, or
    /// if the overlay is hidden or replaced by a new drag.
    #[inline]
    pub fn on_finished(mut self, on_finished: impl Fn() + 'static) -> Self {
        self.on_finished = Some(Rc::new(on_finished));
        self
    }

    /// Presents the configured drag overlay.
    pub fn show(self) {
        DragOverlay::show_configured(self);
    }
}

/// The drag feedback layer.
///
/// This is a namespace rather than a widget: there is one drag at a time and
/// the feedback belongs to it, not to a position in the tree.
pub struct DragOverlay;

impl DragOverlay {
    /// Returns a [`DragOverlayBuilder`] for configuring the feedback, return
    /// animation, and completion callback before showing the overlay.
    #[inline]
    pub fn builder() -> DragOverlayBuilder {
        DragOverlayBuilder::new()
    }

    /// Starts painting `build`'s output at the pointer.
    ///
    /// `grab_offset` is the vector from the feedback's top-left corner to the
    /// pointer, and `start` is where the pointer was when the drag began — the
    /// point a refused drop returns to.
    pub fn show(
        build: Option<Rc<dyn Fn() -> AnyWidget>>,
        grab_offset: Vec2d,
        start: Vec2d,
        axis: DragAxis,
    ) {
        Self::builder()
            .feedback_rc(build)
            .grab_offset(grab_offset)
            .start(start)
            .axis(axis)
            .show();
    }

    /// Starts painting `build`'s output at the pointer, as [`Self::show`] does,
    /// with what `scope` holds in place for the feedback: it reads, and follows,
    /// the providers of the place the scope was taken, which is the card's.
    pub fn show_in(
        scope: ModalScope,
        build: Option<Rc<dyn Fn() -> AnyWidget>>,
        grab_offset: Vec2d,
        start: Vec2d,
        axis: DragAxis,
    ) {
        Self::builder()
            .scope(scope)
            .feedback_rc(build)
            .grab_offset(grab_offset)
            .start(start)
            .axis(axis)
            .show();
    }

    fn show_configured(config: DragOverlayBuilder) {
        let origin_corner = Vec2d {
            x: config.start.x - config.grab_offset.x,
            y: config.start.y - config.grab_offset.y,
        };
        let previous_finished = OVERLAY.with_borrow_mut(|overlay| {
            let prev = overlay
                .take()
                .and_then(|mut state| state.on_finished.take());
            *overlay = Some(OverlayState {
                build: config.build,
                scope: config.scope,
                hosted: None,
                scale: Rc::new(Cell::new(1.0)),
                last_position: Rc::new(Cell::new(origin_corner)),
                last_presentation: Rc::new(Cell::new((1.0, 1.0))),
                grab_offset: config.grab_offset,
                start: config.start,
                axis: config.axis,
                return_animation: config.return_animation,
                spring: None,
                resolving: false,
                on_completed: None,
                on_finished: config.on_finished,
            });
            prev
        });
        if let Some(finished) = previous_finished {
            finished();
        }
        HANDLE.with_borrow_mut(|handle| {
            if handle.is_none() {
                *handle = Some(OverlayLayer::install(Rc::new(|ctx, _canvas| tick(ctx))));
            }
        });
        request_animation_frame();
    }

    /// Removes the feedback immediately, as an accepted drop does.
    pub fn hide() {
        clear_hover();
        let finished = OVERLAY.with_borrow_mut(|overlay| {
            overlay
                .take()
                .and_then(|mut state| state.on_finished.take())
        });
        if let Some(finished) = finished {
            finished();
        }
        request_animation_frame();
    }

    /// Sends the feedback back to where the drag started using its configured
    /// [`DragReturnAnimation`], then removes it.
    ///
    /// This is the only feedback a refused drop gives: the card visibly does
    /// not stay where it was let go.
    pub fn spring_back() {
        clear_hover();
        let (springing, finished) = OVERLAY.with_borrow_mut(|overlay| {
            let Some(state) = overlay.as_mut() else {
                return (false, None);
            };
            let from = if DragSession::is_active() {
                state.painted_position()
            } else {
                state.last_position.get()
            };
            let frame = DragReturnFrame {
                from,
                to: state.origin_corner(),
                elapsed: Duration::ZERO,
            };
            if state.return_animation.evaluate(frame).is_none() {
                let done = state.on_finished.take();
                *overlay = None;
                return (false, done);
            }
            state.spring = Some(SpringBack {
                started: Cell::new(None),
                from,
            });
            (true, None)
        });
        if let Some(finished) = finished {
            finished();
            request_animation_frame();
        } else if springing {
            request_animation_frame();
        }
    }

    /// Records that a drop was requested and must be settled next frame.
    ///
    /// Whether a target accepted the payload is only knowable *after* the
    /// routed drop pass, which runs inside the dispatcher once the releasing
    /// element has already returned. Rather than invent a second callback from
    /// the dispatcher back into this crate, the answer is read one frame later
    /// from the session itself: if the payload is gone, somebody took it.
    pub fn resolve_on_next_frame(on_completed: Option<Rc<dyn Fn(bool)>>) {
        OVERLAY.with_borrow_mut(|overlay| {
            if let Some(state) = overlay.as_mut() {
                state.resolving = true;
                state.on_completed = on_completed;
            }
        });
        request_animation_frame();
    }

    /// Returns whether feedback is currently being painted.
    pub fn is_showing() -> bool {
        OVERLAY.with_borrow(|overlay| overlay.is_some())
    }
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        if let Some(hosted) = self.hosted.take() {
            hosted.remove();
        }
    }
}

impl OverlayState {
    /// Where the feedback's top-left corner is right now, in logical window
    /// pixels: under the pointer, or part-way along a spring-back. `None` once
    /// a spring-back has arrived.
    fn position_now(&self) -> Option<Vec2d> {
        if self.spring.is_some() {
            self.spring_position(AnimInstant::now())
        } else {
            Some(self.painted_position())
        }
    }

    /// Where the feedback's top-left corner is this frame.
    fn painted_position(&self) -> Vec2d {
        let pointer = DragSession::position().unwrap_or(self.start);
        let constrained = self.axis.constrain(self.start, pointer);
        Vec2d {
            x: constrained.x - self.grab_offset.x,
            y: constrained.y - self.grab_offset.y,
        }
    }

    /// Where the feedback's top-left corner returns to, in logical window
    /// pixels.
    #[inline]
    fn origin_corner(&self) -> Vec2d {
        Vec2d {
            x: self.start.x - self.grab_offset.x,
            y: self.start.y - self.grab_offset.y,
        }
    }

    /// Where a spring-back has reached, or `None` once it has arrived.
    fn spring_step(&self, now: AnimInstant) -> Option<DragReturnStep> {
        let spring = self.spring.as_ref()?;
        let started = match spring.started.get() {
            Some(started) => started,
            None => {
                spring.started.set(Some(now));
                now
            }
        };
        let elapsed = now.duration_since(started);
        self.return_animation.evaluate_step(DragReturnFrame {
            from: spring.from,
            to: self.origin_corner(),
            elapsed,
        })
    }

    fn spring_position(&self, now: AnimInstant) -> Option<Vec2d> {
        self.spring_step(now).map(|step| step.position)
    }

    fn presentation_now(&self) -> Option<(f32, f32)> {
        if self.spring.is_some() {
            self.spring_step(AnimInstant::now())
                .map(|step| (step.opacity, step.scale))
        } else {
            Some((1.0, 1.0))
        }
    }
}

/// Advances the drag one frame: settles a requested drop, carries a refused
/// one back, and makes sure the feedback is hosted.
///
/// Returns whether the layer stays installed. It stays for as long as the
/// application lives once a first drag has happened, because installing and
/// removing it per drag would cost a modal-host command each time and it does
/// nothing at all when no drag is in flight.
fn tick(ctx: &BuildContext) -> bool {
    let (completed_cb, finished_cb) = OVERLAY.with_borrow_mut(|overlay| {
        let Some(state) = overlay.as_mut() else {
            return (None, None);
        };
        state.scale.set(ctx.scale);

        let mut completed_cb: Option<(Rc<dyn Fn(bool)>, bool)> = None;
        let mut finished_cb: Option<Rc<dyn Fn()>> = None;

        if state.resolving {
            state.resolving = false;
            // The drag is over either way, so no target may keep believing it
            // is hovered.
            clear_hover();
            let accepted = !DragSession::is_active();
            if let Some(completed) = state.on_completed.take() {
                completed_cb = Some((completed, accepted));
            }
            if accepted {
                finished_cb = state.on_finished.take();
                *overlay = None;
                request_animation_frame();
                return (completed_cb, finished_cb);
            }
            // Refused: capture the painted position *before* cancelling the
            // session, otherwise `DragSession::position()` is already `None`
            // and the feedback would jump straight to `start`.
            let from = state.painted_position();
            DragSession::cancel_any();
            let initial = DragReturnFrame {
                from,
                to: state.origin_corner(),
                elapsed: Duration::ZERO,
            };
            if state.return_animation.evaluate(initial).is_none() {
                finished_cb = state.on_finished.take();
                *overlay = None;
                request_animation_frame();
                return (completed_cb, finished_cb);
            }
            state.spring = Some(SpringBack {
                started: Cell::new(None),
                from,
            });
        }

        if state.spring.is_some() {
            if state.spring_position(AnimInstant::now()).is_some() {
                request_animation_frame();
            } else {
                finished_cb = state.on_finished.take();
                *overlay = None;
                request_animation_frame();
                return (completed_cb, finished_cb);
            }
        }

        if state.hosted.is_none()
            && let Some(build) = state.build.clone()
        {
            let position = follower_position(&state.scale, &state.last_position);
            let presentation = follower_presentation(&state.last_presentation);
            state.hosted = Some(match &state.scope {
                Some(scope) => {
                    let element = scope.with(ctx, |ctx| build().to_element(ctx));
                    OverlayLayer::host_element_in_with_presentation(
                        element,
                        position,
                        presentation,
                        scope.clone(),
                    )
                }
                None => OverlayLayer::host_element_with_presentation(
                    build().to_element(ctx),
                    position,
                    presentation,
                ),
            });
        }
        (completed_cb, finished_cb)
    });

    if let Some((completed, accepted)) = completed_cb {
        completed(accepted);
    }
    if let Some(finished) = finished_cb {
        finished();
    }
    true
}

/// The place the hosted feedback asks for each time the render tree syncs, in
/// device pixels.
///
/// The drag's position comes from pointer events and cached element bounds,
/// which are logical, while the tree places elements in device pixels — so it
/// is scaled here, at the one place the two spaces meet. Skipping this puts the
/// feedback at `1 / scale` of its distance from the window origin, which is
/// invisible on a 1:1 display and half a screen out on a retina one.
fn follower_position(
    scale: &Rc<Cell<f32>>,
    last_position: &Rc<Cell<Vec2d>>,
) -> Rc<dyn Fn() -> Vec2d> {
    let scale = Rc::clone(scale);
    let last_position = Rc::clone(last_position);
    Rc::new(move || {
        let logical = OVERLAY
            .with_borrow(|overlay| overlay.as_ref().and_then(OverlayState::position_now))
            .unwrap_or_else(|| last_position.get());
        last_position.set(logical);
        Vec2d {
            x: logical.x * scale.get(),
            y: logical.y * scale.get(),
        }
    })
}

fn follower_presentation(last: &Rc<Cell<(f32, f32)>>) -> Rc<dyn Fn() -> (f32, f32)> {
    let last = Rc::clone(last);
    Rc::new(move || {
        let value = OVERLAY
            .with_borrow(|overlay| overlay.as_ref().and_then(OverlayState::presentation_now))
            .unwrap_or_else(|| last.get());
        last.set(value);
        value
    })
}

#[cfg(test)]
mod tests {
    use aimer_container::{Container, ZeroSizedBox};
    use aimer_events::pointer::PointerSource;
    use aimer_widget::PointerKey;

    use super::*;
    use crate::DragPayload;
    use crate::test_support::headless_context;

    /// The feedback's top-left corner, in logical window coordinates.
    fn painted_corner() -> Vec2d {
        OVERLAY.with_borrow(|overlay| {
            overlay
                .as_ref()
                .expect("the overlay is showing")
                .position_now()
                .expect("the feedback is not springing back")
        })
    }

    /// Where the hosted feedback asks to be placed, in device pixels.
    fn device_corner() -> Vec2d {
        let (scale, last) = OVERLAY.with_borrow(|overlay| {
            let state = overlay.as_ref().expect("the overlay is showing");
            (Rc::clone(&state.scale), Rc::clone(&state.last_position))
        });
        follower_position(&scale, &last)()
    }

    /// Coordinates arrive from events in logical units and the canvas draws in
    /// device pixels, so a display that is not 1:1 is the only place the
    /// difference shows: at scale 2 an unconverted position lands at half the
    /// distance from the origin, and the card floats away from the pointer.
    #[test]
    fn the_feedback_sits_under_the_pointer_on_a_scaled_display() {
        DragSession::cancel_any();
        DragOverlay::hide();

        let pointer = PointerKey::new(PointerSource::Mouse, 0);
        let start = Vec2d { x: 100.0, y: 100.0 };
        let grab_offset = Vec2d { x: 20.0, y: 10.0 };

        assert!(DragSession::begin(pointer, DragPayload::new(7u32), start));
        DragOverlay::show(
            Some(Rc::new(|| {
                Container::new()
                    .width(120)
                    .height(60)
                    .child(ZeroSizedBox)
                    .boxed()
            })),
            grab_offset,
            start,
            DragAxis::Free,
        );
        DragSession::update(pointer, Vec2d { x: 260.0, y: 190.0 });

        let mut ctx = headless_context(800.0, 600.0);
        ctx.scale = 2.0;
        assert!(tick(&ctx), "the layer stays installed");

        assert_eq!(
            painted_corner(),
            Vec2d { x: 240.0, y: 180.0 },
            "the corner is the pointer minus the grab offset, whatever the scale"
        );
        assert_eq!(
            device_corner(),
            Vec2d { x: 480.0, y: 360.0 },
            "the tree places it in device pixels"
        );

        DragSession::cancel_any();
        DragOverlay::hide();
    }

    #[test]
    fn a_free_axis_follows_the_pointer_exactly() {
        let start = Vec2d { x: 3.0, y: 4.0 };
        let now = Vec2d { x: 30.0, y: 40.0 };

        assert_eq!(DragAxis::Free.constrain(start, now), now);
    }

    #[test]
    fn a_constrained_axis_freezes_the_other_one() {
        let start = Vec2d { x: 3.0, y: 4.0 };
        let now = Vec2d { x: 30.0, y: 40.0 };

        assert_eq!(
            DragAxis::Vertical.constrain(start, now),
            Vec2d { x: 3.0, y: 40.0 }
        );
        assert_eq!(
            DragAxis::Horizontal.constrain(start, now),
            Vec2d { x: 30.0, y: 4.0 }
        );
    }

    #[test]
    fn a_refused_drop_springs_back_from_the_release_point_to_the_start() {
        DragSession::cancel_any();
        DragOverlay::hide();

        let pointer = PointerKey::new(PointerSource::Mouse, 0);
        let start = Vec2d { x: 100.0, y: 100.0 };
        let grab_offset = Vec2d { x: 20.0, y: 10.0 };
        let release = Vec2d { x: 300.0, y: 250.0 };
        let finished = Rc::new(Cell::new(false));
        let finished_in = Rc::clone(&finished);

        assert!(DragSession::begin(pointer, DragPayload::new(7u32), start));
        DragOverlay::builder()
            .feedback(|| {
                Container::new()
                    .width(120)
                    .height(60)
                    .child(ZeroSizedBox)
                    .boxed()
            })
            .grab_offset(grab_offset)
            .start(start)
            .axis(DragAxis::Free)
            .on_finished(move || finished_in.set(true))
            .show();
        DragSession::update(pointer, release);

        let ctx = headless_context(800.0, 600.0);
        assert!(tick(&ctx));

        let completed = Rc::new(Cell::new(None));
        let completed_in = Rc::clone(&completed);
        DragOverlay::resolve_on_next_frame(Some(Rc::new(move |accepted| {
            completed_in.set(Some(accepted));
        })));
        assert!(tick(&ctx));

        assert_eq!(completed.get(), Some(false));
        assert!(DragOverlay::is_showing(), "overlay stays up while springing back");
        assert!(!finished.get(), "on_finished waits until the return flight lands");

        let (from, mid, end) = OVERLAY.with_borrow(|overlay| {
            let state = overlay.as_ref().expect("overlay is springing back");
            let spring = state.spring.as_ref().expect("spring animation started");
            let started = spring.started.get().expect("spring start instant recorded");
            let mid = state.spring_position(started + DragReturnAnimation::DEFAULT_DURATION / 2);
            let end = state.spring_position(started + DragReturnAnimation::DEFAULT_DURATION);
            (spring.from, mid, end)
        });
        assert_eq!(
            from,
            Vec2d { x: 280.0, y: 240.0 },
            "spring-back must start from the release position, not the origin"
        );
        let mid = mid.expect("mid-flight position should be present");
        assert!(mid.x < 280.0 && mid.x > 80.0, "expected mid.x between 80 and 280, got {}", mid.x);
        assert!(mid.y < 240.0 && mid.y > 90.0, "expected mid.y between 90 and 240, got {}", mid.y);
        assert!(end.is_none(), "spring-back should finish at DEFAULT_DURATION");

        DragOverlay::hide();
        assert!(finished.get(), "hiding an in-flight overlay notifies on_finished");
        DragSession::cancel_any();
    }

    #[test]
    fn spring_back_preserves_last_painted_position_even_after_session_cancel() {
        DragSession::cancel_any();
        DragOverlay::hide();

        let pointer = PointerKey::new(PointerSource::Mouse, 0);
        let start = Vec2d { x: 100.0, y: 100.0 };
        let grab_offset = Vec2d { x: 20.0, y: 10.0 };
        let release = Vec2d { x: 300.0, y: 250.0 };

        assert!(DragSession::begin(pointer, DragPayload::new(7u32), start));
        DragOverlay::show(
            Some(Rc::new(|| {
                Container::new()
                    .width(120)
                    .height(60)
                    .child(ZeroSizedBox)
                    .boxed()
            })),
            grab_offset,
            start,
            DragAxis::Free,
        );
        DragSession::update(pointer, release);

        let ctx = headless_context(800.0, 600.0);
        assert!(tick(&ctx));
        let _ = device_corner();

        DragSession::cancel(pointer);
        DragOverlay::spring_back();

        let from = OVERLAY.with_borrow(|overlay| {
            overlay
                .as_ref()
                .expect("overlay is springing back")
                .spring
                .as_ref()
                .expect("spring animation started")
                .from
        });
        assert_eq!(
            from,
            Vec2d { x: 280.0, y: 240.0 },
            "spring_back must start from the last painted position even if the session was cancelled first"
        );

        DragSession::cancel_any();
        DragOverlay::hide();
    }

    #[test]
    fn return_animation_none_hides_immediately_and_fires_on_finished() {
        DragSession::cancel_any();
        DragOverlay::hide();

        let pointer = PointerKey::new(PointerSource::Mouse, 0);
        let start = Vec2d { x: 50.0, y: 50.0 };
        let finished = Rc::new(Cell::new(false));
        let finished_in = Rc::clone(&finished);

        assert!(DragSession::begin(pointer, DragPayload::new(7u32), start));
        DragOverlay::builder()
            .start(start)
            .return_animation(DragReturnAnimation::none())
            .on_finished(move || finished_in.set(true))
            .show();
        DragSession::update(pointer, Vec2d { x: 200.0, y: 200.0 });

        let ctx = headless_context(800.0, 600.0);
        assert!(tick(&ctx));

        DragOverlay::resolve_on_next_frame(None);
        assert!(tick(&ctx));

        assert!(!DragOverlay::is_showing());
        assert!(finished.get());
        DragSession::cancel_any();
    }

    #[test]
    fn custom_return_animation_drives_motion_and_ends_on_none() {
        let anim = DragReturnAnimation::custom(|frame| {
            if frame.elapsed >= Duration::from_millis(100) {
                None
            } else {
                Some(Vec2d {
                    x: frame.from.x - 10.0,
                    y: frame.to.y + 5.0,
                })
            }
        });
        let frame = DragReturnFrame {
            from: Vec2d { x: 100.0, y: 80.0 },
            to: Vec2d { x: 20.0, y: 10.0 },
            elapsed: Duration::from_millis(40),
        };
        assert_eq!(anim.evaluate(frame), Some(Vec2d { x: 90.0, y: 15.0 }));
        assert_eq!(
            anim.evaluate(DragReturnFrame {
                elapsed: Duration::from_millis(100),
                ..frame
            }),
            None
        );
    }

    #[test]
    fn fade_out_holds_full_opacity_until_fade_start_then_dissolves_and_scales() {
        let anim = DragReturnAnimation::new()
            .duration(Duration::from_millis(200))
            .curve(curves::LINEAR)
            .fade_out(true)
            .scale_to(0.9);
        let from = Vec2d { x: 200.0, y: 100.0 };
        let to = Vec2d { x: 0.0, y: 0.0 };

        // At 50% (before DEFAULT_FADE_START = 0.55): still full opacity, halfway scaled.
        let mid = anim
            .evaluate_step(DragReturnFrame {
                from,
                to,
                elapsed: Duration::from_millis(100),
            })
            .expect("mid step");
        assert!((mid.position.x - 100.0).abs() < 0.01);
        assert!((mid.opacity - 1.0).abs() < 0.001, "opacity should hold at 1.0 before fade_start");
        assert!((mid.scale - 0.95).abs() < 0.01, "scale should be halfway to 0.9, got {}", mid.scale);

        // At 80% (past DEFAULT_FADE_START): fading out smoothly and continuing to scale down.
        let late = anim
            .evaluate_step(DragReturnFrame {
                from,
                to,
                elapsed: Duration::from_millis(160),
            })
            .expect("late step");
        assert!(late.opacity > 0.0 && late.opacity < 1.0, "expected fading opacity, got {}", late.opacity);
        assert!(late.scale < mid.scale && late.scale > 0.9);

        assert!(
            anim.evaluate_step(DragReturnFrame {
                from,
                to,
                elapsed: Duration::from_millis(200),
            })
            .is_none()
        );
    }

    #[test]
    fn duration_range_adapts_duration_to_travel_distance() {
        let anim = DragReturnAnimation::new()
            .duration_range(Duration::from_millis(180), Duration::from_millis(300))
            .curve(curves::LINEAR);
        let to = Vec2d { x: 0.0, y: 0.0 };

        // Short drag (0px) finishes at min_duration (180ms).
        assert!(
            anim.evaluate_step(DragReturnFrame {
                from: Vec2d { x: 0.0, y: 0.0 },
                to,
                elapsed: Duration::from_millis(180),
            })
            .is_none()
        );
        // Long drag (600px) is still in flight at 200ms and finishes at 300ms.
        assert!(
            anim.evaluate_step(DragReturnFrame {
                from: Vec2d { x: 600.0, y: 0.0 },
                to,
                elapsed: Duration::from_millis(200),
            })
            .is_some()
        );
        assert!(
            anim.evaluate_step(DragReturnFrame {
                from: Vec2d { x: 600.0, y: 0.0 },
                to,
                elapsed: Duration::from_millis(300),
            })
            .is_none()
        );
    }
}
