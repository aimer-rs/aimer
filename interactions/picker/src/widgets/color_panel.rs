//! [`ColorPanel`]: a color, edited in place.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_canvas::Canvas;
use aimer_container::SizedBox;
use aimer_cupid::draw_cmd::Rect;
use aimer_events::element::{ElementEvent, KeyAction, Modifiers, NamedKey};
use aimer_events::pointer::PointerButton;
use aimer_input::TextEditingController;
use aimer_input::input::TextField;
use aimer_style::{BoxDecoration, LayoutSpacing, TextStyle, ThemeTokens};
use aimer_widget::base::{BuildContext, Color};
use aimer_widget::{
    AnyElement, CreatedAt, Drawable, Element, EventElement, EventResult, FocusNode, InteractionBounds, LayoutElement,
    PointerKey, Rebuildable, State, StateUpdater, StateView, StatefulElement, VisitorElement, Widget,
};

use super::color_panel_paint::paint_panel;
use super::{draw_child, layout_child, theme};
use crate::{ColorChannel, ColorNotation, Hsva, Swatch};

/// A callback given each color the panel is brought to.
pub type ColorChangeCallback = Rc<dyn Fn(Color)>;

/// A panel that edits a color: an area of its saturation and brightness, a bar of the hues, one of how opaque it is, the color as
/// text, in the notations of [`ColorNotation`], and a row of swatches to start from.
///
/// It has no OK and no Cancel: [`on_change`](Self::on_change) is called with every color it is brought to, while it is dragged as
/// well, and what is around it says what closing it means. It can be put anywhere; over other things it goes in a
/// [`Floating`](aimer_modal::Floating), whose [`on_escape`](aimer_modal::Floating::on_escape) takes back what was picked, if that is
/// what Escape is to do.
///
/// The arrows move the part that has the focus by one, and by ten with Shift; Tab goes to the next part, and Return calls
/// [`on_submit`](Self::on_submit).
///
/// # Examples
///
/// ```
/// use aimer_picker::ColorPanel;
/// use aimer_widget::base::Color;
///
/// let panel = ColorPanel::new()
///     .color(Color::Hex(0xFC03B1))
///     .on_change(|color| println!("{color:?}"));
/// # let _ = panel;
/// ```
#[derive(Clone)]
pub struct ColorPanel {
    color: Hsva,
    alpha: bool,
    notation: ColorNotation,
    swatches: Rc<[Swatch]>,
    width: f32,
    text_style: TextStyle,
    tokens: Option<ThemeTokens>,
    on_change: Option<ColorChangeCallback>,
    on_change_hsva: Option<Rc<dyn Fn(Hsva)>>,
    on_submit: Option<Rc<dyn Fn()>>,
    on_close: Option<Rc<dyn Fn()>>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for ColorPanel {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl ColorPanel {
    /// How wide the panel is, in logical pixels, unless it is said.
    pub const DEFAULT_WIDTH: f32 = 248.0;

    /// Creates a panel of opaque black, which has no swatches.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            color: Hsva::from_color(Color::BLACK),
            alpha: true,
            notation: ColorNotation::default(),
            swatches: Rc::from([]),
            width: Self::DEFAULT_WIDTH,
            text_style: TextStyle::default(),
            tokens: None,
            on_change: None,
            on_change_hsva: None,
            on_submit: None,
            on_close: None,
            created_at: CreatedAt::here(),
        }
    }

    /// Sets the color the panel begins with. Another one, given later, is taken over; the same one leaves what was picked.
    #[inline]
    pub fn color(mut self, color: impl Into<Hsva>) -> Self {
        self.color = color.into();
        self
    }

    /// Sets whether the color can be see-through, which it can unless it is said. Without it the bar for it is not shown, and what
    /// is typed is made opaque.
    #[inline]
    pub fn alpha(mut self, alpha: bool) -> Self {
        self.alpha = alpha;
        self
    }

    /// Sets the notation the color is written in to begin with. The button before the text goes on to the next one.
    #[inline]
    pub fn notation(mut self, notation: ColorNotation) -> Self {
        self.notation = notation;
        self
    }

    /// Sets the colors that are offered under the others.
    #[inline]
    pub fn swatches(mut self, swatches: impl IntoIterator<Item = Swatch>) -> Self {
        self.swatches = swatches.into_iter().collect();
        self
    }

