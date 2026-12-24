//! Colors as CSS writes them: read from any of its common notations, and written in the one that is asked for.

use aimer_widget::base::Color;

/// A way CSS writes a color down.
///
/// # Examples
///
/// ```
/// use aimer_picker::ColorNotation;
/// use aimer_widget::base::Color;
///
/// let (color, notation) = ColorNotation::parse("rgb(255 0 0 / 50%)").unwrap();
/// assert_eq!(color, Color::Rgba(255, 0, 0, 128));
/// assert_eq!(notation, ColorNotation::Rgb);
/// assert_eq!(ColorNotation::Hex.format(color), "#ff000080");
/// ```
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ColorNotation {
    /// `#rrggbb`, and `#rrggbbaa` for a color that is not opaque.
    #[default]
    Hex,
    /// `rgb(r, g, b)`, and `rgba(r, g, b, a)` for a color that is not opaque.
    Rgb,
    /// `hsl(h, s%, l%)`, and `hsla(h, s%, l%, a)` for a color that is not opaque.
    Hsl,
}

impl ColorNotation {
    /// Reads a color: a hexadecimal one of three, four, six or eight digits, `rgb()`, `rgba()`, `hsl()` or `hsla()` with commas or
    /// with spaces, or a name, which is given as [`Hex`](Self::Hex). The case of the letters and the blanks around do not matter.
    /// `None` for what is none of these, such as a half-typed one.
    pub fn parse(text: &str) -> Option<(Color, Self)> {
        let text = text.trim();
        if let Some(digits) = text.strip_prefix('#') {
            return Some((hex(digits)?, Self::Hex));
        }
        let Some((name, rest)) = text.split_once('(') else {
            return Some((named(text)?, Self::Hex));
        };
        let arguments = Arguments::parse(rest.strip_suffix(')')?)?;
        if name.eq_ignore_ascii_case("rgb") || name.eq_ignore_ascii_case("rgba") {
            let channel = |text: &str| number(text, 255.0).map(|value| value.clamp(0.0, 255.0).round() as u8);
            let [red, green, blue] = arguments.channels;
            Some((
                Color::Rgba(channel(red)?, channel(green)?, channel(blue)?, arguments.alpha),
                Self::Rgb,
            ))
        } else if name.eq_ignore_ascii_case("hsl") || name.eq_ignore_ascii_case("hsla") {
            let [hue, saturation, lightness] = arguments.channels;
            let share = |text: &str| {
                // The sign is not needed in the newer way of writing it.
                Some((number(text.strip_suffix('%').unwrap_or(text), 1.0)? / 100.0).clamp(0.0, 1.0))
            };
            let (red, green, blue) = Color::hsl_to_rgb(degrees(hue)?, share(saturation)?, share(lightness)?);
            Some((Color::Rgba(red, green, blue, arguments.alpha), Self::Hsl))
        } else {
            None
        }
    }

    /// Writes `color`. What is written reads back as the same color, but for the few that [`Hsl`](Self::Hsl) cannot tell apart in
    /// two decimals.
    pub fn format(self, color: Color) -> String {
        let (red, green, blue, alpha) = color.to_rgba();
        match self {
            Self::Hex if alpha == u8::MAX => format!("#{red:02x}{green:02x}{blue:02x}"),
            Self::Hex => format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}"),
            Self::Rgb if alpha == u8::MAX => format!("rgb({red}, {green}, {blue})"),
            Self::Rgb => format!("rgba({red}, {green}, {blue}, {})", alpha_text(alpha)),
            Self::Hsl => {
                let [hue, saturation, lightness] = hsl_text(color);
                if alpha == u8::MAX {
                    format!("hsl({hue}, {saturation}%, {lightness}%)")
                } else {
                    format!("hsla({hue}, {saturation}%, {lightness}%, {})", alpha_text(alpha))
                }
            }
        }
    }

    /// The notation after this one, the first after the last.
    pub fn next(self) -> Self {
        match self {
            Self::Hex => Self::Rgb,
            Self::Rgb => Self::Hsl,
            Self::Hsl => Self::Hex,
        }
    }

    /// What the notation is called, in capitals.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hex => "HEX",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
        }
    }
}

/// The hue in degrees (`0..360`), and the saturation and the lightness (`0.0..=1.0`), of `color`, as [`Color::Hsl`] takes them.
pub fn hsl_of(color: Color) -> (f32, f32, f32) {
    let (red, green, blue, _) = color.to_rgba();
    let (hue, max, min) = hue_of(red, green, blue);
    let lightness = (max + min) / 2.0;
    let chroma = max - min;
    let saturation = if chroma == 0.0 {
        0.0
    } else {
        chroma / (1.0 - (2.0 * lightness - 1.0).abs())
    };
    (hue, saturation.min(1.0), lightness)
}

