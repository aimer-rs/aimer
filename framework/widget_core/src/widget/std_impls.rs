//! [`Widget`] for the standard sum types, so a conditional child needs no
//! `if … else { placeholder }` at the call site.
//!
//! `()` deliberately has no implementation: it is the type of a `build` that
//! forgot its value (a stray trailing `;`), and making it a widget would turn
//! that compile error into a silently empty UI.

use aimer_attribute::{Dimension, Size};

use crate::base::BuildContext;
use crate::{
    AnyElement, ContentHash, ContentHasher, Drawable, Element, EventElement, EventTreeRole, Key, LayoutElement,
    Rebuildable, VisitorElement, Widget,
};

/// The name `None` reports, as a widget and as an element.
const VACANT: &str = "Vacant";

/// The element an empty slot builds: a zero-size leaf that paints nothing.
///
/// Every `None` converts to this same type, so flipping a slot between `None`
/// and `Some` is an ordinary element replacement, and an empty slot never
/// branches in layout, event or draw code: it is a leaf like any other.
struct Vacant;

impl VisitorElement for Vacant {}

impl Element for Vacant {
    #[inline]
    fn name(&self) -> &'static str {
        VACANT
    }
}

impl Drawable for Vacant {
    // No children and no state, so nothing below it can change.
    #[inline]
    fn reusable_walk(&self) -> bool {
        true
    }

    #[inline]
    fn update(&self, _: &BuildContext) {}

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }
}

impl EventElement for Vacant {
    #[inline]
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}

impl LayoutElement for Vacant {
    #[inline]
    fn is_absent(&self) -> bool {
        true
    }

    #[inline]
    fn is_layout_stable(&self) -> bool {
        true
    }

    #[inline]
    fn size(&self) -> Option<Size> {
        Some(Size {
            width: Dimension::Px(0.0),
            height: Dimension::Px(0.0),
        })
    }
}

impl Rebuildable for Vacant {}

/// The hash of an empty slot: its type is all there is to hash.
///
/// `Some` for every `None`, so a retained part holding an empty slot can still
/// be recognised as unchanged.
#[inline]
fn vacant_hash() -> Option<ContentHash> {
    ContentHasher::new::<Vacant>().finish_hash()
}

/// An optional widget is a widget: `Some` is the widget inside, `None` is an
/// empty, zero-size placeholder.
///
/// The widget's [`key`](Widget::key), [`name`](Widget::name),
/// [`hash`](Widget::hash) and [`text_content`](Widget::text_content) are
/// forwarded, because `Some(widget)` builds exactly the element `widget` would.
/// `None` has no key or text, is named `"Vacant"` and hashes to a constant.
///
/// # Notes
///
/// - `Row`, `Column` and `Flex` give `None` no slot: it adds no gap and is not
///   counted when justifying. A `FlexList` with a declared `item_extent` still
///   reserves that extent, and a `Grid` still gives it a cell.
/// - Flipping a slot between `None` and `Some` replaces the element in it,
///   because the two build different element types. Keep one `Some` where a
///   widget stays and only its content changes.
/// - `Option<W>` is also a widget where a child is *required*, so
///   `.child(None)` cannot infer `W`; write `None::<MyWidget>`.
///
/// # Example
///
/// ```
/// use aimer_widget_core::{ErrorWidget, Widget};
///
/// fn badge(unread: bool) -> Option<ErrorWidget> {
///     unread.then(|| ErrorWidget::new("3"))
/// }
///
/// assert_eq!(badge(true).name(), "ErrorWidget");
/// assert_eq!(badge(false).name(), "Vacant");
/// ```
impl<W: Widget> Widget for Option<W> {
    #[inline]
    fn key(&self) -> Option<Key> {
        self.as_ref().and_then(W::key)
    }

