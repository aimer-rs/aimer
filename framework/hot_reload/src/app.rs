//! What the app says about itself: its `main`, or the functions that take its place.
use crate::{
    reload::{find, run},
    root,
    source::say,
};
use aimer_quiver::capture::{Captured, capture_app, restyle_window, restyle_windows};
use aimer_quiver::{AimerApp, WindowAttr};
use aimer_time::Instant;
use aimer_widget::AnyWidget;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

aimer_tls::thread_local! {
    /// The widget `main` wanted to show, until the root shows it.
    static WIDGET: RefCell<Option<AnyWidget>> = const { RefCell::new(None) };
    /// What the app's setup returned, which lives as long as the app.
    static KEPT: RefCell<Vec<Box<dyn Any>>> = const { RefCell::new(vec![]) };
    /// How many setups the app has.
    static SETUPS: Cell<usize> = const { Cell::new(0) };
}

/// Runs the app's `main`, which hands over its application instead of starting it. `None` without a `main`.
///
/// It is interpreted, and there is no window or an old picture until it ends. An app that prepares its pictures
/// there can take seconds, so it is told before as well as after.
fn main() -> Option<Result<Captured, String>> {
    let id = find::<()>("main")?;
    say("running the app's `main`...");
    let start = Instant::now();
    // The message of a panic was shown when it happened.
    let captured = catch_unwind(AssertUnwindSafe(|| capture_app(|| run::<()>(id))));
    if matches!(captured, Ok(Some(_))) {
        say(&took(start.elapsed()));
    }
    Some(match captured {
        Ok(Some(captured)) => Ok(captured),
        Ok(None) => Err("`main` ended without starting an `AimerApp`".into()),
        Err(_) => Err("`main` panicked".into()),
    })
}
/// Says how long `main` took.
fn took(time: Duration) -> String {
    match time.as_secs_f64() {
        s if s < 1.0 => format!("`main` took {:.0} ms", s * 1e3),
        s => format!("interpreted took `main` {s:.1} s"),
    }
}
fn setup(hooks: Vec<Box<dyn FnOnce() -> Box<dyn Any>>>) {
    SETUPS.set(hooks.len());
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
/// Prepares an app that was just loaded into a program with a window. Of its settings, only the attributes of the
/// window and what the setup installs reach that window.
pub(crate) fn begin_again() -> Result<(), String> {
    if let Some(captured) = main() {
        let captured = captured?;
        restyle_window(&captured.app);
        WIDGET.set(Some(captured.widget));
        setup(captured.startup_hooks);
    } else if let Some(id) = find::<()>("setup") {
        run::<()>(id)
    }
    restyle_windows(true);
    Ok(())
}
/// Shows the widget of a changed `main`. Whatever fits the old one keeps its state. The setup runs again if it
/// changed as well, or if there are more or fewer of them.
pub(crate) fn remake(setup_changed: bool) {
    match main() {
        Some(Ok(captured)) => {
            let again = setup_changed || captured.startup_hooks.len() != SETUPS.get();
            if again {
                // As after a restart, the old setup ends before the new one begins.
                drop(KEPT.take());
                if catch_unwind(AssertUnwindSafe(|| setup(captured.startup_hooks))).is_err() {
                    say("the setup panicked, so the app goes on without all of it")
                }
            }
            restyle_window(&captured.app);
            restyle_windows(again);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_of_main_is_told_in_a_unit_that_fits() {
        assert_eq!(took(Duration::from_millis(12)), "`main` took 12 ms");
        assert_eq!(took(Duration::from_millis(3240)), "`main` took 3.2 s, as it is interpreted");
    }
}
