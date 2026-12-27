# aimer_localization

Shows an application in the language of its reader. The messages are structs of the application, as `aimer_i18n` describes, and
`Localized` picks one of them for everything below it.

```rust
use aimer_localization::{LocaleController, Localized, Translation};
use aimer_i18n::Plural;
use aimer_widget::base::BuildContext;

pub struct Strings {
    pub greeting: &'static str,
    pub items: Plural,
}

impl Translation for Strings {}

static EN: Strings = Strings {
    greeting: "Welcome",
    items: Plural::other("{count} items").one("{count} item"),
};
static FR: Strings = Strings {
    greeting: "Bienvenue",
    items: Plural::other("{count} articles").one("{count} article"),
};

// Around the application. The first language is for readers of none of them.
# fn around<A: aimer_widget::Widget + 'static>(app: A) -> impl aimer_widget::Widget {
Localized::new().language("en", &EN).language("fr", &FR).child(app)
# }

// In a widget below it. The widget is built again when the language changes.
fn summary(ctx: &BuildContext, count: i64) -> String {
    let l10n = Strings::of(ctx);
    format!("{} - {}", l10n.greeting, l10n.items.format(l10n.locale(), count))
}

// In a button that switches the language.
fn to_french(ctx: &BuildContext) -> impl Fn() {
    let locale = LocaleController::of(ctx);
    move || locale.set("fr".parse().expect("a locale tag"))
}
```

Only the widgets that read the language are built again when it changes; the rest of the application is left as it is.

The application starts in the language of the system. To start in one that was chosen before, give it to `Localized::locale`, and
save it where `LocaleController::set` is called: nothing is stored here. The languages of the system are read when the application
starts and by `LocaleController::follow_system`; a change in the settings of the system is not noticed in between.

Right-to-left languages change nothing about the layout yet. `Locale::direction` says which way text runs.
