//! Whole gestures, in the words an agent or a person already uses for them.
//!
//! A [`Command`] is one event; a click is three of them, a drag is a dozen. These
//! build the sequence so a caller says `click(x, y)` or `key("ctrl+shift+a")` and
//! gets what a real mouse or keyboard would have produced. The vocabulary is
//! the one computer-use tools share — click, drag, scroll by direction and
//! amount, `key` with a `ctrl+a` combo, `type` — plus the touch gestures a
//! phone needs: tap, swipe and pinch.
//!
//! Positions are logical pixels in window coordinates, as in [`Command`]. Every
//! builder checks its numbers and returns an [`ActionError`] instead of a
//! sequence the app would mistranslate.
//!
//! # Examples
//!
//! ```
//! use aimer_prendre::actions;
//! use aimer_prendre::PointerButton;
//!
//! let lines: Vec<String> = actions::click(Some((120.0, 48.0)), PointerButton::Primary, 1)?
//!     .iter()
//!     .map(ToString::to_string)
//!     .collect();
//! assert_eq!(lines, ["glide 120 48", "down 120 48 primary", "up 120 48 primary"]);
//! # Ok::<(), actions::ActionError>(())
//! ```

use std::fmt;
use std::str::FromStr;

use crate::Command;
use crate::model::{KeyAction, Modifiers, NamedKey, PointerButton, TouchPhase, WindowAction, WindowEdge};

/// How many moves a drag or swipe is cut into. Few enough to be quick, enough
/// that a widget watching the pointer sees a path and not a jump.
const PATH_STEPS: u32 = 8;
/// How many steps a pinch is cut into.
const PINCH_STEPS: u32 = 5;
/// The most wheel steps one scroll may ask for; beyond it is a typo.
const MAX_SCROLL_AMOUNT: f32 = 10_000.0;
/// The most pixels one wheel step may be.
const MAX_STEP_PIXELS: f32 = 10_000.0;
/// The finger every touch gesture uses.
const FINGER: u64 = 1;

/// Why an action could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionError(String);

impl ActionError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ActionError {}

/// The way a scroll reveals more content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Reveal what is above.
    Up,
    /// Reveal what is below.
    Down,
    /// Reveal what is to the left.
    Left,
    /// Reveal what is to the right.
    Right,
}

impl FromStr for Direction {
    type Err = ActionError;

    fn from_str(text: &str) -> Result<Self, ActionError> {
        match text.to_ascii_lowercase().as_str() {
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            _ => Err(ActionError::new("a direction is up, down, left or right")),
        }
    }
}

fn finite(values: &[f32], what: &str) -> Result<(), ActionError> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(ActionError::new(format!("{what} must be finite numbers")))
    }
}

