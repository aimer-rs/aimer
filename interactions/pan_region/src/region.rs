//! [`PanRegion`], the widget.

use aimer_widget::CreatedAt;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;

use aimer_attribute::dimension::Dimension;
use aimer_container::SizedBox;
use aimer_input::gesture::gesture_detector::GestureDetector;
use aimer_input::gesture::{DragUpdateData, GestureEvent, ScaleData, ScrollData, SmartZoomData};
use aimer_input::mouse_region::MouseRegion;
use aimer_space::{Positioned, Stack};
use aimer_utils::cursor::{CursorClaim, CursorIcon};
use aimer_widget::base::{BuildContext, WindowHandle};
use aimer_widget::{
    AnyElement, AnyWidget, ChildBuilder, RequiredChild, State, StateUpdater, StateView, StatefulElement, Widget,
};

use crate::controller::{PanController, PanListener};
use crate::viewport::PanViewport;

/// What a smart zoom, the two-finger double tap of a trackpad, multiplies the zoom by when the child is fitted.
const SMART_ZOOM: f32 = 2.0;

/// What a person is doing to the child, which the cursor says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Activity {
    /// Nothing: the pointer is over the child, which can be taken.
    Idle,
    /// The child is being dragged.
    Dragging,
    /// The child is being pinched larger.
    ZoomingIn,
    /// The child is being pinched smaller.
    ZoomingOut,
}

impl Activity {
    /// The open hand to take the child, the closed one while holding it, and the magnifier that shows the way of a pinch.
    fn cursor(self) -> CursorIcon {
        match self {
            Self::Idle => CursorIcon::Grab,
            Self::Dragging => CursorIcon::Grabbing,
            Self::ZoomingIn => CursorIcon::ZoomIn,
            Self::ZoomingOut => CursorIcon::ZoomOut,
        }
    }
}

/// The cursor of a region, which is set when the pointer enters it and whenever what is done to the child changes, and given back when
/// the pointer leaves.
///
/// A region that only names its cursor gets it when the pointer crosses its edge, and a drag or a pinch does not cross it. The
/// cursor is window state, so this sets it itself, through the window the region is in, and takes the claim that tells it, when the
/// pointer leaves, whether anyone else has set it since.
struct Cursors {
    activity: Cell<Activity>,
    hovering: Cell<bool>,
    claim: CursorClaim,
    /// The window of the region, which each build says again.
    window: RefCell<Option<WindowHandle>>,
}

impl Cursors {
    fn new() -> Self {
        Self {
            activity: Cell::new(Activity::Idle),
            hovering: Cell::new(false),
            claim: CursorClaim::new(),
            window: RefCell::new(None),
        }
    }

    /// Tells the window the cursor is to be set in.
    fn bind(&self, window: &WindowHandle) {
        *self.window.borrow_mut() = Some(window.clone());
    }

    fn show(&self) {
        if let Some(window) = self.window.borrow().as_ref() {
            window.set_cursor(self.activity.get().cursor());
            self.claim.take();
        }
    }

    /// What is done to the child has changed, which the cursor shows if the pointer is over it.
    fn set_activity(&self, next: Activity) {
        if self.activity.replace(next) != next && self.hovering.get() {
            self.show();
        }
    }

    fn enter(&self) {
        self.hovering.set(true);
        self.show();
    }

    fn leave(&self) {
        self.hovering.set(false);
        if self.claim.release()
            && let Some(window) = self.window.borrow().as_ref()
        {
            window.set_cursor(CursorIcon::Default);
        }
    }
}

/// A region whose child can be zoomed and moved.
///
/// The child is laid out as large as the region, as if it were fitted, and is then drawn larger and moved as the
/// [`PanController`] says. What a zoom pushes out of the region is cut, and the child never leaves an empty edge.
///
/// - A pinch, of a trackpad or of two fingers, zooms about the point it happens at, so what is under the fingers stays under them.
/// - A drag, a scroll, or the movement of two fingers moves the child.
/// - A double click, or the smart zoom of a trackpad, puts a zoomed child back as fitted, or zooms a fitted one in.
///
/// The cursor is an open hand over the child, a closed one while it is dragged, and a magnifier that is plus or minus as a pinch
/// grows or shrinks it.
///
/// The owner of the controller can zoom and move the child too, for a button, and can listen to it for what to say of the zoom.
///
/// ```
/// use aimer_pan_region::{PanController, PanRegion};
/// use aimer_text::Text;
///
/// let controller = PanController::new();
/// let _region = PanRegion::new(controller.clone()).child(Text::new("A large map"));
/// controller.zoom_by(2.0);
/// ```
pub struct PanRegion<W = RequiredChild> {
    controller: PanController,
    child: W,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl PanRegion {
    /// A region that is zoomed and moved by `controller`. Give it its child with [`PanRegion::child`].
    ///
    /// The controller is the region's for as long as the region is mounted: a region that is to have another needs a new key.
    #[track_caller]
    pub fn new(controller: PanController) -> Self {
        Self {
            created_at: CreatedAt::here(),
            controller,
            child: RequiredChild,
        }
    }
}

impl<W> PanRegion<W> {
    /// Sets the child, which is laid out as large as the region.
    #[inline]
    pub fn child<C: Widget + 'static>(self, child: C) -> PanRegion<C> {
        PanRegion {
            created_at: self.created_at,
            controller: self.controller,
            child,
        }
    }

