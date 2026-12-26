//! Gives windows that are open already new settings, for hot reload.
use std::cell::Cell;

use objc2_app_kit::{NSWindow, NSWindowButton, NSWindowStyleMask, NSWindowTitleVisibility};
use winit::window::Window;

use super::{INSTALLED, MacosWindowing, PENDING, native_window};

aimer_tls::thread_local! {
    /// Counts the changes, so that every window can tell whether it has the newest settings.
    static CHANGES: Cell<u32> = const { Cell::new(0) };
}

/// The number of the newest settings, which a new window starts with.
pub(super) fn newest() -> u32 {
    CHANGES.get()
}

/// Lets the open windows take the configuration that was installed since they were made. Without one they become
/// ordinary windows if `or_plain` is set, and stay as they are otherwise.
///
/// Every window does so the next time its event loop is about to wait. [`MacosWindowing::on_created`] is not called.
#[doc(hidden)]
pub fn restyle_open_windows(or_plain: bool) {
    let new = match PENDING.with(|pending| pending.take()) {
        Some(new) => new.settings_copy(),
        None if or_plain => MacosWindowing::new(),
        None => return,
    };
    INSTALLED.with(|installed| installed.replace(Some(new)));
    CHANGES.set(CHANGES.get() + 1)
}

impl MacosWindowing {
    /// The newest settings, if this window does not have them yet.
    pub(super) fn newer(&self) -> Option<Self> {
        (self.change != newest()).then(super::for_new_window)
    }

    /// Gives `window` the settings `new`, where these are for the ones it has.
    pub(super) fn restyle(&mut self, window: &Window, new: Self) {
        let hid_titlebar = self.titlebar_hidden == Some(true);
        // What watches the titlebar goes first, or it would put everything back.
        *self = new;
        let Some(native) = native_window(window) else {
            return;
        };
        let mask = native.styleMask();
        let wanted = self.style_mask(mask, hid_titlebar);
        if wanted != mask {
            native.setStyleMask(wanted);
            // AppKit forgets which view has the keyboard.
            native.makeFirstResponder(native.contentView().as_deref().map(|view| &**view));
            // The buttons are placed relative to where AppKit puts them, which it would do later.
            native.layoutIfNeeded()
        }
        let on = |setting: Option<bool>| setting == Some(true);
        native.setTitlebarAppearsTransparent(on(self.titlebar_transparent));
        native.setTitleVisibility(match on(self.title_hidden) {
            true => NSWindowTitleVisibility::Hidden,
            false => NSWindowTitleVisibility::Visible,
        });
        native.setHasShadow(self.has_shadow != Some(false));
        native.setMovableByWindowBackground(on(self.movable_by_window_background));
        // `window_created` turns it off again if Aimer is to move the window.
        native.setMovable(true);
        self.show_buttons(&native);
        self.window_created(window);
        // AppKit may lay the titlebar out once more in this turn of the event loop.
        self.traffic_light_layout_state.native_layout_changed();
        window.request_redraw()
    }

    fn show_buttons(&self, window: &NSWindow) {
        for button in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = window.standardWindowButton(button) {
                button.setHidden(self.titlebar_buttons_hidden == Some(true))
            }
        }
    }

    /// The style of a window that has the style `mask`. What these settings say nothing about stays.
    fn style_mask(&self, mut mask: NSWindowStyleMask, hid_titlebar: bool) -> NSWindowStyleMask {
        let titlebar = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        let hide_titlebar = self.titlebar_hidden == Some(true);
        if hide_titlebar {
            mask.remove(titlebar)
        } else if hid_titlebar {
            mask.insert(titlebar)
        }
        let full = self.fullsize_content_view == Some(true) && !hide_titlebar;
        mask.set(NSWindowStyleMask::FullSizeContentView, full);
        mask
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos_windowing::for_new_window;

    #[test]
    fn open_windows_take_new_settings_once() {
        MacosWindowing::new().title_hidden(true).install();
        let mut open = for_new_window();
        assert!(open.newer().is_none());

        restyle_open_windows(false);
        assert!(open.newer().is_none(), "nothing was installed");

        MacosWindowing::new().has_shadow(false).install();
        assert!(open.newer().is_none(), "only a restyle reaches open windows");
        restyle_open_windows(false);
        open = open.newer().expect("there are new settings");
        assert_eq!((open.title_hidden, open.has_shadow), (None, Some(false)));
        assert!(open.newer().is_none());

        restyle_open_windows(true);
        open = open.newer().expect("nothing installed means an ordinary window");
        assert_eq!(open.has_shadow, None);
        assert_eq!(for_new_window().has_shadow, None);
    }

    #[test]
    fn the_style_changes_only_where_the_settings_say_so() {
        let plain = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable;
        let full = plain | NSWindowStyleMask::FullSizeContentView;
        let custom = MacosWindowing::new().fullsize_content_view(true);
        assert_eq!(custom.style_mask(plain, false), full);
        assert_eq!(MacosWindowing::new().style_mask(full, false), plain);

        let hidden = MacosWindowing::new().titlebar_hidden(true);
        assert_eq!(hidden.style_mask(full, false), NSWindowStyleMask::Resizable);
        assert_eq!(
            MacosWindowing::new().style_mask(NSWindowStyleMask::Resizable, true),
            plain
        );
        // A window without decorations of its own stays without them.
        assert_eq!(
            MacosWindowing::new().style_mask(NSWindowStyleMask::Resizable, false),
            NSWindowStyleMask::Resizable
        );
    }
}
