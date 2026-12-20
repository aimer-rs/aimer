use std::marker::PhantomData;

use aimer_animation::{ImplicitAnimatedBuilder, curves};
use aimer_attribute::dimension::Dimension;
use aimer_style::LayoutSpacing;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, AnyWidget, ChildBuilder, CreatedAt, RequiredChild, State, StateView, StatefulElement,
    Widget,
};

use super::spacing::Padding;

/// Keeps its child clear of the on-screen keyboard.
///
/// A phone's software keyboard slides up *over* the application rather than
/// resizing it, so a field near the bottom of the window ends up underneath it.
/// This widget pads its child's bottom edge by the height the keyboard covers
/// (see [`aimer_widget::keyboard_insets`]), so whatever it wraps — a form in a
/// `Column`, a chat composer, a scrollable page — is laid out in the room that
/// is left. A flexible child shrinks, a bottom-aligned one rides up. When the
/// keyboard goes away the padding goes with it. On a device with no software
/// keyboard it adds nothing at all.
///
/// Where the platform animates the keyboard (iOS) the padding follows it over
/// the same time; where it reports the animation frame by frame (Android) each
/// value is applied as it arrives.
///
/// Only this widget and the ones that read the insets themselves are rebuilt
/// when the keyboard moves. The child is retained: it is laid out again in its
/// new room but never rebuilt, so a half-typed field keeps its state.
///
/// # Space that is already kept clear
///
/// The keyboard also covers the strip the home indicator occupies, so the height
/// reported is measured from the very bottom of the window. A page that already
/// sits above the safe area has given that strip up and must not give it up
/// again; [`KeyboardAvoiding::reserved_below`] says how much, and only the rest
/// is taken.
///
/// # Examples
///
/// ```
/// use aimer_container::{KeyboardAvoiding, ZeroSizedBox};
/// use aimer_widget::Widget;
///
/// // A page whose content already stops 34 px above the window's edge.
/// let page = KeyboardAvoiding::new()
///     .reserved_below(34.0)
///     .child(ZeroSizedBox);
/// let _erased = page.boxed();
/// ```
pub struct KeyboardAvoiding<W = RequiredChild> {
    child: ChildBuilder,
    reserved_below: f32,
    marker: PhantomData<W>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for KeyboardAvoiding {
    #[inline]
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl KeyboardAvoiding {
    /// Creates a builder that reserves the whole of the keyboard's height.
    ///
    /// Finish the builder with [`KeyboardAvoiding::child`] or
    /// [`KeyboardAvoiding::box_child`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            child: ChildBuilder::required(),
            reserved_below: 0.0,
            marker: PhantomData,
        }
    }
}

impl<W> KeyboardAvoiding<W> {
    /// Sets how much room below this widget is already kept clear, in logical
    /// pixels.
    ///
    /// Pass the safe area's bottom inset when the widget sits above it, or the
    /// height of a bar that stays under the keyboard's reach. Only the keyboard's
    /// height beyond this is taken from the child. Negative and non-finite values
    /// reserve nothing.
    #[inline]
    pub fn reserved_below(mut self, reserved: f32) -> Self {
        self.reserved_below = if reserved.is_finite() { reserved.max(0.0) } else { 0.0 };
        self
    }

    /// Attaches the required child and completes this builder.
    #[inline]
    pub fn child<C: Widget + 'static>(self, child: C) -> KeyboardAvoiding<C> {
        KeyboardAvoiding {
            created_at: self.created_at,
            child: ChildBuilder::from_widget(child),
            reserved_below: self.reserved_below,
            marker: PhantomData,
        }
    }

    /// Attaches `child` and erases the completed widget's concrete type.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget + 'static> Widget for KeyboardAvoiding<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, KeyboardAvoidingState<W>>(
            self,
            ctx,
            "KeyboardAvoiding",
            None,
        )
        .0
        .boxed()
        .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "KeyboardAvoiding"
    }
}

/// Retained state that keeps the child in a [`ChildBuilder`], so following the
/// keyboard never rebuilds it.
#[doc(hidden)]
pub struct KeyboardAvoidingState<W: Widget + 'static> {
    child: ChildBuilder,
    reserved_below: f32,
    marker: PhantomData<W>,
}

impl<W: Widget + 'static> State<KeyboardAvoiding<W>> for KeyboardAvoidingState<W> {
    fn create(widget: KeyboardAvoiding<W>) -> Self {
        KeyboardAvoidingState {
            child: widget.child,
            reserved_below: widget.reserved_below,
            marker: PhantomData,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
        self.reserved_below = new.reserved_below;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let keyboard = ctx.watch_keyboard_insets();
        let bottom = keyboard.bottom_beyond(this.reserved_below);
        let child = this.child.clone();
        // One shape for every duration. A platform that hands over each frame of its own
        // animation (Android, the web) reports none, and a zero duration is an instant jump;
        // switching to a different widget for it would mount the child again, and a field
        // inside would lose focus the moment the keyboard it asked for arrived.
        ImplicitAnimatedBuilder::new(bottom, keyboard.duration, curves::EASE_OUT, move |bottom| {
            padded(*bottom, child.clone())
        })
        .boxed()
    }
}

/// `child` with `bottom` logical pixels kept clear beneath it.
#[inline]
fn padded(bottom: f32, child: ChildBuilder) -> Padding<ChildBuilder> {
    Padding::new()
        .padding(LayoutSpacing::new().bottom(Dimension::Px(bottom)))
        .child(child)
}
