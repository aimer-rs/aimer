//! Which of the browser's focus reports the application should hear.
//!
//! The browser reports focus per element, and winit passes on the canvas's as
//! the window's. A focused text field types into a hidden `<input>` beside the
//! canvas, so the canvas losing focus to it is not the window losing focus.

/// Remembers whether the application was last told it has the keyboard.
#[derive(Default)]
pub(crate) struct WebFocus {
    lost: bool,
}

impl WebFocus {
    /// Returns whether a report of `focused` is a change to act on.
    ///
    /// `text_input_active` says that the hidden text input is the page's active
    /// element.
    pub(crate) fn accept(&mut self, focused: bool, text_input_active: bool) -> bool {
        if (!focused && text_input_active) || focused != self.lost {
            return false;
        }
        self.lost = !focused;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::WebFocus;

    #[test]
    fn focus_moving_to_the_text_input_is_not_a_loss() {
        let mut focus = WebFocus::default();

        assert!(!focus.accept(false, true));
    }

    #[test]
    fn focus_returning_from_the_text_input_is_not_a_gain() {
        let mut focus = WebFocus::default();
        focus.accept(false, true);

        // A press on the canvas takes focus back from the input.
        assert!(!focus.accept(true, false));
    }

    #[test]
    fn leaving_and_returning_to_the_page_is_reported_once_each() {
        let mut focus = WebFocus::default();

        assert!(focus.accept(false, false));
        assert!(!focus.accept(false, false));
        assert!(focus.accept(true, false));
        assert!(!focus.accept(true, false));
    }
}
