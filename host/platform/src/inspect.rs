//! A request for a snapshot of the widget tree, and how the app answers it.
//!
//! The element tree belongs to the UI thread, so anything else — a debugging
//! server, a test — files a request here and waits. The application checks
//! [`is_pending`], one atomic load, at the end of every frame, and answers with
//! [`Pending::complete`]. This is the shape of [`crate::capture`].
//!
//! Only a debug build answers: a release build never starts the server that files
//! requests, and a request made by its own code gets [`Error::TimedOut`].

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use aimer_inspect::{Bounds, Node, Status, Tree};

/// Why a tree could not be had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No event loop is running.
    NoWindow,
    /// No frame ended in time: the window may be hidden or minimised.
    TimedOut,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoWindow => "the app has no window drawing yet",
            Self::TimedOut => "no frame was drawn in time: is the window visible?",
        })
    }
}

impl std::error::Error for Error {}

/// What the asker receives: a tree shared with everyone who asked at once.
pub type Reply = Result<Arc<Tree>, Error>;

/// An inspector is connected.
static WATCHED: AtomicBool = AtomicBool::new(false);
/// The element to draw a box over, `0` for none.
static HIGHLIGHT: AtomicU64 = AtomicU64::new(0);
/// The element under the pointer while picking, `0` for none.
static HOVER: AtomicU64 = AtomicU64::new(0);
static PICKING: AtomicBool = AtomicBool::new(false);
static PICKED: AtomicU64 = AtomicU64::new(0);
static PICKS: AtomicU64 = AtomicU64::new(0);
static REVISION: AtomicU64 = AtomicU64::new(0);

/// Whether an inspector is connected. One atomic load: the app does nothing
/// else for an inspector while this is `false`.
#[inline]
pub fn is_watched() -> bool {
    WATCHED.load(Ordering::Acquire)
}

/// Says whether an inspector is connected. The first one starts picking; when
/// the last one leaves, the highlight, picking and the timing of frames leave
/// with it.
pub fn set_watched(watched: bool) {
    let was = WATCHED.swap(watched, Ordering::AcqRel);
    if !watched {
        set_highlight(None);
        set_picking(false);
        crate::frames::set_recording(false);
    } else if !was {
        set_picking(true);
    }
}

/// The element an inspector wants a box over.
#[inline]
pub fn highlight() -> Option<u64> {
    Some(HIGHLIGHT.load(Ordering::Acquire)).filter(|&element| element != 0)
}

/// Puts the box over `element`, or takes it away, whatever the pointer is over.
/// See [`wake`].
pub fn set_highlight(element: Option<u64>) {
    HIGHLIGHT.store(element.unwrap_or(0), Ordering::Release);
    set_hover(None);
}

/// The element under the pointer while picking. Its box stands in for the
/// highlighted one until the pointer leaves.
#[inline]
pub fn hover() -> Option<u64> {
    Some(HOVER.load(Ordering::Acquire)).filter(|&element| element != 0)
}

/// Says what the pointer is over while picking.
pub fn set_hover(element: Option<u64>) {
    HOVER.store(element.unwrap_or(0), Ordering::Release);
}

/// Whether the app's presses pick elements instead of acting on them.
#[inline]
pub fn is_picking() -> bool {
    PICKING.load(Ordering::Acquire)
}

/// Starts or stops picking. See [`wake`].
pub fn set_picking(picking: bool) {
    PICKING.store(picking, Ordering::Release);
    if !picking {
        set_hover(None);
    }
}

/// Takes `element` as the one picked: it is counted and highlighted.
pub fn record_pick(element: u64) {
    set_highlight(Some(element));
    PICKED.store(element, Ordering::Release);
    // After the element, so whoever sees the count sees which.
    PICKS.fetch_add(1, Ordering::AcqRel);
}

/// Notes that the widgets were built or laid out again, so a tree read before
/// is out of date.
pub fn note_change() {
    REVISION.fetch_add(1, Ordering::AcqRel);
}

/// How things stand, for an inspector to poll. Callable from any thread, and
/// draws nothing.
pub fn status() -> Status {
    let picks = PICKS.load(Ordering::Acquire);
    Status {
        revision: REVISION.load(Ordering::Acquire),
        picks,
        picked: Some(PICKED.load(Ordering::Acquire)).filter(|&element| element != 0),
        picking: is_picking(),
    }
}

/// Asks the app for a frame, to draw what an inspector changed.
pub fn wake() {
    if let Some(proxy) = crate::EVENT_PROXY.get() {
        // A loop that has ended has nothing left to draw.
        let _ = proxy.send_event(crate::AimerNativePlatformEvent::InspectRequested);
    }
}

static WAITING: Mutex<Vec<Sender<Reply>>> = Mutex::new(Vec::new());
static PENDING: AtomicBool = AtomicBool::new(false);

