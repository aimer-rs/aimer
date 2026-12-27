//! The part of the window the on-screen keyboard covers, and the widgets that
//! keep clear of it.
//!
//! A phone's software keyboard slides up *over* the application. Neither iOS
//! nor Android resizes an edge-to-edge surface for it, so a field near the
//! bottom of the window simply ends up underneath, where the user cannot see
//! what they type. The platform layer reports how tall the covered strip is
//! through [`set_keyboard_insets`], in logical pixels measured up from the
//! bottom edge of the window, and everything that has to stay visible asks for
//! it here.
//!
//! This is the counterpart of [`crate::safe_area`], and follows the same
//! contract: widgets that read the insets while building are rebuilt when they
//! change, and only those. The difference is how often it changes. The safe area
//! moves on a rotation; the keyboard moves on every frame of its own animation
//! on a platform that reports the animation, so a reader should be cheap to
//! rebuild — `aimer_container::KeyboardAvoiding` is, because it retains its
//! child.
//!
//! The strip is *not* reduced by the safe area. On a phone with a home
//! indicator the keyboard covers the indicator too, so the number reported is
//! the distance from the window's bottom edge to the keyboard's top edge. A
//! widget that already sits above the safe area subtracts what it has already
//! left free.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use crate::components::context::BuildConsumer;

/// The region the on-screen keyboard covers, in logical pixels.
///
/// Only the bottom edge is ever covered: a floating or undocked keyboard (an
/// iPad's) covers nothing the layout needs to avoid and is reported as
/// [`KeyboardInsets::HIDDEN`]. All-zero — the default — is the answer on a desktop,
/// on a device with a hardware keyboard, and whenever the keyboard is away.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use aimer_element::KeyboardInsets;
///
/// let shown = KeyboardInsets::new(336.0, Duration::from_millis(250));
///
/// assert!(shown.is_visible());
/// assert_eq!(shown.bottom, 336.0);
/// assert!(!KeyboardInsets::HIDDEN.is_visible());
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyboardInsets {
    /// Height of the strip along the bottom edge the keyboard covers.
    pub bottom: f32,
    /// How long the platform takes to bring the keyboard to this height.
    ///
    /// [`Duration::ZERO`] when the change is instant, or when the platform
    /// reports the animation frame by frame instead (Android) and each value is
    /// already the next step of it. A widget that animates its own response uses
    /// this as the length of the animation.
    pub duration: Duration,
}

impl KeyboardInsets {
    /// A window the keyboard does not cover.
    pub const HIDDEN: Self = Self {
        bottom: 0.0,
        duration: Duration::ZERO,
    };

    /// Creates insets from the covered height and the time the platform takes
    /// to reach it.
    ///
    /// A negative or non-finite height is treated as `0.0`: a platform that
    /// reports nonsense must not push content off the screen.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use aimer_element::KeyboardInsets;
    ///
    /// assert_eq!(KeyboardInsets::new(f32::NAN, Duration::ZERO).bottom, 0.0);
    /// assert_eq!(KeyboardInsets::new(-5.0, Duration::ZERO).bottom, 0.0);
    /// ```
    #[inline]
    pub fn new(bottom: f32, duration: Duration) -> Self {
        Self {
            bottom: if bottom.is_finite() && bottom > 0.0 {
                bottom
            } else {
                0.0
            },
            duration,
        }
    }

    /// Returns whether the keyboard covers any of the window.
    #[inline]
    pub fn is_visible(&self) -> bool {
        self.bottom > 0.0
    }

    /// Returns the height a widget has to leave free once `reserved` of it is
    /// already kept clear by something below the widget.
    ///
    /// A page padded by the home indicator's 34 px, under a 336 px keyboard,
    /// has 302 px left to give up; a page that is not padded gives up all 336.
    /// The answer is never negative.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use aimer_element::KeyboardInsets;
    ///
    /// let keyboard = KeyboardInsets::new(336.0, Duration::ZERO);
    ///
    /// assert_eq!(keyboard.bottom_beyond(34.0), 302.0);
    /// assert_eq!(keyboard.bottom_beyond(500.0), 0.0);
    /// ```
    #[inline]
    pub fn bottom_beyond(&self, reserved: f32) -> f32 {
        let reserved = if reserved.is_finite() { reserved.max(0.0) } else { 0.0 };
        (self.bottom - reserved).max(0.0)
    }
}

/// Address of this static is the dependency identity of the keyboard insets.
///
/// [`BuildConsumer::register_dependency`] keys on an address, so taking one
/// that no `Rc` can ever hand out keeps the insets from colliding with a
/// provider or with the safe area.
static KEYBOARD: u8 = 0;