/// The hue of a color in degrees, none being zero, and its largest and smallest channel as shares of one.
pub(crate) fn hue_of(red: u8, green: u8, blue: u8) -> (f32, f32, f32) {
    let (max, min) = (red.max(green).max(blue), red.min(green).min(blue));
    let chroma = f32::from(max) - f32::from(min);
    let step = |a: u8, b: u8| (f32::from(a) - f32::from(b)) / chroma;
    let hue = if chroma == 0.0 {
        0.0
    } else if max == red {
        60.0 * step(green, blue).rem_euclid(6.0)
    } else if max == green {
        60.0 * (step(blue, red) + 2.0)
    } else {
        60.0 * (step(red, green) + 4.0)
    };
    (hue, f32::from(max) / 255.0, f32::from(min) / 255.0)
}

/// The three channels of a color as `hsl()` takes them, without the signs, in as few decimals as read back as the color.
fn hsl_text(color: Color) -> [String; 3] {
    let (hue, saturation, lightness) = hsl_of(color);
    let (red, green, blue, _) = color.to_rgba();
    let written = |decimals: usize| [hue, saturation * 100.0, lightness * 100.0].map(|value| trimmed(value, decimals));
    (0..2)
        .map(written)
        .find(|[h, s, l]| {
            let value = |text: &String| text.parse::<f32>().expect("a number that was just written");
            Color::hsl_to_rgb(value(h) % 360.0, value(s) / 100.0, value(l) / 100.0) == (red, green, blue)
        })
        .unwrap_or_else(|| written(2))
}

/// An alpha channel as a share of one, in as few decimals as read back as the channel.
fn alpha_text(alpha: u8) -> String {
    let share = f32::from(alpha) / 255.0;
    (1..3)
        .map(|decimals| trimmed(share, decimals))
        .find(|text| {
            text.parse::<f32>()
                .is_ok_and(|share| (share * 255.0).round() as u8 == alpha)
        })
        .unwrap_or_else(|| trimmed(share, 3))
}

/// `value` in at most so many decimals, with none that say nothing.
fn trimmed(value: f32, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// What is between the parentheses of a color function.
struct Arguments<'a> {
    channels: [&'a str; 3],
    alpha: u8,
}

impl<'a> Arguments<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let (channels, alpha) = match text.split_once('/') {
            Some((channels, alpha)) => (channels, Some(alpha.trim())),
            None => (text, None),
        };
        let mut parts: Box<dyn Iterator<Item = &str>> = if channels.contains(',') {
            Box::new(channels.split(',').map(str::trim))
        } else {
            Box::new(channels.split_ascii_whitespace())
        };
        let channels = [parts.next()?, parts.next()?, parts.next()?];
        let alpha = match (alpha, parts.next()) {
            (Some(_), Some(_)) => return None,
            (Some(alpha), None) | (None, Some(alpha)) => (number(alpha, 1.0)?.clamp(0.0, 1.0) * 255.0).round() as u8,
            (None, None) => u8::MAX,
        };
        parts.next().is_none().then_some(Self { channels, alpha })
    }
}

/// A number, or a percentage of `whole`. `none` is zero.
fn number(text: &str, whole: f32) -> Option<f32> {
    if text.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    let (digits, share) = match text.strip_suffix('%') {
        Some(digits) => (digits, Some(whole)),
        None => (text, None),
    };
    // `inf` and `NaN` are numbers to Rust and not to CSS.
    let written = digits
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+' | b'e' | b'E'));
    written
        .then(|| digits.parse::<f32>().ok())
        .flatten()
        .filter(|value| value.is_finite())
        .map(|value| match share {
            Some(whole) => value * whole / 100.0,
            None => value,
        })
}

/// An angle in degrees, turned into `0..360`.
fn degrees(text: &str) -> Option<f32> {
    let lower = text.to_ascii_lowercase();
    let (digits, factor) = [
        ("grad", 0.9),
        ("deg", 1.0),
        ("rad", 180.0 / std::f32::consts::PI),
        ("turn", 360.0),
    ]
    .into_iter()
    .find_map(|(unit, factor)| Some((lower.strip_suffix(unit)?, factor)))
    .unwrap_or((&lower, 1.0));
    if digits.ends_with('%') {
        return None;
    }
    // A hair under zero is turned into 360 itself.
    let turned = (number(digits, 1.0)? * factor).rem_euclid(360.0);
    Some(if turned >= 360.0 { 0.0 } else { turned })
}