    /// Sets how wide the panel is, in logical pixels. It is as tall as what is in it. One too narrow for its parts is ignored.
    #[inline]
    pub fn width(mut self, width: f32) -> Self {
        if width.is_finite() && width >= PanelLayout::NARROWEST {
            self.width = width;
        }
        self
    }

    /// Sets the font of the text and of the button before it. The color is that of the theme.
    #[inline]
    pub fn text_style(mut self, text_style: TextStyle) -> Self {
        self.text_style = text_style;
        self
    }

    /// Sets the colors and the shape of the panel, which are the theme's unless it is said.
    #[inline]
    pub fn tokens(mut self, tokens: ThemeTokens) -> Self {
        self.tokens = Some(tokens.normalized());
        self
    }

    /// Registers what is given each color the panel is brought to, by a drag, a key, a swatch or the text.
    #[inline]
    pub fn on_change(mut self, on_change: impl Fn(Color) + 'static) -> Self {
        self.on_change = Some(Rc::new(on_change));
        self
    }

    /// Registers what Return calls.
    #[inline]
    pub fn on_submit(mut self, on_submit: impl Fn() + 'static) -> Self {
        self.on_submit = Some(Rc::new(on_submit));
        self
    }

    /// As [`on_change`](Self::on_change), with the hue and the saturation that a [`Color`] may not have.
    pub(super) fn on_change_hsva(mut self, on_change: impl Fn(Hsva) + 'static) -> Self {
        self.on_change_hsva = Some(Rc::new(on_change));
        self
    }

    /// Registers what is called when what the panel is hosted in is taken away.
    pub(super) fn on_close(mut self, on_close: impl Fn() + 'static) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }
}

impl Widget for ColorPanel {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, ColorPanelState>(self, ctx, "ColorPanel", None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "ColorPanel"
    }
}

/// A part of the panel that the arrows move.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PanelPart {
    /// The saturation across, and the brightness up.
    Area,
    Hue,
    Alpha,
}

/// Where the parts are, in logical pixels from the top left of the panel.
#[derive(Clone, Copy, Debug)]
pub(super) struct PanelLayout {
    width: f32,
    alpha: bool,
    swatches: usize,
}

impl PanelLayout {
    const NARROWEST: f32 = 180.0;
    const PADDING: f32 = 12.0;
    const GAP: f32 = 10.0;
    const AREA_HEIGHT: f32 = 140.0;
    const BAR_HEIGHT: f32 = 12.0;
    /// The preview is as tall as the two bars beside it.
    const PREVIEW: f32 = 2.0 * Self::BAR_HEIGHT + Self::GAP;
    const FIELD_HEIGHT: f32 = 28.0;
    const NOTATION_WIDTH: f32 = 44.0;
    const SWATCH: f32 = 18.0;
    const SWATCH_GAP: f32 = 6.0;

    fn inner(&self) -> f32 {
        self.width - 2.0 * Self::PADDING
    }

    pub(super) fn area(&self) -> Rect {
        Rect::new(Self::PADDING, Self::PADDING, self.inner(), Self::AREA_HEIGHT)
    }

    pub(super) fn preview(&self) -> Rect {
        Rect::new(
            Self::PADDING,
            Self::PADDING + Self::AREA_HEIGHT + Self::GAP,
            Self::PREVIEW,
            Self::PREVIEW,
        )
    }

    pub(super) fn hue(&self) -> Rect {
        let preview = self.preview();
        let x = preview.x + preview.width + Self::GAP;
        // Without a bar of how opaque the color is, this one is in the middle of the height of the two.
        let y = if self.alpha {
            preview.y
        } else {
            preview.y + (Self::PREVIEW - Self::BAR_HEIGHT) / 2.0
        };
        Rect::new(x, y, self.width - Self::PADDING - x, Self::BAR_HEIGHT)
    }

    pub(super) fn alpha(&self) -> Option<Rect> {
        let hue = self.hue();
        self.alpha
            .then(|| Rect::new(hue.x, hue.y + Self::BAR_HEIGHT + Self::GAP, hue.width, hue.height))
    }

    pub(super) fn notation(&self) -> Rect {
        Rect::new(
            Self::PADDING,
            self.preview().y + Self::PREVIEW + Self::GAP,
            Self::NOTATION_WIDTH,
            Self::FIELD_HEIGHT,
        )
    }