/// Files a request, and returns where the answer will arrive.
///
/// This does not wake anything: use [`request_and_wake`] unless a frame is known
/// to be coming.
pub fn request() -> Receiver<Reply> {
    let (tx, rx) = mpsc::channel();
    WAITING.lock().expect("inspect mutex poisoned").push(tx);
    PENDING.store(true, Ordering::Release);
    rx
}

/// Files a request and wakes the event loop to answer it.
///
/// With no event loop running the answer is [`Error::NoWindow`] at once.
pub fn request_and_wake() -> Receiver<Reply> {
    let reply = request();
    match crate::EVENT_PROXY.get() {
        Some(proxy)
            if proxy
                .send_event(crate::AimerNativePlatformEvent::InspectRequested)
                .is_ok() => {}
        _ => {
            if let Some(pending) = take_pending() {
                pending.fail(Error::NoWindow);
            }
        }
    }
    reply
}

/// Wakes the app and waits up to `timeout` for its tree.
///
/// Call this from any thread but the UI thread, which is the one that answers.
///
/// # Errors
///
/// [`Error::NoWindow`] with no event loop running, and [`Error::TimedOut`] when
/// no frame ended within `timeout`.
pub fn snapshot(timeout: Duration) -> Reply {
    request_and_wake().recv_timeout(timeout).unwrap_or(Err(Error::TimedOut))
}

/// Whether someone is waiting for a tree. One atomic load, cheap enough for
/// every frame.
#[inline]
pub fn is_pending() -> bool {
    PENDING.load(Ordering::Acquire)
}

/// The requests waiting for a tree, taken so that one collection answers them.
pub struct Pending {
    senders: Vec<Sender<Reply>>,
}

/// Takes every waiting request, or `None` if nobody is waiting.
pub fn take_pending() -> Option<Pending> {
    let mut waiting = WAITING.lock().expect("inspect mutex poisoned");
    if waiting.is_empty() {
        return None;
    }
    PENDING.store(false, Ordering::Release);
    Some(Pending {
        senders: std::mem::take(&mut *waiting),
    })
}

impl Pending {
    /// Answers everyone waiting with `tree`, shared between them.
    pub fn complete(self, tree: Tree) {
        let shared = Arc::new(tree);
        for sender in self.senders {
            // A requester that gave up has dropped its end: nothing to tell it.
            let _ = sender.send(Ok(Arc::clone(&shared)));
        }
    }

    /// Answers everyone waiting that there will be no tree, and why.
    pub fn fail(self, error: Error) {
        for sender in self.senders {
            let _ = sender.send(Err(error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slot is process-wide and `cargo test` runs tests in one process.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn drain() {
        if let Some(pending) = take_pending() {
            pending.fail(Error::NoWindow);
        }
    }

    #[test]
    fn everyone_waiting_gets_the_same_tree_and_it_is_taken_once() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        drain();
        assert!(!is_pending());
        let (first, second) = (request(), request());
        assert!(is_pending());
        take_pending().expect("pending").complete(Tree::default());
        assert!(!is_pending() && take_pending().is_none());
        let first = first.recv().expect("answered").expect("a tree");
        let second = second.recv().expect("answered").expect("a tree");
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn a_pick_is_counted_and_highlighted_and_picking_goes_on() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_watched(true);
        set_picking(true);
        assert!(is_picking() && status().picking);
        let picks = status().picks;

        record_pick(12);

        let now = status();
        assert_eq!((now.picks, now.picked, now.picking), (picks + 1, Some(12), true));
        assert_eq!(highlight(), Some(12));
        set_watched(false);
    }

    #[test]
    fn what_an_inspector_set_is_dropped_when_it_leaves() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_watched(true);
        set_highlight(Some(3));
        set_picking(true);
        assert_eq!((is_watched(), highlight(), is_picking()), (true, Some(3), true));

        set_watched(false);

        assert_eq!((is_watched(), highlight(), is_picking()), (false, None, false));
    }

    #[test]
    fn an_inspector_starts_picking_when_it_connects_and_not_again_while_connected() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_watched(false);
        set_watched(true);
        assert!(is_picking());

        set_picking(false);
        // Another inspector joins the first.
        set_watched(true);
        assert!(!is_picking(), "what was turned off stays off");
        set_watched(false);
    }

    #[test]
    fn choosing_a_box_or_ending_picking_drops_the_one_under_the_pointer() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_watched(true);
        set_hover(Some(4));
        set_highlight(Some(3));
        assert_eq!(hover(), None);

        set_hover(Some(4));
        set_picking(false);
        assert_eq!((hover(), highlight()), (None, Some(3)));
        set_watched(false);
    }

    #[test]
    fn a_change_moves_the_revision() {
        let before = status().revision;
        note_change();
        assert!(status().revision > before);
    }

    #[test]
    fn with_no_event_loop_the_answer_comes_at_once() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        drain();
        assert_eq!(snapshot(Duration::from_secs(5)).unwrap_err(), Error::NoWindow);
    }
}
