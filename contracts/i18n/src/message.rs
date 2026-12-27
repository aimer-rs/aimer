//! Messages whose words depend on a value.

use crate::number::write_integer;
use crate::{Locale, PluralCategory};

/// Copies `pattern` to `output`, handing the name in every `{name}` to `value`, which writes what belongs there. A name it
/// answers `false` for stays as it is written.
pub(crate) fn fill(pattern: &str, output: &mut String, mut value: impl FnMut(&str, &mut String) -> bool) {
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        output.push_str(&rest[..open]);
        if !value(&rest[open + 1..close], output) {
            output.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    output.push_str(rest);
}

/// A message about a number of things, with a form for each way the language says it.
///
/// Give the forms the language has and leave out the rest: a count without its own form takes [`Plural::other`]. In every
/// form `{count}` stands for the number, which is written as the locale writes numbers.
///
/// # Examples
///
/// ```
/// use aimer_i18n::{Locale, Plural};
///
/// const ITEMS: Plural = Plural::other("{count} items").one("{count} item");
/// const PREDMETY: Plural = Plural::other("{count} предмета")
///     .one("{count} предмет")
///     .few("{count} предмета")
///     .many("{count} предметов");
///
/// assert_eq!(ITEMS.format(Locale::new("en"), 1), "1 item");
/// assert_eq!(ITEMS.format(Locale::new("en"), 1234), "1,234 items");
/// assert_eq!(PREDMETY.format(Locale::new("ru"), 5), "5 предметов");
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plural {
    zero: Option<&'static str>,
    one: Option<&'static str>,
    two: Option<&'static str>,
    few: Option<&'static str>,
    many: Option<&'static str>,
    other: &'static str,
}

impl Plural {
    /// Creates a message with the form every language has, which counts without a form of their own take.
    #[inline]
    pub const fn other(form: &'static str) -> Self {
        Self {
            zero: None,
            one: None,
            two: None,
            few: None,
            many: None,
            other: form,
        }
    }

    /// Sets the form of [`PluralCategory::Zero`]. It is a form of the language, and English has none: it is not used for `0`.
    #[inline]
    pub const fn zero(mut self, form: &'static str) -> Self {
        self.zero = Some(form);
        self
    }

    /// Sets the singular, the form of [`PluralCategory::One`].
    #[inline]
    pub const fn one(mut self, form: &'static str) -> Self {
        self.one = Some(form);
        self
    }

    /// Sets the dual, the form of [`PluralCategory::Two`].
    #[inline]
    pub const fn two(mut self, form: &'static str) -> Self {
        self.two = Some(form);
        self
    }

    /// Sets the form of [`PluralCategory::Few`].
    #[inline]
    pub const fn few(mut self, form: &'static str) -> Self {
        self.few = Some(form);
        self
    }

    /// Sets the form of [`PluralCategory::Many`].
    #[inline]
    pub const fn many(mut self, form: &'static str) -> Self {
        self.many = Some(form);
        self
    }

    /// The form `count` takes, as it was written. This allocates nothing.
    pub fn form(&self, locale: Locale, count: i64) -> &'static str {
        match locale.plural_category(count) {
            PluralCategory::Zero => self.zero,
            PluralCategory::One => self.one,
            PluralCategory::Two => self.two,
            PluralCategory::Few => self.few,
            PluralCategory::Many => self.many,
            PluralCategory::Other => None,
        }
        .unwrap_or(self.other)
    }

    /// The message about `count`.
    ///
    /// `locale` has to be of the language the forms are in, since it decides which one `count` takes.
    pub fn format(&self, locale: Locale, count: i64) -> String {
        let form = self.form(locale, count);
        let mut output = String::with_capacity(form.len() + 8);
        fill(form, &mut output, |name, output| {
            let known = name == "count";
            if known {
                write_integer(locale, count, output);
            }
            known
        });
        output
    }
}

/// A message chosen by a word, such as a role or a grammatical gender.
///
/// A choice that is an enum of the application needs none of this: a `fn(Role) -> &'static str` with a `match` is checked by
/// the compiler. This is for words that come from elsewhere.
///
/// # Examples
///
/// ```
/// use aimer_i18n::Select;
///
/// const JOINED: Select = Select::other("They joined").cases(&[("female", "She joined"), ("male", "He joined")]);
///
/// assert_eq!(JOINED.pick("female"), "She joined");
/// assert_eq!(JOINED.pick("unknown"), "They joined");
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Select {
    cases: &'static [(&'static str, &'static str)],
    other: &'static str,
}

impl Select {
    /// Creates a message with the text for every word that has no case.
    #[inline]
    pub const fn other(text: &'static str) -> Self {
        Self { cases: &[], other: text }
    }

    /// Sets the words that have a text of their own, each with it.
    #[inline]
    pub const fn cases(mut self, cases: &'static [(&'static str, &'static str)]) -> Self {
        self.cases = cases;
        self
    }

    /// The text for `word`.
    pub fn pick(&self, word: &str) -> &'static str {
        self.cases
            .iter()
            .find_map(|(case, text)| (*case == word).then_some(*text))
            .unwrap_or(self.other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_takes_its_form_or_the_other_one() {
        let (english, arabic) = (Locale::new("en"), Locale::new("ar-EG"));
        let items = Plural::other("{count} items").zero("never").one("{count} item");
        assert_eq!(items.format(english, 0), "0 items");
        assert_eq!(items.format(english, 1), "1 item");
        assert_eq!(items.format(english, -12_345), "-12,345 items");
        assert_eq!(items.format(arabic, 0), "never");
        assert_eq!(items.format(arabic, 5), "٥ items");
        assert_eq!(items.form(english, 2), "{count} items");
    }

    #[test]
    fn only_the_known_name_is_filled() {
        let locale = Locale::new("en");
        assert_eq!(Plural::other("{count}/{count} of {name}").format(locale, 3), "3/3 of {name}");
        assert_eq!(Plural::other("no name").format(locale, 3), "no name");
        assert_eq!(Plural::other("open {count").format(locale, 3), "open {count");
        assert_eq!(Plural::other("} {} é{count}é").format(locale, 3), "} {} é3é");
    }

    #[test]
    fn a_word_without_a_case_takes_the_other_text() {
        let select = Select::other("other").cases(&[("a", "A")]);
        assert_eq!([select.pick("a"), select.pick("b"), select.pick("")], ["A", "other", "other"]);
        assert_eq!(Select::other("other").pick("a"), "other");
    }
}