fn lerp(from: (f32, f32), to: (f32, f32), step: u32) -> (f32, f32) {
    // The last step is the target itself, not a float that nearly is.
    if step == PATH_STEPS {
        return to;
    }
    let t = step as f32 / PATH_STEPS as f32;
    (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
}

/// The pointer glides to `(x, y)`, crossing what lies between as a mouse would,
/// so a hover starts and ends on the way and a viewer can follow it. A raw,
/// instant `move` is a command of its own.
pub fn mouse_move(x: f32, y: f32) -> Result<Vec<Command>, ActionError> {
    mouse_move_with(x, y, Modifiers::default())
}

/// [`mouse_move`] while `modifiers` are held, so a hover that depends on a key (a link that
/// opens only with `meta` held, a drag handle that shows with `alt`) can be driven.
pub fn mouse_move_with(x: f32, y: f32, modifiers: Modifiers) -> Result<Vec<Command>, ActionError> {
    finite(&[x, y], "a position")?;
    Ok(vec![Command::PointerGlide {
        x,
        y,
        millis: None,
        modifiers,
    }])
}

/// Clicks `button` `count` times (one to three), at `at` or, without one, where
/// the injected mouse already is.
///
/// With a point the mouse glides there first, and the press waits for the glide
/// to arrive, so it lands on the point and does not cut the glide short. Without
/// one there is no glide: the server presses at the mouse's current position,
/// and answers with an error if nothing has placed the mouse yet.
pub fn click(at: Option<(f32, f32)>, button: PointerButton, count: u8) -> Result<Vec<Command>, ActionError> {
    click_with(at, button, count, Modifiers::default())
}

/// [`click`] with `modifiers` held for the whole gesture, the glide and every press and release:
/// a shift-click that extends a selection, a ctrl-click, a cmd-click that follows a link, or
/// any combination of the four (`Modifiers { ctrl: true, shift: true, .. }`).
pub fn click_with(
    at: Option<(f32, f32)>,
    button: PointerButton,
    count: u8,
    modifiers: Modifiers,
) -> Result<Vec<Command>, ActionError> {
    if let Some((x, y)) = at {
        finite(&[x, y], "a position")?;
    }
    if !(1..=3).contains(&count) {
        return Err(ActionError::new("a click is one to three presses"));
    }
    let mut commands = Vec::with_capacity(1 + 2 * usize::from(count));
    if let Some((x, y)) = at {
        commands.push(Command::PointerGlide {
            x,
            y,
            millis: None,
            modifiers,
        });
    }
    for _ in 0..count {
        commands.push(match at {
            Some((x, y)) => Command::PointerDown {
                x,
                y,
                button,
                modifiers,
            },
            None => Command::PointerDownHere { button, modifiers },
        });
        commands.push(match at {
            Some((x, y)) => Command::PointerUp {
                x,
                y,
                button,
                modifiers,
            },
            None => Command::PointerUpHere { button, modifiers },
        });
    }
    Ok(commands)
}

/// Glides to `from`, presses, glides to `to` holding the button, and releases
/// there. Each press and release waits for the glide before it to arrive.
pub fn drag(from: (f32, f32), to: (f32, f32)) -> Result<Vec<Command>, ActionError> {
    drag_with(from, to, Modifiers::default())
}

/// [`drag`] with `modifiers` held throughout: a drag with `alt` that copies instead of moves, or
/// with `shift` that constrains.
pub fn drag_with(from: (f32, f32), to: (f32, f32), modifiers: Modifiers) -> Result<Vec<Command>, ActionError> {
    finite(&[from.0, from.1, to.0, to.1], "a position")?;
    let button = PointerButton::Primary;
    Ok(vec![
        Command::PointerGlide {
            x: from.0,
            y: from.1,
            millis: None,
            modifiers,
        },
        Command::PointerDown {
            x: from.0,
            y: from.1,
            button,
            modifiers,
        },
        Command::PointerGlide {
            x: to.0,
            y: to.1,
            millis: None,
            modifiers,
        },
        Command::PointerUp {
            x: to.0,
            y: to.1,
            button,
            modifiers,
        },
    ])
}

/// How far one wheel step scrolls, in pixels: about a notch of a mouse wheel on
/// the desktop toolkits that settle on 40.
const PIXELS_PER_STEP: f32 = 40.0;

/// Scrolls `amount` wheel steps (40 pixels each) so that `direction` is
/// revealed: scrolling down moves the content up.
///
/// It scrolls as a trackpad does — a smooth, eased swipe over a fraction of a
/// second, with a gesture's start and end — not as the single jump of a mouse
/// wheel pulse.
///
/// With `at`, the mouse glides there first and the scroll waits for it to arrive.
/// Without, it scrolls wherever the mouse already is: the position the app last
/// had for it, injected or real.
pub fn scroll(at: Option<(f32, f32)>, direction: Direction, amount: f32) -> Result<Vec<Command>, ActionError> {
    scroll_with(at, direction, amount, Modifiers::default())
}

/// [`scroll`] with `modifiers` held: `ctrl` or `meta` zooms where an app treats a wheel with it
/// held as a zoom, and `shift` scrolls sideways where a toolkit does.
pub fn scroll_with(
    at: Option<(f32, f32)>,
    direction: Direction,
    amount: f32,
    modifiers: Modifiers,
) -> Result<Vec<Command>, ActionError> {
    scroll_by(
        at,
        direction,
        amount,
        &ScrollOptions {
            modifiers,
            ..ScrollOptions::default()
        },
    )
}

/// How a scroll is carried out. Every field left out keeps the pace [`scroll`] has.
///
/// A scroll's length in pixels is fixed by its amount and `step_pixels`, so a
/// `duration_millis` and a `speed` both say how long it takes and only one may be
/// given.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollOptions {
    /// Held through the whole gesture. See [`scroll_with`].
    pub modifiers: Modifiers,
    /// How many milliseconds the whole scroll takes, from 1 to
    /// [`MAX_GLIDE_MILLIS`](crate::command::MAX_GLIDE_MILLIS). Without it, and
    /// without a `speed`, the time follows the distance.
    pub duration_millis: Option<u32>,
    /// How many pixels a second the scroll covers on average. The time it takes is
    /// worked out from the distance, so it cannot be given with a `duration_millis`,
    /// and it cannot be so slow that the scroll takes more than the longest swipe.
    pub speed: Option<f32>,
    /// How many pixels one wheel step of the amount is, above 0 and at most
    /// 10,000; 40 without it.
    pub step_pixels: Option<f32>,
    /// How many milliseconds pass between two events of the scroll, from 1 to
    /// [`MAX_STEP_MILLIS`](crate::command::MAX_STEP_MILLIS); 12 without it.
    pub interval_millis: Option<u32>,
}

