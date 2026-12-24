//! What a [`TimeWheel`](super::TimeWheel) is made of: a [`Drum`] for each part of a time.

use std::cell::{Cell, RefCell};
use std::f32::consts::FRAC_PI_2;
use std::rc::Rc;
use std::sync::Arc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_canvas::Canvas;
use aimer_cupid::draw_cmd::Rect;
use aimer_events::element::{ElementEvent, KeyAction, Modifiers, NamedKey};
use aimer_events::pointer::{PointerButton, PointerInfo, note_scroll_used};
use aimer_haptics::Haptics;
use aimer_style::{TextStyle, ThemeTokens};
use aimer_utils::AnimInstant;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, CreatedAt, Drawable, Element, EventElement, EventResult, FocusNode, InteractionBounds, LayoutElement,
    PointerKey, Rebuildable, State, StateView, StatefulElement, VisitorElement, Widget,
    request_isolated_animation_frame,
};

use super::drum::{Drum, Trail};
use super::moment_paint::{Pen, fill, number, stroke, well};
use super::moment_panel::is_shortcut;
use super::theme;
use crate::segments::{TimeSegment, Typing};
use crate::{PickerLocale, TimeOfDay};

/// How far a finger goes before it turns the drum, and does not only press on a row.
const SLOP: f32 = 4.0;

/// The wheel as it is set up.
#[derive(Clone)]
pub(super) struct WheelModel {
    pub(super) time: TimeOfDay,
    pub(super) use_24_hours: bool,
    pub(super) seconds: bool,
    pub(super) locale: PickerLocale,
    pub(super) width: f32,
    pub(super) autofocus: bool,
    pub(super) text_style: TextStyle,
    pub(super) tokens: Option<ThemeTokens>,
    pub(super) on_change: Option<Rc<dyn Fn(TimeOfDay)>>,
    pub(super) on_submit: Option<Rc<dyn Fn()>>,
    /// Called when what the wheel is hosted in may have been taken away.
    pub(super) on_close: Option<Rc<dyn Fn()>>,
    /// Where the widget was created, for an inspector.
    created_at: CreatedAt,
}

impl WheelModel {
    #[track_caller]
    pub(super) fn new(width: f32) -> Self {
        Self {
            time: TimeOfDay::midnight(),
            use_24_hours: false,
            seconds: false,
            locale: PickerLocale::new(),
            width,
            autofocus: false,
            text_style: TextStyle::default(),
            tokens: None,
            on_change: None,
            on_submit: None,
            on_close: None,
            created_at: CreatedAt::here(),
        }
    }

    /// The drums that are shown, from the left.
    fn segments(&self) -> impl DoubleEndedIterator<Item = TimeSegment> + use<> {
        let (seconds, period) = (self.seconds, !self.use_24_hours);
        [TimeSegment::Hour, TimeSegment::Minute]
            .into_iter()
            .chain(seconds.then_some(TimeSegment::Second))
            .chain(period.then_some(TimeSegment::Period))
    }

    pub(super) fn to_element(self, ctx: &BuildContext) -> AnyElement {
        Widget::to_element(self, ctx)
    }
}

impl Widget for WheelModel {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, WheelState>(self, ctx, "TimeWheel", None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "TimeWheel"
    }
}

/// Where the drums are. All are the same, and there is as much room beside the first as there is beside the last.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WheelLayout {
    width: f32,
    drums: u8,
}

impl WheelLayout {
    const PADDING: f32 = 8.0;
    /// How tall the row in front is, and the band it is in.
    const ROW: f32 = 34.0;
    /// Half of what is seen of a drum from the front, which is all of it.
    const RADIUS: f32 = 92.0;
    const HEIGHT: f32 = 2.0 * (Self::PADDING + Self::RADIUS);
    const MIDDLE: f32 = Self::HEIGHT / 2.0;
    /// How far around the drum it is from one row to the next.
    const ANGLE: f32 = Self::ROW / Self::RADIUS;
    /// The rows that are seen above the one in front, and below it.
    const BESIDE: i32 = 4;
    /// How much a row is turned to the front where it goes out of sight. Nearer to the rim they would run into each other.
    const RIM: f32 = 0.2;
    const WIDEST_DRUM: f32 = 64.0;

