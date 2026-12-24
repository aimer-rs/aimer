//! The field that shows what a picker has, and opens a panel under it to pick something else.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_events::element::{ElementEvent, KeyAction, NamedKey};
use aimer_events::pointer::PointerButton;
use aimer_modal::{Anchor, AnchorHandle, Floating, FloatingAlign, FloatingSide, ModalHandle, OverflowPolicy};
use aimer_style::ThemeTokens;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, EventResult, FocusNode, InteractionBounds, LayoutElement,
    Rebuildable, VisitorElement, Widget,
};

use super::paint;
use crate::{
    CancelReason, DatePicker, DateSelection, DateTime, DateTimePicker, PICKER_FIELD_HEIGHT, PickerOutcome, TimeOfDay,
    TimePicker,
};

/// A picker whose draft is edited in a panel, and confirmed or cancelled with it.
pub(super) trait FieldModel: Clone + PartialEq + 'static {
    type Value;

    fn is_open(&self) -> bool;
    fn open(&mut self);
    /// Takes the draft over, unless it is not a whole one.
    fn confirm(&mut self) -> Option<Self::Value>;
    fn cancel(&mut self, reason: CancelReason);
}

macro_rules! field_model {
    ($picker:ty, $value:ty) => {
        impl FieldModel for $picker {
            type Value = $value;

            fn is_open(&self) -> bool {
                self.is_open()
            }

            fn open(&mut self) {
                self.open();
            }

            fn confirm(&mut self) -> Option<$value> {
                match self.confirm() {
                    Ok(PickerOutcome::Confirmed(value)) => Some(value),
                    _ => None,
                }
            }

            fn cancel(&mut self, reason: CancelReason) {
                // One that is closed has nothing to cancel.
                let _ = self.cancel(reason);
            }
        }
    };
}

field_model!(DatePicker, DateSelection);
field_model!(DateTimePicker, Option<DateTime>);
field_model!(TimePicker, TimeOfDay);

/// What the field holds from one build to the next.
pub(super) struct FieldRuntime<M> {
    pub(super) picker: RefCell<M>,
    focus_node: FocusNode,
    focused: Cell<bool>,
    /// Builds the field again.
    pub(super) rebuild: RefCell<Option<Rc<dyn Fn()>>>,
    anchor: AnchorHandle,
    /// The panel, while it is shown.
    popup: RefCell<Option<ModalHandle>>,
}

impl<M: FieldModel> FieldRuntime<M> {
    pub(super) fn new(picker: M) -> Rc<Self> {
        Rc::new(Self {
            picker: RefCell::new(picker),
            focus_node: FocusNode::new(),
            focused: Cell::new(false),
            rebuild: RefCell::new(None),
            anchor: AnchorHandle::new(),
            popup: RefCell::new(None),
        })
    }

    /// Edits the draft, which the field shows as it is edited.
    pub(super) fn edit(&self, edit: impl FnOnce(&mut M)) {
        edit(&mut self.picker.borrow_mut());
        self.request_rebuild();
    }

    fn request_rebuild(&self) {
        let rebuild = self.rebuild.borrow().clone();
        if let Some(rebuild) = rebuild {
            rebuild();
        }
    }

    /// Takes the panel away and confirms what was picked in it, if it was not cancelled. Half a range is given up.
    fn finish(&self, on_confirm: Option<&Rc<dyn Fn(M::Value)>>) {
        let popup = self.popup.borrow_mut().take();
        if let Some(popup) = popup {
            popup.dismiss();
        }
        if !self.picker.borrow().is_open() {
            return;
        }
        let confirmed = self.picker.borrow_mut().confirm();
        match confirmed {
            Some(value) => {
                if let Some(on_confirm) = on_confirm {
                    on_confirm(value);
                }
            }
            None => self.picker.borrow_mut().cancel(CancelReason::OutsideClick),
        }
        self.request_rebuild();
    }

    fn cancel(&self) {
        self.edit(|picker| picker.cancel(CancelReason::Escape));
    }
}

/// What a panel in a field calls: when Return is pressed in it, and when it may have been taken away.
pub(super) struct PanelHooks {
    pub(super) submit: Rc<dyn Fn()>,
    pub(super) close: Rc<dyn Fn()>,
}

/// The field as each of the pickers sets it up.
pub(super) struct PickerField<M: FieldModel> {
    pub(super) runtime: Rc<FieldRuntime<M>>,
    /// What it shows of the draft.
    pub(super) text: String,
    pub(super) width: f32,
    pub(super) tokens: ThemeTokens,
    pub(super) on_confirm: Option<Rc<dyn Fn(M::Value)>>,
    /// Makes the panel for the picker, which was just opened.
    pub(super) panel: Box<dyn Fn(&M, PanelHooks) -> AnyWidget>,
}

