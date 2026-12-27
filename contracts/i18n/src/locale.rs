//! Which language, script and region text is for, and which of the supported ones suits a reader.

use std::fmt;
use std::str::FromStr;

use crate::Direction;

/// A language with an optional script and region, such as `fr`, `pt-BR` or `zh-Hant-TW`.
///
/// It is `Copy` and owns nothing on the heap, so it can be passed and compared freely. The parts are kept in their usual
/// case, whatever case they were written in. Variants and extensions (`de-1996`, `en-u-ca-buddhist`) are not modelled:
/// [`Locale::parse`] refuses them and [`Locale::from_platform_tag`] leaves them out.
///
/// # Examples
///
/// ```
/// use aimer_i18n::Locale;
///
/// // Checked while compiling.
/// const TAIWAN: Locale = Locale::new("zh_hant_tw");
///
/// assert_eq!(TAIWAN.to_string(), "zh-Hant-TW");
/// assert_eq!(TAIWAN.region(), Some("TW"));
/// ```
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Locale {
    // Padded with zeros; all zeros where the part is absent. Always ASCII.
    language: [u8; 8],
    script: [u8; 4],
    region: [u8; 3],
}

/// Why a tag is not a [`Locale`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocaleError {
    /// The tag has no characters.
    Empty,
    /// The language is not two to eight ASCII letters.
    InvalidLanguage,
    /// The script is not four ASCII letters.
    InvalidScript,
    /// The region is not two ASCII letters or three digits.
    InvalidRegion,
    /// A part is empty, repeated, out of order, or a variant or extension.
    InvalidTag,
}

impl LocaleError {
    const fn message(self) -> &'static str {
        match self {
            Self::Empty => "locale tag is empty",
            Self::InvalidLanguage => "locale language must be 2-8 ASCII letters",
            Self::InvalidScript => "locale script must be four ASCII letters",
            Self::InvalidRegion => "locale region must be two letters or three digits",
            Self::InvalidTag => "locale tag has an unsupported or misplaced part",
        }
    }
}

impl fmt::Display for LocaleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for LocaleError {}

impl Locale {
    /// Reads a tag that is written in the source.
    ///
    /// # Panics
    ///
    /// Panics when the tag is malformed, which in a `const` is a compile error. Use [`Locale::parse`] for a tag that comes
    /// from elsewhere.
    #[track_caller]
    pub const fn new(tag: &str) -> Self {
        match Self::parse(tag) {
            Ok(locale) => locale,
            Err(error) => panic!("{}", error.message()),
        }
    }

    /// Reads a tag of a language, then a script, then a region, separated by `-` or `_`.
    ///
    /// The withdrawn codes `iw`, `in` and `ji`, which some platforms still report, are read as `he`, `id` and `yi`.
    pub const fn parse(tag: &str) -> Result<Self, LocaleError> {
        let bytes = tag.as_bytes();
        if bytes.is_empty() {
            return Err(LocaleError::Empty);
        }
        let end = part_end(bytes, 0);
        if end < 2 || end > 8 || !all_letters(bytes, 0, end) {
            return Err(LocaleError::InvalidLanguage);
        }
        let mut locale = Self {
            language: [0; 8],
            script: [0; 4],
            region: [0; 3],
        };
        let mut at = 0;
        while at < end {
            locale.language[at] = bytes[at].to_ascii_lowercase();
            at += 1;
        }
        locale.language = match &locale.language {
            b"iw\0\0\0\0\0\0" => *b"he\0\0\0\0\0\0",
            b"in\0\0\0\0\0\0" => *b"id\0\0\0\0\0\0",
            b"ji\0\0\0\0\0\0" => *b"yi\0\0\0\0\0\0",
            _ => locale.language,
        };

        while at < bytes.len() {
            let start = at + 1;
            let end = part_end(bytes, start);
            let empty_region = locale.region[0] == 0;
            match end - start {
                4 if locale.script[0] == 0 && empty_region => {
                    if !all_letters(bytes, start, end) {
                        return Err(LocaleError::InvalidScript);
                    }
                    locale.script = [
                        bytes[start].to_ascii_uppercase(),
                        bytes[start + 1].to_ascii_lowercase(),
                        bytes[start + 2].to_ascii_lowercase(),
                        bytes[start + 3].to_ascii_lowercase(),
                    ];
                }
                2 if empty_region => {
                    if !all_letters(bytes, start, end) {
                        return Err(LocaleError::InvalidRegion);
                    }
                    locale.region = [bytes[start].to_ascii_uppercase(), bytes[start + 1].to_ascii_uppercase(), 0];
                }
                3 if empty_region => {
                    let digits = [bytes[start], bytes[start + 1], bytes[start + 2]];
                    if !(digits[0].is_ascii_digit() && digits[1].is_ascii_digit() && digits[2].is_ascii_digit()) {
                        return Err(LocaleError::InvalidRegion);
                    }
                    locale.region = digits;
                }
                _ => return Err(LocaleError::InvalidTag),
            }
            at = end;
        }
        Ok(locale)
    }