    #[inline]
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        match self {
            Some(widget) => widget.to_element(ctx),
            None => Vacant.boxed(),
        }
    }

    #[inline]
    fn name(&self) -> &'static str {
        match self {
            Some(widget) => widget.name(),
            None => VACANT,
        }
    }

    #[inline]
    fn hash(&self) -> Option<ContentHash> {
        match self {
            Some(widget) => widget.hash(),
            None => vacant_hash(),
        }
    }

    #[inline]
    fn text_content(&self) -> Option<&str> {
        self.as_ref().and_then(W::text_content)
    }
}

/// A result of two widgets is a widget: `Ok` is the first, `Err` the second.
///
/// Like [`Option`], it forwards [`key`](Widget::key), [`name`](Widget::name),
/// [`hash`](Widget::hash) and [`text_content`](Widget::text_content) from
/// whichever arm is present, since that arm builds the element. Its hash is the
/// arm's own, with no variant tag: an `Ok` and an `Err` holding equal widgets
/// build the same element, so treating them as unchanged is correct.
///
/// It suits a `build` that shows content or the reason there is none, with `?`
/// left out of it: both arms are widgets, so nothing needs unwrapping.
///
/// # Example
///
/// ```
/// use aimer_widget_core::{ErrorWidget, Widget};
///
/// fn load(ok: bool) -> Result<ErrorWidget, ErrorWidget> {
///     if ok { Ok(ErrorWidget::new("loaded")) } else { Err(ErrorWidget::new("failed")) }
/// }
///
/// assert_eq!(load(false).name(), "ErrorWidget");
/// ```
impl<T: Widget, E: Widget> Widget for Result<T, E> {
    #[inline]
    fn key(&self) -> Option<Key> {
        match self {
            Ok(widget) => widget.key(),
            Err(widget) => widget.key(),
        }
    }