/// [`scroll_with`] paced as `options` say.
///
/// # Errors
///
/// When the amount, the position or any option is out of range, or when both a
/// `duration_millis` and a `speed` are given.
pub fn scroll_by(
    at: Option<(f32, f32)>,
    direction: Direction,
    amount: f32,
    options: &ScrollOptions,
) -> Result<Vec<Command>, ActionError> {
    finite(&[amount], "an amount")?;
    if let Some((x, y)) = at {
        finite(&[x, y], "a position")?;
    }
    if amount <= 0.0 || amount > MAX_SCROLL_AMOUNT {
        return Err(ActionError::new(format!(
            "an amount is above 0 and at most {MAX_SCROLL_AMOUNT}"
        )));
    }
    let step = match options.step_pixels {
        Some(step) => {
            finite(&[step], "a step")?;
            if step <= 0.0 || step > MAX_STEP_PIXELS {
                return Err(ActionError::new(format!(
                    "a step is above 0 and at most {MAX_STEP_PIXELS} pixels"
                )));
            }
            step
        }
        None => PIXELS_PER_STEP,
    };
    // The same bound on the distance whatever the size of a step.
    let pixels = amount * step;
    if pixels > MAX_SCROLL_AMOUNT * PIXELS_PER_STEP {
        return Err(ActionError::new(format!(
            "a scroll is at most {} pixels",
            MAX_SCROLL_AMOUNT * PIXELS_PER_STEP
        )));
    }
    let max_millis = crate::command::MAX_GLIDE_MILLIS;
    let millis = match (options.duration_millis, options.speed) {
        (Some(_), Some(_)) => return Err(ActionError::new("give a duration or a speed, not both")),
        (Some(millis), None) => {
            if !(1..=max_millis).contains(&millis) {
                return Err(ActionError::new(format!(
                    "a duration is from 1 to {max_millis} milliseconds"
                )));
            }
            Some(millis)
        }
        (None, Some(speed)) => {
            finite(&[speed], "a speed")?;
            if speed <= 0.0 {
                return Err(ActionError::new("a speed is above 0 pixels a second"));
            }
            let millis = (pixels / speed * 1000.0).round().max(1.0);
            if millis > max_millis as f32 {
                return Err(ActionError::new(format!(
                    "{speed} pixels a second would take over {max_millis} milliseconds to scroll {pixels} pixels"
                )));
            }
            Some(millis as u32)
        }
        (None, None) => None,
    };
    let every = match options.interval_millis {
        Some(every) if !(1..=crate::command::MAX_STEP_MILLIS).contains(&every) => {
            return Err(ActionError::new(format!(
                "an interval is from 1 to {} milliseconds, or the app stops reading the scroll as a trackpad's",
                crate::command::MAX_STEP_MILLIS
            )));
        }
        every => every,
    };
    // The content moves the other way: the offset of a list scrolled down is negative.
    let (dx, dy) = match direction {
        Direction::Up => (0.0, pixels),
        Direction::Down => (0.0, -pixels),
        Direction::Left => (pixels, 0.0),
        Direction::Right => (-pixels, 0.0),
    };
    let modifiers = options.modifiers;
    let scroll = Command::TrackpadScroll {
        dx,
        dy,
        millis,
        every,
        modifiers,
    };
    Ok(match at {
        Some((x, y)) => vec![
            Command::PointerGlide {
                x,
                y,
                millis: None,
                modifiers,
            },
            Command::Settle,
            scroll,
        ],
        None => vec![scroll],
    })
}