    fn band(&self) -> Rect {
        Rect::new(
            Self::PADDING,
            Self::MIDDLE - Self::ROW / 2.0,
            (self.width - 2.0 * Self::PADDING).max(0.0),
            Self::ROW,
        )
    }

    fn drum_width(&self) -> f32 {
        ((self.width - 2.0 * Self::PADDING) / f32::from(self.drums)).clamp(0.0, Self::WIDEST_DRUM)
    }

    fn first_drum(&self) -> f32 {
        (self.width - self.drum_width() * f32::from(self.drums)) / 2.0
    }

    /// The left of the drum at `index`, and how wide it is.
    fn drum(&self, index: usize) -> (f32, f32) {
        let width = self.drum_width();
        (self.first_drum() + width * index as f32, width)
    }

    /// The drum at `x`, or the nearest to it: there is nothing else to press beside them.
    fn drum_at(&self, x: f32) -> usize {
        let index = (x - self.first_drum()) / self.drum_width().max(1.0);
        (index.max(0.0) as usize).min(usize::from(self.drums) - 1)
    }

    /// How far the middle of the row that is `rows` from the front is from it, and how much it is turned to the front, from 1 to
    /// 0. One that is at the rim is not seen, nor one behind it.
    fn row(rows: f32) -> Option<(f32, f32)> {
        let angle = rows * Self::ANGLE;
        (angle.abs() < FRAC_PI_2 && angle.cos() > Self::RIM).then(|| (Self::RADIUS * angle.sin(), angle.cos()))
    }

    /// How many rows from the front the one is that is seen at `y`.
    fn rows_at(y: f32) -> f32 {
        ((y - Self::MIDDLE) / Self::RADIUS).clamp(-1.0, 1.0).asin() / Self::ANGLE
    }
}

/// A finger on a drum.
#[derive(Clone, Copy)]
struct Drag {
    pointer: PointerKey,
    segment: TimeSegment,
    /// Where the finger was when the drum was at `at`.
    from: f32,
    at: f32,
    /// Whether it went far enough to turn the drum.
    turns: bool,
    /// Whether the drum was on its way when the finger stopped it.
    caught: bool,
    trail: Trail,
}

/// What the wheel holds from one build to the next.
struct WheelRuntime {
    /// The time the drums come to rest on.
    time: Cell<TimeOfDay>,
    /// Those of the hours, the minutes, the seconds and the half of the day, whether they are shown or not. That of the hours goes
    /// through the whole day in both clocks.
    drums: RefCell<[Drum; 4]>,
    /// The drum the keys go to.
    part: Cell<TimeSegment>,
    hovered: Cell<Option<TimeSegment>>,
    focused: Cell<bool>,
    /// Whether the wheel was last used by a key, and not by the pointer.
    keyboard: Cell<bool>,
    typing: Cell<Option<Typing>>,
    drag: Cell<Option<Drag>>,
    /// Whether the drums are on their way to a time from outside, which nobody's finger feels.
    is_told: Cell<bool>,
    focus_node: FocusNode,
}

fn index(segment: TimeSegment) -> usize {
    match segment {
        TimeSegment::Hour => 0,
        TimeSegment::Minute => 1,
        TimeSegment::Second => 2,
        TimeSegment::Period => 3,
    }
}

/// The row of `time` on the drum of `segment`.
fn row_of(time: TimeOfDay, segment: TimeSegment) -> u8 {
    match segment {
        TimeSegment::Hour => time.hour(),
        TimeSegment::Minute => time.minute(),
        TimeSegment::Second => time.second(),
        TimeSegment::Period => u8::from(time.hour() >= 12),
    }
}