    fn field(&self) -> Rect {
        let notation = self.notation();
        let x = notation.x + notation.width + Self::SWATCH_GAP;
        Rect::new(x, notation.y, self.width - Self::PADDING - x, Self::FIELD_HEIGHT)
    }

    fn swatches_in_row(&self) -> usize {
        (((self.inner() + Self::SWATCH_GAP) / (Self::SWATCH + Self::SWATCH_GAP)) as usize).max(1)
    }

    pub(super) fn swatch(&self, index: usize) -> Rect {
        let (row, column) = (index / self.swatches_in_row(), index % self.swatches_in_row());
        let step = Self::SWATCH + Self::SWATCH_GAP;
        let top = self.notation().y + Self::FIELD_HEIGHT + Self::GAP;
        Rect::new(
            Self::PADDING + column as f32 * step,
            top + row as f32 * step,
            Self::SWATCH,
            Self::SWATCH,
        )
    }

    pub(super) fn height(&self) -> f32 {
        let last = match self.swatches.checked_sub(1) {
            Some(last) => self.swatch(last),
            None => self.notation(),
        };
        last.y + last.height + Self::PADDING
    }

    /// The part a press at `(x, y)` takes hold of. The bars are taken hold of from a little above and below them too.
    fn part_at(&self, x: f32, y: f32) -> Option<PanelPart> {
        let within = |rect: Rect, slack: f32| {
            x >= rect.x - slack
                && x <= rect.x + rect.width + slack
                && y >= rect.y - slack
                && y <= rect.y + rect.height + slack
        };
        if within(self.area(), 0.0) {
            Some(PanelPart::Area)
        } else if within(self.hue(), 4.0) {
            Some(PanelPart::Hue)
        } else if self.alpha().is_some_and(|alpha| within(alpha, 4.0)) {
            Some(PanelPart::Alpha)
        } else {
            None
        }
    }

    fn swatch_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.swatches).find(|&index| contains(self.swatch(index), x, y))
    }
}

fn contains(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

/// What the panel holds from one build to the next.
pub(super) struct PanelRuntime {
    pub(super) color: Cell<Hsva>,
    pub(super) notation: Cell<ColorNotation>,
    /// The part the arrows move.
    pub(super) part: Cell<PanelPart>,
    /// Whether the panel itself has the focus, and not its text.
    focused: Cell<bool>,
    /// Whether the panel was last moved by a key, and not by the pointer.
    keyboard: Cell<bool>,
    drag: Cell<Option<(PointerKey, PanelPart)>>,
    text: TextEditingController,
    focus_node: FocusNode,
    text_focus: FocusNode,
    updater: RefCell<Option<StateUpdater<ColorPanelState>>>,
}

impl PanelRuntime {
    /// The bar to draw the focus ring around: the one the arrows move, while it is the keyboard that is used. The area
    /// never has one; its thumb shows where it is.
    pub(super) fn ringed(&self) -> Option<PanelPart> {
        let part = self.part.get();
        (self.focused.get() && self.keyboard.get() && part != PanelPart::Area).then_some(part)
    }

    /// Gives the arrows to `part`. Tab goes through the parts first, and leaves the panel from the last of them, which is to its text;
    /// Shift+Tab leaves it from the first.
    fn set_part(&self, part: PanelPart) {
        self.part.set(part);
        self.focus_node.set_claims_tab(true);
        self.focus_node.set_holds_tab(part != PanelPart::Area);
    }

    /// Writes the color in the text, in the notation it has.
    fn write_text(&self) {
        self.text
            .set_text(self.notation.get().format(self.color.get().to_color()));
    }

    fn request_rebuild(&self) {
        if let Some(updater) = self.updater.borrow().as_ref() {
            updater.set_state(|_| {});
        }
    }
}

/// Retained state for [`ColorPanel`].
pub struct ColorPanelState {
    model: ColorPanel,
    runtime: Rc<PanelRuntime>,
}

impl State<ColorPanel> for ColorPanelState {
    fn create(widget: ColorPanel) -> Self {
        let runtime = PanelRuntime {
            color: Cell::new(widget.color),
            notation: Cell::new(widget.notation),
            part: Cell::new(PanelPart::Area),
            focused: Cell::new(false),
            keyboard: Cell::new(false),
            drag: Cell::new(None),
            text: TextEditingController::new(),
            focus_node: FocusNode::new(),
            text_focus: FocusNode::new(),
            updater: RefCell::new(None),
        };
        runtime.set_part(PanelPart::Area);
        runtime.write_text();
        Self {
            model: widget,
            runtime: Rc::new(runtime),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        if new.model.color != self.model.color {
            self.runtime.color.set(new.model.color);
            self.runtime.write_text();
        }
        self.model = new.model;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        *this.runtime.updater.borrow_mut() = Some(this.updater());
        RawColorPanel {
            runtime: Rc::clone(&this.runtime),
            model: this.model.clone(),
            tokens: this.model.tokens.unwrap_or_else(|| theme::tokens(ctx)),
        }
    }
}

/// The panel as it is built, before its text field is.
struct RawColorPanel {
    runtime: Rc<PanelRuntime>,
    model: ColorPanel,
    tokens: ThemeTokens,
}

impl Widget for RawColorPanel {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let core = Rc::new(PanelCore {
            layout: PanelLayout {
                width: self.model.width,
                alpha: self.model.alpha,
                swatches: self.model.swatches.len(),
            },
            runtime: self.runtime,
            model: self.model,
            tokens: self.tokens,
        });
        let field = PanelCore::field(&core).to_element(ctx);
        Element::boxed(ColorPanelElement {
            core,
            field,
            bounds: InteractionBounds::new(),
        })
    }

    fn name(&self) -> &'static str {
        "RawColorPanel"
    }
}

