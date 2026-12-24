//! The text wire format a [`Command`] travels in: one command per line.
//!
//! ```text
//! move X Y [OPTS]                   down X Y [BUTTON] [OPTS]   up X Y [BUTTON] [OPTS]
//! glide X Y [MS] [OPTS]             settle                     leave
//! scroll DX DY [OPTS]               trackpad DX DY [MS] [OPTS]
//! resize EDGE DX DY [MS]           resize-step EDGE DX DY PHASE
//! window maximize|unmaximize|minimize|unminimize
//! screenshot [width=PIXELS] [jpeg=QUALITY]
//! tree
//! touch start|move|end ID X Y       touch cancel
//! pinch X Y DELTA PHASE             rotate X Y DELTA PHASE     pan X Y DX DY PHASE
//! smartzoom X Y                     pressure X Y PRESSURE none|click|force
//! key press|release|repeat MODS KEY text TEXT                  preedit RANGE [TEXT]
//! soft-backspace                    back start|progress P|invoke|cancel
//! link URL                          menu undo|redo|cut|copy|paste|select-all
//! file-hover PATH                   file-hover-cancel          file-drop PATH
//! file-open PATH
//! quit
//! ```
//!
//! `BUTTON` is `primary` (the default), `secondary`, `middle` or `other:N`.
//! `MODS` is `-` or `+`-joined `ctrl`, `shift`, `alt`, `meta`. `KEY` is one of
//! the [`NamedKey`] names in lowercase (`pageup`, `enter`, ...) or `other:NAME`.
//! `PHASE` is `start`, `move`, `end` or `cancel`. `RANGE` is `-` or the byte
//! range `START,END` of the active segment inside the preedit text.
//!
//! `EDGE` is the edge or corner of the window to drag: `n`, `s`, `e`, `w`, `ne`,
//! `nw`, `se` or `sw` (the long names, `north`, `north-east`, ... are read too).
//! `DX DY` is how far the pointer travels; an edge moves along one axis, so the
//! other distance must be `0`.
//!
//! `MS` is how long a `glide`, a `resize` or a `trackpad` swipe takes, from 1 to 3000
//! milliseconds. `every=MS` on `trackpad` is how long passes between two of its events,
//! from 1 to 19 (12 without it): past that the app no longer reads the stream as a trackpad.
//!
//! `OPTS` are `name=value` words after the positional arguments, in any order,
//! each at most once: `mods=MODS` on `move`, `glide`, `down`, `up` and `scroll`, and on
//! `scroll` also `kind=pixel|line` (default `pixel`) and `phase=PHASE` (default
//! `move`). A command's default is never written, so the shortest line is also
//! the one a person would type.
//!
//! `TEXT`, `NAME`, `URL` and `PATH` run to the end of the line, so they may hold
//! spaces; `\`, newline and carriage return are written `\\`, `\n` and `\r`.
//!
//! Text keeps the protocol greppable and lets a shell script or `nc` drive an
//! app without a client library, and an input event is rare enough that
//! parsing a line costs nothing next to the frame it triggers.

use std::fmt::{self, Write as _};
use std::str::FromStr;

use std::path::PathBuf;

use crate::model::{
    KeyAction, Modifiers, NamedKey, PointerButton, PressureStage, ScrollDeltaKind, TouchPhase, WindowAction, WindowEdge,
};

use crate::Command;
use crate::command::{BackStep, EditShortcut, MAX_GLIDE_MILLIS, MAX_SCREENSHOT_WIDTH, MAX_STEP_MILLIS};

/// Why a line could not be read as a [`Command`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The line held nothing but whitespace.
    Empty,
    /// The first word is not a command.
    UnknownCommand,
    /// A required argument, named here, is absent.
    Missing(&'static str),
    /// The named argument is present but unreadable, or not a finite number.
    Invalid(&'static str),
    /// The command takes fewer arguments than the line carries.
    TooMany,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty command"),
            Self::UnknownCommand => f.write_str("unknown command"),
            Self::Missing(what) => write!(f, "missing {what}"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
            Self::TooMany => f.write_str("too many arguments"),
        }
    }
}