impl WheelRuntime {
    fn new(time: TimeOfDay) -> Self {
        let drum = |segment, count| Drum::new(count, segment != TimeSegment::Period, row_of(time, segment));
        Self {
            time: Cell::new(time),
            drums: RefCell::new([
                drum(TimeSegment::Hour, 24),
                drum(TimeSegment::Minute, 60),
                drum(TimeSegment::Second, 60),
                drum(TimeSegment::Period, 2),
            ]),
            part: Cell::new(TimeSegment::Hour),
            hovered: Cell::new(None),
            focused: Cell::new(false),
            keyboard: Cell::new(false),
            typing: Cell::new(None),
            drag: Cell::new(None),
            is_told: Cell::new(false),
            focus_node: FocusNode::new(),
        }
    }

    /// Turns the drums to `time`. The hours of a 12-hour clock do not turn from 1 to 1.
    fn turn_to(&self, time: TimeOfDay, use_24_hours: bool) {
        self.time.set(time);
        let mut drums = self.drums.borrow_mut();
        let before = drums[index(TimeSegment::Hour)].row();
        if !use_24_hours && (before >= 12) != (time.hour() >= 12) {
            drums[index(TimeSegment::Hour)].shift(if before >= 12 { -12.0 } else { 12.0 });
        }
        for segment in [
            TimeSegment::Hour,
            TimeSegment::Minute,
            TimeSegment::Second,
            TimeSegment::Period,
        ] {
            drums[index(segment)].go_to(row_of(time, segment));
        }
    }

    /// Turns the drums that are on their way as far as they get by `now`, and says whether any has not arrived.
    fn tick(&self, now: AnimInstant, is_instant: bool) -> bool {
        let mut is_moving = false;
        for drum in self.drums.borrow_mut().iter_mut().filter(|drum| drum.is_moving()) {
            drum.tick(now, is_instant);
            is_moving |= drum.is_moving();
        }
        is_moving
    }
}

/// Retained state for [`WheelModel`].
struct WheelState {
    model: WheelModel,
    runtime: Rc<WheelRuntime>,
}

impl State<WheelModel> for WheelState {
    fn create(widget: WheelModel) -> Self {
        let runtime = Rc::new(WheelRuntime::new(widget.time));
        Self { model: widget, runtime }
    }

    fn adopt_config_from(&mut self, new: Self) {
        let time = new.model.time;
        // An application that keeps what it is told gives it back, which is no reason to stop a drum.
        if self.model.time != time && self.runtime.time.get() != time {
            self.runtime.typing.set(None);
            self.runtime.drag.set(None);
            self.runtime.is_told.set(true);
            self.runtime.turn_to(time, new.model.use_24_hours);
        }
        self.model = new.model;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        RawTimeWheel {
            runtime: Rc::clone(&this.runtime),
            tokens: this.model.tokens.unwrap_or_else(|| theme::tokens(ctx)),
            model: this.model.clone(),
        }
    }
}

struct RawTimeWheel {
    runtime: Rc<WheelRuntime>,
    model: WheelModel,
    tokens: ThemeTokens,
}

impl RawTimeWheel {
    fn into_core(self) -> WheelCore {
        let Self { runtime, model, tokens } = self;
        let layout = WheelLayout {
            width: model.width,
            drums: model.segments().count() as u8,
        };
        let periods = [0, 12].map(|hour| model.locale.period_name(hour).into());
        let core = WheelCore {
            layout: Cell::new(layout),
            device_scale: Cell::new(1.0),
            periods,
            runtime,
            model,
            tokens,
        };
        // The drum that had the keys may be gone.
        let part = core.runtime.part.get();
        core.set_part(if core.model.segments().any(|other| other == part) {
            part
        } else {
            TimeSegment::Hour
        });
        core
    }
}

