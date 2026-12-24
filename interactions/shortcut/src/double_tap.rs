//! Recognizes a modifier key that is tapped twice.

use std::time::Duration;

use aimer_time::Instant;

use crate::{ChordMods, Key};

/// A modifier that was tapped twice, and the modifiers that were held while it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tapped {
    /// The modifier that was tapped: exactly one.
    pub modifier: ChordMods,
    /// The modifiers held the whole time, empty for a plain `DoubleShift` and `META` for `Cmd+DoubleShift`.
    pub held: ChordMods,
}

/// A modifier that went down and has stayed so, on top of what was held then.
#[derive(Clone, Copy, Debug)]
struct Press {
    held: ChordMods,
    modifier: ChordMods,
    at: Instant,
}

/// Recognizes a modifier key tapped twice, which is a shortcut of its own: the double `Shift` that opens a search in many
/// editors, or that with another modifier held, as `Cmd` and then `Shift` twice.
///
/// A *tap* is a modifier pressed and let go soon after, with the same other modifiers held all along and no other key,
/// modifier or click in between. Two taps of the same modifier, with the same others held, that follow each other closely are
/// a double tap, and then the pair is spent, so a third tap starts a new one.
///
/// The detector knows nothing of the window: the application loop reports each change of the modifiers held
/// ([`DoubleTap::observe`]) and every other key or click ([`DoubleTap::interrupt`]). The time is given, not read, which
/// keeps it testable.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use aimer_shortcut::{ChordMods, DoubleTap};
/// use aimer_time::Instant;
///
/// let start = Instant::now();
/// let at = |ms| start + Duration::from_millis(ms);
/// let mut tap = DoubleTap::new();
/// tap.modifiers_changed(ChordMods::SHIFT, at(0));
/// tap.modifiers_changed(ChordMods::NONE, at(50));
/// tap.modifiers_changed(ChordMods::SHIFT, at(120));
/// assert_eq!(tap.modifiers_changed(ChordMods::NONE, at(170)), Some(ChordMods::SHIFT));
/// ```
#[derive(Debug, Default)]
pub struct DoubleTap {
    /// What was held at the last report.
    held: ChordMods,
    /// A modifier that went down and has stayed so.
    pressed: Option<Press>,
    /// The tap that is complete and waits for its pair, and when it was let go.
    first: Option<Press>,
}

impl DoubleTap {
    /// How long a tap may be held, and how long may pass between the two taps of a pair, from the release of the first to the
    /// release of the second.
    pub const WINDOW: Duration = Duration::from_millis(400);

    /// Makes a detector that has seen nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reports that the modifiers held are now `held`, at `now`. It answers the modifier that was double-tapped, when this
    /// change is the end of the second tap and nothing else was held while it was. See [`DoubleTap::observe`] for a double
    /// tap made with another modifier held.
    pub fn modifiers_changed(&mut self, held: ChordMods, now: Instant) -> Option<ChordMods> {
        self.observe(held, now)
            .filter(|tapped| tapped.held.is_empty())
            .map(|tapped| tapped.modifier)
    }

    /// Reports that the modifiers held are now `held`, at `now`. It answers what was double-tapped and what was held with it,
    /// when this change is the end of the second tap.
    pub fn observe(&mut self, held: ChordMods, now: Instant) -> Option<Tapped> {
        let before = std::mem::replace(&mut self.held, held);
        if held == before {
            // Nothing changed: while something is held that spoils the tap that was going, as it always did.
            if !held.is_empty() {
                self.interrupt();
            }
            return None;
        }
        if before.contains(held) {
            return self.released(before.without(held), held, now);
        }
        let added = held.without(before);
        if held.contains(before) && Key::double_tap(added).is_some() {
            // Down on top of what is held, one at a time, starts a tap.
            self.pressed = Some(Press {
                held: before,
                modifier: added,
                at: now,
            });
        } else {
            self.interrupt();
        }
        None
    }

    /// `removed` was let go, and what is held now is `held`.
    fn released(&mut self, removed: ChordMods, held: ChordMods, now: Instant) -> Option<Tapped> {
        let Some(press) = self.pressed.take() else {
            // A release that no press was seen for ends nothing, unless it left a modifier that spoils.
            if !held.is_empty() {
                self.interrupt();
            }
            return None;
        };
        // Only the modifier that went down is let go, and what was held with it still is.
        let clean = press.modifier == removed && press.held == held;
        if !clean || now.saturating_duration_since(press.at) > Self::WINDOW {
            self.first = None;
            return None;
        }
        match self.first.take() {
            Some(first)
                if first.modifier == press.modifier
                    && first.held == press.held
                    && now.saturating_duration_since(first.at) <= Self::WINDOW =>
            {
                Some(Tapped {
                    modifier: press.modifier,
                    held: press.held,
                })
            }
            _ => {
                self.first = Some(Press { at: now, ..press });
                None
            }
        }
    }

    /// Reports a key (other than a modifier) or a click: what comes during a tap or between two makes them no double tap.
    pub fn interrupt(&mut self) {
        self.pressed = None;
        self.first = None;
    }
}

#[cfg(test)]
#[path = "double_tap_tests.rs"]
mod double_tap_tests;
