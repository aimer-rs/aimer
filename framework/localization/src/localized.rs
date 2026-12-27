//! The widget that puts a language on everything below it.

use std::any::type_name;
use std::cell::RefCell;
use std::fmt::Debug;
use std::marker::PhantomData;
use std::rc::Rc;

use aimer_i18n::Locale;
use aimer_provider::{Provider, ProviderStore};
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, AnyWidget, ChildBuilder, CreatedAt, Element, RequiredChild, State, StateView, StatefulElement, Widget,
};

use crate::{L10n, LocaleController, system_locales};

/// Gives everything below it the messages of an application in the language of the reader.
///
/// Name the languages with [`Localized::language`] and attach the application with [`Localized::child`]. A widget below reads
/// the messages with [`Translation::of`](crate::Translation::of) and changes the language through [`LocaleController`].
///
/// # Examples
///
/// ```
/// use aimer_localization::Localized;
/// # struct App;
/// # impl aimer_widget::Widget for App {
/// #     fn to_element(self, _ctx: &aimer_widget::base::BuildContext) -> aimer_widget::AnyElement {
/// #         unreachable!("this example only builds the widget")
/// #     }
/// # }
///
/// struct Strings {
///     greeting: &'static str,
/// }
///
/// static EN: Strings = Strings { greeting: "Welcome" };
/// static FR: Strings = Strings { greeting: "Bienvenue" };
///
/// let app = Localized::new().language("en", &EN).language("fr", &FR).child(App);
/// ```
pub struct Localized<T: 'static, W = RequiredChild> {
    languages: Vec<L10n<T>>,
    locale: Option<Locale>,
    system: fn() -> Vec<Locale>,
    child: ChildBuilder,
    marker: PhantomData<W>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<T: 'static> Localized<T> {
    /// Creates a builder without languages.
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            languages: Vec::new(),
            locale: None,
            system: system_locales,
            child: ChildBuilder::required(),
            marker: PhantomData,
            created_at: CreatedAt::here(),
        }
    }

    /// Adds a language: the locale of its messages, and the messages. The first one is for readers of none of them.
    ///
    /// # Panics
    ///
    /// Panics when `locale` is a malformed tag.
    #[track_caller]
    pub fn language(mut self, locale: impl TryInto<Locale, Error: Debug>, strings: &'static T) -> Self {
        let locale = locale.try_into().expect("a language needs a well-formed locale tag");
        self.languages.push(L10n::new(locale, strings));
        self
    }

    /// Sets the locale the application starts in, such as one the reader chose before. `None` follows the system, as does not
    /// calling this.
    ///
    /// Once the widget is in the tree, giving it another locale than before replaces what [`LocaleController::set`] chose.
    #[inline]
    pub fn locale(mut self, locale: impl Into<Option<Locale>>) -> Self {
        self.locale = locale.into();
        self
    }

    /// Attaches the application and completes the widget.
    ///
    /// # Panics
    ///
    /// Panics when no language was added.
    #[inline]
    #[track_caller]
    pub fn child<C: Widget + 'static>(self, child: C) -> Localized<T, C> {
        assert!(!self.languages.is_empty(), "Localized::language must be called before child");
        Localized {
            languages: self.languages,
            locale: self.locale,
            system: self.system,
            child: ChildBuilder::from_widget(child),
            marker: PhantomData,
            created_at: self.created_at,
        }
    }

    /// Attaches the application and erases the type of the completed widget.
    #[inline]
    #[track_caller]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<T: 'static> Default for Localized<T> {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static, W: Widget + 'static> Widget for Localized<T, W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        // Named after the messages: a state is only kept for a widget of the same name, and one of other messages has another.
        StatefulElement::new_with_name::<Self, LocalizedState<T, W>>(self, ctx, type_name::<Localized<T>>(), None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        type_name::<Localized<T>>()
    }
}

/// What the widgets below read, and what changes it.
struct Published<T: 'static> {
    languages: Rc<RefCell<Vec<L10n<T>>>>,
    controller: LocaleController,
    strings: ProviderStore<L10n<T>>,
    locale: ProviderStore<Locale>,
    handle: ProviderStore<LocaleController>,
}

impl<T: 'static> Published<T> {
    fn new(languages: Vec<L10n<T>>, chosen: Option<Locale>, system: fn() -> Vec<Locale>) -> Self {
        let supported = languages.iter().map(L10n::locale).collect();
        let strings = ProviderStore::new(languages[0]);
        let locale = ProviderStore::new(languages[0].locale());
        let languages = Rc::new(RefCell::new(languages));
        let show = {
            let (languages, strings, locale) = (languages.clone(), strings.clone(), locale.clone());
            move |index: usize, current: Locale| {
                let next = languages.borrow()[index].with_locale(current);
                // An update builds every reader again, also one that changes nothing.
                if !strings.read().is(&next) {
                    strings.update(|strings| *strings = next);
                }
                if *locale.read() != current {
                    locale.update(|locale| *locale = current);
                }
            }
        };
        let controller = LocaleController::new(system, supported, chosen, Box::new(show));
        Self {
            languages,
            handle: ProviderStore::new(controller.clone()),
            controller,
            strings,
            locale,
        }
    }
}