impl<M: FieldModel> Widget for PickerField<M> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let anchor = self.runtime.anchor.clone();
        Anchor::new()
            .handle(anchor)
            .child(RawField {
                field: self,
                bounds: InteractionBounds::new(),
            })
            .to_element(ctx)
    }

    fn name(&self) -> &'static str {
        "PickerField"
    }
}

struct RawField<M: FieldModel> {
    field: PickerField<M>,
    bounds: InteractionBounds,
}

impl<M: FieldModel> RawField<M> {
    fn open(&self) -> EventResult {
        let runtime = &self.field.runtime;
        if runtime.picker.borrow().is_open() {
            return EventResult::consumed();
        }
        runtime.edit(FieldModel::open);
        let submit = {
            let (runtime, on_confirm) = (Rc::clone(runtime), self.field.on_confirm.clone());
            Rc::new(move || runtime.finish(on_confirm.as_ref()))
        };
        let close = {
            let (runtime, submit) = (Rc::clone(runtime), Rc::clone(&submit));
            Rc::new(move || {
                // The panel is told of more than its going, such as that a press was taken from it.
                let is_gone = runtime.popup.borrow().as_ref().is_some_and(|popup| !popup.is_showing());
                if is_gone {
                    submit();
                }
            })
        };
        let panel = (self.field.panel)(&runtime.picker.borrow(), PanelHooks { submit, close });
        let cancelled = Rc::clone(runtime);
        let popup = Floating::new()
            .anchor(runtime.anchor.clone())
            .side(FloatingSide::Bottom)
            .align(FloatingAlign::Start)
            .gap(4.0)
            .overflow(OverflowPolicy::Flip)
            .on_escape(move || cancelled.cancel())
            .child(panel)
            .show();
        *runtime.popup.borrow_mut() = Some(popup);
        EventResult::consumed().with_redraw()
    }

    fn save_bounds(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.computed_size(ctx);
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, size.width, size.height);
        size
    }
}

impl<M: FieldModel> Widget for RawField<M> {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        Element::boxed(self)
    }

    fn name(&self) -> &'static str {
        "RawPickerField"
    }
}

impl<M: FieldModel> VisitorElement for RawField<M> {}

impl<M: FieldModel> Element for RawField<M> {
    fn name(&self) -> &'static str {
        "RawPickerField"
    }
}

impl<M: FieldModel> EventElement for RawField<M> {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn focus_node(&self) -> Option<&FocusNode> {
        Some(&self.field.runtime.focus_node)
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        let focused = &self.field.runtime.focused;
        match event {
            ElementEvent::PointerDown(pointer)
                if pointer.button == PointerButton::Primary && self.bounds.is_inside(pointer.pos.x, pointer.pos.y) =>
            {
                focused.set(true);
                self.open()
            }
            ElementEvent::FocusGained => {
                focused.set(true);
                EventResult::redraw()
            }
            ElementEvent::FocusLost => {
                focused.set(false);
                EventResult::redraw()
            }
            ElementEvent::KeyInput {
                key: NamedKey::Enter,
                action: KeyAction::Pressed,
                ..
            } => self.open(),
            _ => EventResult::ignored(),
        }
    }
}

impl<M: FieldModel> LayoutElement for RawField<M> {
    fn size(&self) -> Option<Size> {
        Some(Size::new(self.field.width, PICKER_FIELD_HEIGHT))
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let room = ctx.box_constraint;
        ResolvedSize {
            width: self.field.width.min(room.max_width).max(room.min_width),
            height: PICKER_FIELD_HEIGHT.min(room.max_height).max(room.min_height),
        }
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.save_bounds(ctx)
    }

    /// None to keep: a scroll moves this without laying it out again, so where it is now is asked for with each event.
    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        None
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl<M: FieldModel> Drawable for RawField<M> {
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
    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("RawPickerField")
    }

    fn update(&self, ctx: &BuildContext) {
        // The field is painted by `paint`; this only publishes where it sits.
        self.save_bounds(ctx);
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    fn paint(&self, ctx: &BuildContext) {
        let size = self.computed_size(ctx);
        let runtime = &self.field.runtime;
        paint::record_local_v2(ctx, |painter| {
            paint::draw_picker_field(
                painter,
                &self.field.text,
                size.width,
                runtime.picker.borrow().is_open(),
                runtime.focused.get(),
                &self.field.tokens,
            );
        });
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.save_bounds(ctx);
    }
}

impl<M: FieldModel> Rebuildable for RawField<M> {}
