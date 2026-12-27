//! Text direction, and what it means for horizontal navigation.

use std::fmt;

use crate::Locale;

/// The inline direction used by text, layout, and logical navigation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Left-to-right direction, used by most locales.
    Ltr,
    /// Right-to-left direction, used by Arabic, Hebrew, and related locales.
    Rtl,
}

impl Direction {
    /// Returns whether this direction is right-to-left.
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }
}

impl fmt::Display for Direction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Ltr => "ltr",
            Self::Rtl => "rtl",
        })
    }
}

/// A logical horizontal navigation intent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationIntent {
    /// Move toward the logical start or previous item.
    Previous,
    /// Move toward the logical end or next item.
    Next,
    /// Move to the logical start edge.
    Start,
    /// Move to the logical end edge.
    End,
}

/// A physical horizontal navigation direction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhysicalNavigation {
    /// Move toward the physical left edge.
    Left,
    /// Move toward the physical right edge.
    Right,
}

/// Direction-aware policy for layout-facing and keyboard-facing navigation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionPolicy {
    direction: Direction,
    mirror_horizontal_navigation: bool,
    mirror_horizontal_gestures: bool,
}

impl DirectionPolicy {
    /// Creates the policy implied by a locale.
    pub fn for_locale(locale: Locale) -> Self {
        Self {
            direction: locale.direction(),
            mirror_horizontal_navigation: locale.direction().is_rtl(),
            mirror_horizontal_gestures: locale.direction().is_rtl(),
        }
    }

    /// Creates an explicit left-to-right policy.
    pub const fn ltr() -> Self {
        Self {
            direction: Direction::Ltr,
            mirror_horizontal_navigation: false,
            mirror_horizontal_gestures: false,
        }
    }

    /// Creates an explicit right-to-left policy.
    pub const fn rtl() -> Self {
        Self {
            direction: Direction::Rtl,
            mirror_horizontal_navigation: true,
            mirror_horizontal_gestures: true,
        }
    }

    /// Returns the text/layout direction.
    pub const fn direction(self) -> Direction {
        self.direction
    }

    /// Returns whether this policy is right-to-left.
    pub const fn is_rtl(self) -> bool {
        self.direction.is_rtl()
    }

    /// Returns whether physical horizontal navigation is mirrored.
    pub const fn mirrors_horizontal_navigation(self) -> bool {
        self.mirror_horizontal_navigation
    }

    /// Returns whether horizontal swipe gestures should be mirrored.
    pub const fn mirrors_horizontal_gestures(self) -> bool {
        self.mirror_horizontal_gestures
    }

    /// Resolves a logical intent to a physical left/right movement.
    pub const fn physical_for(self, intent: NavigationIntent) -> PhysicalNavigation {
        let ltr = !self.mirror_horizontal_navigation;
        match (ltr, intent) {
            (true, NavigationIntent::Previous | NavigationIntent::Start)
            | (false, NavigationIntent::Next | NavigationIntent::End) => PhysicalNavigation::Left,
            _ => PhysicalNavigation::Right,
        }
    }

    /// Resolves a physical left/right movement to a logical intent.
    pub const fn logical_for(self, direction: PhysicalNavigation) -> NavigationIntent {
        match (self.mirror_horizontal_navigation, direction) {
            (false, PhysicalNavigation::Left) | (true, PhysicalNavigation::Right) => NavigationIntent::Previous,
            _ => NavigationIntent::Next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_follows_the_language_and_an_explicit_script_wins() {
        for tag in ["ar", "ar-EG", "he", "fa-IR", "ur", "az-Arab", "pa-Arab-PK", "iw"] {
            assert_eq!(Locale::new(tag).direction(), Direction::Rtl, "{tag}");
        }
        for tag in ["en", "az", "zh-Hant", "ar-Latn", "xx"] {
            assert_eq!(Locale::new(tag).direction(), Direction::Ltr, "{tag}");
        }
    }

    #[test]
    fn navigation_is_mirrored_right_to_left_and_reads_back() {
        let ltr = DirectionPolicy::for_locale(Locale::new("en"));
        let rtl = DirectionPolicy::for_locale(Locale::new("ar"));
        assert_eq!((ltr, rtl), (DirectionPolicy::ltr(), DirectionPolicy::rtl()));
        assert_eq!(ltr.physical_for(NavigationIntent::Next), PhysicalNavigation::Right);
        assert_eq!(rtl.physical_for(NavigationIntent::Next), PhysicalNavigation::Left);
        assert_eq!(rtl.physical_for(NavigationIntent::Start), PhysicalNavigation::Right);
        for policy in [ltr, rtl] {
            for intent in [NavigationIntent::Next, NavigationIntent::Previous] {
                assert_eq!(policy.logical_for(policy.physical_for(intent)), intent);
            }
        }
    }
}
