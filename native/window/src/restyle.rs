//! Gives the application's open window new attributes, for hot reload.

use std::cell::RefCell;

use winit::dpi::LogicalSize;
use winit::window::Window;

use crate::WindowAttr;

aimer_tls::thread_local! {
    /// The newest attributes, until the window takes them.
    static NEWEST: RefCell<Option<WindowAttr>> = const { RefCell::new(None) };
}

/// Leaves attributes for the window the application started with. It takes them the next time its event loop is about
/// to wait. Call this on the UI thread.
pub fn leave_attributes(new: WindowAttr) {
    NEWEST.set(Some(new))
}

/// What was left since the last call.
pub fn take_attributes() -> Option<WindowAttr> {
    if NEWEST.with_borrow(Option::is_none) {
        return None;
    }
    NEWEST.take()
}

/// One thing to do to a window.
#[derive(Clone, Debug, PartialEq)]
enum Change {
    Title(String),
    Decorations(bool),
    ExtendIntoTitlebar(bool),
    Transparent(bool),
    Resizable(bool),
    MinInnerSize(Option<(u32, u32)>),
    MaxInnerSize(Option<(u32, u32)>),
    InnerSize(u32, u32),
    Maximized(bool),
    Visible(bool),
}

/// What makes a window with the attributes `old` one with `new`. What is the same in both is left out, because the
/// user or the application may have changed it in the meantime.
fn changes(old: &WindowAttr, new: &WindowAttr) -> Vec<Change> {
    let WindowAttr {
        title,
        inner_size,
        min_inner_size,
        max_inner_size,
        resizable,
        decorations,
        transparent,
        visible,
        maximized,
        extend_into_titlebar,
        // Read when they are needed.
        titlebar_drag_height: _,
        remember: _,
    } = new;
    let all = [
        (*title != old.title).then(|| Change::Title(title.clone())),
        (*decorations != old.decorations).then_some(Change::Decorations(*decorations)),
        (*extend_into_titlebar != old.extend_into_titlebar)
            .then_some(Change::ExtendIntoTitlebar(*extend_into_titlebar)),
        (*transparent != old.transparent).then_some(Change::Transparent(*transparent)),
        (*resizable != old.resizable).then_some(Change::Resizable(*resizable)),
        // The limits come before the size they apply to.
        (*min_inner_size != old.min_inner_size).then_some(Change::MinInnerSize(*min_inner_size)),
        (*max_inner_size != old.max_inner_size).then_some(Change::MaxInnerSize(*max_inner_size)),
        (*inner_size != old.inner_size).then_some(Change::InnerSize(inner_size.0, inner_size.1)),
        (*maximized != old.maximized).then_some(Change::Maximized(*maximized)),
        (*visible != old.visible).then_some(Change::Visible(*visible)),
    ];
    all.into_iter().flatten().collect()
}

/// Gives `window`, which was made with the attributes `old`, those that are different in `new`.
pub fn restyle_window(window: &Window, old: &WindowAttr, new: &WindowAttr) {
    let size = |(width, height)| LogicalSize::new(width, height);
    for change in changes(old, new) {
        match change {
            Change::Title(title) => window.set_title(&title),
            Change::Decorations(on) => window.set_decorations(on),
            #[cfg(target_os = "windows")]
            Change::ExtendIntoTitlebar(on) => {
                aimer_platform::ffi_utils::windows_titlebar::set_extended(window, on);
            }
            // The other platforms have settings of their own for this.
            #[cfg(not(target_os = "windows"))]
            Change::ExtendIntoTitlebar(_) => {}
            Change::Transparent(on) => window.set_transparent(on),
            Change::Resizable(on) => window.set_resizable(on),
            Change::MinInnerSize(limit) => window.set_min_inner_size(limit.map(size)),
            Change::MaxInnerSize(limit) => window.set_max_inner_size(limit.map(size)),
            Change::InnerSize(width, height) => {
                // A refusal is the platform's answer: the window may be maximized.
                let _ = window.request_inner_size(size((width, height)));
            }
            Change::Maximized(on) => window.set_maximized(on),
            Change::Visible(on) => window.set_visible(on),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_different_changes() {
        let old = WindowAttr::new().title("Calendar").inner_size(1024, 712);
        assert_eq!(changes(&old, &old), []);
        let new = old
            .clone()
            .title("Hello")
            .extend_into_titlebar(true)
            .titlebar_drag_height(52.0);
        let expected = [Change::Title("Hello".into()), Change::ExtendIntoTitlebar(true)];
        assert_eq!(changes(&old, &new), expected);
        let back = [Change::Title("Calendar".into()), Change::ExtendIntoTitlebar(false)];
        assert_eq!(changes(&new, &old), back);
    }

    #[test]
    fn a_new_limit_applies_to_the_new_size() {
        let old = WindowAttr::new().inner_size(800, 600).max_inner_size(900, 700);
        let new = WindowAttr::new().inner_size(1200, 800).decorations(false);
        let expected = [
            Change::Decorations(false),
            Change::MaxInnerSize(None),
            Change::InnerSize(1200, 800),
        ];
        assert_eq!(changes(&old, &new), expected);
    }

    #[test]
    fn attributes_are_taken_once_and_only_the_newest() {
        assert_eq!(take_attributes(), None);
        leave_attributes(WindowAttr::new().title("one"));
        leave_attributes(WindowAttr::new().title("two"));
        assert_eq!(take_attributes(), Some(WindowAttr::new().title("two")));
        assert_eq!(take_attributes(), None);
    }
}
