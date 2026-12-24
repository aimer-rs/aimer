//! Where in the source a widget was created, for an inspector to show.

use crate::AnyElement;
use crate::inspect::InspectProperties;

/// The line of source a widget was created on.
///
/// A widget's constructor takes one with [`here`](Self::here), keeps it, and
/// hands it to the element it becomes with [`AnyElement::created_at`]. An
/// inspector then shows it as that element's `source` property.
///
/// Only a debug build can be inspected. In a release build this is empty and
/// takes no room.
///
/// # Examples
///
/// ```
/// use aimer_element::CreatedAt;
///
/// struct Badge {
///     created_at: CreatedAt,
/// }
///
/// impl Badge {
///     // `#[track_caller]` is what makes the line the caller's, not this one.
///     #[track_caller]
///     fn new() -> Self {
///         Self { created_at: CreatedAt::here() }
///     }
/// }
/// ```
#[derive(Clone, Copy, Debug, Default)]
pub struct CreatedAt {
    #[cfg(debug_assertions)]
    location: Option<&'static std::panic::Location<'static>>,
}

/// Where a widget was created is no part of what it is, so two widgets that
/// differ only in this are equal.
impl PartialEq for CreatedAt {
    #[inline]
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for CreatedAt {}

impl CreatedAt {
    /// The line that called this, or, from a `#[track_caller]` function, the
    /// line that called that function.
    #[inline]
    #[track_caller]
    pub const fn here() -> Self {
        Self {
            #[cfg(debug_assertions)]
            location: Some(std::panic::Location::caller()),
        }
    }

    /// Adds the `source` property, as `file:line`, when the place is known.
    #[cfg(debug_assertions)]
    pub(crate) fn tell(self, properties: &mut InspectProperties) {
        if let Some(location) = self.location {
            properties.add("source", format_args!("{}:{}", location.file(), location.line()));
        }
    }
}

impl AnyElement {
    /// Notes where the widget this element was made from was created. See
    /// [`CreatedAt`].
    ///
    /// Call it on the element the widget boxed itself: called on an element that
    /// was handed back by another widget, it replaces that widget's place.
    #[inline]
    #[must_use]
    pub fn created_at(self, at: CreatedAt) -> Self {
        #[cfg(debug_assertions)]
        self.set_created_at(at);
        #[cfg(not(debug_assertions))]
        let _ = at;
        self
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use crate::base::BuildContext;
    use crate::{Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement};

    struct Leaf;

    impl VisitorElement for Leaf {}
    impl EventElement for Leaf {}
    impl LayoutElement for Leaf {}
    impl Rebuildable for Leaf {}

    impl Drawable for Leaf {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl Element for Leaf {
        fn name(&self) -> &'static str {
            "Leaf"
        }

        fn inspect(&self, properties: &mut InspectProperties) {
            properties.add("own", 1);
        }
    }

    fn said(element: &AnyElement) -> Vec<(String, String)> {
        let mut properties = InspectProperties::default();
        element.inspect(&mut properties);
        properties.into_entries()
    }

    fn pair(name: &str, value: impl ToString) -> (String, String) {
        (name.to_owned(), value.to_string())
    }

    #[test]
    fn an_element_says_where_it_was_created_before_anything_else() {
        let (at, line) = (CreatedAt::here(), line!());
        let element = Leaf.boxed().created_at(at);
        assert_eq!(
            said(&element),
            [pair("source", format_args!("{}:{line}", file!())), pair("own", 1)]
        );
    }

    #[test]
    fn an_element_nobody_placed_says_only_its_own() {
        assert_eq!(said(&Leaf.boxed()), [pair("own", 1)]);
        assert_eq!(said(&Leaf.boxed().created_at(CreatedAt::default())), [pair("own", 1)]);
    }

    #[test]
    fn a_tracked_constructor_reports_its_callers_line() {
        #[track_caller]
        fn make() -> AnyElement {
            let at = CreatedAt::here();
            Leaf.boxed().created_at(at)
        }
        let (element, line) = (make(), line!());
        assert_eq!(said(&element)[0], pair("source", format_args!("{}:{line}", file!())));
    }
}
