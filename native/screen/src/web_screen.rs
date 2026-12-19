//! The browser, from `screen.orientation.type`.
//!
//! The Screen Orientation API names the screen's position as primary or
//! secondary rather than by direction; [`DeviceOrientation`] documents how those
//! map. A browser without the API, or a window that does not exist, reports
//! nothing.

use std::cell::Cell;
use std::time::Duration;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Event, OrientationType, VisualViewport};

use crate::keyboard_frame::{insets, viewport_overlap};
use crate::{DeviceOrientation, set_keyboard_insets};

std::thread_local! {
    /// Whether the viewport listeners are installed. The browser is
    /// single-threaded, which is why this is thread-local and not atomic.
    static OBSERVING_KEYBOARD: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn device_orientation() -> Option<DeviceOrientation> {
    let screen = web_sys::window()?.screen().ok()?;
    let kind = match screen.orientation().type_().ok()? {
        OrientationType::PortraitPrimary => "portrait-primary",
        OrientationType::PortraitSecondary => "portrait-secondary",
        OrientationType::LandscapePrimary => "landscape-primary",
        OrientationType::LandscapeSecondary => "landscape-secondary",
        _ => return None,
    };
    DeviceOrientation::from_screen_orientation_type(kind)
}

/// Starts reporting the on-screen keyboard, once.
///
/// A mobile browser does not resize the page for its keyboard: the *layout*
/// viewport (`window.innerHeight`) keeps its height while the *visual* viewport
/// (`window.visualViewport`) shrinks to what is left visible. The difference is
/// the strip the keyboard covers (see [`viewport_overlap`]), re-read when the
/// visual viewport resizes or scrolls. A browser without the API reports
/// nothing, and the page stays fully usable, which is what it is.
///
/// The browser animates the keyboard itself and reports no length, so the
/// change is reported as instant. Everything happens on the one thread the page
/// has, so the insets are applied in place instead of through the inbox.
pub(super) fn observe_keyboard() {
    if OBSERVING_KEYBOARD.get() {
        return;
    }
    let Some(viewport) = web_sys::window().and_then(|window| window.visual_viewport()) else {
        return;
    };
    OBSERVING_KEYBOARD.set(true);
    report_keyboard(&viewport);

    let reporter = viewport.clone();
    let listener = Closure::<dyn FnMut(Event)>::new(move |_: Event| report_keyboard(&reporter));
    let callback = listener.as_ref().unchecked_ref();
    for name in ["resize", "scroll"] {
        let _ = viewport.add_event_listener_with_callback(name, callback);
    }
    // The listener lives as long as the document does, so the closure is handed
    // to the browser rather than kept and dropped.
    listener.forget();
}

fn report_keyboard(viewport: &VisualViewport) {
    let Some(layout_height) = web_sys::window()
        .and_then(|window| window.inner_height().ok())
        .and_then(|height| height.as_f64())
    else {
        return;
    };
    let overlap = viewport_overlap(
        layout_height,
        viewport.height(),
        viewport.offset_top(),
        viewport.scale(),
    );
    if set_keyboard_insets(insets(f64::from(overlap), Duration::ZERO)) > 0 {
        aimer_events::window::request_animation_frame();
    }
}
