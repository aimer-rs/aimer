use std::path::PathBuf;

use crate::model::{
    KeyAction, Modifiers, NamedKey, PointerButton, PressureStage, ScrollDeltaKind, TouchPhase, WindowAction, WindowEdge,
};

/// An editing shortcut the application menu offers, delivered without a menu.
///
/// On macOS the menu bar claims `Cmd`+`C` before the window sees it and hands it
/// back as a [`MenuShortcut`]; this is that hand-back, so a driver can copy,
/// paste or undo whatever has focus on any platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditShortcut {
    /// `Cmd`/`Ctrl`+`Z`.
    Undo,
    /// `Cmd`/`Ctrl`+`Shift`+`Z`.
    Redo,
    /// `Cmd`/`Ctrl`+`X`.
    Cut,
    /// `Cmd`/`Ctrl`+`C`.
    Copy,
    /// `Cmd`/`Ctrl`+`V`.
    Paste,
    /// `Cmd`/`Ctrl`+`A`.
    SelectAll,
}

impl EditShortcut {
    pub(crate) const ALL: [(&'static str, Self); 6] = [
        ("undo", Self::Undo),
        ("redo", Self::Redo),
        ("cut", Self::Cut),
        ("copy", Self::Copy),
        ("paste", Self::Paste),
        ("select-all", Self::SelectAll),
    ];
}

/// One step of the system's back.
///
/// Android's predictive back reports a gesture in pieces: it starts, may
/// progress, and then is invoked or cancelled. A plain back is just
/// [`Invoked`](Self::Invoked).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BackStep {
    /// The user started the back gesture.
    Started,
    /// How far the gesture has gone, from `0.0` to `1.0`.
    Progressed(f32),
    /// The gesture completed, or a plain back was pressed.
    Invoked,
    /// The user let go without completing the gesture.
    Cancelled,
}

/// The longest a glide may take, in milliseconds. A client gives up waiting for
/// the reply to a command after five seconds.
pub const MAX_GLIDE_MILLIS: u32 = 3000;

/// The longest wait between two events of a trackpad scroll, in milliseconds.
/// Past it the receiving side no longer reads the stream as a trackpad.
pub const MAX_STEP_MILLIS: u32 = 19;

/// The widest a screenshot may be asked to be, in pixels. Wider is a typo.
pub const MAX_SCREENSHOT_WIDTH: u32 = 16_384;

/// The most bytes a screenshot reply may carry. A picture that encodes to more is
/// refused, with advice on making it smaller, instead of being sent.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// The most bytes a widget tree reply may carry.
pub const MAX_TREE_BYTES: usize = 16 * 1024 * 1024;