impl std::error::Error for ParseError {}

const KEYS: [(&str, NamedKey); 12] = [
    ("backspace", NamedKey::Backspace),
    ("delete", NamedKey::Delete),
    ("up", NamedKey::ArrowUp),
    ("down", NamedKey::ArrowDown),
    ("left", NamedKey::ArrowLeft),
    ("right", NamedKey::ArrowRight),
    ("pageup", NamedKey::PageUp),
    ("pagedown", NamedKey::PageDown),
    ("home", NamedKey::Home),
    ("end", NamedKey::End),
    ("enter", NamedKey::Enter),
    ("escape", NamedKey::Escape),
];

fn escape(text: &str, out: &mut impl fmt::Write) -> fmt::Result {
    for ch in text.chars() {
        match ch {
            '\\' => out.write_str("\\\\")?,
            '\n' => out.write_str("\\n")?,
            '\r' => out.write_str("\\r")?,
            ch => out.write_char(ch)?,
        }
    }
    Ok(())
}

fn unescape(text: &str, what: &'static str) -> Result<String, ParseError> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            _ => return Err(ParseError::Invalid(what)),
        }
    }
    Ok(out)
}

fn button_name(button: PointerButton, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match button {
        PointerButton::Primary => out.write_str("primary"),
        PointerButton::Secondary => out.write_str("secondary"),
        PointerButton::Middle => out.write_str("middle"),
        PointerButton::Other(code) => write!(out, "other:{code}"),
    }
}

fn parse_button(word: &str) -> Result<PointerButton, ParseError> {
    match word {
        "primary" => Ok(PointerButton::Primary),
        "secondary" => Ok(PointerButton::Secondary),
        "middle" => Ok(PointerButton::Middle),
        other => other
            .strip_prefix("other:")
            .and_then(|code| code.parse().ok())
            .map(PointerButton::Other)
            .ok_or(ParseError::Invalid("button")),
    }
}

fn parse_edge(word: &str) -> Result<WindowEdge, ParseError> {
    WindowEdge::ALL
        .iter()
        .find(|(short, long, _)| word == *short || word == *long)
        .map(|(.., edge)| *edge)
        .ok_or(ParseError::Invalid("edge"))
}

/// Reads `EDGE DX DY` of a resize.
fn parse_edge_drag(words: &mut std::str::SplitAsciiWhitespace<'_>) -> Result<(WindowEdge, f32, f32), ParseError> {
    let edge = parse_edge(words.next().ok_or(ParseError::Missing("edge"))?)?;
    let (dx, dy) = (number(words.next(), "dx")?, number(words.next(), "dy")?);
    // A distance along an axis the edge does not move would be ignored, which is a
    // command that quietly means less than it says.
    if !edge.moves_x() && dx != 0.0 {
        return Err(ParseError::Invalid("dx: this edge moves vertically"));
    }
    if !edge.moves_y() && dy != 0.0 {
        return Err(ParseError::Invalid("dy: this edge moves horizontally"));
    }
    Ok((edge, dx, dy))
}

fn parse_modifiers(word: &str) -> Result<Modifiers, ParseError> {
    let mut modifiers = Modifiers::default();
    if word == "-" {
        return Ok(modifiers);
    }
    for part in word.split('+') {
        match part {
            "ctrl" => modifiers.ctrl = true,
            "shift" => modifiers.shift = true,
            "alt" => modifiers.alt = true,
            "meta" => modifiers.meta = true,
            _ => return Err(ParseError::Invalid("modifiers")),
        }
    }
    Ok(modifiers)
}

fn parse_key(word: &str) -> Result<NamedKey, ParseError> {
    if let Some(name) = word.strip_prefix("other:") {
        let name = unescape(name, "key")?;
        return if name.is_empty() {
            Err(ParseError::Invalid("key"))
        } else {
            Ok(NamedKey::Other(name))
        };
    }
    if word == "tab" {
        return Ok(NamedKey::Tab);
    }
    KEYS.iter()
        .find(|(name, _)| *name == word)
        .map(|(_, key)| key.clone())
        .ok_or(ParseError::Invalid("key"))
}