    /// Reads a tag as an operating system or a browser writes it, keeping the parts a [`Locale`] has and leaving out the rest.
    ///
    /// `None` when there is no language in it, as in `C` and `POSIX`.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_i18n::Locale;
    ///
    /// let read = |tag| Locale::from_platform_tag(tag).map(|locale| locale.to_string());
    /// assert_eq!(read("en_US.UTF-8").as_deref(), Some("en-US"));
    /// assert_eq!(read("sr_RS@latin").as_deref(), Some("sr-Latn-RS"));
    /// assert_eq!(read("de-DE-u-co-phonebk").as_deref(), Some("de-DE"));
    /// assert_eq!(read("C.UTF-8"), None);
    /// ```
    pub fn from_platform_tag(tag: &str) -> Option<Self> {
        let (tag, modifier) = tag.split_once('@').unwrap_or((tag, ""));
        let tag = tag.split('.').next().unwrap_or_default();
        let mut parts = tag.split(['-', '_']);
        let language = parts.next()?;
        if ["posix", "und", "root"].iter().any(|none| language.eq_ignore_ascii_case(none)) {
            return None;
        }
        let mut locale = Self::parse(language).ok()?;
        for part in parts {
            // One character opens an extension, and everything after it belongs to one.
            if part.len() == 1 {
                break;
            }
            let Ok(read) = Self::parse(&format!("und-{part}")) else {
                continue;
            };
            if read.script[0] != 0 && locale.script[0] == 0 && locale.region[0] == 0 {
                locale.script = read.script;
            } else if read.region[0] != 0 && locale.region[0] == 0 {
                locale.region = read.region;
            }
        }
        if locale.script[0] == 0 {
            locale.script = match modifier {
                "latin" => *b"Latn",
                "cyrillic" => *b"Cyrl",
                _ => locale.script,
            };
        }
        Some(locale)
    }

    /// The language, in lower case.
    #[inline]
    pub fn language(&self) -> &str {
        text(&self.language)
    }

    /// The script with a leading capital, when the tag names one.
    #[inline]
    pub fn script(&self) -> Option<&str> {
        (self.script[0] != 0).then(|| text(&self.script))
    }

    /// The region in capitals, when the tag names one.
    #[inline]
    pub fn region(&self) -> Option<&str> {
        (self.region[0] != 0).then(|| text(&self.region))
    }

    /// Which way text in this locale runs. A script named in the tag decides; otherwise the language's usual one does.
    pub fn direction(&self) -> Direction {
        let rtl = match self.script() {
            Some(script) => matches!(script, "Arab" | "Hebr" | "Thaa" | "Syrc" | "Nkoo" | "Adlm" | "Rohg"),
            None => matches!(
                self.language(),
                "ar" | "ckb" | "dv" | "fa" | "he" | "ks" | "ps" | "sd" | "ug" | "ur" | "yi"
            ),
        };
        if rtl { Direction::Rtl } else { Direction::Ltr }
    }

    /// The script this locale is written in, for the languages where readers of one may not read the other.
    fn written_in(&self) -> Option<&str> {
        self.script().or_else(|| match (self.language(), self.region()) {
            ("zh", Some("TW" | "HK" | "MO")) => Some("Hant"),
            ("zh", _) => Some("Hans"),
            ("sr", _) => Some("Cyrl"),
            ("pa", Some("PK")) => Some("Arab"),
            ("pa", _) => Some("Guru"),
            ("az" | "uz", _) => Some("Latn"),
            _ => None,
        })
    }

