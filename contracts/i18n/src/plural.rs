//! Which form of a word goes with a count.

use crate::Locale;

/// The form of a word a count takes, as CLDR names them.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PluralCategory {
    /// The form for zero, in Arabic and Latvian among others.
    Zero,
    /// The singular. In some languages more counts than one take it.
    One,
    /// The dual.
    Two,
    /// The form for a few.
    Few,
    /// The form for many.
    Many,
    /// The form of every other count, and the only one of languages without plurals.
    Other,
}

impl Locale {
    /// The form of a word that goes with `count` in this language.
    ///
    /// A language whose rules are not known has only [`PluralCategory::Other`]; the README lists the ones that are.
    pub fn plural_category(&self, count: i64) -> PluralCategory {
        use PluralCategory::{Few, Many, One, Other, Two, Zero};

        let n = count.unsigned_abs();
        let (n10, n100) = (n % 10, n % 100);
        match (self.language(), self.region()) {
            (
                "en" | "de" | "nl" | "sv" | "da" | "nb" | "nn" | "no" | "fi" | "et" | "hu" | "el" | "bg" | "tr" | "ur" | "uz"
                | "kk" | "az" | "ka" | "sq" | "eu",
                _,
            ) => {
                if n == 1 { One } else { Other }
            }
            ("es" | "it" | "ca" | "gl", _) | ("pt", Some("PT")) => match n {
                1 => One,
                _ if n != 0 && n % 1_000_000 == 0 => Many,
                _ => Other,
            },
            ("fr" | "pt", _) => match n {
                0 | 1 => One,
                _ if n % 1_000_000 == 0 => Many,
                _ => Other,
            },
            ("hi" | "fa" | "hy", _) => {
                if n <= 1 { One } else { Other }
            }
            ("ru" | "uk" | "be", _) => match (n10, n100) {
                (1, _) if n100 != 11 => One,
                (2..=4, _) if !(12..=14).contains(&n100) => Few,
                _ => Many,
            },
            ("hr" | "sr" | "bs", _) => match (n10, n100) {
                (1, _) if n100 != 11 => One,
                (2..=4, _) if !(12..=14).contains(&n100) => Few,
                _ => Other,
            },
            ("pl", _) => match n10 {
                _ if n == 1 => One,
                2..=4 if !(12..=14).contains(&n100) => Few,
                _ => Many,
            },
            ("cs" | "sk", _) => match n {
                1 => One,
                2..=4 => Few,
                _ => Other,
            },
            ("sl", _) => match n100 {
                1 => One,
                2 => Two,
                3 | 4 => Few,
                _ => Other,
            },
            ("ro", _) => match n100 {
                _ if n == 1 => One,
                _ if n == 0 => Few,
                1..=19 => Few,
                _ => Other,
            },
            ("lt", _) => match n10 {
                _ if (11..=19).contains(&n100) => Other,
                1 => One,
                2..=9 => Few,
                _ => Other,
            },
            ("lv", _) => match n10 {
                0 => Zero,
                _ if (11..=19).contains(&n100) => Zero,
                1 => One,
                _ => Other,
            },
            ("is" | "mk", _) => {
                if n10 == 1 && n100 != 11 { One } else { Other }
            }
            ("he", _) => match n {
                1 => One,
                2 => Two,
                _ => Other,
            },
            ("ar", _) => match n100 {
                _ if n == 0 => Zero,
                _ if n == 1 => One,
                _ if n == 2 => Two,
                3..=10 => Few,
                11..=99 => Many,
                _ => Other,
            },
            _ => Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The categories of the counts from zero, by their first letters, with `w` for two.
    fn first(tag: &str, counts: i64) -> String {
        (0..counts)
            .map(|count| match Locale::new(tag).plural_category(count) {
                PluralCategory::Zero => 'z',
                PluralCategory::One => 'o',
                PluralCategory::Two => 'w',
                PluralCategory::Few => 'f',
                PluralCategory::Many => 'm',
                PluralCategory::Other => '-',
            })
            .collect()
    }

    #[test]
    fn small_counts_take_the_forms_cldr_gives_them() {
        // From `Intl.PluralRules` of ICU 79.
        for (tags, expected) in [
            (&["en", "de", "tr", "es", "it", "pt-PT"][..], "-o----------------------"),
            (&["fr", "pt", "pt-BR", "hi"], "oo----------------------"),
            (&["ru", "uk"], "mofffmmmmmmmmmmmmmmmmoff"),
            (&["pl"], "mofffmmmmmmmmmmmmmmmmmff"),
            (&["hr", "sr"], "-offf----------------off"),
            (&["cs", "sk"], "-offf-------------------"),
            (&["ar", "ar-EG"], "zowffffffffmmmmmmmmmmmmm"),
            (&["ro"], "foffffffffffffffffff----"),
            (&["lt"], "-offffffff-----------off"),
            (&["lv"], "zo--------zzzzzzzzzzzo--"),
            (&["zh", "ja", "ko", "km", "vi", "xx"], "------------------------"),
        ] {
            for tag in tags {
                assert_eq!(first(tag, 24), expected, "{tag}");
            }
        }
    }

    #[test]
    fn large_and_negative_counts_have_forms_too() {
        let category = |tag, count| Locale::new(tag).plural_category(count);
        assert_eq!(category("en", -1), PluralCategory::One);
        assert_eq!(category("fr", 1_000_000), PluralCategory::Many);
        assert_eq!(category("fr", 1_000_001), PluralCategory::Other);
        assert_eq!(category("ar", 100), PluralCategory::Other);
        assert_eq!(category("ar", 103), PluralCategory::Few);
        assert_eq!(category("sl", 102), PluralCategory::Two);
        assert_eq!(category("ru", 111), PluralCategory::Many);
        assert_eq!(category("en", i64::MIN), PluralCategory::Other);
    }
}
