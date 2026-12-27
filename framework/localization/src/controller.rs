//! The handle that changes the language.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use aimer_i18n::Locale;
use aimer_provider::ProviderContext;
use aimer_widget::base::BuildContext;

/// Puts the locale at a position among the languages on screen.
type Show = Box<dyn Fn(usize, Locale)>;

struct Shared {
    /// What was asked for; `None` follows the system.
    chosen: Cell<Option<Locale>>,
    current: Cell<Locale>,
    supported: RefCell<Rc<[Locale]>>,
    system: fn() -> Vec<Locale>,
    show: Show,
}

/// Changes the language of the [`Localized`](crate::Localized) that owns it.
///
/// It is cheap to clone, and every clone is of the same language.
///
/// # Examples
///
/// ```
/// use aimer_i18n::Locale;
/// use aimer_localization::LocaleController;
/// use aimer_widget::base::BuildContext;
///
/// fn french_button(ctx: &BuildContext) -> impl Fn() {
///     let controller = LocaleController::of(ctx);
///     move || controller.set(Locale::new("fr"))
/// }
/// ```
#[derive(Clone)]
pub struct LocaleController(Rc<Shared>);

impl LocaleController {
    pub(crate) fn new(system: fn() -> Vec<Locale>, supported: Rc<[Locale]>, chosen: Option<Locale>, show: Show) -> Self {
        let controller = Self(Rc::new(Shared {
            chosen: Cell::new(chosen),
            current: Cell::new(Locale::default()),
            supported: RefCell::new(supported),
            system,
            show,
        }));
        controller.resolve();
        controller
    }

    /// Returns the controller of the nearest [`Localized`](crate::Localized) above.
    ///
    /// This does not build the widget again when the language changes: one that shows it reads it with
    /// [`Translation::of`](crate::Translation::of) or [`watch_locale`](crate::watch_locale).
    ///
    /// # Panics
    ///
    /// Panics when no `Localized` is above the widget.
    #[track_caller]
    pub fn of(context: &BuildContext) -> Self {
        let Some(controller) = context.try_read::<Self>() else {
            panic!("No `Localized` found in the current widget scope")
        };
        Self::clone(&controller)
    }

    /// Returns the current locale, whose language is one of [`LocaleController::supported`].
    #[inline]
    pub fn locale(&self) -> Locale {
        self.0.current.get()
    }

    /// Returns the languages there are messages for, in the order they were given.
    #[inline]
    pub fn supported(&self) -> Rc<[Locale]> {
        self.0.supported.borrow().clone()
    }

    /// Returns the position in [`LocaleController::supported`] of the language on screen.
    pub fn selected(&self) -> usize {
        Locale::best_match(&[self.locale()], &self.supported()).unwrap_or(0)
    }

    /// Returns whether the language is the system's choice and not one made with [`LocaleController::set`].
    #[inline]
    pub fn follows_system(&self) -> bool {
        self.0.chosen.get().is_none()
    }

    /// Changes to the supported language that suits `locale` best, or to the first one when none does.
    ///
    /// The region of `locale` is kept for dates and numbers: `en-GB` shows the messages for `en` with British dates.
    pub fn set(&self, locale: Locale) {
        self.0.chosen.set(Some(locale));
        self.resolve();
    }

    /// Hands the choice back to the system, whose languages are read again.
    pub fn follow_system(&self) {
        self.0.chosen.set(None);
        self.resolve();
    }

    pub(crate) fn set_supported(&self, supported: Rc<[Locale]>) {
        *self.0.supported.borrow_mut() = supported;
        self.resolve();
    }

    fn resolve(&self) {
        let wanted = match self.0.chosen.get() {
            Some(locale) => vec![locale],
            None => (self.0.system)(),
        };
        let supported = self.supported();
        let best = |wanted: &[Locale]| Locale::best_match(wanted, &supported);
        let (index, locale) = match best(&wanted) {
            Some(index) => {
                let wish = wanted.iter().find(|wish| best(&[**wish]).is_some());
                let wish = *wish.expect("a list that matches has a wish that does");
                (index, supported[index].formatting_for(wish))
            }
            None => (0, supported[0]),
        };
        self.0.current.set(locale);
        (self.0.show)(index, locale);
    }
}

impl PartialEq for LocaleController {
    /// Two controllers are equal when they change the same language.
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for LocaleController {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocaleController")
            .field("locale", &self.locale())
            .field("follows_system", &self.follows_system())
            .finish()
    }
}