impl Widget for RawTimeWheel {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        Element::boxed(TimeWheelElement {
            core: self.into_core(),
            bounds: InteractionBounds::new(),
            painted: Cell::new(None),
        })
    }

    fn name(&self) -> &'static str {
        "RawTimeWheel"
    }
}

struct WheelCore {
    /// As it was last laid out.
    layout: Cell<WheelLayout>,
    /// How many pixels of the screen there are to a logical one, which is what a trackpad counts.
    device_scale: Cell<f32>,
    /// The names of the halves of the day.
    periods: [Arc<str>; 2],
    runtime: Rc<WheelRuntime>,
    model: WheelModel,
    tokens: ThemeTokens,
}

impl WheelCore {
    /// Changes the drum of `segment`, and says the time there is with it, if it is another one.
    fn turn(&self, segment: TimeSegment, change: impl FnOnce(&mut Drum)) {
        let runtime = &self.runtime;
        let before = runtime.time.get();
        runtime.is_told.set(false);
        let next = {
            let mut drums = runtime.drums.borrow_mut();
            let [hours, minutes, seconds, period] = &mut *drums;
            match segment {
                TimeSegment::Hour => {
                    change(hours);
                    // Past noon it is the other half of the day. One that is held says so when it is let go.
                    if !period.is_held() {
                        period.go_to(u8::from(hours.row() >= 12));
                    }
                }
                TimeSegment::Minute => change(minutes),
                TimeSegment::Second => change(seconds),
                TimeSegment::Period => {
                    change(period);
                    // The same hour is shown in both halves, so nothing is seen of this.
                    match (hours.row() >= 12, period.row() == 1) {
                        (true, false) => hours.shift(-12.0),
                        (false, true) => hours.shift(12.0),
                        _ => {}
                    }
                }
            }
            let (hour, minute, second) = (hours.row(), minutes.row(), seconds.row());
            if (hour, minute, second) == (before.hour(), before.minute(), before.second()) {
                return;
            }
            // What is not shown is not kept behind a time that was picked without it.
            let (second, nanosecond) = if self.model.seconds {
                (second, before.nanosecond())
            } else {
                (0, 0)
            };
            TimeOfDay::try_new(hour, minute, second, nanosecond).expect("the rows of the drums are those of a time")
        };
        if !self.model.seconds {
            // Its drum is not seen to turn either.
            runtime.drums.borrow_mut()[index(TimeSegment::Second)] = Drum::new(60, true, 0);
        }
        runtime.time.set(next);
        self.tell(next);
    }

    /// Whether a row came to the front of a drum that is seen, since this was asked last, for one who turns it to feel.
    fn is_felt(&self) -> bool {
        let mut drums = self.runtime.drums.borrow_mut();
        // Every drum is asked, so that none is behind the next time.
        let passed = self
            .model
            .segments()
            .filter(|&segment| drums[index(segment)].passed())
            .count()
            > 0;
        passed && !self.runtime.is_told.get()
    }

    fn tell(&self, time: TimeOfDay) {
        if let Some(on_change) = &self.model.on_change {
            on_change(time);
        }
    }

    fn part_at(&self, index: usize) -> TimeSegment {
        self.model
            .segments()
            .nth(index)
            .expect("a drum of the layout is one of the wheel")
    }

    /// Gives the keys to `part`. Tab goes through the drums and leaves the wheel from the last; Shift+Tab leaves it from the first.
    fn set_part(&self, part: TimeSegment) {
        let runtime = &self.runtime;
        if runtime.part.replace(part) != part {
            runtime.typing.set(None);
        }
        let is_first = part == TimeSegment::Hour;
        let is_last = self.model.segments().next_back() == Some(part);
        runtime.focus_node.set_claims_tab(!is_last);
        runtime.focus_node.set_holds_tab(!is_last && !is_first);
    }

    /// Gives the keys to the drum beside, and says whether there is one.
    fn move_part(&self, back: bool) -> bool {
        let part = self.runtime.part.get();
        let next = if back {
            self.model.segments().rev().skip_while(|&other| other != part).nth(1)
        } else {
            self.model.segments().skip_while(|&other| other != part).nth(1)
        };
        next.inspect(|&next| self.set_part(next)).is_some()
    }

