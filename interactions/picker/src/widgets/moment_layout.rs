//! Where the parts of a [`MomentPanel`](super::moment_panel::MomentPanel) are, in logical pixels from its top left.

use aimer_cupid::draw_cmd::Rect;

use crate::segments::TimeSegment;

/// Something in the panel that can be pressed. The text is not one: it is a widget of its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Spot {
    /// The name of the month, which opens the months and then the years.
    Title,
    Back,
    Next,
    /// One of the 42 days that are shown.
    Day(usize),
    /// One of the twelve months or years that are shown instead of the days.
    Choice(usize),
    Segment(TimeSegment),
    /// The upper half of the stepper, and the lower one.
    More,
    Less,
    Preset(usize),
}

/// What the calendar shows under its title.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Page {
    Days,
    Months,
    Years,
}

/// What a panel has in it, and how much room there is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MomentLayout {
    pub(super) width: f32,
    /// The height a calendar that is nothing else is given; a panel is as tall as what is in it.
    pub(super) height: Option<f32>,
    pub(super) has_text: bool,
    pub(super) has_calendar: bool,
    pub(super) has_time: bool,
    pub(super) seconds: bool,
    pub(super) period: bool,
    pub(super) presets: usize,
}

impl MomentLayout {
    pub(super) const PADDING: f32 = 12.0;
    const GAP: f32 = 10.0;
    const TEXT_HEIGHT: f32 = 28.0;
    const HEADER: f32 = 34.0;
    const ARROW: f32 = 28.0;
    const WEEKDAYS: f32 = 24.0;
    const CELL_HEIGHT: f32 = 30.0;
    const SEGMENT_HEIGHT: f32 = 30.0;
    const SEGMENT: f32 = 28.0;
    /// The colon between two segments.
    pub(super) const COLON: f32 = 10.0;
    const PERIOD: f32 = 36.0;
    const PERIOD_GAP: f32 = 6.0;
    const STEPPER_GAP: f32 = 8.0;
    const STEPPER: f32 = 20.0;
    const PRESET_HEIGHT: f32 = 26.0;
    const PRESET_GAP: f32 = 6.0;
    pub(super) const PRESETS_IN_ROW: usize = 2;

    /// The least width all the parts of a time fit in, whichever are shown.
    pub(super) const NARROWEST: f32 = 2.0 * Self::PADDING
        + 3.0 * Self::SEGMENT
        + 2.0 * Self::COLON
        + Self::PERIOD_GAP
        + Self::PERIOD
        + Self::STEPPER_GAP
        + Self::STEPPER;

    /// A calendar that is nothing else goes to its edges.
    fn padding(&self) -> f32 {
        if self.height.is_some() { 0.0 } else { Self::PADDING }
    }

    fn inner(&self) -> f32 {
        (self.width - 2.0 * self.padding()).max(0.0)
    }

    pub(super) fn text(&self) -> Option<Rect> {
        self.has_text
            .then(|| Rect::new(self.padding(), self.padding(), self.inner(), Self::TEXT_HEIGHT))
    }

    fn header_top(&self) -> f32 {
        self.padding()
            + if self.has_text {
                Self::TEXT_HEIGHT + Self::GAP / 2.0
            } else {
                0.0
            }
    }

    pub(super) fn arrow(&self, next: bool) -> Rect {
        let from_right = if next { Self::ARROW } else { 2.0 * Self::ARROW };
        let y = self.header_top() + (Self::HEADER - Self::ARROW) / 2.0;
        Rect::new(self.padding() + self.inner() - from_right, y, Self::ARROW, Self::ARROW)
    }

    pub(super) fn title(&self) -> Rect {
        let back = self.arrow(false);
        Rect::new(self.padding(), back.y, (back.x - self.padding()).max(0.0), back.height)
    }

    pub(super) fn weekday(&self, column: usize) -> Rect {
        let width = self.inner() / 7.0;
        Rect::new(
            self.padding() + column as f32 * width,
            self.header_top() + Self::HEADER,
            width,
            Self::WEEKDAYS,
        )
    }

    fn days(&self) -> Rect {
        let top = self.header_top() + Self::HEADER + Self::WEEKDAYS;
        let height = self
            .height
            .map_or(6.0 * Self::CELL_HEIGHT, |height| (height - top).max(0.0));
        Rect::new(self.padding(), top, self.inner(), height)
    }

