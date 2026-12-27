//! The localization page: one set of messages in five languages, and a switch between them.
//!
//! [`Localized`] is around the page alone here, where an application has it around everything.

use aimer::i18n::{
    CivilDate, CivilDateTime, CivilTime, DateStyle, NumberFormat, Plural, TimeStyle, format_date,
    format_number, format_time,
};
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::picker::{Calendar, Date, DateBounds, DatePanel, DateSelectionMode};
use aimer::style::{
    BoxAlignment, BoxDecoration, Color, FontWeight, LayoutSpacing, OverflowBehavior, TextStyle,
    Theme, ThemeData,
};
use aimer::text::Text;
use aimer::{
    AnyWidget, BuildContext, Column, Container, Dimension, LocaleController,
    Localized, Row, ScrollAxis, Scrollable, SizedBox, StatelessWidget, Translation, Widget,
};

use crate::theme;

/// Narrow enough for a phone.
const CARD_WIDTH: f32 = 340.0;
/// Room for the longest label.
const LABEL_WIDTH: f32 = 110.0;

/// What each language is called by those who speak it, in the order they are given to [`Localized`].
const LANGUAGES: [&str; 5] = ["English", "Français", "Русский", "ខ្មែរ", "中文"];

struct Strings {
    greeting: &'static str,
    items: Plural,
    locale_label: &'static str,
    date_label: &'static str,
    time_label: &'static str,
    number_label: &'static str,
    system: &'static str,
}

impl Translation for Strings {}

static EN: Strings = Strings {
    greeting: "Welcome",
    items: Plural::other("{count} items in the cart").one("{count} item in the cart"),
    locale_label: "Locale",
    date_label: "Date",
    time_label: "Time",
    number_label: "Number",
    system: "System",
};

static FR: Strings = Strings {
    greeting: "Bienvenue",
    items: Plural::other("{count} articles dans le panier").one("{count} article dans le panier"),
    locale_label: "Locale",
    date_label: "Date",
    time_label: "Heure",
    number_label: "Nombre",
    system: "Système",
};

static RU: Strings = Strings {
    greeting: "Добро пожаловать",
    items: Plural::other("{count} товара в корзине")
        .one("{count} товар в корзине")
        .few("{count} товара в корзине")
        .many("{count} товаров в корзине"),
    locale_label: "Локаль",
    date_label: "Дата",
    time_label: "Время",
    number_label: "Число",
    system: "Системный",
};

static KM: Strings = Strings {
    greeting: "សូមស្វាគមន៍",
    items: Plural::other("ទំនិញ {count} ក្នុងកន្ត្រក"),
    locale_label: "មូលដ្ឋាន",
    date_label: "កាលបរិច្ឆេទ",
    time_label: "ម៉ោង",
    number_label: "លេខ",
    system: "ប្រព័ន្ធ",
};

static ZH: Strings = Strings {
    greeting: "欢迎",
    items: Plural::other("购物车中有 {count} 件商品"),
    locale_label: "区域",
    date_label: "日期",
    time_label: "时间",
    number_label: "数字",
    system: "跟随系统",
};

/// Builds the localization page without starting an application.
pub fn i18n_example() -> impl Widget {
    Localized::new()
        .language("en", &EN)
        .language("fr", &FR)
        .language("ru", &RU)
        .language("km", &KM)
        .language("zh-Hans", &ZH)
        .child(
            Scrollable::new()
                .axis(ScrollAxis::Vertical)
                .child(I18nExample),
        )
}

#[derive(StatelessWidget)]
struct I18nExample;

impl StatelessWidget for I18nExample {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = ThemeData::copied(ctx);
        let l10n = Strings::of(ctx);
        let locale = l10n.locale();
        let controller = LocaleController::of(ctx);

        let supported = controller.supported();
        let follows = controller.follows_system();
        let system = controller.clone();
        let mut choices = vec![choice(l10n.system, follows, &theme, move || {
            system.follow_system()
        })];
        choices.extend(LANGUAGES.into_iter().enumerate().map(|(index, name)| {
            let (controller, language) = (controller.clone(), supported[index]);
            let chosen = !follows && index == controller.selected();
            choice(name, chosen, &theme, move || controller.set(language))
        }));

        let moment = CivilDateTime::new(
            CivilDate::new(2024, 5, 15).expect("the example's date exists"),
            CivilTime::new(15, 5, 0).expect("the example's time exists"),
        );
        let price = NumberFormat::new().fraction_digits(2, 2);
        let items = [1, 3, 1_234].map(|count| {
            text(
                l10n.items.format(locale, count),
                16,
                theme.on_surface_color,
                FontWeight::Normal,
            )
        });
        let mut lines = vec![
            text(l10n.greeting, 28, theme.on_surface_color, FontWeight::Bold),
            SizedBox::new()
                .height(Dimension::Px(4.0))
                .boxed(),
        ];
        lines.extend(items);
        lines.push(
            SizedBox::new()
                .height(Dimension::Px(8.0))
                .boxed(),
        );
        lines.extend([
            value(l10n.locale_label, locale.to_string(), &theme),
            value(
                l10n.date_label,
                format_date(locale, moment.date(), DateStyle::Full),
                &theme,
            ),
            value(
                l10n.time_label,
                format_time(locale, moment.time(), TimeStyle::Short),
                &theme,
            ),
            value(
                l10n.number_label,
                format_number(locale, 1_234_567.5, price),
                &theme,
            ),
        ]);