/// A finite `f32` argument; `NaN` and infinities would poison hit testing.
fn number(word: Option<&str>, what: &'static str) -> Result<f32, ParseError> {
    let value: f32 = word
        .ok_or(ParseError::Missing(what))?
        .parse()
        .map_err(|_| ParseError::Invalid(what))?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ParseError::Invalid(what))
    }
}

fn no_more(mut words: std::str::SplitAsciiWhitespace<'_>) -> Result<(), ParseError> {
    if words.next().is_some() {
        Err(ParseError::TooMany)
    } else {
        Ok(())
    }
}

/// The `name=value` words that follow a command's positional arguments.
#[derive(Default)]
struct Options {
    modifiers: Option<Modifiers>,
    kind: Option<ScrollDeltaKind>,
    phase: Option<TouchPhase>,
    every: Option<u32>,
}

/// Which options a command accepts.
#[derive(Clone, Copy)]
enum Accepts {
    Modifiers,
    Scroll,
    Trackpad,
}

impl Options {
    fn parse<'a>(words: impl Iterator<Item = &'a str>, accepts: Accepts) -> Result<Self, ParseError> {
        let mut options = Self::default();
        for word in words {
            let (name, value) = word.split_once('=').ok_or(ParseError::Invalid("option"))?;
            let scroll = matches!(accepts, Accepts::Scroll);
            match name {
                "mods" if options.modifiers.is_none() => options.modifiers = Some(parse_modifiers(value)?),
                "kind" if scroll && options.kind.is_none() => options.kind = Some(parse_kind(value)?),
                "phase" if scroll && options.phase.is_none() => options.phase = Some(parse_phase(value)?),
                "every" if matches!(accepts, Accepts::Trackpad) && options.every.is_none() => {
                    options.every = Some(parse_every(value)?)
                }
                _ => return Err(ParseError::Invalid("option")),
            }
        }
        Ok(options)
    }

    fn modifiers(&mut self) -> Modifiers {
        self.modifiers.take().unwrap_or_default()
    }
}

fn parse_every(word: &str) -> Result<u32, ParseError> {
    word.parse::<u32>()
        .ok()
        .filter(|ms| (1..=MAX_STEP_MILLIS).contains(ms))
        .ok_or(ParseError::Invalid("interval"))
}

fn parse_kind(word: &str) -> Result<ScrollDeltaKind, ParseError> {
    match word {
        "pixel" => Ok(ScrollDeltaKind::Pixel),
        "line" => Ok(ScrollDeltaKind::Line),
        _ => Err(ParseError::Invalid("kind")),
    }
}

fn parse_phase(word: &str) -> Result<TouchPhase, ParseError> {
    match word {
        "start" => Ok(TouchPhase::Started),
        "move" => Ok(TouchPhase::Moved),
        "end" => Ok(TouchPhase::Ended),
        "cancel" => Ok(TouchPhase::Cancelled),
        _ => Err(ParseError::Invalid("phase")),
    }
}

fn parse_stage(word: &str) -> Result<PressureStage, ParseError> {
    match word {
        "none" => Ok(PressureStage::None),
        "click" => Ok(PressureStage::Click),
        "force" => Ok(PressureStage::Force),
        _ => Err(ParseError::Invalid("stage")),
    }
}

fn stage_name(stage: PressureStage) -> &'static str {
    match stage {
        PressureStage::None => "none",
        PressureStage::Click => "click",
        PressureStage::Force => "force",
    }
}

fn phase_name(phase: TouchPhase) -> &'static str {
    match phase {
        TouchPhase::Started => "start",
        TouchPhase::Moved => "move",
        TouchPhase::Ended => "end",
        TouchPhase::Cancelled => "cancel",
    }
}