    fn press(&self, pointer: &PointerInfo, at: Vec2d) -> EventResult {
        let runtime = &self.runtime;
        if runtime.drag.get().is_some() {
            // Another finger has a drum.
            return EventResult::consumed();
        }
        runtime.keyboard.set(false);
        runtime.focus_node.request_focus();
        let segment = self.part_at(self.layout.get().drum_at(at.x));
        self.set_part(segment);
        runtime.typing.set(None);
        let drum = runtime.drums.borrow()[index(segment)];
        self.turn(segment, Drum::hold);
        let key = PointerKey::new(pointer.source, pointer.id);
        runtime.drag.set(Some(Drag {
            pointer: key,
            segment,
            from: at.y,
            at: drum.at(),
            turns: false,
            caught: drum.is_moving(),
            trail: Trail::new(),
        }));
        // What is around the wheel does not take a turn of it for a scroll.
        aimer_widget::claim_pointer(key);
        EventResult::consumed().with_pointer_capture(key).with_redraw()
    }

    fn drag_to(&self, mut drag: Drag, y: f32, now: AnimInstant) -> EventResult {
        if !drag.turns {
            if (y - drag.from).abs() < SLOP {
                return EventResult::consumed();
            }
            // From here on, so that the drum does not jump.
            drag.turns = true;
            drag.from = y;
        }
        let at = drag.at - (y - drag.from) / WheelLayout::ROW;
        drag.trail.add(now, at);
        self.runtime.drag.set(Some(drag));
        self.turn(drag.segment, |drum| drum.drag_to(at));
        EventResult::consumed().with_redraw()
    }

    fn release(&self, drag: Drag, y: f32, now: AnimInstant) -> EventResult {
        self.runtime.drag.set(None);
        self.turn(drag.segment, |drum| {
            drum.release(if drag.turns { drag.trail.speed(now) } else { 0.0 });
            // A press on a drum that turns stops it, and does no more.
            if !drag.turns && !drag.caught {
                drum.step(WheelLayout::rows_at(y).round() as i32);
            }
        });
        EventResult::consumed().with_pointer_release(drag.pointer).with_redraw()
    }

    /// Lets go of a drum whose finger is taken away.
    fn cancel(&self) {
        if let Some(drag) = self.runtime.drag.take() {
            self.turn(drag.segment, |drum| drum.release(0.0));
        }
    }

    /// Turns the drum the pointer is over, if the wheel has the focus: a page that is scrolled under the pointer is not stopped by
    /// one it only comes past.
    fn scroll(&self, delta: f32) -> EventResult {
        let runtime = &self.runtime;
        let Some(segment) = runtime.hovered.get() else {
            return EventResult::ignored();
        };
        if !runtime.focused.get() || !delta.is_finite() {
            return EventResult::ignored();
        }
        // Whatever scrolls around the wheel stays where it is.
        note_scroll_used();
        if delta == 0.0 || runtime.drag.get().is_some() {
            return EventResult::consumed();
        }
        self.set_part(segment);
        runtime.typing.set(None);
        // The rows go where the fingers go. The notches of a wheel come as the pixels they go too, a few in each frame.
        self.turn(segment, |drum| {
            drum.scroll(-delta / self.device_scale.get() / WheelLayout::ROW)
        });
        EventResult::consumed().with_redraw()
    }

