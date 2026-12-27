//! What months, days and halves of the day are called, and with which day weeks begin.

use crate::{Locale, Weekday};

type Months = [&'static str; 12];
type Weekdays = [&'static str; 7];

struct Names {
    /// As they are written alone, over a calendar.
    months: &'static Months,
    /// As they are written in a date, where that is another form.
    months_in_date: &'static Months,
    weekdays: &'static Weekdays,
    /// Short enough for the columns of a calendar.
    weekdays_short: &'static Weekdays,
    periods: [&'static str; 2],
}

const AM_PM: [&str; 2] = ["AM", "PM"];

macro_rules! names {
    ($name:ident, $months:expr, $in_date:expr, $weekdays:expr, $short:expr, $periods:expr) => {
        static $name: Names = Names {
            months: &$months,
            months_in_date: &$in_date,
            weekdays: &$weekdays,
            weekdays_short: &$short,
            periods: $periods,
        };
    };
}

const EN_MONTHS: Months = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const EN_WEEKDAYS: Weekdays = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const EN_WEEKDAYS_SHORT: Weekdays = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
names!(EN, EN_MONTHS, EN_MONTHS, EN_WEEKDAYS, EN_WEEKDAYS_SHORT, AM_PM);

const FR_MONTHS: Months = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
const FR_WEEKDAYS: Weekdays = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const FR_WEEKDAYS_SHORT: Weekdays = ["lu", "ma", "me", "je", "ve", "sa", "di"];
names!(FR, FR_MONTHS, FR_MONTHS, FR_WEEKDAYS, FR_WEEKDAYS_SHORT, AM_PM);

const DE_MONTHS: Months = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
const DE_WEEKDAYS: Weekdays = ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"];
const DE_WEEKDAYS_SHORT: Weekdays = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
names!(DE, DE_MONTHS, DE_MONTHS, DE_WEEKDAYS, DE_WEEKDAYS_SHORT, AM_PM);

const DE_AT_MONTHS: Months = ["Jänner", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
names!(DE_AT, DE_AT_MONTHS, DE_AT_MONTHS, DE_WEEKDAYS, DE_WEEKDAYS_SHORT, AM_PM);

const ES_MONTHS: Months = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
const ES_WEEKDAYS: Weekdays = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
const ES_WEEKDAYS_SHORT: Weekdays = ["lu", "ma", "mi", "ju", "vi", "sá", "do"];
names!(ES, ES_MONTHS, ES_MONTHS, ES_WEEKDAYS, ES_WEEKDAYS_SHORT, ["a. m.", "p. m."]);

const IT_MONTHS: Months = ["gennaio", "febbraio", "marzo", "aprile", "maggio", "giugno", "luglio", "agosto", "settembre", "ottobre", "novembre", "dicembre"];
const IT_WEEKDAYS: Weekdays = ["lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato", "domenica"];
const IT_WEEKDAYS_SHORT: Weekdays = ["lu", "ma", "me", "gi", "ve", "sa", "do"];
names!(IT, IT_MONTHS, IT_MONTHS, IT_WEEKDAYS, IT_WEEKDAYS_SHORT, AM_PM);

const PT_MONTHS: Months = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const PT_WEEKDAYS: Weekdays = ["segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado", "domingo"];
const PT_WEEKDAYS_SHORT: Weekdays = ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"];
names!(PT, PT_MONTHS, PT_MONTHS, PT_WEEKDAYS, PT_WEEKDAYS_SHORT, AM_PM);

const RU_MONTHS: Months = ["январь", "февраль", "март", "апрель", "май", "июнь", "июль", "август", "сентябрь", "октябрь", "ноябрь", "декабрь"];
const RU_MONTHS_IN_DATE: Months = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
const RU_WEEKDAYS: Weekdays = ["понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье"];
const RU_WEEKDAYS_SHORT: Weekdays = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"];
names!(RU, RU_MONTHS, RU_MONTHS_IN_DATE, RU_WEEKDAYS, RU_WEEKDAYS_SHORT, AM_PM);

const AR_MONTHS: Months = ["يناير", "فبراير", "مارس", "أبريل", "مايو", "يونيو", "يوليو", "أغسطس", "سبتمبر", "أكتوبر", "نوفمبر", "ديسمبر"];
const AR_WEEKDAYS: Weekdays = ["الاثنين", "الثلاثاء", "الأربعاء", "الخميس", "الجمعة", "السبت", "الأحد"];
const AR_WEEKDAYS_SHORT: Weekdays = ["ن", "ث", "ر", "خ", "ج", "س", "ح"];
names!(AR, AR_MONTHS, AR_MONTHS, AR_WEEKDAYS, AR_WEEKDAYS_SHORT, ["ص", "م"]);

const AR_LEVANT_MONTHS: Months = ["كانون الثاني", "شباط", "آذار", "نيسان", "أيار", "حزيران", "تموز", "آب", "أيلول", "تشرين الأول", "تشرين الثاني", "كانون الأول"];
names!(AR_LEVANT, AR_LEVANT_MONTHS, AR_LEVANT_MONTHS, AR_WEEKDAYS, AR_WEEKDAYS_SHORT, ["ص", "م"]);

const AR_MAGHREB_MONTHS: Months = ["جانفي", "فيفري", "مارس", "أفريل", "ماي", "جوان", "جويلية", "أوت", "سبتمبر", "أكتوبر", "نوفمبر", "ديسمبر"];
names!(AR_MAGHREB, AR_MAGHREB_MONTHS, AR_MAGHREB_MONTHS, AR_WEEKDAYS, AR_WEEKDAYS_SHORT, ["ص", "م"]);

const AR_MA_MONTHS: Months = ["يناير", "فبراير", "مارس", "أبريل", "ماي", "يونيو", "يوليوز", "غشت", "شتنبر", "أكتوبر", "نونبر", "دجنبر"];
names!(AR_MA, AR_MA_MONTHS, AR_MA_MONTHS, AR_WEEKDAYS, AR_WEEKDAYS_SHORT, ["ص", "م"]);

const AR_MR_MONTHS: Months = ["يناير", "فبراير", "مارس", "إبريل", "مايو", "يونيو", "يوليو", "أغشت", "شتمبر", "أكتوبر", "نوفمبر", "دجمبر"];
names!(AR_MR, AR_MR_MONTHS, AR_MR_MONTHS, AR_WEEKDAYS, AR_WEEKDAYS_SHORT, ["ص", "م"]);

const ZH_MONTHS: Months = ["一月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "十一月", "十二月"];
const ZH_WEEKDAYS: Weekdays = ["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"];
const ZH_WEEKDAYS_SHORT: Weekdays = ["一", "二", "三", "四", "五", "六", "日"];
names!(ZH, ZH_MONTHS, ZH_MONTHS, ZH_WEEKDAYS, ZH_WEEKDAYS_SHORT, ["上午", "下午"]);

const JA_MONTHS: Months = ["1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月"];
const JA_WEEKDAYS: Weekdays = ["月曜日", "火曜日", "水曜日", "木曜日", "金曜日", "土曜日", "日曜日"];
const JA_WEEKDAYS_SHORT: Weekdays = ["月", "火", "水", "木", "金", "土", "日"];
names!(JA, JA_MONTHS, JA_MONTHS, JA_WEEKDAYS, JA_WEEKDAYS_SHORT, ["午前", "午後"]);

const KO_MONTHS: Months = ["1월", "2월", "3월", "4월", "5월", "6월", "7월", "8월", "9월", "10월", "11월", "12월"];
const KO_WEEKDAYS: Weekdays = ["월요일", "화요일", "수요일", "목요일", "금요일", "토요일", "일요일"];
const KO_WEEKDAYS_SHORT: Weekdays = ["월", "화", "수", "목", "금", "토", "일"];
names!(KO, KO_MONTHS, KO_MONTHS, KO_WEEKDAYS, KO_WEEKDAYS_SHORT, ["오전", "오후"]);

const KM_MONTHS: Months = ["មករា", "កុម្ភៈ", "មីនា", "មេសា", "ឧសភា", "មិថុនា", "កក្កដា", "សីហា", "កញ្ញា", "តុលា", "វិច្ឆិកា", "ធ្នូ"];
const KM_WEEKDAYS: Weekdays = ["ចន្ទ", "អង្គារ", "ពុធ", "ព្រហស្បតិ៍", "សុក្រ", "សៅរ៍", "អាទិត្យ"];
const KM_WEEKDAYS_SHORT: Weekdays = ["ច", "អ", "ព", "ព", "ស", "ស", "អ"];
names!(KM, KM_MONTHS, KM_MONTHS, KM_WEEKDAYS, KM_WEEKDAYS_SHORT, AM_PM);

fn names(locale: Locale) -> &'static Names {
    match (locale.language(), locale.region()) {
        ("fr", _) => &FR,
        ("de", Some("AT")) => &DE_AT,
        ("de", _) => &DE,
        ("es", _) => &ES,
        ("it", _) => &IT,
        ("pt", _) => &PT,
        ("ru", _) => &RU,
        ("ar", Some("IQ" | "JO" | "LB" | "PS" | "SY")) => &AR_LEVANT,
        ("ar", Some("DZ" | "TN")) => &AR_MAGHREB,
        ("ar", Some("MA")) => &AR_MA,
        ("ar", Some("MR")) => &AR_MR,
        ("ar", _) => &AR,
        ("zh", _) => &ZH,
        ("ja", _) => &JA,
        ("ko", _) => &KO,
        ("km", _) => &KM,
        _ => &EN,
    }
}

/// The names of months, days and halves of the day are in English for a language the README does not list, where there is
/// nothing better to show over a calendar. [`format_date`](crate::format_date) writes no names for those.
impl Locale {
    /// The names of the months from January, as they are written alone.
    #[inline]
    pub fn month_names(&self) -> &'static [&'static str; 12] {
        names(*self).months
    }

    /// The names of the days from Monday, whatever the weeks begin with.
    #[inline]
    pub fn weekday_names(&self) -> &'static [&'static str; 7] {
        names(*self).weekdays
    }

    /// The names of the days from Monday, short enough for the columns of a calendar.
    #[inline]
    pub fn short_weekday_names(&self) -> &'static [&'static str; 7] {
        names(*self).weekdays_short
    }

    /// The names of the halves of the day on a 12-hour clock, the one before noon first.
    pub fn day_period_names(&self) -> &'static [&'static str; 2] {
        match (self.language(), self.region()) {
            ("en", Some("CA")) | ("es", Some("CU" | "MX" | "US")) => &["a.m.", "p.m."],
            ("en", Some("AU" | "HK" | "JM" | "NZ" | "PK" | "SG")) => &["am", "pm"],
            _ => &names(*self).periods,
        }
    }

    /// The name of a day of the week.
    #[inline]
    pub fn weekday_name(&self, weekday: Weekday) -> &'static str {
        self.weekday_names()[usize::from(weekday.index())]
    }

    /// The day weeks begin with in the region, or where most speakers of the language live when the tag names none.
    pub fn first_weekday(&self) -> Weekday {
        let region = self.region().unwrap_or(match self.language() {
            "en" => "US",
            "ar" => "EG",
            "pt" => "BR",
            "ja" => "JP",
            "ko" => "KR",
            "km" => "KH",
            "zh" if self.script() == Some("Hant") => "TW",
            "he" => "IL",
            "hi" => "IN",
            "th" => "TH",
            "id" => "ID",
            "fa" => "IR",
            "ur" => "PK",
            _ => "",
        });
        match region {
            "MV" => Weekday::Friday,
            "AF" | "BH" | "DJ" | "DZ" | "EG" | "IQ" | "IR" | "JO" | "KW" | "LY" | "OM" | "QA" | "SD" | "SY" => {
                Weekday::Saturday
            }
            "AG" | "AS" | "BD" | "BR" | "BS" | "BT" | "BW" | "BZ" | "CA" | "CO" | "DM" | "DO" | "ET" | "GT" | "GU" | "HK"
            | "HN" | "ID" | "IL" | "IN" | "IS" | "JM" | "JP" | "KE" | "KH" | "KR" | "LA" | "MH" | "MM" | "MO" | "MT" | "MX"
            | "MZ" | "NI" | "NP" | "PA" | "PE" | "PH" | "PK" | "PR" | "PT" | "PY" | "SA" | "SG" | "SV" | "TH" | "TT" | "TW"
            | "UM" | "US" | "VE" | "VI" | "WS" | "YE" | "ZA" | "ZW" => Weekday::Sunday,
            _ => Weekday::Monday,
        }
    }

    pub(crate) fn month_name_in_date(&self, month: u8) -> &'static str {
        names(*self).months_in_date[usize::from(month - 1)]
    }

    pub(crate) fn day_period_name(&self, hour: u8) -> &'static str {
        self.day_period_names()[usize::from(hour >= 12)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_alone_may_have_another_form_than_in_a_date() {
        let russian = Locale::new("ru");
        assert_eq!(russian.month_names()[4], "май");
        assert_eq!(russian.month_name_in_date(5), "мая");
        assert_eq!(Locale::new("fr").month_names()[4], "mai");
        assert_eq!(Locale::new("ja").month_names()[4], "5月");
    }

    #[test]
    fn names_differ_by_region_where_people_do() {
        assert_eq!(Locale::new("de-AT").month_names()[0], "Jänner");
        assert_eq!(Locale::new("de-DE").month_names()[0], "Januar");
        assert_eq!(Locale::new("ar-SY").month_names()[1], "شباط");
        assert_eq!(Locale::new("ar-EG").month_names()[1], "فبراير");
        assert_eq!(Locale::new("en-AU").day_period_names(), &["am", "pm"]);
    }

    #[test]
    fn a_language_without_names_has_english_ones() {
        assert_eq!(Locale::new("xx").month_names(), Locale::new("en").month_names());
        assert_eq!(Locale::new("xx").weekday_name(Weekday::Sunday), "Sunday");
    }

    #[test]
    fn weeks_begin_with_the_region_s_day() {
        for (tag, weekday) in [
            ("en", Weekday::Sunday),
            ("en-GB", Weekday::Monday),
            ("fr", Weekday::Monday),
            ("fr-CA", Weekday::Sunday),
            ("ar", Weekday::Saturday),
            ("ar-SA", Weekday::Sunday),
            ("zh", Weekday::Monday),
            ("zh-Hant", Weekday::Sunday),
            ("xx", Weekday::Monday),
        ] {
            assert_eq!(Locale::new(tag).first_weekday(), weekday, "{tag}");
        }
    }
}