fn parse_cursor(word: &str, text: &str) -> Result<Option<(usize, usize)>, ParseError> {
    if word == "-" {
        return Ok(None);
    }
    let invalid = ParseError::Invalid("cursor");
    let (start, end) = word.split_once(',').ok_or(invalid.clone())?;
    let start: usize = start.parse().map_err(|_| invalid.clone())?;
    let end: usize = end.parse().map_err(|_| invalid.clone())?;
    // The range is sliced out of the text downstream, so it must be one.
    if start <= end && end <= text.len() && text.is_char_boundary(start) && text.is_char_boundary(end) {
        Ok(Some((start, end)))
    } else {
        Err(invalid)
    }
}

/// An unescaped, non-empty argument that runs to the end of the line.
fn rest_of_line(rest: Option<&str>, what: &'static str) -> Result<String, ParseError> {
    let text = unescape(rest.ok_or(ParseError::Missing(what))?, what)?;
    if text.is_empty() {
        Err(ParseError::Invalid(what))
    } else {
        Ok(text)
    }
}

/// Writes the modifiers as `ctrl+shift`, and reports whether any were held.
fn write_modifiers(modifiers: &Modifiers, f: &mut fmt::Formatter<'_>) -> Result<bool, fmt::Error> {
    let flags = [
        (modifiers.ctrl, "ctrl"),
        (modifiers.shift, "shift"),
        (modifiers.alt, "alt"),
        (modifiers.meta, "meta"),
    ];
    let mut any = false;
    for (_, name) in flags.iter().filter(|(on, _)| *on) {
        if any {
            f.write_char('+')?;
        }
        f.write_str(name)?;
        any = true;
    }
    Ok(any)
}

/// Writes ` mods=...` when any modifier is held.
fn write_mods_option(modifiers: &Modifiers, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if *modifiers != Modifiers::default() {
        f.write_str(" mods=")?;
        write_modifiers(modifiers, f)?;
    }
    Ok(())
}

