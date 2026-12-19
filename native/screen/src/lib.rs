//! The screen the application is shown on: how the window and the device are
//! turned, and where and how far a foldable device bends.
//!
//! [`MediaQuery`] is how a widget asks. It answers five different questions, and
//! a widget is rebuilt only when the answer to the one it asked changes:
//!
//! | Question | Reads | Rebuilt when |
//! |----------|-------|--------------|
//! | How big is the window? | [`MediaQuery::of`], [`MediaQuery::select`] | the window is resized, or moves to another display |
//! | Is the window portrait or landscape? | [`MediaQuery::orientation_of`] | the window flips shape |
//! | Which way is the *device* turned? | [`MediaQuery::device_orientation_of`] | the device is rotated |
//! | Where are the folds and hinges? | [`MediaQuery::display_features_of`], [`MediaQuery::panes_of`] | a foldable is opened, closed or half opened |
//! | How far open is the hinge? | [`MediaQuery::hinge_of`] | the hinge moves |
//!
//! The window's shape and the device's orientation are different things. A phone
//! held sideways in split-screen shows a portrait window; a desktop window has a
//! shape and no rotation at all.
//!
//! Availability: macOS, iOS, Android 7+, Windows, Linux, Web
//!
//! # Where each answer comes from
//!
//! | Platform | Device orientation | Folds and hinges | Hinge angle |
//! |----------|--------------------|------------------|-------------|
//! | iOS 27.1+ | `UIDevice.orientation` (main thread) | `UIView.reservedRegions` division regions | `UIHingeInteraction` |
//! | iOS before 27.1 | `UIDevice.orientation` (main thread) | none | none |
//! | Android | `Display.getRotation()` over JNI | Jetpack WindowManager, through `ScreenBridge.kt` | none |
//! | Web | `screen.orientation.type` | none | none |
//! | macOS, Windows, Linux | none (`None`) | none | none |
//!
//! The platform host calls [`refresh`] when the window changes shape, which is
//! how a rotation reaches an application, and [`apply_pending`] when a platform
//! reports a fold from a callback of its own (Android, and iOS for the hinge,
//! which also needs [`set_change_waker`]). Nothing is polled per frame.
//!
//! # The on-screen keyboard
//!
//! A phone's software keyboard slides over the window instead of resizing it.
//! [`KeyboardInsets`] says how tall the covered strip along the bottom is, in
//! logical pixels, and `ctx.watch_keyboard_insets()` rebuilds a widget when it
//! changes; `aimer_container::KeyboardAvoiding` is the widget that gives the
//! strip up. [`observe_keyboard`] subscribes to the platform once, after the
//! window exists.
//!
//! | Platform | Reported from |
//! |----------|---------------|
//! | iOS | `UIKeyboardWillChangeFrameNotification`, with the animation length |
//! | Android | `AimerActivity.kt`, once per frame of the keyboard's own animation |
//! | Web | `window.visualViewport` against the layout viewport |
//! | Desktop | nothing (no software keyboard) |
//!
//! # Folds and hinges
//!
//! A [`DisplayFeature`] is a hinge (it hides the content under it, as on the
//! Microsoft Surface Duo) or a fold (a bend in a continuous display). Where one
//! divides the window, [`split_panes`] and [`MediaQuery::panes_of`] give the two
//! usable areas to lay out independently.
//!
//! On iOS the fold comes from the *division* regions UIKit reserves in the key
//! window, and the angle from a `UIHingeInteraction` installed on that window
//! (both need iOS 27.1; on an older system the classes are absent and the app
//! sees no features). The angle is a [`HingeState`] in radians, read through
//! [`MediaQuery::hinge_of`]; it is separate from the features so that a layout
//! is not rebuilt for every degree.
//!
//! On Android the features come from `android/ScreenBridge.kt` in this crate:
//! copy it into the app's `com.aimer` package, add `androidx.window:window` and
//! `androidx.window:window-java` to its dependencies, and call
//! `ScreenBridge.attach(this)` from the activity's `onCreate`. Without that the
//! app runs normally and sees no features.
//!
//! # Examples
//!
//! ```
//! use aimer_screen::{Bounds, DisplayFeature, FoldState, split_panes};
//!
//! // A hinge down the middle of a dual-screen phone, 2784 x 1800 logical pixels.
//! let hinge = DisplayFeature {
//!     bounds: Bounds::new(1350.0, 0.0, 1434.0, 1800.0),
//!     occludes: true,
//!     state: FoldState::HalfOpened,
//!     separating: true,
//! };
//!
//! let panes = split_panes(2784.0, 1800.0, &[hinge]).expect("the hinge divides the window");
//! assert_eq!(panes.first.right, 1350.0);
//! assert_eq!(panes.second.left, 1434.0);
//! ```