        Column::new()
            .horizontal_alignment(BoxAlignment::Start)
            .gaps(LayoutSpacing::new().bottom(20))
            .children([
                Row::new()
                    .overflow(OverflowBehavior::Wrap)
                    .gaps(LayoutSpacing::all(8))
                    .children(choices)
                    .boxed(),
                Row::new()
                    .overflow(OverflowBehavior::Wrap)
                    .vertical_alignment(BoxAlignment::Start)
                    .gaps(LayoutSpacing::new().right(20).bottom(20))
                    .children([
                        Container::new()
                            .width(Dimension::Px(CARD_WIDTH))
                            .padding(LayoutSpacing::all(20))
                            .box_decoration(
                                BoxDecoration::new()
                                    .background_color(theme::raised_surface(&theme))
                                    .border_radius(12),
                            )
                            .child(
                                Column::new()
                                    .horizontal_alignment(BoxAlignment::Start)
                                    .gaps(LayoutSpacing::new().bottom(8))
                                    .children(lines),
                            )
                            .boxed(),
                        DatePanel::new()
                            .calendar(calendar())
                            .locale(locale)
                            .boxed(),
                    ])
                    .boxed(),
            ])
    }
}

/// A language to choose, filled when it is the one that was chosen.
fn choice(
    label: &'static str,
    chosen: bool,
    theme: &ThemeData,
    press: impl Fn() + 'static,
) -> AnyWidget {
    let (background, color) = if chosen {
        (theme.primary_color, theme.on_primary_color)
    } else {
        (theme::raised_surface(theme), theme.on_surface_color)
    };
    GestureDetector::new()
        .on_tap(press)
        .child(
            Container::new()
                .padding(
                    LayoutSpacing::new()
                        .left(14)
                        .right(14)
                        .top(8)
                        .bottom(8),
                )
                .box_decoration(
                    BoxDecoration::new()
                        .background_color(background)
                        .border_radius(18),
                )
                .child(
                    Text::new(label).text_style(
                        TextStyle::new()
                            .font_size(15)
                            .color(color),
                    ),
                ),
        )
        .boxed()
}

/// What a value is, and how the locale writes it.
fn value(label: &'static str, written: String, theme: &ThemeData) -> AnyWidget {
    Row::new()
        .children([
            SizedBox::new()
                .width(Dimension::Px(LABEL_WIDTH))
                .child(text(
                    label,
                    15,
                    theme::muted_text(theme),
                    FontWeight::Normal,
                ))
                .boxed(),
            text(written, 15, theme.primary_color, FontWeight::Bold),
        ])
        .boxed()
}

fn text(
    words: impl Into<String>,
    size: u32,
    color: Color,
    weight: FontWeight,
) -> AnyWidget {
    Text::new(words.into())
        .text_style(
            TextStyle::new()
                .font_size(size)
                .font_weight(weight)
                .color(color),
        )
        .boxed()
}

/// A calendar with the date of the example selected.
fn calendar() -> Calendar {
    let date = Date::try_new(2024, 5, 15).expect("the example's date exists");
    let mut calendar = Calendar::try_new(date, DateBounds::unbounded(), DateSelectionMode::Single)
        .expect("any day is in no bounds");
    calendar
        .select(date)
        .expect("any day can be selected");
    calendar
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::AimerApp;
    use aimer::i18n::Locale;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The page with a widget beside it that hands out the controller.
    struct Probe(Rc<RefCell<Option<LocaleController>>>);

    impl Widget for Probe {
        fn to_element(self, ctx: &BuildContext) -> aimer::AnyElement {
            *self.0.borrow_mut() = Some(LocaleController::of(ctx));
            I18nExample.to_element(ctx)
        }
    }

    #[test]
    fn the_page_is_shown_in_every_language_it_offers() {
        let found = Rc::new(RefCell::new(None));
        let page = Localized::new()
            .language("en", &EN)
            .language("fr", &FR)
            .language("ru", &RU)
            .language("km", &KM)
            .language("zh-Hans", &ZH)
            .locale(Locale::new("en"))
            .child(Probe(found.clone()));
        let mut app = AimerApp::start_headless(theme::provide(page));
        app.pump_frames(2);

        let controller = found.borrow().clone().expect("the page was built");
        assert_eq!(controller.supported().len(), LANGUAGES.len());
        for (index, language) in controller.supported().iter().enumerate() {
            controller.set(*language);
            app.pump_frames(2);
            assert_eq!(controller.selected(), index, "{language}");
        }
    }

    #[test]
    fn russian_counts_take_their_forms() {
        let russian = Locale::new("ru");
        assert_eq!(RU.items.format(russian, 1), "1 товар в корзине");
        assert_eq!(RU.items.format(russian, 3), "3 товара в корзине");
        assert_eq!(RU.items.format(russian, 5), "5 товаров в корзине");
    }
}