/// Drags `edge` of the window by `(dx, dy)` logical pixels, smoothly, the way a
/// person resizes it: the pointer's travel, so dragging the east edge right
/// widens the window and dragging the west edge right narrows it. The side
/// opposite the held edge stays where it is.
///
/// An edge moves along one axis, so the distance along the other must be `0`;
/// a corner takes both. `millis` is about how long it takes, from 1 to
/// [`MAX_GLIDE_MILLIS`](crate::command::MAX_GLIDE_MILLIS), and without it the
/// time follows the distance. The command replies when the drag is over.
pub fn resize(edge: WindowEdge, dx: f32, dy: f32, millis: Option<u32>) -> Result<Vec<Command>, ActionError> {
    finite(&[dx, dy], "a distance")?;
    if (!edge.moves_x() && dx != 0.0) || (!edge.moves_y() && dy != 0.0) {
        return Err(ActionError::new(format!(
            "the {} edge moves along one axis only: the distance along the other is 0",
            edge.name()
        )));
    }
    if millis.is_some_and(|ms| !(1..=crate::command::MAX_GLIDE_MILLIS).contains(&ms)) {
        return Err(ActionError::new("a duration is 1 to 3000 milliseconds"));
    }
    Ok(vec![Command::ResizeWindow { edge, dx, dy, millis }])
}

/// Maximizes, minimizes or brings back the window, as its title-bar buttons do.
pub fn window(action: WindowAction) -> Vec<Command> {
    vec![Command::Window(action)]
}

/// A finger touches `(x, y)` and lifts.
pub fn tap(x: f32, y: f32) -> Result<Vec<Command>, ActionError> {
    finite(&[x, y], "a position")?;
    Ok(vec![
        Command::Touch {
            phase: TouchPhase::Started,
            id: FINGER,
            x,
            y,
        },
        Command::Touch {
            phase: TouchPhase::Ended,
            id: FINGER,
            x,
            y,
        },
    ])
}

/// A finger touches `from`, slides to `to`, and lifts.
pub fn swipe(from: (f32, f32), to: (f32, f32)) -> Result<Vec<Command>, ActionError> {
    finite(&[from.0, from.1, to.0, to.1], "a position")?;
    let mut commands = vec![Command::Touch {
        phase: TouchPhase::Started,
        id: FINGER,
        x: from.0,
        y: from.1,
    }];
    for step in 1..=PATH_STEPS {
        let (x, y) = lerp(from, to, step);
        commands.push(Command::Touch {
            phase: TouchPhase::Moved,
            id: FINGER,
            x,
            y,
        });
    }
    commands.push(Command::Touch {
        phase: TouchPhase::Ended,
        id: FINGER,
        x: to.0,
        y: to.1,
    });
    Ok(commands)
}

