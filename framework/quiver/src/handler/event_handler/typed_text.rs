//! Which text a key event stands for.

use winit::event::ElementState;
use winit::keyboard::Key;

/// The text `key` types, or typed when it goes up.
///
/// Only a press has a `text` on native platforms. A release is named by the key
/// itself, or an app could never tell that a letter it holds was let go. A press
/// without text types nothing: it belongs to an input method or a dead key.
pub(super) fn typed_text(text: Option<&str>, key: &Key, state: ElementState) -> Option<String> {
    if let Some(text) = text {
        return Some(text.to_owned());
    }
    match key {
        Key::Character(character) if cfg!(target_arch = "wasm32") || state == ElementState::Released => {
            Some(character.to_string())
        }
        _ => None,
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use winit::keyboard::NamedKey;

    use super::*;

    #[test]
    fn a_letter_going_up_is_reported_without_a_text() {
        let key = Key::Character("d".into());
        assert_eq!(typed_text(Some("d"), &key, ElementState::Pressed).as_deref(), Some("d"));
        assert_eq!(typed_text(None, &key, ElementState::Released).as_deref(), Some("d"));
    }

    #[test]
    fn a_press_without_text_and_a_named_key_type_nothing() {
        let key = Key::Character("´".into());
        assert_eq!(typed_text(None, &key, ElementState::Pressed), None);
        assert_eq!(typed_text(None, &Key::Named(NamedKey::Shift), ElementState::Released), None);
    }
}