    /// Sets the child, and erases the type of the region.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).notype()
    }
}

/// What a mounted [`PanRegion`] keeps.
pub struct PanRegionState<W: Widget + 'static> {
    controller: PanController,
    child: ChildBuilder,
    /// Counts the changes of the controller, which is what makes a build differ from the one before.
    revision: u32,
    /// Keeps the region drawn again when the controller changes, for as long as it is mounted.
    listener: Option<PanListener>,
    /// The cursor, which follows what is being done to the child.
    cursors: Rc<Cursors>,
    marker: PhantomData<W>,
}

impl<W: Widget + 'static> Widget for PanRegion<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, PanRegionState<W>>(self, ctx, "PanRegion", None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "PanRegion"
    }
}

impl<W: Widget + 'static> State<PanRegion<W>> for PanRegionState<W> {
    fn create(widget: PanRegion<W>) -> Self {
        Self {
            controller: widget.controller,
            child: ChildBuilder::from_widget(widget.child),
            revision: 0,
            listener: None,
            cursors: Rc::new(Cursors::new()),
            marker: PhantomData,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.listener = Some(self.controller.listen(std::rc::Rc::new(move || {
            updater.try_set_state(|state| state.revision = state.revision.wrapping_add(1));
        })));
    }

    fn adopt_config_from(&mut self, new: Self) {
        // The controller is the region's own for as long as it is mounted; only the child is new.
        self.child = new.child;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        this.cursors.bind(ctx.window());
        let controller = this.controller.clone();
        let (drag, scroll, scale, double, smart) = (
            controller.clone(),
            controller.clone(),
            controller.clone(),
            controller.clone(),
            controller.clone(),
        );
        let (pinching, gestures, entered, left) = (
            Rc::clone(&this.cursors),
            Rc::clone(&this.cursors),
            Rc::clone(&this.cursors),
            Rc::clone(&this.cursors),
        );
        // As fitted, the child is as large as the region whatever the region is. Zoomed, it is the size of the region times the zoom,
        // which the region has said, and is where the offset puts it.
        let (width, height) = controller.size();
        let (offset_x, offset_y) = controller.offset();
        let factor = controller.scale();
        let placed = if controller.is_fitted() || width <= 0.0 || height <= 0.0 {
            (
                Dimension::Percent(100.0),
                Dimension::Percent(100.0),
                Dimension::Px(0.0),
                Dimension::Px(0.0),
            )
        } else {
            (
                Dimension::Px(width * factor),
                Dimension::Px(height * factor),
                Dimension::Px(offset_x),
                Dimension::Px(offset_y),
            )
        };
        let content = Stack::new().add_child(
            Positioned::new().left(placed.2).top(placed.3).box_child(
                SizedBox::new()
                    .width(placed.0)
                    .height(placed.1)
                    .box_child(this.child.clone()),
            ),
        );
        let detector = GestureDetector::new()
            .on_drag_update(move |update: DragUpdateData| drag.pan_by(update.delta_x, update.delta_y))
            .on_scroll(move |scrolled: ScrollData| scroll.pan_by(scrolled.delta_x, scrolled.delta_y))
            .on_scale(move |pinch: ScaleData| {
                scale.zoom_at_window(pinch.delta_scale, (pinch.focal_x, pinch.focal_y));
                scale.pan_by(pinch.focal_delta_x, pinch.focal_delta_y);
                // A pinch that only moves keeps the cursor it has.
                if pinch.delta_scale > 1.0 {
                    pinching.set_activity(Activity::ZoomingIn);
                } else if pinch.delta_scale < 1.0 {
                    pinching.set_activity(Activity::ZoomingOut);
                }
            })
            .on_gesture(move |event: GestureEvent| match event {
                GestureEvent::DragStart { .. } => gestures.set_activity(Activity::Dragging),
                GestureEvent::DragEnd { .. } | GestureEvent::DragCancel | GestureEvent::ScaleEnd => {
                    gestures.set_activity(Activity::Idle)
                }
                _ => {}
            })
            .on_double_press(move || double.reset())
            .on_smart_zoom(move |at: SmartZoomData| {
                if smart.is_fitted() {
                    smart.zoom_at_window(SMART_ZOOM, (at.x, at.y));
                } else {
                    smart.reset();
                }
            })
            .child(
                // The open hand is named here, and not only set by `Cursors`, because a region that names a cursor is one that takes the
                // pointer's moves, and a move that nothing takes puts the default cursor back.
                MouseRegion::new()
                    .cursor(Activity::Idle.cursor())
                    .on_hover_enter(move || entered.enter())
                    .on_hover_exit(move || left.leave())
                    .child(
                        SizedBox::new()
                            .width(Dimension::Percent(100.0))
                            .height(Dimension::Percent(100.0))
                            .box_child(PanViewport::new(controller, content)),
                    ),
            );
        detector
    }
}