    /// How well text for `self` suits a reader who asked for `wanted`: nothing at all is `0`.
    fn suits(&self, wanted: Self) -> u8 {
        if self.language != wanted.language {
            return 0;
        }
        if let (Some(ours), Some(theirs)) = (self.written_in(), wanted.written_in())
            && ours != theirs
        {
            // Both ways of writing Chinese and Serbian are widely read; others are not assumed to be.
            return u8::from(matches!(self.language(), "zh" | "sr"));
        }
        if self.region == wanted.region {
            4
        } else if self.region[0] == 0 {
            3
        } else {
            2
        }
    }

    /// The position in `supported` of the locale that suits a reader best, who prefers the `wanted` locales in their order.
    ///
    /// An earlier wish wins over a closer match for a later one. Within one, the same region is best, then text for no region
    /// in particular, then the first of the other regions. `None` when no language is shared.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_i18n::Locale;
    ///
    /// let supported = ["en", "zh-Hans", "zh-Hant"].map(Locale::new);
    /// assert_eq!(Locale::best_match(&[Locale::new("zh-TW")], &supported), Some(2));
    /// assert_eq!(Locale::best_match(&["sv", "en-GB"].map(Locale::new), &supported), Some(0));
    /// assert_eq!(Locale::best_match(&[Locale::new("sv")], &supported), None);
    /// ```
    pub fn best_match(wanted: &[Self], supported: &[Self]) -> Option<usize> {
        wanted.iter().find_map(|&wanted| {
            let mut best = (0, None);
            for (index, locale) in supported.iter().enumerate() {
                let suits = locale.suits(wanted);
                if suits > best.0 {
                    best = (suits, Some(index));
                }
            }
            best.1
        })
    }

    /// The locale to format values with, next to text written for `self`, for a reader who asked for `wanted`.
    ///
    /// Text for `en` shown to a reader from the United Kingdom goes with British dates. A wish that says nothing about the
    /// region, or is for another language or script, leaves the locale of the text.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_i18n::Locale;
    ///
    /// let text = Locale::new("en");
    /// assert_eq!(text.formatting_for(Locale::new("en-GB")), Locale::new("en-GB"));
    /// assert_eq!(text.formatting_for(Locale::new("fr-CA")), text);
    /// ```
    pub fn formatting_for(self, wanted: Self) -> Self {
        if self.suits(wanted) > 1 && wanted.region[0] != 0 {
            wanted
        } else {
            self
        }
    }
}

/// Where the part that begins at `at` ends.
const fn part_end(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() && bytes[at] != b'-' && bytes[at] != b'_' {
        at += 1;
    }
    at
}

const fn all_letters(bytes: &[u8], mut at: usize, end: usize) -> bool {
    while at < end {
        if !bytes[at].is_ascii_alphabetic() {
            return false;
        }
        at += 1;
    }
    true
}

#[inline]
fn text(part: &[u8]) -> &str {
    let len = part.iter().position(|byte| *byte == 0).unwrap_or(part.len());
    std::str::from_utf8(&part[..len]).expect("the parts of a locale are ASCII")
}

impl Default for Locale {
    /// American English.
    fn default() -> Self {
        const { Self::new("en-US") }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.language())?;
        for part in [self.script(), self.region()].into_iter().flatten() {
            write!(formatter, "-{part}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Locale {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Locale({self})")
    }
}

impl FromStr for Locale {
    type Err = LocaleError;

    fn from_str(tag: &str) -> Result<Self, LocaleError> {
        Self::parse(tag)
    }
}

impl TryFrom<&str> for Locale {
    type Error = LocaleError;