impl fmt::Display for Command {
    /// Writes the command as one wire line without the trailing newline.
    ///
    /// A command holding a non-finite float is not representable: its line is
    /// rejected by [`Command::from_str`].
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PointerMove { x, y, modifiers } => {
                write!(f, "move {x} {y}")?;
                write_mods_option(modifiers, f)
            }
            Self::PointerDown {
                x,
                y,
                button,
                modifiers,
            } => {
                write!(f, "down {x} {y} ")?;
                button_name(*button, f)?;
                write_mods_option(modifiers, f)
            }
            Self::PointerUp {
                x,
                y,
                button,
                modifiers,
            } => {
                write!(f, "up {x} {y} ")?;
                button_name(*button, f)?;
                write_mods_option(modifiers, f)
            }
            Self::PointerDownHere { button, modifiers } => {
                f.write_str("down ")?;
                button_name(*button, f)?;
                write_mods_option(modifiers, f)
            }
            Self::PointerUpHere { button, modifiers } => {
                f.write_str("up ")?;
                button_name(*button, f)?;
                write_mods_option(modifiers, f)
            }
            Self::PointerGlide {
                x,
                y,
                millis,
                modifiers,
            } => {
                write!(f, "glide {x} {y}")?;
                if let Some(millis) = millis {
                    write!(f, " {millis}")?;
                }
                write_mods_option(modifiers, f)
            }
            Self::TrackpadScroll {
                dx,
                dy,
                millis,
                every,
                modifiers,
            } => {
                write!(f, "trackpad {dx} {dy}")?;
                if let Some(millis) = millis {
                    write!(f, " {millis}")?;
                }
                write_mods_option(modifiers, f)?;
                if let Some(every) = every {
                    write!(f, " every={every}")?;
                }
                Ok(())
            }
            Self::ResizeWindow { edge, dx, dy, millis } => {
                write!(f, "resize {} {dx} {dy}", edge.name())?;
                if let Some(millis) = millis {
                    write!(f, " {millis}")?;
                }
                Ok(())
            }
            Self::Window(action) => write!(f, "window {}", action.name()),
            Self::ResizeStep { edge, dx, dy, phase } => {
                write!(f, "resize-step {} {dx} {dy} {}", edge.name(), phase_name(*phase))
            }
            Self::Typing { text, millis } => {
                match millis {
                    Some(millis) => write!(f, "typing {millis} ")?,
                    None => f.write_str("typing - ")?,
                }
                escape(text, f)
            }
            Self::Screenshot { width, jpeg } => {
                f.write_str("screenshot")?;
                if let Some(width) = width {
                    write!(f, " width={width}")?;
                }
                if let Some(quality) = jpeg {
                    write!(f, " jpeg={quality}")?;
                }
                Ok(())
            }
            Self::Tree => f.write_str("tree"),
            Self::Settle => f.write_str("settle"),
            Self::PointerLeave => f.write_str("leave"),
            Self::Scroll {
                dx,
                dy,
                kind,
                phase,
                modifiers,
            } => {
                write!(f, "scroll {dx} {dy}")?;
                if *kind == ScrollDeltaKind::Line {
                    f.write_str(" kind=line")?;
                }
                if *phase != TouchPhase::Moved {
                    write!(f, " phase={}", phase_name(*phase))?;
                }
                write_mods_option(modifiers, f)
            }
            Self::Touch { phase, id, x, y } => write!(f, "touch {} {id} {x} {y}", phase_name(*phase)),
            Self::TouchCancel => f.write_str("touch cancel"),
            Self::Pinch { x, y, delta, phase } => write!(f, "pinch {x} {y} {delta} {}", phase_name(*phase)),
            Self::Rotate { x, y, delta, phase } => write!(f, "rotate {x} {y} {delta} {}", phase_name(*phase)),
            Self::Pan { x, y, dx, dy, phase } => write!(f, "pan {x} {y} {dx} {dy} {}", phase_name(*phase)),
            Self::SmartZoom { x, y } => write!(f, "smartzoom {x} {y}"),
            Self::Pressure { x, y, pressure, stage } => write!(f, "pressure {x} {y} {pressure} {}", stage_name(*stage)),
            Self::Key { key, action, modifiers } => {
                f.write_str(match action {
                    KeyAction::Pressed => "key press ",
                    KeyAction::Released => "key release ",
                    KeyAction::Repeat => "key repeat ",
                })?;
                if !write_modifiers(modifiers, f)? {
                    f.write_char('-')?;
                }
                f.write_char(' ')?;
                match key {
                    NamedKey::Tab => f.write_str("tab"),
                    NamedKey::Other(name) => {
                        f.write_str("other:")?;
                        escape(name, f)
                    }
                    named => {
                        let name = KEYS.iter().find(|(_, k)| k == named).map(|(n, _)| *n);
                        f.write_str(name.expect("every non-Other, non-Tab key is in KEYS"))
                    }
                }
            }
            Self::Text(text) => {
                f.write_str("text ")?;
                escape(text, f)
            }
            Self::Preedit { text, cursor } => {
                match cursor {
                    Some((start, end)) => write!(f, "preedit {start},{end}")?,
                    None => f.write_str("preedit -")?,
                }
                if !text.is_empty() {
                    f.write_char(' ')?;
                    escape(text, f)?;
                }
                Ok(())
            }
            Self::SoftBackspace => f.write_str("soft-backspace"),
            Self::Back(BackStep::Started) => f.write_str("back start"),
            Self::Back(BackStep::Progressed(p)) => write!(f, "back progress {p}"),
            Self::Back(BackStep::Invoked) => f.write_str("back invoke"),
            Self::Back(BackStep::Cancelled) => f.write_str("back cancel"),
            Self::Link(url) => {
                f.write_str("link ")?;
                escape(url, f)
            }
            Self::Menu(shortcut) => {
                let name = EditShortcut::ALL.iter().find(|(_, s)| s == shortcut).map(|(n, _)| *n);
                write!(f, "menu {}", name.expect("every shortcut is in ALL"))
            }
            Self::FileHover(path) => {
                f.write_str("file-hover ")?;
                escape(&path.to_string_lossy(), f)
            }
            Self::FileHoverCancel => f.write_str("file-hover-cancel"),
            Self::FileDrop(path) => {
                f.write_str("file-drop ")?;
                escape(&path.to_string_lossy(), f)
            }
            Self::FileOpen(path) => {
                f.write_str("file-open ")?;
                escape(&path.to_string_lossy(), f)
            }
            Self::Quit => f.write_str("quit"),
        }
    }
}