/// What the element and the callbacks of its text field share.
pub(super) struct PanelCore {
    pub(super) layout: PanelLayout,
    pub(super) runtime: Rc<PanelRuntime>,
    pub(super) model: ColorPanel,
    pub(super) tokens: ThemeTokens,
}

impl PanelCore {
    pub(super) fn swatches(&self) -> &[Swatch] {
        &self.model.swatches
    }

    pub(super) fn text_style(&self) -> TextStyle {
        self.model.text_style.color(self.tokens.colors.on_surface)
    }

    fn field(this: &Rc<Self>) -> impl Widget + use<> {
        let rect = this.layout.field();
        let (typed, keyed) = (Rc::clone(this), Rc::clone(this));
        let field = TextField::new()
            .controller(this.runtime.text.clone())
            .focus_node(this.runtime.text_focus.clone())
            .text_style(this.text_style())
            .decoration(
                BoxDecoration::new()
                    .background_color(this.tokens.colors.background)
                    .border_radius(this.tokens.shape.small),
            )
            .padding(LayoutSpacing::new().left(8).right(8).top(6))
            .on_changed(move |text: String| typed.typed(&text))
            .on_key(move |key, _: &Modifiers| match key {
                NamedKey::Enter => {
                    keyed.submit();
                    true
                }
                _ => false,
            });
        SizedBox::new().width(rect.width).height(rect.height).child(field)
    }

    /// Takes over what was typed, once it is a color, and leaves the text as it is typed.
    fn typed(&self, text: &str) {
        let Some((color, _)) = ColorNotation::parse(text) else {
            return;
        };
        let color = if self.model.alpha {
            color
        } else {
            color.with_opacity(u8::MAX)
        };
        let next = self.runtime.color.get().with_color(color);
        if self.runtime.color.replace(next) != next {
            self.tell(next);
        }
        self.runtime.request_rebuild();
    }

    /// Brings the panel to `next`, which is said and written in the text.
    fn change(&self, next: Hsva) {
        if self.runtime.color.replace(next) != next {
            self.runtime.write_text();
            self.tell(next);
        }
    }

    fn tell(&self, color: Hsva) {
        if let Some(on_change) = &self.model.on_change_hsva {
            on_change(color);
        }
        if let Some(on_change) = &self.model.on_change {
            on_change(color.to_color());
        }
    }

    fn submit(&self) {
        if let Some(on_submit) = &self.model.on_submit {
            on_submit();
        }
    }

