use crate::base::BuildContext;
use crate::{AnyElement, AnyWidget, ContentHash, RequiredChild, Widget};

/// Builds a widget only while a condition holds.
///
/// When the condition is `true` the closure runs and its widget takes this
/// place. When it is `false` the closure is dropped without running, and the
/// place is [absent](Widget::absent): zero-size, painting nothing, and given no
/// gap by `Row`, `Column` and `Flex`.
///
/// The condition is `false` until [`Conditional::condition`] sets it.
///
/// # Notes
///
/// - The closure runs at conversion time, once per build that places the widget.
/// - Flipping the condition replaces the element, so state below it is not kept
///   while it is hidden.
/// - The [`key`](Widget::key) of the built widget is not forwarded, because that
///   widget does not exist until the closure runs.
///
/// # Example
///
/// ```
/// use aimer_widget_core::{Conditional, ErrorWidget};
///
/// let unread = 3;
/// let badge = Conditional::new()
///     .condition(unread > 0)
///     .on_true(move || ErrorWidget::new(&unread.to_string()));
/// ```
pub struct Conditional<F = RequiredChild> {
    condition: bool,
    on_true: F,
}

impl Conditional {
    /// Creates a builder whose condition is `false`.
    ///
    /// Finish it with [`Conditional::on_true`].
    #[inline]
    pub fn new() -> Self {
        Self {
            condition: false,
            on_true: RequiredChild,
        }
    }
    
    /// Creates a builder that need to provide `condition` as argument
    #[inline]
    pub fn with(condition: bool) -> Self {
        Self {
            condition,
            on_true: RequiredChild,
        }
    }

    /// Sets whether the widget is built.
    #[inline]
    pub fn condition(mut self, condition: bool) -> Self {
        self.condition = condition;
        self
    }

    /// Attaches the closure that builds the widget, and completes this builder.
    #[inline]
    pub fn on_true<F, W>(self, on_true: F) -> Conditional<F>
    where
        F: FnOnce() -> W,
        W: Widget,
    {
        Conditional {
            condition: self.condition,
            on_true,
        }
    }

    /// Attaches the closure that builds the widget, completes this builder and then erase the type into [`AnyWidget`]
    #[inline]
    pub fn on_true_any<F, W>(self, on_true: F) -> AnyWidget
    where
        F: 'static + FnOnce() -> W,
        W: Widget,
    {
        Conditional {
            condition: self.condition,
            on_true,
        }
        .notype()
    }
}

impl Default for Conditional {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<F, W> Widget for Conditional<F>
where
    F: FnOnce() -> W,
    W: Widget,
{
    #[inline]
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        // `None` is what `Widget::absent` holds; going through it directly
        // skips erasing a placeholder only to convert it on the next line.
        self.condition.then(self.on_true).to_element(ctx)
    }

    #[inline]
    fn name(&self) -> &'static str {
        "Conditional"
    }

    /// Hashes as an absent widget while the condition is `false`. A closure
    /// cannot be hashed, so there is no hash while it is `true`.
    #[inline]
    fn hash(&self) -> Option<ContentHash> {
        if self.condition {
            None
        } else {
            Widget::hash(&None::<AnyWidget>)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::ErrorWidget;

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

    #[tokio::test]
    async fn a_true_condition_builds_the_widget_once_at_conversion() {
        let builds = Cell::new(0);
        let widget = Conditional::new().condition(true).on_true(|| {
            builds.set(builds.get() + 1);
            ErrorWidget::new("shown")
        });
        assert_eq!(builds.get(), 0);

        let element = widget.to_element(&context());

        assert_eq!(builds.get(), 1);
        assert_eq!(element.name(), "ErrorWidget");
        assert!(!element.is_absent());
    }

    #[tokio::test]
    async fn a_false_condition_is_absent_and_never_runs_the_closure() {
        let builds = Cell::new(0);
        let widget = Conditional::new().condition(false).on_true(|| {
            builds.set(builds.get() + 1);
            ErrorWidget::new("hidden")
        });

        let element = widget.to_element(&context());

        assert_eq!(builds.get(), 0);
        assert!(element.is_absent());
    }

    #[tokio::test]
    async fn the_condition_is_false_by_default_and_absence_survives_erasure() {
        let widget = Conditional::new().on_true(|| ErrorWidget::new("hidden")).boxed();

        assert!(widget.to_element(&context()).is_absent());
    }

    #[test]
    fn only_a_false_condition_can_be_hashed() {
        let hash = |condition| {
            Widget::hash(
                &Conditional::new()
                    .condition(condition)
                    .on_true(|| ErrorWidget::new("a")),
            )
        };

        assert_eq!(hash(false), Widget::hash(&None::<AnyWidget>));
        assert!(hash(false).is_some());
        assert_eq!(hash(true), None);
    }
}