/// A pinch anchored at `(x, y)` that multiplies the scale by `scale`: above `1`
/// zooms in, below `1` zooms out.
pub fn pinch(x: f32, y: f32, scale: f32) -> Result<Vec<Command>, ActionError> {
    finite(&[x, y, scale], "a position and a scale")?;
    if scale <= 0.0 {
        return Err(ActionError::new("a scale is above 0"));
    }
    let step = (scale - 1.0) / PINCH_STEPS as f32;
    let at = |delta, phase| Command::Pinch { x, y, delta, phase };
    let mut commands = vec![at(0.0, TouchPhase::Started)];
    commands.extend((0..PINCH_STEPS).map(|_| at(step, TouchPhase::Moved)));
    commands.push(at(0.0, TouchPhase::Ended));
    Ok(commands)
}

/// Types `text` the way a person does: one keystroke at a time, at an uneven
/// human pace, and the command replies when the last one is in.
///
/// A text too long to type at that pace in [`MAX_GLIDE_MILLIS`](crate::command::MAX_GLIDE_MILLIS)
/// is typed faster. See [`type_text`] for the instant way.
pub fn typing(text: &str) -> Command {
    Command::Typing {
        text: text.to_owned(),
        millis: None,
    }
}

/// Types `text` as one edit, as an input method would commit it: all of it at
/// once, with no pacing. See [`typing`] for text that looks typed.
pub fn type_text(text: &str) -> Command {
    Command::Text(text.to_owned())
}

/// Reads modifier keys from text: one or several joined by `+` or `,`, in any case and in any
/// order, with the names people use for them.
///
/// `ctrl` (or `control`), `shift`, `alt` (`option`, `opt`) and `meta` (`cmd`, `command`, `super`,
/// `win`, `windows`) name the four keys; `none` and `-` name no key at all. Naming one twice is the
/// same as naming it once.
///
/// # Examples
///
/// ```
/// use aimer_prendre::Modifiers;
///
/// let held: Modifiers = "Ctrl+Shift".parse()?;
/// assert!(held.ctrl && held.shift && !held.alt && !held.meta);
///
/// assert_eq!("cmd,option".parse::<Modifiers>()?, Modifiers { meta: true, alt: true, ..Modifiers::default() });
/// assert!("shift+hyper".parse::<Modifiers>().is_err());
/// # Ok::<(), aimer_prendre::actions::ActionError>(())
/// ```
impl FromStr for Modifiers {
    type Err = ActionError;

    fn from_str(text: &str) -> Result<Self, ActionError> {
        let text = text.trim();
        let mut modifiers = Modifiers::default();
        if text.is_empty() || text == "-" || text.eq_ignore_ascii_case("none") {
            return Ok(modifiers);
        }
        for part in text.split(['+', ',']) {
            let name = part.trim().to_ascii_lowercase();
            if name.is_empty() {
                return Err(ActionError::new(
                    "modifiers are joined by `+`, with a name on each side: `ctrl+shift`",
                ));
            }
            if !modifier(&name, &mut modifiers) {
                return Err(ActionError::new(format!(
                    "`{}` is not a modifier: ctrl, shift, alt or meta",
                    part.trim()
                )));
            }
        }
        Ok(modifiers)
    }
}

/// The modifiers named by each of `names`, together: `["shift", "ctrl+alt"]` holds all three. A
/// list is how a command line (`--mods shift --mods ctrl`) or a tool call (`["shift", "ctrl"]`)
/// names several keys; an empty list holds none.
///
/// # Errors
///
/// An [`ActionError`] naming the first word that is not a modifier.
pub fn modifiers_of<S: AsRef<str>>(names: &[S]) -> Result<Modifiers, ActionError> {
    let mut held = Modifiers::default();
    for name in names {
        let one: Modifiers = name.as_ref().parse()?;
        held.ctrl |= one.ctrl;
        held.shift |= one.shift;
        held.alt |= one.alt;
        held.meta |= one.meta;
    }
    Ok(held)
}