/// Retained state for [`Localized`].
pub struct LocalizedState<T: 'static, W> {
    languages: Vec<L10n<T>>,
    /// The locale the parent gave last, to tell a new one from the same one again.
    configured: Option<Locale>,
    system: fn() -> Vec<Locale>,
    child: ChildBuilder,
    /// Made when the state mounts, so that one that only brings a new configuration does not ask the system.
    published: Option<Published<T>>,
    marker: PhantomData<W>,
}

impl<T: 'static, W: Widget + 'static> State<Localized<T, W>> for LocalizedState<T, W> {
    fn create(widget: Localized<T, W>) -> Self {
        Self {
            languages: widget.languages,
            configured: widget.locale,
            system: widget.system,
            child: widget.child,
            published: None,
            marker: PhantomData,
        }
    }

    fn init_state(&mut self) {
        self.published = Some(Published::new(self.languages.clone(), self.configured, self.system));
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
        self.system = new.system;
        let same = self.languages.len() == new.languages.len()
            && self.languages.iter().zip(&new.languages).all(|(old, new)| old.is(new));
        let reconfigured = self.configured != new.configured;
        self.languages = new.languages;
        self.configured = new.configured;

        let Some(published) = &self.published else {
            return;
        };
        if !same {
            *published.languages.borrow_mut() = self.languages.clone();
            published
                .controller
                .set_supported(self.languages.iter().map(L10n::locale).collect());
        }
        if reconfigured {
            match self.configured {
                Some(locale) => published.controller.set(locale),
                None => published.controller.follow_system(),
            }
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let published = this.published.as_ref().expect("a state is mounted before it builds");
        Provider::new()
            .store(published.strings.clone())
            .store(published.locale.clone())
            .store(published.handle.clone())
            .child(this.child.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use aimer_i18n::Plural;
    use aimer_quiver::winit::dpi::PhysicalSize;
    use aimer_quiver::{AimerApp, HeadlessAimerApp, HeadlessOptions};
    use aimer_container::SizedBox;
    use aimer_widget::{StatelessElement, StateUpdater};

    use super::*;
    use crate::{Translation, watch_locale};

    struct Strings {
        greeting: &'static str,
        items: Plural,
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
    static ZH: Strings = Strings {
        greeting: "欢迎",
        items: Plural::other("{count} 件"),
    };

    /// What the widgets below saw, one entry a build.
    #[derive(Default)]
    struct Seen {
        strings: RefCell<Vec<String>>,
        locales: RefCell<Vec<String>>,
        bystander: Cell<u32>,
        controller: RefCell<Option<LocaleController>>,
    }

    impl Seen {
        fn controller(&self) -> LocaleController {
            self.controller.borrow().clone().expect("a widget found the controller")
        }

        fn last(&self) -> String {
            self.strings.borrow().last().expect("the reader was built").clone()
        }
    }

    /// A widget that runs `read` in its build and shows nothing of it.
    struct Reader<F>(F);

    impl<F: Fn(&BuildContext) + 'static> Widget for Reader<F> {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatelessElement::from_builder(
                ctx,
                move |ctx| {
                    (self.0)(ctx);
                    SizedBox::new().width(10).height(10).to_element(ctx)
                },
                None,
                "Reader",
            )
            .boxed()
        }
    }

    /// Three widgets side by side in depth: one reads the messages, one the locale, and one neither.
    struct Below(Rc<Seen>);

    impl Widget for Below {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            let (strings, locale, bystander) = (self.0.clone(), self.0.clone(), self.0);
            aimer_flex::Column::new()
                .children([
                    Reader(move |ctx: &BuildContext| {
                        let l10n = Strings::of(ctx);
                        let line = format!("{} {} {}", l10n.locale(), l10n.greeting, l10n.items.format(l10n.locale(), 1234));
                        strings.strings.borrow_mut().push(line);
                    })
                    .boxed(),
                    Reader(move |ctx: &BuildContext| {
                        let seen = watch_locale(ctx).expect("a locale is provided").to_string();
                        locale.locales.borrow_mut().push(seen);
                    })
                    .boxed(),
                    Reader(move |ctx: &BuildContext| {
                        bystander.bystander.set(bystander.bystander.get() + 1);
                        *bystander.controller.borrow_mut() = Some(LocaleController::of(ctx));
                    })
                    .boxed(),
                ])
                .to_element(ctx)
        }
    }

    fn system() -> Vec<Locale> {
        vec![Locale::new("sv"), Locale::new("fr-CA"), Locale::new("en-US")]
    }