    fn key(&self, key: &NamedKey, modifiers: &Modifiers) -> EventResult {
        let runtime = &self.runtime;
        let part = runtime.part.get();
        if matches!(key, NamedKey::Tab) {
            return if self.move_part(modifiers.shift) {
                EventResult::consumed().with_redraw()
            } else {
                EventResult::ignored()
            };
        }
        let is_turn = matches!(
            key,
            NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Home | NamedKey::End
        );
        if is_turn && runtime.drag.get().is_some() {
            return EventResult::consumed();
        }
        if is_turn {
            runtime.typing.set(None);
        }
        match key {
            // To the row that is seen there.
            NamedKey::ArrowUp => self.turn(part, |drum| drum.step(-1)),
            NamedKey::ArrowDown => self.turn(part, |drum| drum.step(1)),
            NamedKey::Home | NamedKey::End => self.pick(part.end(runtime.time.get(), matches!(key, NamedKey::End))),
            NamedKey::ArrowLeft | NamedKey::ArrowRight => {
                self.move_part(matches!(key, NamedKey::ArrowLeft));
            }
            NamedKey::Enter => {
                if let Some(on_submit) = &self.model.on_submit {
                    on_submit();
                }
            }
            _ => return EventResult::ignored(),
        }
        EventResult::consumed().with_redraw()
    }

    /// Turns the wheel to `time`, and says so.
    fn pick(&self, time: TimeOfDay) {
        let time = if self.model.seconds {
            time
        } else {
            TimeOfDay::try_new(time.hour(), time.minute(), 0, 0).unwrap_or(time)
        };
        if self.runtime.time.get() != time {
            self.runtime.is_told.set(false);
            self.runtime.turn_to(time, self.model.use_24_hours);
            self.tell(time);
        }
    }

    /// Types `ch` on the drum that has the keys.
    fn character(&self, ch: char) -> bool {
        let runtime = &self.runtime;
        if runtime.drag.get().is_some() {
            return false;
        }
        let part = runtime.part.get();
        if ch == ':' {
            // After a full number the keys are already with the next drum: `17:45` and `1745` are the same time.
            if runtime.typing.get().is_some() {
                self.move_part(false);
            }
            return true;
        }
        if part == TimeSegment::Period {
            let Some(after_noon) = self.model.locale.period_that_begins(ch) else {
                return false;
            };
            self.pick(crate::segments::in_period(runtime.time.get(), after_noon));
            return true;
        }
        let Some(typed) = ch.to_digit(10).and_then(|digit| {
            part.typed(
                runtime.typing.get(),
                digit as u8,
                runtime.time.get(),
                self.model.use_24_hours,
            )
        }) else {
            return false;
        };
        if let Some(time) = typed.time {
            self.pick(time);
        }
        runtime.typing.set(Some(typed.typing));
        if typed.is_full {
            self.move_part(false);
            runtime.typing.set(None);
        }
        true
    }

    fn typed(&self, chars: impl Iterator<Item = char>) -> EventResult {
        // Every one of them is given over, whether or not the one before was taken.
        if chars.filter(|&ch| self.character(ch)).count() == 0 {
            return EventResult::ignored();
        }
        self.runtime.keyboard.set(true);
        EventResult::consumed().with_redraw()
    }

    /// The drum to draw the focus ring on: the one that has the keys, while it is the keyboard that is used.
    fn ringed(&self) -> Option<TimeSegment> {
        let runtime = &self.runtime;
        (runtime.focused.get() && runtime.keyboard.get()).then(|| runtime.part.get())
    }