fn hex(digits: &str) -> Option<Color> {
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let doubled = |shift: u32| (((value >> shift) & 0xF) * 0x11) as u8;
    match digits.len() {
        3 => Some(Color::Rgb(doubled(8), doubled(4), doubled(0))),
        4 => Some(Color::Rgba(doubled(12), doubled(8), doubled(4), doubled(0))),
        6 => Some(Color::Hex(value)),
        8 => Some(Color::HexA(value)),
        _ => None,
    }
}

/// The color CSS gives a name to.
fn named(name: &str) -> Option<Color> {
    // The longest name has twenty letters.
    if name.len() > 20 || !name.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let name = name.to_ascii_lowercase();
    if name == "transparent" {
        return Some(Color::Transparent);
    }
    NAMED
        .binary_search_by_key(&name.as_str(), |(name, _)| name)
        .ok()
        .map(|at| Color::Hex(NAMED[at].1))
}

/// The names of CSS, in order.
const NAMED: [(&str, u32); 148] = [
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn color(text: &str) -> Option<Color> {
        ColorNotation::parse(text).map(|(color, _)| color)
    }

    #[test]
    fn every_notation_of_css_is_read() {
        let half_red = Some(Color::Rgba(255, 0, 0, 128));
        for text in [
            "#ff000080",
            " #FF000080 ",
            "rgba(255, 0, 0, 0.5)",
            "rgb(255 0 0 / 50%)",
            "RGB(100% 0% 0% / .5)",
            "hsla(0, 100%, 50%, 0.5)",
            "hsl(1turn 100% 50% / 50%)",
            "hsl(-360deg 100 50 / 0.5)",
        ] {
            assert_eq!(color(text), half_red, "{text}");
        }
        assert_eq!(color("#1a2"), Some(Color::Rgb(0x11, 0xAA, 0x22)));
        assert_eq!(color("#1a2f"), Some(Color::Rgb(0x11, 0xAA, 0x22)));
        assert_eq!(color("RebeccaPurple"), Some(Color::Hex(0x663399)));
        assert_eq!(color("transparent"), Some(Color::Transparent));
        assert_eq!(color("rgb(300, -5, none)"), Some(Color::Rgb(255, 0, 0)));
    }

    #[test]
    fn what_is_no_color_is_not_read() {
        for text in [
            "",
            "#",
            "#12",
            "#12345",
            "#1234567",
            "#ggg",
            "#é12",
            "rgb(1, 2)",
            "rgb(1, 2, 3, 4, 5)",
            "rgb(1 2 3",
            "rgb(inf 0 0)",
            "rgb(1, 2, 3, 0.5 / 1)",
            "hsl(5% 1% 1%)",
            "url(a)",
            "reddish",
            "var(--a)",
            "currentcolor",
        ] {
            assert_eq!(color(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_names_are_in_order_so_that_each_is_found() {
        assert!(NAMED.is_sorted_by(|a, b| a.0 < b.0));
        for (name, value) in NAMED {
            assert_eq!(color(name), Some(Color::Hex(value)), "{name}");
        }
    }

    #[test]
    fn what_is_written_reads_back_as_the_same_color() {
        for red in (0..=255_u8).step_by(15) {
            for green in (0..=255_u8).step_by(17) {
                for blue in (0..=255_u8).step_by(5) {
                    let color = Color::Rgba(red, green, blue, blue ^ 0x5A);
                    for notation in [ColorNotation::Hex, ColorNotation::Rgb, ColorNotation::Hsl] {
                        let text = notation.format(color);
                        assert_eq!(ColorNotation::parse(&text), Some((color, notation)), "{text}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_color_is_written_shortly() {
        assert_eq!(ColorNotation::Hex.format(Color::RED), "#ff0000");
        assert_eq!(
            ColorNotation::Rgb.format(Color::Rgba(1, 2, 3, 128)),
            "rgba(1, 2, 3, 0.5)"
        );
        assert_eq!(ColorNotation::Rgb.format(Color::Transparent), "rgba(0, 0, 0, 0)");
        assert_eq!(
            ColorNotation::Hsl.format(Color::Rgb(255, 0, 255)),
            "hsl(300, 100%, 50%)"
        );
        assert_eq!(ColorNotation::Hsl.format(Color::WHITE), "hsl(0, 0%, 100%)");
    }
}
