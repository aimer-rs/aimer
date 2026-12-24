//! How a [`MomentPanel`](super::moment_panel::MomentPanel) is drawn. Everything is in logical pixels from its top left.

use std::sync::Arc;

use aimer_canvas::Canvas;
use aimer_cupid::draw_cmd::Rect;
use aimer_style::{ColorTokens, TextStyle};
use aimer_widget::base::{BuildContext, Color};

use super::moment_layout::{MomentLayout, Page, Spot};
use super::moment_panel::{MomentCore, Part};
use crate::Weekday;
use crate::segments::TimeSegment;

aimer_tls::thread_local! {
    /// The numbers a panel shows, with one digit where that is enough and with two. A calendar is drawn again with every day the
    /// pointer comes to, and makes no text for it.
    static NUMBERS: [[Arc<str>; 60]; 2] =
        [std::array::from_fn(|number| number.to_string().into()), std::array::from_fn(|number| format!("{number:02}").into())];
}

/// What text is drawn with, and measured.
pub(super) struct Pen<'a, 'b> {
    canvas: &'a Canvas,
    ctx: &'a BuildContext<'b>,
    style: TextStyle,
    size: f32,
}

impl<'a, 'b> Pen<'a, 'b> {
    pub(super) fn new(canvas: &'a Canvas, ctx: &'a BuildContext<'b>, style: TextStyle) -> Self {
        let size = if style.font_size == 0 {
            14.0
        } else {
            style.font_size as f32
        };
        Self {
            canvas,
            ctx,
            style,
            size,
        }
    }

    /// The size of the text that is not scaled.
    pub(super) fn size(&self) -> f32 {
        self.size
    }

    /// Draws `text` in the middle of the height of `rect`, and `across` of the room beside it from its left.
    fn text(&self, text: Arc<str>, rect: Rect, across: f32, scale: f32, color: Color) {
        let (style, size) = (&self.style, self.size * scale);
        let weight = style.font_weight.numeric();
        let left = if across == 0.0 {
            rect.x
        } else {
            let measured = self.ctx.canvas.measure_text_metrics_styled(
                &text,
                size,
                0.0,
                style.font_family,
                style.font_style,
                weight,
            );
            rect.x + (rect.width - measured.width).max(0.0) * across
        };
        let (red, green, blue, alpha) = color.to_rgba();
        self.canvas.draw_text_styled(
            text,
            // The middle of a capital or a digit is that of the box: both stand on the line, and are about 0.7 of the size tall.
            aimer_cupid::utilities::Vec2d::new(left, rect.y + (rect.height + size * 0.7) / 2.0),
            size,
            aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha),
            None,
            None,
            aimer_cupid::text_pipeline::TextOverflowMode::Clip,
            aimer_cupid::text_pipeline::text_layout::TextHorizontalAlign::Left,
            style.font_family,
            style.font_style,
            weight,
            None,
            true,
        );
    }

    pub(super) fn centered(&self, text: Arc<str>, rect: Rect, scale: f32, color: Color) {
        self.text(text, rect, 0.5, scale, color);
    }
}

pub(super) fn number(value: u8, two_digits: bool) -> Arc<str> {
    NUMBERS.with(|numbers| Arc::clone(&numbers[usize::from(two_digits)][usize::from(value)]))
}

pub(super) fn paint_panel(canvas: &Canvas, ctx: &BuildContext, core: &MomentCore, layout: &MomentLayout) {
    let tokens = &core.tokens;
    let whole = Rect::new(0.0, 0.0, layout.width, layout.total_height());
    fill(canvas, whole, tokens.colors.surface, tokens.shape.medium);
    if layout.height.is_none() {
        stroke(canvas, whole, tokens.colors.outline, 1.0, tokens.shape.medium);
    }
    let pen = Pen::new(canvas, ctx, core.text_style());
    if layout.has_calendar {
        paint_header(&pen, core, layout);
        match core.runtime.page.get() {
            Page::Days => paint_days(&pen, core, layout),
            Page::Months | Page::Years => paint_choices(&pen, core, layout),
        }
    }
    if layout.has_time {
        paint_time(&pen, core, layout);
    }
    paint_presets(&pen, core, layout);
}