#[inline]
fn identity() -> usize {
    &KEYBOARD as *const u8 as usize
}

aimer_tls::thread_local! {
    /// The insets the platform last reported.
    ///
    /// Held per thread because it is only ever written by the platform layer on
    /// the thread that owns the event loop, and only ever read by the widget
    /// tree on that same thread. There is one keyboard on a device, so unlike
    /// the safe area this is not kept per window.
    static CURRENT: Cell<KeyboardInsets> = const { Cell::new(KeyboardInsets::HIDDEN) };

    /// Every widget whose current build read the insets.
    static SUBSCRIBERS: RefCell<HashMap<u64, Weak<BuildConsumer>>> = RefCell::new(HashMap::new());
    static NEXT_SUBSCRIBER: Cell<u64> = const { Cell::new(0) };
}

/// Reads the insets the platform last reported.
///
/// Reading through this function registers nothing: a widget that has to follow
/// later changes reads it with
/// [`BuildContext::watch_keyboard_insets`](crate::base::BuildContext::watch_keyboard_insets)
/// instead.
///
/// # Examples
///
/// ```
/// use aimer_element::{KeyboardInsets, keyboard_insets};
///
/// // A platform that reports nothing leaves the whole window usable.
/// let _insets: KeyboardInsets = keyboard_insets();
/// ```
#[inline]
pub fn keyboard_insets() -> KeyboardInsets {
    CURRENT.with(Cell::get)
}

/// Reports the region the keyboard covers and rebuilds the widgets that follow
/// it.
///
/// Called by the platform layer when the keyboard appears, moves, or goes away.
/// Returns how many widgets were marked for rebuild, which tells the caller
/// whether the change is visible at all and so whether a frame is worth asking
/// for.
///
/// Only a change of height marks anything: platforms re-announce the same
/// keyboard on every layout pass, and a different animation length for the same
/// height changes nothing on screen. The new duration is still kept, for the
/// next widget to read.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use aimer_element::{KeyboardInsets, keyboard_insets, set_keyboard_insets};
///
/// set_keyboard_insets(KeyboardInsets::new(336.0, Duration::from_millis(250)));
/// assert_eq!(keyboard_insets().bottom, 336.0);
///
/// assert_eq!(set_keyboard_insets(keyboard_insets()), 0);
/// # set_keyboard_insets(KeyboardInsets::HIDDEN);
/// ```
pub fn set_keyboard_insets(insets: KeyboardInsets) -> usize {
    let previous = CURRENT.with(|current| current.replace(insets));
    if previous.bottom == insets.bottom {
        return 0;
    }
    if insets.is_visible() {
        // The keyboard takes room the focused field's caret may be sitting in;
        // the scrollable holding it brings the caret back above the keyboard.
        crate::caret_reveal::request_reveal();
    }
    // The page follows the keyboard also where no widget does.
    aimer_events::window::request_animation_frame();
    notify()
}

/// Marks every live follower, and drops the followers that have left the tree.
fn notify() -> usize {
    SUBSCRIBERS.with(|subscribers| {
        let mut notified = 0;
        subscribers.borrow_mut().retain(|_, consumer| {
            let Some(consumer) = consumer.upgrade() else {
                return false;
            };
            consumer.mark_needs_rebuild();
            notified += 1;
            true
        });
        notified
    })
}