    pub(super) fn day(&self, index: usize) -> Rect {
        cell(self.days(), index, 7, 6)
    }

    /// The months and the years have the room of the names of the days too.
    pub(super) fn choice(&self, index: usize) -> Rect {
        let days = self.days();
        let all = Rect::new(
            days.x,
            days.y - Self::WEEKDAYS,
            days.width,
            days.height + Self::WEEKDAYS,
        );
        cell(all, index, 3, 4)
    }

    fn time_top(&self) -> f32 {
        if self.has_calendar {
            let days = self.days();
            days.y + days.height + Self::GAP
        } else {
            self.padding()
        }
    }

    pub(super) fn segments(&self) -> impl DoubleEndedIterator<Item = TimeSegment> + use<> {
        let (has_time, seconds, period) = (self.has_time, self.seconds, self.period);
        [
            TimeSegment::Hour,
            TimeSegment::Minute,
            TimeSegment::Second,
            TimeSegment::Period,
        ]
        .into_iter()
        .filter(move |segment| match segment {
            TimeSegment::Hour | TimeSegment::Minute => has_time,
            TimeSegment::Second => has_time && seconds,
            TimeSegment::Period => has_time && period,
        })
    }

    /// The left of the time, which is in the middle of the panel, and of what comes after its numbers.
    fn time_columns(&self) -> (f32, f32) {
        let numbers = if self.seconds { 3.0 } else { 2.0 };
        let numbers = numbers * Self::SEGMENT + (numbers - 1.0) * Self::COLON;
        let period = if self.period {
            Self::PERIOD_GAP + Self::PERIOD
        } else {
            0.0
        };
        let all = numbers + period + Self::STEPPER_GAP + Self::STEPPER;
        let left = ((self.width - all) / 2.0).max(self.padding());
        (left, left + numbers)
    }

    pub(super) fn segment(&self, segment: TimeSegment) -> Rect {
        let (left, after) = self.time_columns();
        let step = Self::SEGMENT + Self::COLON;
        let (x, width) = match segment {
            TimeSegment::Hour => (left, Self::SEGMENT),
            TimeSegment::Minute => (left + step, Self::SEGMENT),
            TimeSegment::Second => (left + 2.0 * step, Self::SEGMENT),
            TimeSegment::Period => (after + Self::PERIOD_GAP, Self::PERIOD),
        };
        Rect::new(x, self.time_top(), width, Self::SEGMENT_HEIGHT)
    }

    /// The upper half of the stepper, or the lower one.
    pub(super) fn stepper(&self, more: bool) -> Rect {
        let (_, after) = self.time_columns();
        let period = if self.period {
            Self::PERIOD_GAP + Self::PERIOD
        } else {
            0.0
        };
        let half = Self::SEGMENT_HEIGHT / 2.0;
        let y = self.time_top() + if more { 0.0 } else { half };
        Rect::new(after + period + Self::STEPPER_GAP, y, Self::STEPPER, half)
    }

    fn presets_top(&self) -> f32 {
        if self.has_time {
            self.time_top() + Self::SEGMENT_HEIGHT + Self::GAP
        } else {
            self.time_top()
        }
    }

    pub(super) fn preset(&self, index: usize) -> Rect {
        let columns = Self::PRESETS_IN_ROW as f32;
        let width = ((self.inner() - (columns - 1.0) * Self::PRESET_GAP) / columns).max(0.0);
        let (row, column) = (index / Self::PRESETS_IN_ROW, index % Self::PRESETS_IN_ROW);
        Rect::new(
            self.padding() + column as f32 * (width + Self::PRESET_GAP),
            self.presets_top() + row as f32 * (Self::PRESET_HEIGHT + Self::PRESET_GAP),
            width,
            Self::PRESET_HEIGHT,
        )
    }

    pub(super) fn total_height(&self) -> f32 {
        if let Some(height) = self.height {
            return height;
        }
        let last = if let Some(last) = self.presets.checked_sub(1) {
            self.preset(last)
        } else if self.has_time {
            self.segment(TimeSegment::Hour)
        } else {
            self.days()
        };
        last.y + last.height + Self::PADDING
    }