/// One synthetic input event that can be sent to a running application.
///
/// Positions and deltas are in **logical pixels** in window coordinates, the
/// same space the platform bridges report in. Every float in a command that
/// came from [`Command::parse`](crate::Command::parse) is finite.
///
/// Every event a person or the system can cause from outside the process has a
/// command. What is left out is not input: focus changes, the drag-over events
/// between in-app widgets, and the revisioned mirror of a native text editor
/// are all produced by the framework in response to input, and the frame,
/// render and window wake-ups are its own bookkeeping.
///
/// # Examples
///
/// ```
/// use aimer_prendre::Command;
///
/// let click: Vec<Command> = ["down 10 20", "up 10 20"]
///     .iter()
///     .map(|line| line.parse().expect("valid command"))
///     .collect();
/// assert_eq!(click.len(), 2);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// The mouse moved to `(x, y)` while `modifiers` were held.
    PointerMove { x: f32, y: f32, modifiers: Modifiers },
    /// `button` went down at `(x, y)` while `modifiers` were held.
    PointerDown {
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: Modifiers,
    },
    /// `button` came up at `(x, y)` while `modifiers` were held.
    PointerUp {
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: Modifiers,
    },
    /// `button` went down where the injected mouse is now, while `modifiers` were
    /// held. The server fills in the position — the end of a glide in progress,
    /// waited for, or wherever the last injected mouse event left it — and
    /// replies with an error if the mouse has not been placed yet. Handed to
    /// [`Command::deliver`] directly, which has no mouse to ask, it does nothing.
    PointerDownHere {
        button: PointerButton,
        modifiers: Modifiers,
    },
    /// `button` came up where the injected mouse is now; see
    /// [`Command::PointerDownHere`].
    PointerUpHere {
        button: PointerButton,
        modifiers: Modifiers,
    },
    /// The mouse left the window.
    PointerLeave,
    /// The mouse glides to `(x, y)` instead of appearing there, and the command
    /// replies at once while it is still on its way.
    ///
    /// The server steers the injected mouse toward the target as ordinary moves,
    /// easing out of the start and into the end, so whatever lies between sees it
    /// pass — a hover starts and ends — and a viewer can follow it. A second
    /// glide sent mid-flight retargets it: the mouse keeps its velocity and turns
    /// toward the new target at a limited rate, in an arc, as a hand does.
    /// `millis` is about how long a glide takes, from 1 to [`MAX_GLIDE_MILLIS`];
    /// without it the time follows the distance. With nowhere to glide from,
    /// because nothing has been injected yet, it is a single move. Handed to
    /// [`Command::deliver`] directly, which has no time to spend, it is that
    /// single move too.
    PointerGlide {
        x: f32,
        y: f32,
        millis: Option<u32>,
        modifiers: Modifiers,
    },
    /// Scrolls by `(dx, dy)` pixels the way a trackpad does, smoothly, at the
    /// mouse's current position, and replies when the swipe is over.
    ///
    /// Where [`Command::Scroll`] is one event — a wheel pulse the app turns into a
    /// quick burst — this is a swipe: the server sends a steady stream of small
    /// pixel deltas, eased so it starts and ends gently, bracketed by a start and
    /// an end that stand for the finger landing and lifting. `millis` is about how
    /// long it takes, from 1 to [`MAX_GLIDE_MILLIS`]; without it the time follows
    /// the distance. `every` is how many milliseconds pass between two events,
    /// from 1 to [`MAX_STEP_MILLIS`]; without it, 12. A negative `dy` scrolls down: the content moves up. Handed to
    /// [`Command::deliver`] directly, which has no time to spend, it is one pixel
    /// scroll of the whole distance.
    TrackpadScroll {
        dx: f32,
        dy: f32,
        millis: Option<u32>,
        every: Option<u32>,
        modifiers: Modifiers,
    },
    /// Drags an edge or a corner of the window by `(dx, dy)` logical pixels,
    /// smoothly, as a person resizes it, and replies when the drag is over.
    ///
    /// The distances are how far the pointer travels, so dragging the east edge
    /// right by 120 widens the window by 120 and dragging the west edge right by
    /// 120 narrows it by 120 and moves the window with it: the side opposite the
    /// held edge never moves. An edge moves along one axis, so the other
    /// distance must be zero; a corner moves along both. The server sends the
    /// window a steady stream of intermediate sizes, eased so it starts and ends
    /// gently, so the app lays out at every step instead of once at the end.
    /// `millis` is about how long it takes, from 1 to [`MAX_GLIDE_MILLIS`];
    /// without it the time follows the distance. Only a desktop window can be
    /// resized, and the platform may refuse, for a window that is maximized or
    /// fixed in size. Handed to [`Command::deliver`] directly, which has no time
    /// to spend, it is the whole distance at once.
    ResizeWindow {
        edge: WindowEdge,
        dx: f32,
        dy: f32,
        millis: Option<u32>,
    },
    /// One step of a window edge drag, at a distance from where the edge was
    /// grabbed: what [`Command::ResizeWindow`] is made of, as `move` is to `glide`.
    ///
    /// `(dx, dy)` is the pointer's travel **since the grab**, not since the last
    /// step. [`TouchPhase::Started`] grabs the edge, which takes note of the
    /// window's size and position, [`Moved`](TouchPhase::Moved) resizes from
    /// there, and [`Ended`](TouchPhase::Ended) resizes one last time and lets go.
    /// A step with no grab before it grabs first, so a lone `Ended` is a whole
    /// drag at once. `Cancelled` is read as `Ended`: a window that was resized
    /// stays resized.
    ResizeStep {
        edge: WindowEdge,
        dx: f32,
        dy: f32,
        phase: TouchPhase,
    },
    /// Maximizes, minimizes or brings back the window, as its title-bar buttons do.
    ///
    /// The window input goes to is the one changed. Only a desktop window has
    /// these states; elsewhere it does nothing. The platform animates the change
    /// itself and may refuse it, for a window that cannot be resized. A minimized
    /// window gets no input a person could send, so
    /// [`Unminimize`](WindowAction::Unminimize) is how it comes back.
    Window(WindowAction),
    /// Types `text` one keystroke at a time at a human pace, and replies when the
    /// last one is in.
    ///
    /// Where [`Command::Text`] is one edit — the whole string lands at once, as an
    /// input method's commit does — this is a hand at the keys: each character is
    /// its own commit, the rhythm is uneven, there is a breath after a word and a
    /// longer one after a sentence. `millis` is about how long all of it takes,
    /// from 1 to [`MAX_GLIDE_MILLIS`]; without it the time follows the length, and
    /// a text too long to type at that pace in [`MAX_GLIDE_MILLIS`] is typed
    /// faster, every character still sent. Handed to [`Command::deliver`]
    /// directly, which has no time to spend, it is one commit of the whole text.
    Typing { text: String, millis: Option<u32> },
    /// Asks for a snapshot of the widget tree as the next frame leaves it.
    ///
    /// Like [`Command::Screenshot`] it is a question, answered to the connection
    /// that asked and not delivered to the app:
    /// [`Client::tree`](crate::Client::tree) reads the answer.
    Tree,
    /// Asks for a picture of the window, which is the reply and not an input.
    ///
    /// The reply is `ok image MIME LENGTH WIDTH HEIGHT SCALE` on one line, then
    /// exactly `LENGTH` bytes of the picture. `SCALE` is how many of the picture's
    /// pixels make a logical pixel of the window, so a point in the picture can be
    /// found in the window's own coordinates.
    ///
    /// `width` is the widest the picture may be. Without it the picture is made
    /// the window's *logical* width, so a point in it is a point that can be
    /// clicked; `0` keeps the real pixels. `jpeg` is a quality from 1 to 100 for a
    /// much smaller JPEG; without it the picture is a lossless PNG.
    Screenshot { width: Option<u32>, jpeg: Option<u8> },
    /// Waits until the mouse has finished gliding, then replies.
    ///
    /// A `glide` replies at once and the mouse is still on its way, so a command
    /// that acts *at* the mouse — a scroll — sends this first. `move`, `down` and
    /// `up` carry a position, and wait for the mouse by themselves. Replies with
    /// an error if the mouse has not arrived within a few seconds.
    Settle,
    /// A scroll by `(dx, dy)`: pixels, or wheel steps for [`ScrollDeltaKind::Line`].
    ///
    /// `phase` is where the scroll is in its gesture, as a trackpad reports it;
    /// a plain wheel only ever moves.
    Scroll {
        dx: f32,
        dy: f32,
        kind: ScrollDeltaKind,
        phase: TouchPhase,
        modifiers: Modifiers,
    },
    /// A finger `id` touched down, moved, or lifted at `(x, y)`.
    ///
    /// `phase` is never [`TouchPhase::Cancelled`]; that is [`Command::TouchCancel`].
    Touch { phase: TouchPhase, id: u64, x: f32, y: f32 },
    /// The system took the touch away; the framework cancels every press.
    TouchCancel,
    /// A pinch anchored at `(x, y)` that changed the scale by `delta`, as a
    /// fraction: `0.1` grows the content by 10 %.
    Pinch {
        x: f32,
        y: f32,
        delta: f32,
        phase: TouchPhase,
    },
    /// A rotation anchored at `(x, y)` by `delta` radians, clockwise positive.
    Rotate {
        x: f32,
        y: f32,
        delta: f32,
        phase: TouchPhase,
    },
    /// A multi-finger pan anchored at `(x, y)` that moved by `(dx, dy)`.
    Pan {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        phase: TouchPhase,
    },
    /// A trackpad smart zoom (two-finger double tap) at `(x, y)`.
    SmartZoom { x: f32, y: f32 },
    /// The pressure of a press on a Force Touch trackpad at `(x, y)`: how hard, from `0` to `1`, and what stage of the press
    /// that is. A force click is a press that reaches [`PressureStage::Force`].
    Pressure {
        x: f32,
        y: f32,
        pressure: f32,
        stage: PressureStage,
    },
    /// A named key changed state.
    Key {
        key: NamedKey,
        action: KeyAction,
        modifiers: Modifiers,
    },
    /// Text committed as one edit, exactly like an IME commit.
    Text(String),
    /// Text an input method is still composing; empty text ends the composition.
    ///
    /// `cursor` is the byte range of the active segment inside `text`.
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    /// The soft keyboard's backspace, which reaches the focused field without
    /// being a key event.
    SoftBackspace,
    /// A step of the system's back: Android's predictive back, or a plain back.
    Back(BackStep),
    /// The app was opened with a link, such as a deep link or a universal link.
    Link(String),
    /// An editing shortcut handed back from the menu bar.
    Menu(EditShortcut),
    /// A file drag entered the window carrying this path.
    FileHover(PathBuf),
    /// The file drag left the window without dropping.
    FileHoverCancel,
    /// The file drag was released over the window.
    FileDrop(PathBuf),
    /// The application was asked to open this file: dropped on its icon, chosen
    /// with "Open With", or double-clicked in a file manager. Unlike
    /// [`Command::FileDrop`] it has no position and no window under it; the app's
    /// registered file handlers take it, or it waits for the first to register.
    FileOpen(PathBuf),
    /// The process was asked to quit, as `SIGTERM` would: the loop exits in an
    /// orderly way and the app's services are told.
    Quit,
}
