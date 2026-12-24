//! [`ColorPickerView`]: a field that shows a color, and opens a [`ColorPanel`] to pick another.

use aimer_widget::CreatedAt;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_events::element::{ElementEvent, KeyAction, NamedKey};
use aimer_events::pointer::PointerButton;
use aimer_modal::{
    Anchor, AnchorHandle, Floating, FloatingAlign, FloatingSide, ModalHandle, OverflowPolicy,
};
use aimer_style::ThemeTokens;
use aimer_widget::InteractionBounds;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, Drawable, Element, EventElement, EventResult, FocusNode, LayoutElement, Rebuildable,
    State, StateView, StateUpdater, StatefulElement, VisitorElement, Widget,
};

use super::{
    ColorPanel, ColorPicker, ColorPickerSemantics, ColorSelectionCallback, Hsva, PickerOutcome,
};
use super::{paint, theme};
use crate::{CancelReason, ColorNotation, PICKER_FIELD_HEIGHT};

/// A field that shows a color and opens a [`ColorPanel`] under it.
///
/// The color is confirmed by Return, or by a press outside of the panel; Escape
/// keeps the one there was. The panel is presented through the application modal
/// host.
#[derive(Clone)]
pub struct ColorPickerView {
    picker: ColorPicker,
    width: f32,
    on_selection: Option<ColorSelectionCallback>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for ColorPickerView {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl ColorPickerView {
    /// Creates a closed opaque-black color picker with alpha editing enabled.
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            picker: ColorPicker::new(
                Hsva::try_new(0, 0, 0, 100).expect("default color is valid"),
                true,
            ),
            width: 280.0,
            on_selection: None,
        }
    }

    /// Replaces the color-picker model.
    #[inline]
    pub fn picker(mut self, picker: ColorPicker) -> Self {
        self.picker = picker;
        self
    }

    /// Sets the logical width of the field. The panel is as wide, unless that is too narrow for it.
    #[inline]
    pub fn width(mut self, width: f32) -> Self {
        if width.is_finite() && width >= 0.0 {
            self.width = width;
        }
        self
    }

    /// Registers a callback invoked after a color draft is confirmed.
    #[inline]
    pub fn on_selection<F>(mut self, callback: F) -> Self
    where
        F: Fn(Hsva) + 'static,
    {
        self.on_selection = Some(Rc::new(callback));
        self
    }
}

struct ColorPickerRuntime {
    picker: RefCell<ColorPicker>,
    focus_node: FocusNode,
    focused: Cell<bool>,
    updater: RefCell<Option<StateUpdater<ColorPickerViewState>>>,
    anchor: AnchorHandle,
    /// The panel, while it is shown.
    popup: RefCell<Option<ModalHandle>>,
}

impl ColorPickerRuntime {
    fn request_rebuild(&self) {
        if let Some(updater) = self.updater.borrow().as_ref() {
            updater.set_state(|_| {});
        }
    }

    /// Takes the panel away and confirms what was picked in it, if it was not cancelled.
    fn confirm(&self, on_selection: Option<&ColorSelectionCallback>) {
        if let Some(popup) = self.popup.borrow_mut().take() {
            popup.dismiss();
        }
        let outcome = self.picker.borrow_mut().confirm();
        if let Ok(PickerOutcome::Confirmed(value)) = outcome {
            if let Some(callback) = on_selection {
                callback(value);
            }
            self.request_rebuild();
        }
    }
}

/// Retained state for [`ColorPickerView`].
pub struct ColorPickerViewState {
    model: ColorPickerView,
    runtime: Rc<ColorPickerRuntime>,
}

impl ColorPickerViewState {
    /// Returns the last confirmed color.
    #[inline]
    pub fn value(&self) -> Hsva {
        self.runtime.picker.borrow().value()
    }

    /// Returns whether the color editor is open.
    #[inline]
    pub fn is_open(&self) -> bool {
        self.runtime.picker.borrow().is_open()
    }

    /// Returns semantic state for the retained color-picker model.
    #[inline]
    pub fn semantics(&self) -> ColorPickerSemantics {
        self.runtime.picker.borrow().semantics()
    }
}

impl State<ColorPickerView> for ColorPickerViewState {
    fn create(widget: ColorPickerView) -> Self {
        let runtime = Rc::new(ColorPickerRuntime {
            picker: RefCell::new(widget.picker.clone()),
            focus_node: FocusNode::new(),
            focused: Cell::new(false),
            updater: RefCell::new(None),
            anchor: AnchorHandle::new(),
            popup: RefCell::new(None),
        });
        ColorPickerViewState {
            model: widget,
            runtime,
        }
    }


    fn adopt_config_from(&mut self, new: Self) {
        if self.model.picker != new.model.picker {
            *self.runtime.picker.borrow_mut() = new.model.picker.clone();
        }
        self.model = new.model;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        *this.runtime.updater.borrow_mut() = Some(this.updater());
        ColorPickerField {
            runtime: Rc::clone(&this.runtime),
            width: this.model.width,
            on_selection: this.model.on_selection.clone(),
            tokens: theme::tokens(ctx),
        }
    }
}

impl Widget for ColorPickerView {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, ColorPickerViewState>(self, ctx, "ColorPickerView", None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "ColorPickerView"
    }
}

struct ColorPickerField {
    runtime: Rc<ColorPickerRuntime>,
    width: f32,
    on_selection: Option<ColorSelectionCallback>,
    tokens: ThemeTokens,
}