impl FromStr for Command {
    type Err = ParseError;

    /// Reads one wire line, without its trailing newline.
    fn from_str(line: &str) -> Result<Self, ParseError> {
        let (verb, rest) = match line.split_once(' ') {
            Some((verb, rest)) => (verb, Some(rest)),
            None => (line, None),
        };
        if verb.is_empty() && rest.is_none_or(|r| r.trim().is_empty()) {
            return Err(ParseError::Empty);
        }
        let mut words = rest.unwrap_or("").split_ascii_whitespace();
        match verb {
            "move" => {
                let (x, y) = (number(words.next(), "x")?, number(words.next(), "y")?);
                let mut options = Options::parse(words, Accepts::Modifiers)?;
                Ok(Self::PointerMove {
                    x,
                    y,
                    modifiers: options.modifiers(),
                })
            }
            "down" | "up" => {
                let mut words = words.peekable();
                // A point is two numbers; without one the press is where the mouse is.
                let at = if words.peek().is_some_and(|w| w.parse::<f32>().is_ok()) {
                    Some((number(words.next(), "x")?, number(words.next(), "y")?))
                } else {
                    None
                };
                let button = match words.next_if(|w| !w.contains('=')) {
                    Some(word) => parse_button(word)?,
                    None => PointerButton::Primary,
                };
                let mut options = Options::parse(words, Accepts::Modifiers)?;
                let modifiers = options.modifiers();
                Ok(match (verb, at) {
                    ("down", Some((x, y))) => Self::PointerDown {
                        x,
                        y,
                        button,
                        modifiers,
                    },
                    ("down", None) => Self::PointerDownHere { button, modifiers },
                    (_, Some((x, y))) => Self::PointerUp {
                        x,
                        y,
                        button,
                        modifiers,
                    },
                    (_, None) => Self::PointerUpHere { button, modifiers },
                })
            }
            "glide" | "trackpad" => {
                let (a, b) = if verb == "glide" {
                    (number(words.next(), "x")?, number(words.next(), "y")?)
                } else {
                    (number(words.next(), "dx")?, number(words.next(), "dy")?)
                };
                let mut words = words.peekable();
                let millis = words
                    .next_if(|w| !w.contains('='))
                    .map(|w| {
                        w.parse::<u32>()
                            .ok()
                            .filter(|ms| (1..=MAX_GLIDE_MILLIS).contains(ms))
                            .ok_or(ParseError::Invalid("duration"))
                    })
                    .transpose()?;
                let accepts = if verb == "glide" {
                    Accepts::Modifiers
                } else {
                    Accepts::Trackpad
                };
                let mut options = Options::parse(words, accepts)?;
                let modifiers = options.modifiers();
                Ok(if verb == "glide" {
                    Self::PointerGlide {
                        x: a,
                        y: b,
                        millis,
                        modifiers,
                    }
                } else {
                    Self::TrackpadScroll {
                        dx: a,
                        dy: b,
                        millis,
                        every: options.every,
                        modifiers,
                    }
                })
            }
            "window" => {
                let word = words.next().ok_or(ParseError::Missing("action"))?;
                let action = WindowAction::ALL
                    .iter()
                    .find(|(name, _)| word == *name)
                    .map(|(_, action)| *action)
                    .ok_or(ParseError::Invalid("action"))?;
                no_more(words).map(|()| Self::Window(action))
            }
            "resize" | "resize-step" => {
                let (edge, dx, dy) = parse_edge_drag(&mut words)?;
                if verb == "resize-step" {
                    let phase = parse_phase(words.next().ok_or(ParseError::Missing("phase"))?)?;
                    // A drag that is abandoned is not undone, so there is no cancel to say.
                    if phase == TouchPhase::Cancelled {
                        return Err(ParseError::Invalid("phase"));
                    }
                    no_more(words)?;
                    return Ok(Self::ResizeStep { edge, dx, dy, phase });
                }
                let millis = words
                    .next()
                    .map(|w| {
                        w.parse::<u32>()
                            .ok()
                            .filter(|ms| (1..=MAX_GLIDE_MILLIS).contains(ms))
                            .ok_or(ParseError::Invalid("duration"))
                    })
                    .transpose()?;
                no_more(words)?;
                Ok(Self::ResizeWindow { edge, dx, dy, millis })
            }
            "screenshot" => {
                let (mut width, mut jpeg) = (None, None);
                for word in words {
                    let (name, value) = word.split_once('=').ok_or(ParseError::Invalid("option"))?;
                    match name {
                        "width" if width.is_none() => {
                            width = Some(
                                value
                                    .parse::<u32>()
                                    .ok()
                                    .filter(|w| *w <= MAX_SCREENSHOT_WIDTH)
                                    .ok_or(ParseError::Invalid("width"))?,
                            );
                        }
                        "jpeg" if jpeg.is_none() => {
                            jpeg = Some(
                                value
                                    .parse::<u8>()
                                    .ok()
                                    .filter(|q| (1..=100).contains(q))
                                    .ok_or(ParseError::Invalid("jpeg"))?,
                            );
                        }
                        _ => return Err(ParseError::Invalid("option")),
                    }
                }
                Ok(Self::Screenshot { width, jpeg })
            }
            "tree" => no_more(words).map(|()| Self::Tree),
            "settle" => no_more(words).map(|()| Self::Settle),
            "leave" => no_more(words).map(|()| Self::PointerLeave),
            "scroll" => {
                let (dx, dy) = (number(words.next(), "dx")?, number(words.next(), "dy")?);
                let mut options = Options::parse(words, Accepts::Scroll)?;
                Ok(Self::Scroll {
                    dx,
                    dy,
                    kind: options.kind.unwrap_or(ScrollDeltaKind::Pixel),
                    phase: options.phase.unwrap_or(TouchPhase::Moved),
                    modifiers: options.modifiers(),
                })
            }
            "touch" => {
                let phase = parse_phase(words.next().ok_or(ParseError::Missing("phase"))?)?;
                match phase {
                    TouchPhase::Cancelled => no_more(words).map(|()| Self::TouchCancel),
                    phase => {
                        let id = words
                            .next()
                            .ok_or(ParseError::Missing("id"))?
                            .parse()
                            .map_err(|_| ParseError::Invalid("id"))?;
                        let (x, y) = (number(words.next(), "x")?, number(words.next(), "y")?);
                        no_more(words)?;
                        Ok(Self::Touch { phase, id, x, y })
                    }
                }
            }
            "pinch" | "rotate" => {
                let (x, y) = (number(words.next(), "x")?, number(words.next(), "y")?);
                let delta = number(words.next(), "delta")?;
                let phase = parse_phase(words.next().ok_or(ParseError::Missing("phase"))?)?;
                no_more(words)?;
                Ok(if verb == "pinch" {
                    Self::Pinch { x, y, delta, phase }
                } else {
                    Self::Rotate { x, y, delta, phase }
                })
            }
            "pan" => {
                let (x, y) = (number(words.next(), "x")?, number(words.next(), "y")?);
                let (dx, dy) = (number(words.next(), "dx")?, number(words.next(), "dy")?);
                let phase = parse_phase(words.next().ok_or(ParseError::Missing("phase"))?)?;
                no_more(words)?;
                Ok(Self::Pan { x, y, dx, dy, phase })
            }
            "pressure" => {
                let (x, y) = (number(words.next(), "x")?, number(words.next(), "y")?);
                let pressure = number(words.next(), "pressure")?;
                let stage = parse_stage(words.next().ok_or(ParseError::Missing("stage"))?)?;
                no_more(words)?;
                Ok(Self::Pressure { x, y, pressure, stage })
            }
            "smartzoom" => {
                let (x, y) = (number(words.next(), "x")?, number(words.next(), "y")?);
                no_more(words)?;
                Ok(Self::SmartZoom { x, y })
            }
            "key" => {
                // The key name runs to the end of the line, so split by hand.
                let mut parts = rest.unwrap_or("").splitn(3, ' ');
                let action = match parts.next().filter(|w| !w.is_empty()) {
                    Some("press") => KeyAction::Pressed,
                    Some("release") => KeyAction::Released,
                    Some("repeat") => KeyAction::Repeat,
                    Some(_) => return Err(ParseError::Invalid("action")),
                    None => return Err(ParseError::Missing("action")),
                };
                let modifiers = parse_modifiers(parts.next().ok_or(ParseError::Missing("modifiers"))?)?;
                let key = parse_key(parts.next().ok_or(ParseError::Missing("key"))?)?;
                Ok(Self::Key { key, action, modifiers })
            }
            "typing" => {
                // A time or `-`, then the text exactly as `text` takes it.
                let (when, text) = match rest.ok_or(ParseError::Missing("duration"))?.split_once(' ') {
                    Some((when, text)) => (when, Some(text)),
                    None => (rest.unwrap_or(""), None),
                };
                let millis = match when {
                    "-" => None,
                    when => Some(
                        when.parse::<u32>()
                            .ok()
                            .filter(|ms| (1..=MAX_GLIDE_MILLIS).contains(ms))
                            .ok_or(ParseError::Invalid("duration"))?,
                    ),
                };
                let text = unescape(text.ok_or(ParseError::Missing("text"))?, "escape")?;
                Ok(Self::Typing { text, millis })
            }
            "text" => Ok(Self::Text(unescape(
                rest.ok_or(ParseError::Missing("text"))?,
                "escape",
            )?)),
            "preedit" => {
                let (range, text) = match rest.ok_or(ParseError::Missing("cursor"))?.split_once(' ') {
                    Some((range, text)) => (range, text),
                    None => (rest.unwrap_or(""), ""),
                };
                let text = unescape(text, "escape")?;
                let cursor = parse_cursor(range, &text)?;
                Ok(Self::Preedit { text, cursor })
            }
            "soft-backspace" => no_more(words).map(|()| Self::SoftBackspace),
            "back" => {
                let signal = match words.next().ok_or(ParseError::Missing("signal"))? {
                    "start" => BackStep::Started,
                    "progress" => BackStep::Progressed({
                        let progress = number(words.next(), "progress")?;
                        if !(0.0..=1.0).contains(&progress) {
                            return Err(ParseError::Invalid("progress"));
                        }
                        progress
                    }),
                    "invoke" => BackStep::Invoked,
                    "cancel" => BackStep::Cancelled,
                    _ => return Err(ParseError::Invalid("signal")),
                };
                no_more(words)?;
                Ok(Self::Back(signal))
            }
            "link" => rest_of_line(rest, "url").map(Self::Link),
            "menu" => {
                let name = words.next().ok_or(ParseError::Missing("shortcut"))?;
                let shortcut = EditShortcut::ALL
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, s)| *s)
                    .ok_or(ParseError::Invalid("shortcut"))?;
                no_more(words)?;
                Ok(Self::Menu(shortcut))
            }
            "file-hover" => rest_of_line(rest, "path").map(|p| Self::FileHover(PathBuf::from(p))),
            "file-drop" => rest_of_line(rest, "path").map(|p| Self::FileDrop(PathBuf::from(p))),
            "file-open" => rest_of_line(rest, "path").map(|p| Self::FileOpen(PathBuf::from(p))),
            "file-hover-cancel" => no_more(words).map(|()| Self::FileHoverCancel),
            "quit" => no_more(words).map(|()| Self::Quit),
            _ => Err(ParseError::UnknownCommand),
        }
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
