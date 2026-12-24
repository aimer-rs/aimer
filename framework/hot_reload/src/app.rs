//! What the app says about itself: its `main`, or the functions that take its place.
use crate::{
    reload::{find, run},
    root,
    source::say,
};
use aimer_quiver::capture::{Captured, capture_app};
use aimer_quiver::{AimerApp, WindowAttr};
use aimer_widget::AnyWidget;
use std::any::Any;
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

aimer_tls::thread_local! {
    /// The widget `main` wanted to show, until the root shows it.
    static WIDGET: RefCell<Option<AnyWidget>> = const { RefCell::new(None) };
    /// What the app's setup returned, which lives as long as the app.
    static KEPT: RefCell<Vec<Box<dyn Any>>> = const { RefCell::new(vec![]) };
}

/// Runs the app's `main`, which hands over its application instead of starting it. `None` without a `main`.
fn main() -> Option<Result<Captured, String>> {
    let id = find::<()>("main")?;
    // The message of a panic was shown when it happened.
    let captured = catch_unwind(AssertUnwindSafe(|| capture_app(|| run::<()>(id))));
    Some(match captured {
        Ok(Some(captured)) => Ok(captured),
        Ok(None) => Err("`main` ended without starting an `AimerApp`".into()),
        Err(_) => Err("`main` panicked".into()),
    })
}
fn setup(hooks: Vec<Box<dyn FnOnce() -> Box<dyn Any>>>) {
    for hook in hooks {
        let kept = hook();
        KEPT.with_borrow_mut(|k| k.push(kept))
    }
}
/// Prepares an app that was just loaded, before there is a window. `app` holds what the app says nothing about.
pub(crate) fn begin(app: AimerApp) -> Result<AimerApp, String> {
    if let Some(captured) = main() {
        let captured = captured?;
        WIDGET.set(Some(captured.widget));
        let hooks = captured.startup_hooks;
        return Ok(captured.app.setup(move || setup(hooks)));
    }
    if let Some(id) = find::<()>("setup") {
        run::<()>(id)
    }
    Ok(match find::<WindowAttr>("window") {
        Some(id) => app.window(run(id)),
        None => app,
    })
}
/// Prepares an app that was just loaded into a program with a window, whose settings stay as they are.
pub(crate) fn begin_again() -> Result<(), String> {
    if let Some(captured) = main() {
        let captured = captured?;
        WIDGET.set(Some(captured.widget));
        setup(captured.startup_hooks);
    } else if let Some(id) = find::<()>("setup") {
        run::<()>(id)
    }
    Ok(())
}
/// Shows the widget of a changed `main`. Whatever fits the old one keeps its state.
pub(crate) fn remake() {
    match main() {
        Some(Ok(captured)) => {
            // The setup already ran for this app.
            WIDGET.set(Some(captured.widget));
            root::remake()
        }
        Some(Err(why)) => say(&format!("{why}, so the app goes on without that change")),
        None => {}
    }
}
/// Drops what belongs to the app, while its code is still there.
pub(crate) fn end() {
    drop(WIDGET.take());
    drop(KEPT.take())
}
/// The app's first widget.
pub(crate) fn root() -> AnyWidget {
    if let Some(widget) = WIDGET.take() {
        return widget;
    }
    match main() {
        Some(captured) => captured.unwrap_or_else(|e| panic!("{e}")).widget,
        None => run(find::<AnyWidget>("root").expect("the app needs a `main`, or `pub fn root() -> AnyWidget`")),
    }
}