    /// Brings `part` to where `(x, y)` is on it, or to the nearest it has.
    fn drag_to(&self, part: PanelPart, x: f32, y: f32) {
        let color = self.runtime.color.get();
        let across = |rect: Rect| ((x - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0);
        self.change(match part {
            PanelPart::Area => {
                let area = self.layout.area();
                let up = 1.0 - ((y - area.y) / area.height).clamp(0.0, 1.0);
                color
                    .with_channel(ColorChannel::Saturation, across(area) * 100.0)
                    .with_channel(ColorChannel::Value, up * 100.0)
            }
            PanelPart::Hue => color.with_channel(ColorChannel::Hue, across(self.layout.hue()) * 360.0),
            PanelPart::Alpha => {
                let bar = self.layout.alpha().expect("the bar is there to be dragged");
                color.with_channel(ColorChannel::Alpha, across(bar) * 100.0)
            }
        });
    }

    fn press(&self, pointer: PointerKey, x: f32, y: f32) -> EventResult {
        self.runtime.keyboard.set(false);
        if let Some(part) = self.layout.part_at(x, y) {
            self.runtime.set_part(part);
            self.runtime.focus_node.request_focus();
            self.runtime.drag.set(Some((pointer, part)));
            // The part follows this finger from the press, and what is around it does not take a drag of it for a scroll.
            aimer_widget::claim_pointer(pointer);
            self.drag_to(part, x, y);
            return EventResult::consumed().with_pointer_capture(pointer).with_redraw();
        }
        if contains(self.layout.notation(), x, y) {
            self.runtime.notation.set(self.runtime.notation.get().next());
            self.runtime.write_text();
            return EventResult::consumed().with_redraw();
        }
        if let Some(swatch) = self.layout.swatch_at(x, y).map(|index| self.model.swatches[index])
            && !swatch.is_disabled()
        {
            let color = if self.model.alpha {
                swatch.color()
            } else {
                swatch.color().with_channel(ColorChannel::Alpha, 100.0)
            };
            self.change(color);
            return EventResult::consumed().with_redraw();
        }
        // The rest of the panel is not what is behind it. The text is pressed before the panel is.
        EventResult::consumed()
    }

    fn key(&self, key: &NamedKey, modifiers: &Modifiers) -> EventResult {
        let part = self.runtime.part.get();
        let color = self.runtime.color.get();
        let step = if modifiers.shift { 10.0 } else { 1.0 };
        let (across, up) = match key {
            NamedKey::ArrowLeft => (-step, 0.0),
            NamedKey::ArrowRight => (step, 0.0),
            NamedKey::ArrowUp => (0.0, step),
            NamedKey::ArrowDown => (0.0, -step),
            NamedKey::Home => (f32::NEG_INFINITY, 0.0),
            NamedKey::End => (f32::INFINITY, 0.0),
            NamedKey::Enter => {
                self.submit();
                return EventResult::consumed();
            }
            NamedKey::Tab => {
                self.next_part(modifiers.shift);
                return EventResult::consumed().with_redraw();
            }
            _ => return EventResult::ignored(),
        };
        let moved = |channel: ColorChannel, by: f32| color.with_channel(channel, color.channel(channel) + by);
        self.change(match part {
            PanelPart::Area => {
                let next = moved(ColorChannel::Saturation, across);
                next.with_channel(ColorChannel::Value, color.value() + up)
            }
            PanelPart::Hue => moved(ColorChannel::Hue, across + up),
            PanelPart::Alpha => moved(ColorChannel::Alpha, across + up),
        });
        EventResult::consumed().with_redraw()
    }

    /// Gives the arrows to the next part, or the one before; the text is after the last.
    fn next_part(&self, back: bool) {
        let parts: &[PanelPart] = if self.model.alpha {
            &[PanelPart::Area, PanelPart::Hue, PanelPart::Alpha]
        } else {
            &[PanelPart::Area, PanelPart::Hue]
        };
        let at = parts
            .iter()
            .position(|&part| part == self.runtime.part.get())
            .unwrap_or(0);
        let next = if back { at.checked_sub(1) } else { Some(at + 1) };
        match next.and_then(|next| parts.get(next)) {
            Some(&part) => self.runtime.set_part(part),
            None => self.runtime.text_focus.request_focus(),
        }
    }
}

struct ColorPanelElement {
    core: Rc<PanelCore>,
    field: AnyElement,
    bounds: InteractionBounds,
}

impl ColorPanelElement {
    fn field_offset(&self) -> Vec2d {
        let rect = self.core.layout.field();
        Vec2d { x: rect.x, y: rect.y }
    }

    fn save_bounds(&self, ctx: &BuildContext) {
        let size = self.computed_size(ctx);
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, size.width, size.height);
    }

    /// Where `pos` is in the panel, wherever that is.
    fn local(&self, pos: Vec2d) -> Option<(f32, f32)> {
        let bounds = self.bounds.get_bounds()?;
        Some((pos.x - bounds.x, pos.y - bounds.y))
    }
}