    /// What is at `(x, y)` while the calendar shows `page`.
    pub(super) fn spot_at(&self, page: Page, x: f32, y: f32) -> Option<Spot> {
        let at = |rect: Rect| contains(rect, x, y);
        if self.has_calendar {
            for (spot, rect) in [
                (Spot::Back, self.arrow(false)),
                (Spot::Next, self.arrow(true)),
                (Spot::Title, self.title()),
            ] {
                if at(rect) {
                    return Some(spot);
                }
            }
            let found = match page {
                Page::Days => (0..42).find(|&index| at(self.day(index))).map(Spot::Day),
                Page::Months | Page::Years => (0..12).find(|&index| at(self.choice(index))).map(Spot::Choice),
            };
            if found.is_some() {
                return found;
            }
        }
        if self.has_time {
            if let Some(segment) = self.segments().find(|&segment| at(self.segment(segment))) {
                return Some(Spot::Segment(segment));
            }
            for (spot, more) in [(Spot::More, true), (Spot::Less, false)] {
                if at(self.stepper(more)) {
                    return Some(spot);
                }
            }
        }
        (0..self.presets)
            .find(|&index| at(self.preset(index)))
            .map(Spot::Preset)
    }
}

fn cell(all: Rect, index: usize, columns: usize, rows: usize) -> Rect {
    let (width, height) = (all.width / columns as f32, all.height / rows as f32);
    let (row, column) = (index / columns, index % columns);
    Rect::new(
        all.x + column as f32 * width,
        all.y + row as f32 * height,
        width,
        height,
    )
}

fn contains(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(width: f32) -> MomentLayout {
        MomentLayout {
            width,
            height: None,
            has_text: true,
            has_calendar: true,
            has_time: true,
            seconds: true,
            period: true,
            presets: 3,
        }
    }

    #[test]
    fn every_part_is_found_in_its_middle_and_inside_the_panel() {
        for width in [MomentLayout::NARROWEST, 280.0, 500.0] {
            let layout = layout(width);
            let mut parts = vec![
                (Page::Days, Spot::Title, layout.title()),
                (Page::Days, Spot::Back, layout.arrow(false)),
                (Page::Days, Spot::Next, layout.arrow(true)),
                (Page::Days, Spot::More, layout.stepper(true)),
                (Page::Days, Spot::Less, layout.stepper(false)),
            ];
            parts.extend((0..42).map(|index| (Page::Days, Spot::Day(index), layout.day(index))));
            parts.extend((0..12).map(|index| (Page::Months, Spot::Choice(index), layout.choice(index))));
            parts.extend(
                layout
                    .segments()
                    .map(|segment| (Page::Years, Spot::Segment(segment), layout.segment(segment))),
            );
            parts.extend((0..3).map(|index| (Page::Days, Spot::Preset(index), layout.preset(index))));
            for (page, spot, rect) in parts {
                let middle = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
                assert_eq!(layout.spot_at(page, middle.0, middle.1), Some(spot), "at {width}");
                assert!(
                    rect.x >= 0.0 && rect.x + rect.width <= width + 0.01,
                    "{spot:?} at {width}"
                );
                assert!(rect.y + rect.height <= layout.total_height(), "{spot:?} at {width}");
            }
            assert_eq!(layout.spot_at(Page::Days, -5.0, 100.0), None);
        }
    }

    #[test]
    fn what_is_not_shown_takes_no_room() {
        let all = layout(280.0);
        let without = |change: fn(&mut MomentLayout)| {
            let mut less = all;
            change(&mut less);
            less.total_height()
        };
        assert!(without(|layout| layout.has_text = false) < all.total_height());
        assert!(without(|layout| layout.has_time = false) < all.total_height());
        assert!(without(|layout| layout.has_calendar = false) < all.total_height());
        assert!(without(|layout| layout.presets = 0) < without(|layout| layout.presets = 1));
        assert_eq!(
            without(|layout| layout.presets = 1),
            without(|layout| layout.presets = 2)
        );
        assert_eq!(
            MomentLayout {
                seconds: false,
                period: false,
                ..all
            }
            .segments()
            .count(),
            2
        );
    }
}
