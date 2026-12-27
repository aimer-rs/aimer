//! What a widget reads of the current language.

use std::fmt;
use std::ops::Deref;

use aimer_i18n::Locale;
use aimer_provider::ProviderContext;
use aimer_widget::base::BuildContext;

/// The messages of an application: a struct with a field for each, and a `static` of it for each language.
///
/// There is nothing to implement; the trait gives the struct [`Translation::of`].
///
/// # Examples
///
/// ```
/// use aimer_localization::Translation;
/// use aimer_widget::base::BuildContext;
///
/// struct Strings {
///     save: &'static str,
/// }
///
/// impl Translation for Strings {}
///
/// fn label(ctx: &BuildContext) -> &'static str {
///     Strings::of(ctx).save
/// }
/// ```
pub trait Translation: Sized + 'static {
    /// Returns the messages in the current language, and builds the calling widget again when it changes.
    ///
    /// # Panics
    ///
    /// Panics when no [`Localized`](crate::Localized) with these messages is above the widget, or outside a widget build.
    #[track_caller]
    fn of(context: &BuildContext) -> L10n<Self> {
        let Some(current) = context.try_watch::<L10n<Self>>() else {
            panic!(
                "No `Localized` with `{}` found in the current widget scope",
                std::any::type_name::<Self>()
            )
        };
        *current
    }
}

/// The messages of an application in one language, with the locale to format values in.
///
/// It is `Copy` and dereferences to the messages.
pub struct L10n<T: 'static> {
    strings: &'static T,
    locale: Locale,
}

impl<T> L10n<T> {
    /// Pairs messages with a locale of their language, for a test or for text outside the widget tree.
    #[inline]
    pub const fn new(locale: Locale, strings: &'static T) -> Self {
        Self { strings, locale }
    }

    /// The locale to format numbers, dates and plurals in. Its language is that of the messages, and its region that of the
    /// reader when they named one.
    #[inline]
    pub const fn locale(&self) -> Locale {
        self.locale
    }

    /// The same messages, for a reader from elsewhere.
    pub(crate) fn with_locale(self, locale: Locale) -> Self {
        Self { locale, ..self }
    }

    pub(crate) fn is(&self, other: &Self) -> bool {
        self.locale == other.locale && std::ptr::eq(self.strings, other.strings)
    }
}

impl<T> Clone for L10n<T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for L10n<T> {}

impl<T> Deref for L10n<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        self.strings
    }
}

impl<T> fmt::Debug for L10n<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("L10n").field("locale", &self.locale).finish_non_exhaustive()
    }
}

/// Returns the current locale, and builds the calling widget again when it changes. `None` without a
/// [`Localized`](crate::Localized) above the widget.
///
/// This is for a widget that formats values and does not know the messages of the application; others have
/// [`L10n::locale`].
///
/// # Panics
///
/// Panics when called outside a widget build below a `Localized`.
#[track_caller]
pub fn watch_locale(context: &BuildContext) -> Option<Locale> {
    context.try_watch::<Locale>().map(|locale| *locale)
}
