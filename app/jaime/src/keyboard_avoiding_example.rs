//! A focused showcase for keeping a field clear of the on-screen keyboard.

use aimer::input::TextEditingController;
use aimer::input::input::{InputType, TextField};
use aimer::quiver::AimerApp;
use aimer::style::*;
use aimer::text::Text;
use aimer::*;

/// Starts the keyboard-avoiding showcase on its own.
///
/// The page is wrapped in [`KeyboardAvoiding`] here, as the showcase's catalog
/// wraps it too.
pub fn start_keyboard_avoiding_example() {
    AimerApp::start(crate::theme::provide(
        KeyboardAvoiding::new()
            .child(KeyboardAvoidingExample::new())
            .boxed(),
    ))
}

/// A chat page: a message list that scrolls and a composer pinned to the bottom.
///
/// On a phone the keyboard slides over the window, so without a
/// [`KeyboardAvoiding`] above it the composer ends up underneath. With one, the
/// list gives up the strip the keyboard covers and the composer rides above it.
pub struct KeyboardAvoidingExample {
    draft: TextEditingController,
}

impl KeyboardAvoidingExample {
    /// Creates the page with an empty draft.
    #[inline]
    pub fn new() -> Self {
        Self {
            draft: TextEditingController::new(),
        }
    }
}

impl Default for KeyboardAvoidingExample {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for KeyboardAvoidingExample {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let theme = ThemeData::copied(ctx);
        let muted = crate::theme::muted_text(&theme);

        let messages: Vec<AnyWidget> = (1..=24)
            .map(|index| {
                Container::new()
                    .padding(LayoutSpacing::all(8))
                    .child(
                        Text::new(format!(
                            "Message {index}: the list scrolls above the composer."
                        ))
                        .text_style(
                            TextStyle::new()
                                .font_size(16)
                                .color(theme.on_background_color),
                        ),
                    )
                    .boxed()
            })
            .collect();

        Container::new()
            .color(theme.background_color)
            .padding(LayoutSpacing::all(24))
            .child(Column::new().children(vec![
                Text::new("Keyboard avoiding")
                    .text_style(
                        TextStyle::new()
                            .font_size(28)
                            .font_weight(FontWeight::Bold)
                            .color(theme.on_background_color),
                    )
                    .boxed(),
                Text::new("Tap the composer: the page gives up the strip the keyboard covers.")
                    .text_style(TextStyle::new().font_size(16).color(muted))
                    .boxed(),
                Expanded::new()
                    .child(Scrollable::new().box_child(Column::new().children(messages)))
                    .boxed(),
                TextField::new()
                    .controller(self.draft.clone())
                    .input_type(InputType::Text)
                    .hint("Write a message")
                    .hint_style(TextStyle::new().font_size(16).color(muted))
                    .text_style(TextStyle::new().font_size(16).color(theme.on_surface_color))
                    .decoration(crate::theme::input_decoration(&theme))
                    .hover_decoration(crate::theme::input_hover_decoration(&theme))
                    .focus_decoration(crate::theme::input_focus_decoration(&theme))
                    .cursor_color(crate::theme::input_cursor_color(&theme))
                    .selection_color(theme.primary_color.with_alpha(0.28))
                    .padding(LayoutSpacing::all(12))
                    .boxed(),
            ]))
            .to_element(ctx)
    }
}