impl Widget for ColorPickerField {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let anchor = self.runtime.anchor.clone();
        let raw = RawColorPicker {
            runtime: self.runtime,
            width: self.width,
            on_selection: self.on_selection,
            tokens: self.tokens,
            bounds: InteractionBounds::new(),
        };
        Anchor::new().handle(anchor).child(raw).to_element(ctx)
    }

    fn name(&self) -> &'static str {
        "RawColorPicker"
    }
}

struct RawColorPicker {
    runtime: Rc<ColorPickerRuntime>,
    width: f32,
    on_selection: Option<ColorSelectionCallback>,
    tokens: ThemeTokens,
    bounds: InteractionBounds,
}

impl RawColorPicker {
    fn hit_test(&self, x: f32, y: f32) -> bool {
        self.bounds
            .get_bounds()
            .is_some_and(|bounds| bounds.width > 0.0 && bounds.height > 0.0)
            && self.bounds.is_inside(x, y)
    }

    fn open(&self) -> EventResult {
        self.runtime.picker.borrow_mut().open();
        self.runtime.request_rebuild();
        let panel = {
            let picker = self.runtime.picker.borrow();
            let (picked, submitted, closed) = (
                Rc::clone(&self.runtime),
                Rc::clone(&self.runtime),
                Rc::clone(&self.runtime),
            );
            let (on_submit, on_close) = (self.on_selection.clone(), self.on_selection.clone());
            ColorPanel::new()
                .color(picker.draft())
                .alpha(picker.alpha_enabled())
                .swatches(picker.swatches().iter().copied())
                .width(self.width)
                .tokens(self.tokens)
                .on_change_hsva(move |color| {
                    let _ = picked.picker.borrow_mut().set_draft(color);
                })
                .on_submit(move || submitted.confirm(on_submit.as_ref()))
                .on_close(move || {
                    // The panel is told of more than its going, such as that a press was taken from it.
                    let gone = closed
                        .popup
                        .borrow()
                        .as_ref()
                        .is_some_and(|popup| !popup.is_showing());
                    if gone {
                        closed.confirm(on_close.as_ref());
                    }
                })
        };
        let cancelled = Rc::clone(&self.runtime);
        let popup = Floating::new()
            .anchor(self.runtime.anchor.clone())
            .side(FloatingSide::Bottom)
            .align(FloatingAlign::Start)
            .gap(4.0)
            .overflow(OverflowPolicy::Flip)
            .on_escape(move || {
                let _ = cancelled
                    .picker
                    .borrow_mut()
                    .cancel(CancelReason::Escape);
                cancelled.request_rebuild();
            })
            .child(panel)
            .show();
        *self.runtime.popup.borrow_mut() = Some(popup);
        EventResult::consumed().with_redraw()
    }
}

impl VisitorElement for RawColorPicker {}

impl Element for RawColorPicker {
    fn name(&self) -> &'static str {
        "RawColorPicker"
    }
}

impl EventElement for RawColorPicker {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn focus_node(&self) -> Option<&FocusNode> {
        Some(&self.runtime.focus_node)
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        match event {
            ElementEvent::PointerDown(pointer)
                if pointer.button == PointerButton::Primary
                    && self.hit_test(pointer.pos.x, pointer.pos.y) =>
            {
                self.runtime.focused.set(true);
                self.open()
            }
            ElementEvent::FocusGained => {
                self.runtime.focused.set(true);
                EventResult::redraw()
            }
            ElementEvent::FocusLost => {
                self.runtime.focused.set(false);
                EventResult::redraw()
            }
            ElementEvent::KeyInput {
                key: NamedKey::Enter,
                action: KeyAction::Pressed,
                ..
            } if !self.runtime.picker.borrow().is_open() => self.open(),
            _ => EventResult::ignored(),
        }
    }
}

impl LayoutElement for RawColorPicker {
    fn size(&self) -> Option<Size> {
        Some(Size::new(self.width, PICKER_FIELD_HEIGHT))
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let requested = Size::new(self.width, PICKER_FIELD_HEIGHT).resolve(
            &ResolvedSize {
                width: ctx.box_constraint.max_width,
                height: ctx.box_constraint.max_height,
            },
        );
        ResolvedSize {
            width: requested
                .width
                .min(ctx.box_constraint.max_width)
                .max(ctx.box_constraint.min_width),
            height: requested
                .height
                .min(ctx.box_constraint.max_height)
                .max(ctx.box_constraint.min_height),
        }
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.computed_size(ctx);
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, size.width, size.height);
        size
    }

    /// None to keep: a scroll moves this without laying it out again, so where it is now is asked for with each event.
    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        None
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl Drawable for RawColorPicker {
    /// Hit-tested against the rectangle this element reports as its own size,
    /// which can be larger than the content box its render node is laid out as.
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.computed_size(ctx))
    }

    #[inline]
    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(
        &self,
    ) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("RawColorPicker")
    }

    fn update(&self, ctx: &BuildContext) {
        // The surface is painted by `paint`; this only publishes where it sits.
        let size = self.computed_size(ctx);
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, size.width, size.height);
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    fn paint(&self, ctx: &BuildContext) {
        let size = self.computed_size(ctx);
        let picker = self.runtime.picker.borrow();
        paint::record_local_v2(ctx, |painter| {
            paint::draw_picker_field(
                painter,
                &format!("Color: {}", ColorNotation::Hex.format(picker.draft().to_color())),
                size.width,
                picker.is_open(),
                self.runtime.focused.get(),
                &self.tokens,
            );
        });
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        let size = self.computed_size(ctx);
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, size.width, size.height);
    }
}

impl Rebuildable for RawColorPicker {}

impl Widget for RawColorPicker {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        Element::boxed(self)
    }

    fn name(&self) -> &'static str {
        "RawColorPicker"
    }
}
