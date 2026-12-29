use aimer_events::element::NamedKey;

/// A key of the keyboard, as a game tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Key {
    /// A key that types a character, in lower case whether or not Shift is held. The space bar is `Char(' ')`.
    Char(char),
    Left,
    Right,
    Up,
    Down,
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Shift,
    Control,
    Alt,
    /// Command on a Mac, the Windows key elsewhere.
    Super,
    /// A function key: `F(1)` is F1.
    F(u8),
}

impl Key {
    /// The key that types `character`.
    pub(crate) fn typing(character: char) -> Self {
        let mut lower = character.to_lowercase();
        match (lower.next(), lower.next()) {
            (Some(lower), None) => Self::Char(lower),
            // A letter whose lower case is several characters stays as it is.
            _ => Self::Char(character),
        }
    }

    /// The key an event names, or `None` for one a game has no use for.
    pub(crate) fn named(key: &NamedKey) -> Option<Self> {
        Some(match key {
            NamedKey::ArrowLeft => Self::Left,
            NamedKey::ArrowRight => Self::Right,
            NamedKey::ArrowUp => Self::Up,
            NamedKey::ArrowDown => Self::Down,
            NamedKey::Enter => Self::Enter,
            NamedKey::Escape => Self::Escape,
            NamedKey::Tab => Self::Tab,
            NamedKey::Backspace => Self::Backspace,
            NamedKey::Delete => Self::Delete,
            NamedKey::Home => Self::Home,
            NamedKey::End => Self::End,
            NamedKey::PageUp => Self::PageUp,
            NamedKey::PageDown => Self::PageDown,
            NamedKey::Other(name) => return Self::other(name),
        })
    }

    fn other(name: &str) -> Option<Self> {
        Some(match name {
            "Shift" => Self::Shift,
            "Control" => Self::Control,
            "Alt" => Self::Alt,
            "Super" | "Meta" => Self::Super,
            "Insert" => Self::Insert,
            "Space" => Self::Char(' '),
            name => {
                let mut characters = name.chars();
                match (characters.next(), characters.as_str()) {
                    (Some(character), "") => Self::typing(character),
                    (Some('F'), number) => Self::F(number.parse().ok()?),
                    _ => return None,
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other(name: &str) -> Option<Key> {
        Key::named(&NamedKey::Other(name.into()))
    }

    #[test]
    fn a_letter_is_the_same_key_with_shift() {
        assert_eq!(Key::typing('A'), Key::typing('a'));
        assert_eq!(Key::typing('É'), Key::Char('é'));
        assert_eq!(Key::typing('İ'), Key::Char('İ'));
    }

    #[test]
    fn keys_the_window_only_names_are_told_apart() {
        assert_eq!(other("F9"), Some(Key::F(9)));
        assert_eq!(other("F12"), Some(Key::F(12)));
        assert_eq!(other("Shift"), Some(Key::Shift));
        assert_eq!(other("Meta"), Some(Key::Super));
        assert_eq!(other("Space"), Some(Key::Char(' ')));
        assert_eq!(other("a"), Some(Key::Char('a')));
        assert_eq!(other("F"), Some(Key::Char('f')));
    }

    #[test]
    fn a_key_without_a_name_here_is_none() {
        assert_eq!(other("AudioVolumeUp"), None);
        assert_eq!(other("Fn"), None);
        assert_eq!(other("F999"), None);
        assert_eq!(other(""), None);
    }
}