    #[inline]
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        match self {
            Ok(widget) => widget.to_element(ctx),
            Err(widget) => widget.to_element(ctx),
        }
    }

    #[inline]
    fn name(&self) -> &'static str {
        match self {
            Ok(widget) => widget.name(),
            Err(widget) => widget.name(),
        }
    }

    #[inline]
    fn hash(&self) -> Option<ContentHash> {
        match self {
            Ok(widget) => widget.hash(),
            Err(widget) => widget.hash(),
        }
    }

    #[inline]
    fn text_content(&self) -> Option<&str> {
        match self {
            Ok(widget) => widget.text_content(),
            Err(widget) => widget.text_content(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::base::BuildContext;
    use crate::{AnyElement, AnyWidget, ContentHash, ErrorWidget, Key, Widget};

    fn context() -> BuildContext<'static> {
        let canvas = {
            let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
            aimer_canvas::FrameCanvas::new(inner)
        };
        BuildContext::new(
            canvas,
            Default::default(),
            1.0,
            Default::default(),
            Default::default(),
            crate::base::WindowHandle::headless(Default::default(), 1.0),
            tokio::runtime::Handle::current(),
        )
    }

    /// Reports every identity the framework reads from a widget, so a test can
    /// see whether a wrapper forwards it.
    struct Probe;

    impl Widget for Probe {
        fn key(&self) -> Option<Key> {
            Some(Key::from("probe"))
        }

        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            ErrorWidget::new("probe").to_element(ctx)
        }

        fn name(&self) -> &'static str {
            "Probe"
        }

        fn hash(&self) -> Option<ContentHash> {
            crate::ContentHasher::new::<Self>().finish_hash()
        }

        fn text_content(&self) -> Option<&str> {
            Some("probe text")
        }
    }

    /// A widget that cannot be hashed, as one holding a closure would be.
    struct Unhashable;

    impl Widget for Unhashable {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            ErrorWidget::new("unhashable").to_element(ctx)
        }
    }

    fn hash_of(widget: &impl Widget) -> Option<ContentHash> {
        Widget::hash(widget)
    }

    #[tokio::test]
    async fn some_forwards_everything_the_framework_reads_from_its_widget() {
        let widget = Some(Probe);
        assert_eq!(widget.key(), Some(Key::from("probe")));
        assert_eq!(widget.name(), "Probe");
        assert_eq!(hash_of(&widget), hash_of(&Probe));
        assert_eq!(widget.text_content(), Some("probe text"));
        assert_eq!(
            widget.to_element(&context()).name(),
            Probe.to_element(&context()).name()
        );
    }

    #[tokio::test]
    async fn none_is_an_empty_hashable_placeholder() {
        let widget: Option<Probe> = None;
        assert_eq!(widget.key(), None);
        assert_eq!(widget.text_content(), None);
        assert_eq!(widget.name(), "Vacant");
        assert_eq!(hash_of(&widget), hash_of(&None::<Probe>));
        let element = widget.to_element(&context());
        assert_eq!(element.name(), "Vacant");
        // Nothing to lay out: the placeholder is a zero-size leaf.
        let size = element.size().expect("the placeholder declares its size");
        assert_eq!(
            format!("{:?}", size),
            format!(
                "{:?}",
                aimer_attribute::Size {
                    width: aimer_attribute::Dimension::Px(0.0),
                    height: aimer_attribute::Dimension::Px(0.0),
                }
            )
        );
    }

    /// An empty slot must still be recognisable as unchanged, and as different
    /// from a filled one, or a retained part could neither skip nor update.
    #[test]
    fn none_hashes_apart_from_some_and_stays_hashable_beside_an_unhashable_widget() {
        assert!(hash_of(&None::<Unhashable>).is_some());
        assert_ne!(hash_of(&None::<Probe>), hash_of(&Some(Probe)));
        // The widget decides whether `Some` can be hashed.
        assert_eq!(hash_of(&Some(Unhashable)), None);
    }

    #[tokio::test]
    async fn flipping_between_none_and_some_changes_the_element() {
        let ctx = context();
        let some = Some(ErrorWidget::new("a")).to_element(&ctx);
        let none = None::<ErrorWidget>.to_element(&ctx);
        assert_eq!(some.name(), "ErrorWidget");
        assert_ne!(some.name(), none.name());
    }

    #[tokio::test]
    async fn an_optional_erased_widget_is_a_widget() {
        let ctx = context();
        let filled: Option<AnyWidget> = Some(Probe.boxed());
        assert_eq!(filled.name(), "Probe");
        assert_eq!(filled.to_element(&ctx).name(), "ErrorWidget");
        let empty: Option<AnyWidget> = None;
        assert_eq!(empty.to_element(&ctx).name(), "Vacant");
    }

    #[tokio::test]
    async fn ok_and_err_each_forward_their_own_widget() {
        let ctx = context();
        let ok: Result<Probe, ErrorWidget> = Ok(Probe);
        assert_eq!(ok.key(), Some(Key::from("probe")));
        assert_eq!(ok.name(), "Probe");
        assert_eq!(hash_of(&ok), hash_of(&Probe));
        assert_eq!(ok.text_content(), Some("probe text"));

        let err: Result<Probe, ErrorWidget> = Err(ErrorWidget::new("bad"));
        assert_eq!(err.key(), None);
        assert_eq!(err.name(), "ErrorWidget");
        assert_eq!(hash_of(&err), hash_of(&ErrorWidget::new("bad")));
        assert_eq!(err.text_content(), None);
        assert_eq!(err.to_element(&ctx).name(), "ErrorWidget");
    }

    #[test]
    fn the_hash_follows_the_variant_and_the_widget_inside() {
        let ok = |message| -> Result<ErrorWidget, ErrorWidget> { Ok(ErrorWidget::new(message)) };
        let err = |message| -> Result<ErrorWidget, ErrorWidget> { Err(ErrorWidget::new(message)) };
        assert_eq!(hash_of(&ok("a")), hash_of(&ok("a")));
        assert_ne!(hash_of(&ok("a")), hash_of(&ok("b")));
        assert_ne!(hash_of(&err("a")), hash_of(&err("b")));
        // Both arms build the very same element for the same widget, so a
        // retained part may treat them as unchanged.
        assert_eq!(hash_of(&ok("a")), hash_of(&err("a")));
        let unhashable: Result<Unhashable, Probe> = Ok(Unhashable);
        assert_eq!(hash_of(&unhashable), None);
    }
}