fn paint_header(pen: &Pen, core: &MomentCore, layout: &MomentLayout) {
    let (runtime, colors) = (&core.runtime, &core.tokens.colors);
    let small = core.tokens.shape.small;
    let calendar = runtime.calendar.borrow();
    let month = calendar.visible_month();
    let title = match runtime.page.get() {
        Page::Days => format!("{} {}", core.model.locale.month_name(month.month()), month.year()),
        Page::Months => month.year().to_string(),
        Page::Years => {
            let first = MomentCore::first_year(month);
            format!("{} – {}", first.max(1), (first + 11).min(9999))
        }
    };
    let rect = layout.title();
    if runtime.hovered.get() == Some(Spot::Title) {
        fill(pen.canvas, rect, colors.on_surface.with_alpha(0.06), small);
    }
    if runtime.ringed() == Some(Part::Title) {
        stroke(pen.canvas, rect, colors.primary, 1.5, small);
    }
    let inside = Rect::new(rect.x + 6.0, rect.y, (rect.width - 6.0).max(0.0), rect.height);
    pen.text(title.into(), inside, 0.0, 1.0, colors.on_surface);
    for (spot, forward, sign) in [(Spot::Back, false, "‹"), (Spot::Next, true, "›")] {
        let rect = layout.arrow(forward);
        let is_open = core.turned(&calendar, forward).is_some();
        if is_open && runtime.hovered.get() == Some(spot) {
            fill(pen.canvas, rect, colors.on_surface.with_alpha(0.08), small);
        }
        // These are as low as small letters, so the box they are in the middle of is a little higher.
        let raised = Rect::new(rect.x, rect.y - 1.0, rect.width, rect.height);
        pen.centered(
            sign.into(),
            raised,
            1.4,
            colors.on_surface.with_alpha(if is_open { 0.8 } else { 0.25 }),
        );
    }
}

fn paint_days(pen: &Pen, core: &MomentCore, layout: &MomentLayout) {
    let (runtime, colors) = (&core.runtime, &core.tokens.colors);
    let small = core.tokens.shape.small;
    let calendar = runtime.calendar.borrow();
    let first = core.model.locale.first_day_of_week();
    for column in 0..7 {
        let weekday = Weekday::from_index((first.index() + column) % 7);
        let name = core.model.locale.weekday_name(weekday).into();
        pen.centered(
            name,
            layout.weekday(usize::from(column)),
            0.8,
            colors.on_surface.with_alpha(0.55),
        );
    }
    let selection = calendar.selection();
    let previewed = core.previewed(&calendar);
    let ringed = runtime.ringed() == Some(Part::Grid);
    for index in 0..42 {
        let Some(cell) = calendar.cell_at(index, first) else {
            continue;
        };
        let (date, rect) = (cell.date(), inset(layout.day(index), 1.0));
        let (is_end, is_between) = (selection.is_range_endpoint(date), selection.is_range_interior(date));
        if is_end {
            fill(pen.canvas, rect, colors.primary, small);
        } else if is_between {
            fill(pen.canvas, rect, colors.primary.with_alpha(0.5), small);
        } else if previewed.is_some_and(|(start, end)| date >= start && date <= end) {
            fill(pen.canvas, rect, colors.primary.with_alpha(0.2), small);
        } else if runtime.hovered.get() == Some(Spot::Day(index)) && !cell.is_disabled() {
            fill(pen.canvas, rect, colors.on_surface.with_alpha(0.08), small);
        }
        if ringed && date == calendar.focused_date() {
            stroke(pen.canvas, inset(rect, -1.0), colors.primary, 1.5, small + 1.0);
        }
        let is_today = core.model.today == Some(date);
        let color = if is_end || is_between {
            colors.on_primary
        } else if cell.is_disabled() {
            colors.on_surface.with_alpha(0.25)
        } else if is_today {
            colors.primary
        } else if cell.in_visible_month() {
            colors.on_surface
        } else {
            colors.on_surface.with_alpha(0.45)
        };
        pen.centered(number(date.day(), false), rect, 0.93, color);
        if is_today {
            let dot = Rect::new(rect.x + rect.width / 2.0 - 1.5, rect.y + rect.height - 5.0, 3.0, 3.0);
            fill(pen.canvas, dot, color, 1.5);
        }
    }
}

fn paint_choices(pen: &Pen, core: &MomentCore, layout: &MomentLayout) {
    let (runtime, colors) = (&core.runtime, &core.tokens.colors);
    let small = core.tokens.shape.small;
    let calendar = runtime.calendar.borrow();
    let shown = calendar.visible_month();
    let is_years = runtime.page.get() == Page::Years;
    for index in 0..12 {
        let Some(month) = core.chosen(shown, index) else {
            continue;
        };
        let rect = inset(layout.choice(index), 3.0);
        let is_open = core.is_choice_open(&calendar, month);
        if month == shown {
            fill(pen.canvas, rect, colors.primary, small);
        } else if is_open && runtime.hovered.get() == Some(Spot::Choice(index)) {
            fill(pen.canvas, rect, colors.on_surface.with_alpha(0.08), small);
        }
        if month == shown && runtime.ringed() == Some(Part::Grid) {
            stroke(pen.canvas, inset(rect, -2.0), colors.primary, 1.5, small + 2.0);
        }
        let color = if month == shown {
            colors.on_primary
        } else {
            colors.on_surface.with_alpha(if is_open { 1.0 } else { 0.25 })
        };
        let name: Arc<str> = if is_years {
            month.year().to_string().into()
        } else {
            core.model.locale.month_name(month.month()).into()
        };
        pen.centered(name, rect, 0.93, color);
    }
}