    fn try_from(tag: &str) -> Result<Self, LocaleError> {
        Self::parse(tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_kept_in_its_usual_case() {
        for (tag, written) in [
            ("en", "en"),
            ("EN_us", "en-US"),
            ("zh-hant-tw", "zh-Hant-TW"),
            ("es-419", "es-419"),
            ("iw-IL", "he-IL"),
            ("in", "id"),
            ("inh", "inh"),
        ] {
            assert_eq!(Locale::parse(tag).map(|locale| locale.to_string()).as_deref(), Ok(written), "{tag}");
        }
        assert_eq!(Locale::new("fr").script(), None);
        assert_eq!(Locale::new("fr").region(), None);
        assert_eq!(size_of::<Locale>(), 15);
    }

    #[test]
    fn a_malformed_tag_is_refused_with_its_reason() {
        for (tag, error) in [
            ("", LocaleError::Empty),
            ("e", LocaleError::InvalidLanguage),
            ("-US", LocaleError::InvalidLanguage),
            ("abcdefghi", LocaleError::InvalidLanguage),
            ("é", LocaleError::InvalidLanguage),
            (" en", LocaleError::InvalidLanguage),
            ("en-1234", LocaleError::InvalidScript),
            ("en-U1", LocaleError::InvalidRegion),
            ("en-abc", LocaleError::InvalidRegion),
            ("en-", LocaleError::InvalidTag),
            ("en--US", LocaleError::InvalidTag),
            ("en-US-GB", LocaleError::InvalidTag),
            ("en-US-Latn", LocaleError::InvalidTag),
            ("en-u-ca", LocaleError::InvalidTag),
        ] {
            assert_eq!(Locale::parse(tag), Err(error), "{tag:?}");
        }
    }

    #[test]
    fn a_platform_tag_keeps_what_a_locale_has() {
        for (tag, written) in [
            ("en-US", Some("en-US")),
            ("zh-Hans-CN", Some("zh-Hans-CN")),
            ("ca-ES-valencia", Some("ca-ES")),
            ("zh-yue-HK", Some("zh-HK")),
            ("ar-EG-u-nu-latn", Some("ar-EG")),
            ("uz_UZ.UTF-8@cyrillic", Some("uz-Cyrl-UZ")),
            ("de_DE@euro", Some("de-DE")),
            ("C", None),
            ("POSIX", None),
            ("und", None),
            ("", None),
        ] {
            let read = Locale::from_platform_tag(tag).map(|locale| locale.to_string());
            assert_eq!(read.as_deref(), written, "{tag:?}");
        }
    }

    #[test]
    fn the_best_match_is_the_first_wish_that_shares_a_language() {
        let best = |wanted: &[&str], supported: &[&str]| {
            let read = |tags: &[&str]| tags.iter().map(|tag| Locale::new(tag)).collect::<Vec<_>>();
            Locale::best_match(&read(wanted), &read(supported)).map(|index| supported[index].to_owned())
        };
        for (wanted, supported, expected) in [
            (&["fr-CA"][..], &["en", "fr", "fr-CA"][..], Some("fr-CA")),
            (&["fr-CH"], &["en", "fr-CA", "fr"], Some("fr")),
            (&["pt-AO"], &["en", "pt-BR", "pt-PT"], Some("pt-BR")),
            (&["fr", "en-US"], &["en-US", "fr-CA"], Some("fr-CA")),
            (&["zh-HK"], &["zh", "zh-Hant"], Some("zh-Hant")),
            (&["zh-Hant"], &["en", "zh-Hans"], Some("zh-Hans")),
            (&["az-Arab"], &["en", "az"], None),
            (&["ja"], &["en"], None),
            (&[], &["en"], None),
            (&["en"], &[], None),
        ] {
            assert_eq!(best(wanted, supported).as_deref(), expected, "{wanted:?} from {supported:?}");
        }
    }

    #[test]
    fn values_are_formatted_for_the_reader_s_region_in_the_text_s_language() {
        let formatting = |text, wanted| Locale::new(text).formatting_for(Locale::new(wanted)).to_string();
        assert_eq!(formatting("en", "en-GB"), "en-GB");
        assert_eq!(formatting("en-US", "en-GB"), "en-GB");
        assert_eq!(formatting("en-GB", "en"), "en-GB");
        assert_eq!(formatting("en", "de-DE"), "en");
        assert_eq!(formatting("zh-Hans", "zh-TW"), "zh-Hans");
    }
}