#[cfg(target_os = "android")]
mod android_screen;
mod display_feature;
mod hinge;
mod keyboard_frame;
mod media_query;
#[cfg(target_os = "ios")]
mod ios_screen;
mod orientation;
mod reserved_region;
mod screen_inbox;
mod screen_state;
#[cfg(target_arch = "wasm32")]
mod web_screen;
mod wire;

#[cfg(target_os = "android")]
use android_screen as platform;
#[cfg(target_os = "ios")]
use ios_screen as platform;
#[cfg(target_arch = "wasm32")]
use web_screen as platform;

/// Desktop computers do not rotate.
#[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
mod platform {
    pub(super) fn device_orientation() -> Option<crate::DeviceOrientation> {
        None
    }
}

/// Asks the platform which way the device is turned and records the answer.
///
/// Returns how many widgets were marked for rebuild. The platform host calls
/// this when the window changes shape — on a phone, a rotation arrives as a
/// resize — and once at start-up; it is one query, not a poll. An answer of
/// "unknown" (a device lying flat, a desktop) leaves the last known orientation
/// alone rather than erasing it.
///
/// Call it on the thread that owns the widget tree. On iOS that must be the main
/// thread, which is the only one UIKit answers on.
pub fn refresh() -> usize {
    let orientation = match platform::device_orientation() {
        Some(orientation) => set_device_orientation(Some(orientation)),
        None => 0,
    };
    // Where a foldable bends is asked at the same moments: opening the device
    // reaches the app as a resize.
    #[cfg(target_os = "ios")]
    let folds = platform::refresh_folds();
    #[cfg(not(target_os = "ios"))]
    let folds = 0;
    orientation + folds
}

/// Starts reporting the on-screen keyboard where the platform tells the
/// application about it from a callback of its own.
///
/// iOS posts a notification, and the browser's visual viewport resizes; both are
/// subscribed to here, once, after the window exists. Android reports from
/// `AimerActivity.kt` and needs nothing from here, and a desktop has no software
/// keyboard to report. Repeated calls are ignored. Call it on the thread that
/// owns the widget tree; on iOS that must be the main thread.
pub fn observe_keyboard() {
    #[cfg(any(target_os = "ios", target_arch = "wasm32"))]
    platform::observe_keyboard();
}

pub use display_feature::{
    Bounds, DisplayFeature, DisplayFeatureKind, FoldState, Panes, Posture, split_panes,
};
pub use aimer_widget::{KeyboardInsets, keyboard_insets, set_keyboard_insets};
pub use hinge::{HingeState, HingeStatus};
pub use media_query::MediaQuery;
pub use orientation::{DeviceOrientation, Orientation};
pub use screen_inbox::{
    apply_pending, post_device_orientation, post_display_features, post_hinge, post_keyboard_insets,
    set_change_waker,
};
pub use screen_state::{
    device_orientation, display_features, hinge, set_device_orientation, set_display_features,
    set_hinge,
};
pub use wire::decode_display_features;