fn paint_time(pen: &Pen, core: &MomentCore, layout: &MomentLayout) {
    let (runtime, colors) = (&core.runtime, &core.tokens.colors);
    let small = core.tokens.shape.small;
    let time = runtime.time.get();
    for segment in layout.segments() {
        let rect = layout.segment(segment);
        // The one the stepper steps is marked, also when it is the pointer that is used.
        let is_active = runtime.part.get() == Part::Segment(segment) && runtime.focused.get();
        let is_hovered = runtime.hovered.get() == Some(Spot::Segment(segment));
        fill(
            pen.canvas,
            rect,
            if is_active {
                colors.primary.with_alpha(0.18)
            } else {
                well(colors)
            },
            small,
        );
        if is_active {
            stroke(pen.canvas, rect, colors.primary, 1.5, small);
        } else if is_hovered {
            fill(pen.canvas, rect, colors.on_surface.with_alpha(0.06), small);
        }
        let typed = runtime.typing.get().filter(|typing| typing.segment == segment);
        let text = match (typed, segment.value(time, core.model.use_24_hours)) {
            (Some(typing), _) => number(typing.value, false),
            (None, Some(value)) => number(value, true),
            (None, None) => core.model.locale.period_name(time.hour()).into(),
        };
        pen.centered(text, rect, 1.0, colors.on_surface);
        if matches!(segment, TimeSegment::Minute | TimeSegment::Second) {
            let colon = Rect::new(
                rect.x - MomentLayout::COLON,
                rect.y - 1.0,
                MomentLayout::COLON,
                rect.height,
            );
            pen.centered(":".into(), colon, 1.0, colors.on_surface.with_alpha(0.6));
        }
    }
    for (spot, more, sign) in [(Spot::More, true, "▲"), (Spot::Less, false, "▼")] {
        let rect = layout.stepper(more);
        let is_hovered = runtime.hovered.get() == Some(spot);
        if is_hovered {
            fill(pen.canvas, rect, colors.on_surface.with_alpha(0.08), small);
        }
        pen.centered(
            sign.into(),
            rect,
            0.55,
            colors.on_surface.with_alpha(if is_hovered { 0.9 } else { 0.6 }),
        );
    }
}

fn paint_presets(pen: &Pen, core: &MomentCore, layout: &MomentLayout) {
    if core.model.presets.is_empty() {
        return;
    }
    let (runtime, colors) = (&core.runtime, &core.tokens.colors);
    let small = core.tokens.shape.small;
    let calendar = runtime.calendar.borrow();
    for (index, preset) in core.model.presets.iter().enumerate() {
        let rect = layout.preset(index);
        let taken = calendar.checked_selection(preset.selection());
        let is_selected = taken == Ok(calendar.selection());
        fill(
            pen.canvas,
            rect,
            if is_selected {
                colors.primary.with_alpha(0.18)
            } else {
                well(colors)
            },
            small,
        );
        if is_selected {
            stroke(pen.canvas, rect, colors.primary, 1.0, small);
        } else if taken.is_ok() && runtime.hovered.get() == Some(Spot::Preset(index)) {
            fill(pen.canvas, rect, colors.on_surface.with_alpha(0.06), small);
        }
        let color = colors.on_surface.with_alpha(if taken.is_ok() { 1.0 } else { 0.3 });
        pen.centered(preset.label().into(), rect, 0.85, color);
    }
}

/// What the text, a segment and a preset are on. A theme may have the same color for its background and its surface, so it is made
/// from what is seen on the surface.
pub(super) fn well(colors: &ColorTokens) -> Color {
    colors.on_surface.with_alpha(0.06)
}

fn inset(rect: Rect, by: f32) -> Rect {
    Rect::new(
        rect.x + by,
        rect.y + by,
        (rect.width - 2.0 * by).max(0.0),
        (rect.height - 2.0 * by).max(0.0),
    )
}

pub(super) fn fill(canvas: &Canvas, rect: Rect, color: Color, radius: f32) {
    styled(canvas, rect, color, 0.0, Color::Transparent, radius);
}

pub(super) fn stroke(canvas: &Canvas, rect: Rect, color: Color, width: f32, radius: f32) {
    styled(canvas, rect, Color::Transparent, width, color, radius);
}

fn styled(canvas: &Canvas, rect: Rect, color: Color, border: f32, border_color: Color, radius: f32) {
    let packed = |color: Color| {
        let (red, green, blue, alpha) = color.to_rgba();
        aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha)
    };
    canvas.fill_rect_with_border(rect, packed(color), [radius; 4], border, packed(border_color));
}