    fn localized(seen: &Rc<Seen>, locale: Option<&str>) -> Localized<Strings, Below> {
        let mut widget = Localized::new()
            .language("en", &EN)
            .language("fr", &FR)
            .language(Locale::new("zh-Hans"), &ZH)
            .locale(locale.map(Locale::new));
        widget.system = system;
        widget.child(Below(seen.clone()))
    }

    fn start<W: Widget + 'static>(root: W) -> HeadlessAimerApp<impl Widget + 'static> {
        let options = HeadlessOptions {
            size: PhysicalSize::new(300, 200),
            scale_factor: 1.0,
        };
        let mut app = AimerApp::start_headless_with(root, options);
        app.pump_frames(2);
        app
    }

    #[test]
    fn it_starts_in_the_first_system_language_there_is_text_for() {
        let seen = Rc::<Seen>::default();
        let _app = start(localized(&seen, None));
        assert_eq!(seen.last(), "fr-CA Bienvenue 1\u{a0}234 articles");
        assert!(seen.controller().follows_system());
        assert_eq!(seen.controller().selected(), 1);
    }

    #[test]
    fn a_configured_locale_wins_over_the_system() {
        let seen = Rc::<Seen>::default();
        let _app = start(localized(&seen, Some("en-GB")));
        assert_eq!(seen.last(), "en-GB Welcome 1,234 items");
        assert!(!seen.controller().follows_system());
    }

    #[test]
    fn a_change_builds_only_the_widgets_that_read_the_language() {
        let seen = Rc::<Seen>::default();
        let mut app = start(localized(&seen, Some("en")));
        let controller = seen.controller();
        assert_eq!((seen.strings.borrow().len(), seen.bystander.get()), (1, 1));

        controller.set(Locale::new("zh-CN"));
        app.pump_frames(2);
        assert_eq!(seen.last(), "zh-CN 欢迎 1,234 件");
        assert_eq!(*seen.locales.borrow(), ["en", "zh-CN"]);
        assert_eq!((seen.strings.borrow().len(), seen.bystander.get()), (2, 1));

        // The same again is no change.
        controller.set(Locale::new("zh-CN"));
        app.pump_frames(2);
        assert_eq!(seen.strings.borrow().len(), 2);
    }

    #[test]
    fn a_language_without_text_shows_the_first_one() {
        let seen = Rc::<Seen>::default();
        let mut app = start(localized(&seen, Some("fr")));
        seen.controller().set(Locale::new("ja-JP"));
        app.pump_frames(2);
        assert_eq!(seen.last(), "en Welcome 1,234 items");
        assert_eq!(seen.controller().selected(), 0);
    }

    #[test]
    fn the_choice_can_be_handed_back_to_the_system() {
        let seen = Rc::<Seen>::default();
        let mut app = start(localized(&seen, Some("en")));
        seen.controller().follow_system();
        app.pump_frames(2);
        assert!(seen.last().starts_with("fr-CA Bienvenue"));
        assert!(seen.controller().follows_system());
    }

    /// A parent that can be told to give the widget below it another locale.
    struct Parent {
        seen: Rc<Seen>,
        updater: Rc<RefCell<Option<StateUpdater<ParentState>>>>,
    }

    struct ParentState {
        seen: Rc<Seen>,
        locale: Option<&'static str>,
        updater: Rc<RefCell<Option<StateUpdater<ParentState>>>>,
    }

    impl Widget for Parent {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::new_with_name::<Self, ParentState>(self, ctx, "Parent", None).0.boxed()
        }
    }

    impl State<Parent> for ParentState {
        fn create(widget: Parent) -> Self {
            Self {
                seen: widget.seen,
                locale: Some("en"),
                updater: widget.updater,
            }
        }

        fn on_mount(&mut self, updater: StateUpdater<Self>) {
            *self.updater.borrow_mut() = Some(updater);
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            localized(&this.seen, this.locale)
        }
    }

    #[test]
    fn a_choice_outlives_a_parent_s_rebuild_until_the_parent_decides_anew() {
        let seen = Rc::<Seen>::default();
        let updater = Rc::default();
        let mut app = start(Parent {
            seen: seen.clone(),
            updater: Rc::clone(&updater),
        });
        let updater = updater.borrow().clone().expect("the parent is mounted");
        let controller = seen.controller();

        controller.set(Locale::new("zh-CN"));
        updater.set_state(|_: &mut ParentState| {});
        app.pump_frames(2);
        assert!(seen.last().starts_with("zh-CN"), "a rebuild keeps the choice: {}", seen.last());
        assert_eq!(seen.controller(), controller, "and the controller");

        updater.set_state(|state: &mut ParentState| state.locale = Some("fr"));
        app.pump_frames(2);
        assert!(seen.last().starts_with("fr Bienvenue"), "a new locale replaces it: {}", seen.last());
        assert_eq!(controller.locale(), Locale::new("fr"));
    }

    #[test]
    #[should_panic(expected = "Localized::language must be called before child")]
    fn a_widget_without_languages_is_refused() {
        let _ = Localized::<Strings>::new().child(Below(Rc::default()));
    }
}
