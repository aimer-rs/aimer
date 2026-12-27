# aimer_i18n

Locales, the messages of an application in several languages, and numbers, dates and times written
the way each locale does. It knows nothing of widgets and asks the system for nothing: the same
input gives the same text everywhere. `aimer_localization` shows these messages in a widget tree and
follows the language of the system.

## Messages

A message is a field of a struct of yours, and a language is a `static` of it. There are no keys to
look up: a message that is missing in a language, or used with the wrong arguments, does not
compile.

```rust
use aimer_i18n::{Locale, Plural};

pub struct Strings {
    pub greeting: &'static str,
    pub items: Plural,
    pub hello: fn(&str) -> String,
}

pub static EN: Strings = Strings {
    greeting: "Welcome",
    items: Plural::other("{count} items").one("{count} item"),
    hello: |name| format!("Hello, {name}"),
};

pub static FR: Strings = Strings {
    greeting: "Bienvenue",
    items: Plural::other("{count} articles").one("{count} article"),
    hello: |name| format!("Bonjour {name}"),
};

let french = Locale::new("fr");
assert_eq!(FR.greeting, "Bienvenue");
assert_eq!((FR.hello)("Ana"), "Bonjour Ana");
assert_eq!(FR.items.format(french, 1), "1 article");
```

End a language with `..EN` to have English for what is not translated yet. The compiler then no
longer says what is missing. A `Plural` that comes from `EN` this way is still counted by the rules
of the locale it is formatted with, so translate those first.

## Formatting

`format_number`, `format_integer`, `format_date`, `format_time` and `format_datetime` take a
`Locale` and follow its language and region. These languages have their own dates, times, names and
numbers, checked against CLDR 49:

> Arabic, Chinese, English, French, German, Italian, Japanese, Khmer, Korean, Portuguese, Russian,
> Spanish

A few regional habits are left out: `setiembre` in Peru and Uruguay, `02 de enero` in Honduras, the
short date of Singapore's Chinese, and the finer parts of the day (`凌晨`) in Taiwan.

Every other language has dates as `2024-01-02`, a 24-hour clock, and numbers with a point and no
groups. Czech, Danish, Dutch, Finnish, Polish, Swedish, Turkish and Ukrainian numbers have their own
separators as well.

Plural forms are known for the languages above and for Albanian, Azerbaijani, Armenian, Basque,
Belarusian, Bosnian, Bulgarian, Catalan, Croatian, Czech, Danish, Dutch, Estonian, Finnish,
Galician, Georgian, Greek, Hebrew, Hindi, Hungarian, Icelandic, Kazakh, Latvian, Lithuanian,
Macedonian, Norwegian, Persian, Polish, Romanian, Serbian, Slovak, Slovenian, Swedish, Turkish,
Ukrainian, Urdu and Uzbek. In any other language every count takes `Plural::other`.

## Choosing a language

`Locale::best_match` finds which of the supported locales suits a list of wishes, and
`Locale::formatting_for` keeps the region of the reader for dates and numbers, so that English text
shown in the United Kingdom has British dates.