    fn paint(&self, canvas: &Canvas, ctx: &BuildContext) {
        let (layout, tokens) = (self.layout.get(), &self.tokens);
        let colors = &tokens.colors;
        let whole = Rect::new(0.0, 0.0, layout.width, WheelLayout::HEIGHT);
        fill(canvas, whole, colors.surface, tokens.shape.medium);
        stroke(canvas, whole, colors.outline, 1.0, tokens.shape.medium);
        fill(canvas, layout.band(), well(colors), tokens.shape.small);
        let pen = Pen::new(canvas, ctx, self.model.text_style.color(colors.on_surface));
        let ringed = self.ringed();
        let drums = self.runtime.drums.borrow();
        for (place, segment) in self.model.segments().enumerate() {
            let drum = &drums[index(segment)];
            let (left, width) = layout.drum(place);
            if ringed == Some(segment) {
                let band = layout.band();
                stroke(
                    canvas,
                    Rect::new(left, band.y, width, band.height),
                    colors.primary,
                    1.5,
                    tokens.shape.small,
                );
            }
            let front = drum.at().round();
            for beside in -WheelLayout::BESIDE..=WheelLayout::BESIDE {
                let row = front + beside as f32;
                let away = row - drum.at();
                let (Some(value), Some((down, facing))) = (drum.wrapped(row), WheelLayout::row(away)) else {
                    continue;
                };
                let text = match segment {
                    TimeSegment::Period => Arc::clone(&self.periods[usize::from(value)]),
                    TimeSegment::Hour if !self.model.use_24_hours => number(crate::locale::hour_of_12(value), false),
                    TimeSegment::Hour | TimeSegment::Minute | TimeSegment::Second => number(value, true),
                };
                // Those in front are larger, by whole halves of a pixel: each size of a digit is drawn once and kept.
                let size = (pen.size() * 1.4 * (0.7 + 0.3 * facing) * 2.0).round() / 2.0;
                let dimmed = 1.0 - 0.4 * away.abs().min(1.0);
                let seen = (facing - WheelLayout::RIM) / (1.0 - WheelLayout::RIM);
                let rect = Rect::new(
                    left,
                    WheelLayout::MIDDLE + down - WheelLayout::ROW / 2.0,
                    width,
                    WheelLayout::ROW,
                );
                pen.centered(
                    text,
                    rect,
                    size / pen.size(),
                    colors.on_surface.with_alpha(seen * dimmed),
                );
            }
        }
    }
}

/// What is seen of a wheel, apart from what it is built with.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Painted {
    drums: [f32; 4],
    ringed: Option<TimeSegment>,
    layout: WheelLayout,
    device_scale: f32,
}

struct TimeWheelElement {
    core: WheelCore,
    bounds: InteractionBounds,
    /// What was painted last.
    painted: Cell<Option<Painted>>,
}

impl TimeWheelElement {
    /// The wheel in the room there is for it, which may be narrower than it was asked to be.
    fn fitted(&self, ctx: &BuildContext) -> WheelLayout {
        let room = ctx.box_constraint;
        WheelLayout {
            width: self.core.model.width.min(room.max_width).max(room.min_width),
            ..self.core.layout.get()
        }
    }