impl VisitorElement for ColorPanelElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.field.as_ref());
    }
}

impl Element for ColorPanelElement {
    fn name(&self) -> &'static str {
        "RawColorPanel"
    }
}

impl EventElement for ColorPanelElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn focus_node(&self) -> Option<&FocusNode> {
        Some(&self.core.runtime.focus_node)
    }

    fn autofocus(&self) -> bool {
        true
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        let (core, runtime) = (&self.core, &self.core.runtime);
        match event {
            ElementEvent::PointerDown(pointer)
                if pointer.button == PointerButton::Primary && self.bounds.is_inside(pointer.pos.x, pointer.pos.y) =>
            {
                let key = PointerKey::new(pointer.source, pointer.id);
                self.local(pointer.pos)
                    .map_or_else(EventResult::ignored, |(x, y)| core.press(key, x, y))
            }
            ElementEvent::PointerMove(pointer) => {
                let key = PointerKey::new(pointer.source, pointer.id);
                match (runtime.drag.get(), self.local(pointer.pos)) {
                    (Some((held, part)), Some((x, y))) if held == key => {
                        core.drag_to(part, x, y);
                        EventResult::consumed().with_redraw()
                    }
                    _ => EventResult::ignored(),
                }
            }
            ElementEvent::PointerUp(pointer) => {
                let key = PointerKey::new(pointer.source, pointer.id);
                if runtime.drag.get().is_none_or(|(held, _)| held != key) {
                    return EventResult::ignored();
                }
                runtime.drag.set(None);
                EventResult::consumed().with_pointer_release(key).with_redraw()
            }
            ElementEvent::FocusGained => {
                runtime.focused.set(true);
                EventResult::redraw()
            }
            ElementEvent::FocusLost => {
                runtime.focused.set(false);
                runtime.keyboard.set(false);
                EventResult::redraw()
            }
            ElementEvent::Cancel => {
                runtime.drag.set(None);
                if let Some(on_close) = &core.model.on_close {
                    on_close();
                }
                EventResult::ignored()
            }
            ElementEvent::KeyInput {
                key,
                action: KeyAction::Pressed | KeyAction::Repeat,
                modifiers,
            } if !runtime.text_focus.has_focus() => {
                let result = core.key(key, modifiers);
                if result.is_consumed() {
                    runtime.keyboard.set(true);
                }
                result
            }
            _ => EventResult::ignored(),
        }
    }
}

impl LayoutElement for ColorPanelElement {
    fn size(&self) -> Option<Size> {
        Some(Size::new(self.core.layout.width, self.core.layout.height()))
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize {
            width: self.core.layout.width,
            height: self.core.layout.height(),
        }
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.save_bounds(ctx);
        layout_child(&self.field, ctx, self.field_offset());
        self.computed_size(ctx)
    }

    /// None to keep: a scroll moves this without laying it out again, so where it is now is asked for with each event.
    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        None
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl Drawable for ColorPanelElement {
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
        self.bounds.disagreement("RawColorPanel")
    }

    fn update(&self, ctx: &BuildContext) {
        // The panel is painted by `paint`; this publishes where it is and visits the text.
        self.save_bounds(ctx);
        draw_child(&self.field, ctx, self.field_offset());
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = Canvas::of(ctx);
        paint_panel(&canvas, ctx, &self.core);
        canvas.finish();
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.save_bounds(ctx);
    }

    fn child_context_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        _index: usize,
    ) -> Option<BuildContext<'a>> {
        // What builds the panel asks this for the panel itself too, which is not moved.
        if !std::ptr::eq(child, self.field.as_ref()) {
            return None;
        }
        let offset = self.field_offset();
        let mut child_ctx = ctx.clone();
        let origin = ctx.parent_pos();
        child_ctx.set_parent_pos(Vec2d {
            x: origin.x + offset.x,
            y: origin.y + offset.y,
        });
        Some(child_ctx)
    }

    fn child_geometry_at(&self, ctx: &BuildContext, child: &dyn Element, index: usize) -> Option<(Rect, Option<Rect>)> {
        let child_ctx = self.child_context_at(ctx, child, index)?;
        let field = self.core.layout.field();
        Some((field, child.retained_clip(&child_ctx)))
    }
}

impl Rebuildable for ColorPanelElement {}

#[cfg(test)]
#[path = "color_panel_tests.rs"]
mod tests;