fn modifier(name: &str, modifiers: &mut Modifiers) -> bool {
    match name {
        "ctrl" | "control" => modifiers.ctrl = true,
        "shift" => modifiers.shift = true,
        "alt" | "option" | "opt" => modifiers.alt = true,
        "meta" | "cmd" | "command" | "super" | "win" | "windows" => modifiers.meta = true,
        _ => return false,
    }
    true
}

fn named(name: &str) -> Option<NamedKey> {
    Some(match name {
        "enter" | "return" => NamedKey::Enter,
        "escape" | "esc" => NamedKey::Escape,
        "tab" => NamedKey::Tab,
        "backspace" | "back_space" => NamedKey::Backspace,
        "delete" | "del" => NamedKey::Delete,
        "up" | "arrowup" | "arrow_up" => NamedKey::ArrowUp,
        "down" | "arrowdown" | "arrow_down" => NamedKey::ArrowDown,
        "left" | "arrowleft" | "arrow_left" => NamedKey::ArrowLeft,
        "right" | "arrowright" | "arrow_right" => NamedKey::ArrowRight,
        "pageup" | "page_up" | "pgup" => NamedKey::PageUp,
        "pagedown" | "page_down" | "pgdn" => NamedKey::PageDown,
        "home" => NamedKey::Home,
        "end" => NamedKey::End,
        _ => return None,
    })
}

/// Presses and releases a key or a combination such as `ctrl+shift+a`,
/// `Return`, `cmd+c` or `F5`.
///
/// Modifiers come first, joined with `+`: `ctrl`, `shift`, `alt` (or `option`),
/// `meta` (or `cmd`, `command`, `super`). A character typed with no `ctrl`,
/// `meta` or `alt` held is text, as it is on a real keyboard, so `a` and `space`
/// are [`type_text`]; with one of them held it is a shortcut, so `cmd+c` is the
/// key `c` with `meta`. Other names are passed on as the platform names them.
pub fn key(spec: &str) -> Result<Vec<Command>, ActionError> {
    let spec = spec.trim();
    let mut parts: Vec<&str> = spec.split('+').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(ActionError::new("a key is `NAME` or `MODIFIER+MODIFIER+NAME`"));
    }
    let name = parts.pop().expect("split yields at least one part");
    let mut modifiers = Modifiers::default();
    for part in parts {
        if !modifier(&part.to_ascii_lowercase(), &mut modifiers) {
            return Err(ActionError::new(format!(
                "`{part}` is not a modifier: ctrl, shift, alt or meta"
            )));
        }
    }
    let lower = name.to_ascii_lowercase();
    if modifier(&lower, &mut Modifiers::default()) {
        return Err(ActionError::new("a combination needs a key after its modifiers"));
    }
    let chord = modifiers.ctrl || modifiers.meta || modifiers.alt;

    let key = if let Some(key) = named(&lower) {
        key
    } else if lower == "space" {
        if chord {
            NamedKey::Other("Space".into())
        } else {
            return Ok(vec![type_text(" ")]);
        }
    } else if name.chars().count() == 1 {
        if chord {
            NamedKey::Other(lower)
        } else if modifiers.shift {
            return Ok(vec![type_text(&name.to_uppercase())]);
        } else {
            return Ok(vec![type_text(name)]);
        }
    } else if lower
        .strip_prefix('f')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        NamedKey::Other(name.to_ascii_uppercase())
    } else {
        NamedKey::Other(name.to_owned())
    };
    let event = |action| Command::Key {
        key: key.clone(),
        action,
        modifiers,
    };
    Ok(vec![event(KeyAction::Pressed), event(KeyAction::Released)])
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