    /// Takes over how large the wheel is and where, for the events that come.
    fn place(&self, ctx: &BuildContext) {
        let layout = self.fitted(ctx);
        self.core.layout.set(layout);
        if ctx.device_scale.is_finite() && ctx.device_scale > 0.0 {
            self.core.device_scale.set(ctx.device_scale);
        }
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, layout.width, WheelLayout::HEIGHT);
    }

    /// Where `pos` is in the wheel, wherever that is.
    fn local(&self, pos: Vec2d) -> Option<Vec2d> {
        let bounds = self.bounds.get_bounds()?;
        Some(Vec2d {
            x: pos.x - bounds.x,
            y: pos.y - bounds.y,
        })
    }

    fn seen(&self) -> Painted {
        Painted {
            drums: self.core.runtime.drums.borrow().map(|drum| drum.at()),
            ringed: self.core.ringed(),
            layout: self.core.layout.get(),
            device_scale: self.core.device_scale.get(),
        }
    }

    fn event(&self, event: &ElementEvent, now: AnimInstant) -> EventResult {
        let (core, runtime) = (&self.core, &self.core.runtime);
        let dragged = |pointer: &PointerInfo| {
            runtime
                .drag
                .get()
                .filter(|drag| drag.pointer == PointerKey::new(pointer.source, pointer.id))
        };
        match event {
            ElementEvent::PointerDown(pointer)
                if pointer.button == PointerButton::Primary && self.bounds.is_inside(pointer.pos.x, pointer.pos.y) =>
            {
                self.local(pointer.pos)
                    .map_or_else(EventResult::ignored, |at| core.press(pointer, at))
            }
            ElementEvent::PointerMove(pointer) => {
                let at = self.local(pointer.pos);
                if let (Some(drag), Some(at)) = (dragged(pointer), at) {
                    return core.drag_to(drag, at.y, now);
                }
                let inside = at.filter(|_| self.bounds.is_inside(pointer.pos.x, pointer.pos.y));
                runtime
                    .hovered
                    .set(inside.map(|at| core.part_at(core.layout.get().drum_at(at.x))));
                EventResult::ignored()
            }
            ElementEvent::PointerExited(..) => {
                runtime.hovered.set(None);
                EventResult::ignored()
            }
            ElementEvent::PointerUp(pointer) => match (dragged(pointer), self.local(pointer.pos)) {
                (Some(drag), Some(at)) => core.release(drag, at.y, now),
                _ => EventResult::ignored(),
            },
            ElementEvent::Scroll { delta, .. } => core.scroll(delta.y),
            ElementEvent::FocusGained => {
                runtime.focused.set(true);
                EventResult::redraw()
            }
            ElementEvent::FocusLost => {
                runtime.focused.set(false);
                runtime.typing.set(None);
                EventResult::redraw()
            }
            ElementEvent::Cancel => {
                core.cancel();
                if let Some(on_close) = &core.model.on_close {
                    on_close();
                }
                EventResult::redraw()
            }
            ElementEvent::KeyInput {
                key,
                action: KeyAction::Pressed | KeyAction::Repeat,
                modifiers,
            } => {
                let result = core.key(key, modifiers);
                if result.is_consumed() {
                    runtime.keyboard.set(true);
                }
                result
            }
            ElementEvent::CharInput {
                ch,
                action: KeyAction::Pressed | KeyAction::Repeat,
                modifiers,
            } if !is_shortcut(modifiers) => core.typed(std::iter::once(*ch)),
            ElementEvent::TextInput {
                text,
                action: KeyAction::Pressed | KeyAction::Repeat,
                modifiers,
            } if !is_shortcut(modifiers) => core.typed(text.chars()),
            _ => EventResult::ignored(),
        }
    }
}

impl VisitorElement for TimeWheelElement {}

impl Element for TimeWheelElement {
    fn name(&self) -> &'static str {
        "RawTimeWheel"
    }
}

impl EventElement for TimeWheelElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn focus_node(&self) -> Option<&FocusNode> {
        Some(&self.core.runtime.focus_node)
    }

    fn autofocus(&self) -> bool {
        self.core.model.autofocus
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        self.event(event, AnimInstant::now())
    }
}

impl LayoutElement for TimeWheelElement {
    fn size(&self) -> Option<Size> {
        Some(Size::new(self.core.model.width, WheelLayout::HEIGHT))
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize {
            width: self.fitted(ctx).width,
            height: WheelLayout::HEIGHT,
        }
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.place(ctx);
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

impl Drawable for TimeWheelElement {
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
        self.bounds.disagreement("RawTimeWheel")
    }

    fn update(&self, ctx: &BuildContext) {
        self.place(ctx);
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.place(ctx);
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.place(ctx);
        if self
            .core
            .runtime
            .tick(AnimInstant::now(), self.core.tokens.motion.reduced_motion)
        {
            // A drum that turns changes the picture of the wheel only. Its time was said when it was let go.
            request_isolated_animation_frame(ctx);
        }
        // Once in a frame at most, however many rows went by.
        if self.core.is_felt() {
            Haptics::selection();
        }
        true
    }

    fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
        self.painted.get() != Some(self.seen())
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = Canvas::of(ctx);
        self.core.paint(&canvas, ctx);
        canvas.finish();
        self.painted.set(Some(self.seen()));
    }
}

impl Rebuildable for TimeWheelElement {}

#[cfg(test)]
#[path = "time_wheel_tests.rs"]
mod tests;