/// Registers the widget currently building as a follower of the keyboard, to
/// be rebuilt whenever its height changes.
///
/// Repeated reads within one build cost a hash lookup and nothing more.
pub(crate) fn subscribe(consumer: &Rc<BuildConsumer>) {
    if !consumer.register_dependency(identity()) {
        return;
    }
    let id = NEXT_SUBSCRIBER.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    });
    SUBSCRIBERS.with(|subscribers| {
        subscribers.borrow_mut().insert(id, Rc::downgrade(consumer));
    });
    consumer.add_cleanup(move || {
        SUBSCRIBERS.with(|subscribers| {
            subscribers.borrow_mut().remove(&id);
        });
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn consumer() -> (Rc<BuildConsumer>, Rc<Cell<bool>>) {
        let dirty = Rc::new(Cell::new(false));
        (BuildConsumer::new(dirty.clone()), dirty)
    }

    fn keyboard(bottom: f32) -> KeyboardInsets {
        KeyboardInsets::new(bottom, Duration::from_millis(250))
    }

    /// The store is per thread and shared by every test on it.
    fn reset() {
        CURRENT.with(|current| current.set(KeyboardInsets::HIDDEN));
    }

    #[test]
    fn nonsense_from_the_platform_covers_nothing() {
        assert_eq!(keyboard(f32::NAN).bottom, 0.0);
        assert_eq!(keyboard(f32::INFINITY).bottom, 0.0);
        assert_eq!(keyboard(-12.0).bottom, 0.0);
        assert!(!keyboard(-12.0).is_visible());
    }

    #[test]
    fn a_real_height_is_kept_with_its_animation_length() {
        let insets = keyboard(336.0);

        assert!(insets.is_visible());
        assert_eq!(insets.bottom, 336.0);
        assert_eq!(insets.duration, Duration::from_millis(250));
    }

    #[test]
    fn what_something_below_already_reserves_is_not_given_up_twice() {
        let insets = keyboard(336.0);

        assert_eq!(insets.bottom_beyond(0.0), 336.0);
        assert_eq!(insets.bottom_beyond(34.0), 302.0);
        assert_eq!(insets.bottom_beyond(336.0), 0.0);
        assert_eq!(insets.bottom_beyond(900.0), 0.0, "never negative");
        assert_eq!(insets.bottom_beyond(f32::NAN), 336.0, "nonsense reserves nothing");
        assert_eq!(insets.bottom_beyond(-20.0), 336.0);
    }

    #[test]
    fn the_reported_insets_are_what_is_read_back() {
        reset();

        set_keyboard_insets(keyboard(300.0));

        assert_eq!(keyboard_insets(), keyboard(300.0));
        reset();
    }

    #[test]
    fn a_widget_that_read_the_insets_is_rebuilt_when_they_change() {
        reset();
        let (consumer, dirty) = consumer();
        subscribe(&consumer);

        let notified = set_keyboard_insets(keyboard(300.0));

        assert_eq!(notified, 1);
        assert!(dirty.get(), "the follower was not marked for rebuild");
        reset();
    }

    #[test]
    fn a_widget_that_ignored_the_insets_is_left_alone() {
        reset();
        let (_consumer, dirty) = consumer();

        set_keyboard_insets(keyboard(300.0));

        assert!(!dirty.get(), "a keyboard change rebuilt a widget that never asked");
        reset();
    }

    #[test]
    fn reporting_the_same_height_again_rebuilds_nothing() {
        reset();
        let (consumer, dirty) = consumer();
        set_keyboard_insets(keyboard(300.0));
        subscribe(&consumer);
        dirty.set(false);

        let notified = set_keyboard_insets(keyboard(300.0));

        assert_eq!(notified, 0);
        assert!(!dirty.get(), "a repeated announcement cost a rebuild");
        reset();
    }

    #[test]
    fn a_new_animation_length_for_the_same_height_is_kept_without_a_rebuild() {
        reset();
        let (consumer, dirty) = consumer();
        set_keyboard_insets(keyboard(300.0));
        subscribe(&consumer);
        dirty.set(false);

        let notified = set_keyboard_insets(KeyboardInsets::new(300.0, Duration::from_millis(400)));

        assert_eq!(notified, 0);
        assert!(!dirty.get());
        assert_eq!(keyboard_insets().duration, Duration::from_millis(400));
        reset();
    }

    #[test]
    fn the_keyboard_going_away_rebuilds_the_followers_too() {
        reset();
        let (consumer, dirty) = consumer();
        set_keyboard_insets(keyboard(300.0));
        subscribe(&consumer);
        dirty.set(false);

        let notified = set_keyboard_insets(KeyboardInsets::HIDDEN);

        assert_eq!(notified, 1);
        assert!(dirty.get());
        assert_eq!(keyboard_insets(), KeyboardInsets::HIDDEN);
        reset();
    }

    #[test]
    fn reading_the_insets_twice_in_one_build_registers_once() {
        let (consumer, _dirty) = consumer();
        let before = SUBSCRIBERS.with(|subscribers| subscribers.borrow().len());

        subscribe(&consumer);
        subscribe(&consumer);

        let after = SUBSCRIBERS.with(|subscribers| subscribers.borrow().len());
        assert_eq!(after - before, 1);
    }

    #[test]
    fn a_widget_dropped_from_the_tree_is_forgotten() {
        reset();
        let (consumer, _dirty) = consumer();
        subscribe(&consumer);
        let registered = SUBSCRIBERS.with(|subscribers| subscribers.borrow().len());
        drop(consumer);

        set_keyboard_insets(keyboard(300.0));

        let remaining = SUBSCRIBERS.with(|subscribers| subscribers.borrow().len());
        assert!(remaining < registered);
        reset();
    }
}
