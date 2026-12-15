use aimer_widget::CreatedAt;
use aimer_widget::{ContentHash, ContentHasher};
use std::hash::{Hash, Hasher};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::Duration;

use aimer_animation::{AnimInstant, AnimationController, AnyCurve, Curve};
use aimer_provider::{Provider, ProviderStore};
use aimer_widget::base::{BuildContext, ResolvedSize, Size, Vec2d};
use aimer_widget::{
    AnyElement, AnyWidget, Brightness, ChildBuilder, Drawable, Element, EventElement,
    EventTreeRole, Key, LayoutElement, Rebuildable, RequiredChild, State, StateView, StateUpdater,
    StatefulElement, StatelessElement, VisitorElement, Widget, platform_brightness,
};

use crate::{Theme, ThemeController, ThemeData, ThemeMode, ThemeSelection};

fn request_next_frame() {
    aimer_events::window::request_animation_frame();
}

/// Supplies a [`Theme`] value to descendants, follows the system appearance,
/// and animates every change to it.
///
/// Descendants read the interpolated value with [`Theme::of`]. When the theme
/// changes, `AnimatedTheme` interpolates it without replacing the descendant
/// widget tree. If the target changes during a transition, the new transition
/// begins at the currently displayed theme. A zero duration applies the target
/// immediately.
///
/// The default transition lasts 200 milliseconds and uses [`curves::LINEAR`].
///
/// # Following the system
///
/// A fresh `AnimatedTheme` supplies [`ThemeData::light`] and
/// [`ThemeData::dark`] and follows the appearance the platform reports, so an
/// application that says nothing about theming already switches with the system
/// — and animates while doing it. The switch is followed live: the user
/// changing appearance in the system settings crosses the application into the
/// other theme without restarting it.
///
/// ```
/// use aimer_style::{AnimatedTheme, ThemeData};
/// use aimer_widget::Widget;
///
/// fn themed_app(child: impl Widget + 'static) -> impl Widget {
///     // Light or dark, whichever the system asks for.
///     AnimatedTheme::new().child(child)
/// }
/// ```
///
/// A custom theme follows it too, once both appearances are supplied with
/// [`AnimatedTheme::adaptive`].
///
/// # Ignoring the system
///
/// An application with its own light/dark switch overrides the system with
/// [`AnimatedTheme::mode`], and one with a single theme states it with
/// [`AnimatedTheme::data`]. Neither registers as a follower of the platform, so
/// a system switch cannot rebuild them.
///
/// Changing the mode is a theme change like any other and animates the same
/// way: handing the decision back to a system that asks for the other
/// appearance crosses into it rather than snapping.
///
/// ```
/// use std::time::Duration;
///
/// use aimer_animation::curves;
/// use aimer_style::{AnimatedTheme, ThemeData, ThemeMode};
/// use aimer_widget::Widget;
///
/// fn dark_app(child: impl Widget + 'static) -> impl Widget {
///     AnimatedTheme::new().mode(ThemeMode::Dark)
///                         .duration(Duration::from_millis(300))
///                         .curve(curves::EASE_IN_OUT)
///                         .child(child)
/// }
///
/// fn single_theme_app(child: impl Widget + 'static) -> impl Widget {
///     AnimatedTheme::new().data(ThemeData::dark()).child(child)
/// }
/// ```
///
/// # A theme without a subtree is not a widget
///
/// Supplying a theme to nobody is a mistake worth catching at compile time, so
/// the descendant subtree is part of the type: only [`AnimatedTheme::child`]
/// produces something a parent can build.
///
/// ```compile_fail
/// use aimer_style::AnimatedTheme;
/// use aimer_widget::Widget;
///
/// // error: the trait bound `RequiredChild: Widget` is not satisfied
/// let _ = AnimatedTheme::new().boxed();
/// ```
pub struct AnimatedTheme<W = RequiredChild, T = ThemeData> {
    selection: ThemeSelection<T>,
    duration: Duration,
    curve: AnyCurve,
    child: ChildBuilder,
    // `W` names the child only to keep the type-state: `RequiredChild` does not
    // implement `Widget`, so `AnimatedTheme<RequiredChild, T>` cannot satisfy the
    // bound on the `Widget` impl below and a theme without a subtree stays
    // unbuildable. The subtree itself is erased into the `ChildBuilder`, which
    // holds `ChildBuilder::required` until `child` attaches one — a placeholder
    // that allocates nothing and reports the mistake if it is ever built.
    marker: PhantomData<W>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl AnimatedTheme {
    /// Creates an animated theme that follows the system appearance between the
    /// built-in light and dark themes, with the default transition settings.
    ///
    /// Attach the descendant subtree last with [`AnimatedTheme::child`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            selection: ThemeSelection::adaptive(ThemeData::light(), ThemeData::dark()),
            duration: Duration::from_millis(200),
            curve: AnyCurve::default(),
            child: ChildBuilder::required(),
            marker: PhantomData,
        }
    }
}

impl Default for AnimatedTheme {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

/// Cloning an `AnimatedTheme` copies its settings and shares its child subtree,
/// so a build can keep the configuration it has to resolve again on the next
/// appearance change without duplicating the widgets below it.
impl<W, T: Clone> Clone for AnimatedTheme<W, T> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            created_at: self.created_at,
            selection: self.selection.clone(),
            duration: self.duration,
            curve: self.curve.clone(),
            child: self.child.clone(),
            marker: PhantomData,
        }
    }
}

impl<W, T> AnimatedTheme<W, T> {
    /// Sets the one theme supplied to descendants, whatever the system asks
    /// for.
    ///
    /// This replaces any light/dark pair set before it: an application that
    /// names a single theme means to use it, so the result no longer follows the
    /// system. Add an appearance back with [`AnimatedTheme::dark`].
    #[inline]
    pub fn data<U: Theme>(self, data: U) -> AnimatedTheme<W, U> {
        AnimatedTheme {
            created_at: self.created_at,
            selection: ThemeSelection::fixed(data),
            duration: self.duration,
            curve: self.curve,
            child: self.child,
            marker: PhantomData,
        }
    }

    /// Sets the pair of themes to follow the system appearance between.
    ///
    /// This is how a custom theme adapts: the platform reports an appearance and
    /// the matching half of the pair is supplied to descendants, animated like
    /// any other theme change.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// AnimatedTheme::new().adaptive(BrandTheme::light(), BrandTheme::dark())
    ///                     .child(app)
    /// ```
    #[inline]
    pub fn adaptive<U: Theme>(self, light: U, dark: U) -> AnimatedTheme<W, U> {
        AnimatedTheme {
            created_at: self.created_at,
            selection: ThemeSelection::adaptive(light, dark),
            duration: self.duration,
            curve: self.curve,
            child: self.child,
            marker: PhantomData,
        }
    }

    /// Sets the theme used when the resolved appearance is dark, keeping the
    /// current theme as the light one.
    #[inline]
    pub fn dark(mut self, dark: T) -> Self {
        self.selection.dark = Some(dark);
        self
    }

    /// Sets whether the system appearance is followed or overridden.
    ///
    /// [`ThemeMode::System`] is the default. An explicit mode pins the
    /// appearance and stops the platform from being consulted at all — which is
    /// what an application offering its own theme switch wants.
    #[inline]
    pub fn mode(mut self, mode: ThemeMode) -> Self {
        self.selection.mode = mode;
        self
    }

    /// Sets how long a theme transition lasts.
    ///
    /// A zero duration disables interpolation and publishes the target theme
    /// immediately.
    #[inline]
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// Sets the curve used to transform the transition's linear progress.
    #[inline]
    pub fn curve(mut self, curve: impl Curve) -> Self {
        self.curve = curve.into_any();
        self
    }

    /// Attaches the descendant widget subtree and produces a valid widget.
    ///
    /// The subtree is stored as a [`ChildBuilder`], so the theme can build it
    /// again on every tick of a transition without the caller having to describe
    /// it more than once.
    #[inline]
    pub fn child<C: Widget + 'static>(self, child: C) -> AnimatedTheme<C, T> {
        AnimatedTheme {
            created_at: self.created_at,
            selection: self.selection,
            duration: self.duration,
            curve: self.curve,
            child: ChildBuilder::from_widget(child),
            marker: PhantomData,
        }
    }

    /// Attaches the descendant subtree and type-erases the completed theme
    /// widget.
    ///
    /// This is equivalent to calling [`AnimatedTheme::child`] followed by
    /// [`Widget::boxed`]. Use it when different code paths must return one
    /// [`AnyWidget`] type.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget
    where
        T: Theme,
    {
        self.child(child).boxed()
    }
}

/// The theme an [`AnimatedTheme`] settled on, and the animation that carries it.
///
/// Resolving the appearance and animating the result are two jobs: this is the
/// second one. Splitting them is what lets a system switch reach the animation
/// the same way an application's own theme change does — as a new configuration
/// of this widget, which retargets the running transition instead of replacing
/// the subtree.
struct ResolvedTheme<T> {
    data: T,
    duration: Duration,
    curve: AnyCurve,
    child: ChildBuilder,
    key: Option<Key>,
}

/// Adds a theme selection to `hasher`: both themes, and which one is in use. A
/// theme without a hash leaves the whole hash without one.
fn hash_selection<T: Theme>(hasher: &mut ContentHasher, selection: &ThemeSelection<T>) {
    hasher.write_child(selection.light.content_hash());
    hasher.write_u8(u8::from(selection.dark.is_some()));
    if let Some(dark) = &selection.dark {
        hasher.write_child(dark.content_hash());
    }
    selection.mode.hash(hasher);
}

impl<T: Theme> Widget for ResolvedTheme<T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        hasher.write_child(self.data.content_hash());
        self.duration.hash(&mut hasher);
        self.curve.hash(&mut hasher);
        self.key.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn key(&self) -> Option<Key> {
        self.key.clone()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let __key = Widget::key(&self);
        StatefulElement::new_with_name::<Self, AnimatedThemeState<T>>(self, ctx, "AnimatedTheme", __key)
            .0
            .boxed()
    }

    fn name(&self) -> &'static str {
        "AnimatedTheme"
    }
}

#[derive(Clone, Debug)]
struct ThemeTransition<T> {
    begin: T,
    end: T,
}

impl<T: Theme> ThemeTransition<T> {
    fn new(value: T) -> Self {
        Self {
            begin: value.clone(),
            end: value,
        }
    }

    fn sample(&self, progress: f32) -> T {
        self.begin.lerp(&self.end, progress)
    }

    fn retarget(&mut self, target: T, progress: f32) -> bool {
        if self.end == target {
            return false;
        }
        self.begin = self.sample(progress);
        self.end = target;
        true
    }
}

#[doc(hidden)]
pub struct AnimatedThemeState<T: Theme> {
    target: T,
    current: Rc<RefCell<T>>,
    duration: Duration,
    curve: AnyCurve,
    child: ChildBuilder,
    controller: AnimationController,
    transition: Rc<RefCell<ThemeTransition<T>>>,
    store: ProviderStore<T>,
}

impl<T: Theme> State<ResolvedTheme<T>> for AnimatedThemeState<T> {
    fn create(widget: ResolvedTheme<T>) -> Self {
        AnimatedThemeState {
            target: widget.data.clone(),
            current: Rc::new(RefCell::new(widget.data.clone())),
            duration: widget.duration,
            controller: AnimationController::new(widget.duration, widget.curve.clone()),
            curve: widget.curve,
            child: widget.child.clone(),
            transition: Rc::new(RefCell::new(ThemeTransition::new(widget.data.clone()))),
            store: ProviderStore::new(widget.data.clone()),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.duration = new.duration;
        self.curve = new.curve;
        self.child = new.child;
        self.controller.set_duration(self.duration);
        self.controller.set_curve(self.curve.clone());

        let new_target = new.target;
        if !self
            .transition
            .borrow_mut()
            .retarget(new_target.clone(), self.controller.value())
        {
            return;
        }

        self.target = new_target;
        self.controller.reset();
        if self.duration.is_zero() {
            self.controller.set_value(1.0);
            self.publish(self.target.clone());
        } else {
            *self.current.borrow_mut() = self.transition.borrow().sample(0.0);
            self.controller.forward_from_first_tick();
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        AnimatedThemeFrame {
            current: this.current.clone(),
            child: this.child.clone(),
            controller: this.controller.clone(),
            transition: this.transition.clone(),
            store: this.store.clone(),
        }
    }
}

impl<T: Theme> AnimatedThemeState<T> {
    fn publish(&self, value: T) {
        if *self.current.borrow() != value {
            *self.current.borrow_mut() = value.clone();
            self.store.update(|theme| *theme = value);
        }
    }
}

/// The state an [`AnimatedTheme`] owns across rebuilds: which appearance it is in.
///
/// The decision between the light and dark theme cannot live in the
/// configuration a parent hands over, because a descendant has to be able to
/// change it. It lives here instead, in the [`ThemeController`] this host
/// creates once and provides to everything below it. The parent still has the
/// last word: configuring a mode *different* from the one it configured before
/// replaces whatever the controller set.
struct ThemeHost<T> {
    selection: ThemeSelection<T>,
    duration: Duration,
    curve: AnyCurve,
    child: ChildBuilder,
    key: Option<Key>,
}

impl<T: Theme> Widget for ThemeHost<T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        hash_selection(&mut hasher, &self.selection);
        self.duration.hash(&mut hasher);
        self.curve.hash(&mut hasher);
        self.key.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn key(&self) -> Option<Key> {
        self.key.clone()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let __key = Widget::key(&self);
        StatefulElement::new_with_name::<Self, ThemeHostState<T>>(self, ctx, std::any::type_name::<Self>(), __key)
            .0
            .boxed()
    }

    /// Named after the theme type, not just "ThemeHost".
    ///
    /// Reconciliation reuses a stateful element whose key and debug name match,
    /// and silently keeps the old state when the new widget's state is a
    /// different type. A constant name would therefore let a host of one theme
    /// type adopt the place of a host of another — which is what replacing one
    /// themed screen with another does — and leave the old subtree on screen.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
}

#[doc(hidden)]
pub struct ThemeHostState<T: Theme> {
    selection: ThemeSelection<T>,
    /// The mode the parent configured last, to tell a new decision from above
    /// apart from a rebuild that repeats the old one.
    configured_mode: ThemeMode,
    duration: Duration,
    curve: AnyCurve,
    child: ChildBuilder,
    controller: ThemeController,
    provided: ProviderStore<ThemeController>,
}

impl<T: Theme> State<ThemeHost<T>> for ThemeHostState<T> {
    fn create(widget: ThemeHost<T>) -> Self {
        let controller = ThemeController::new(widget.selection.mode);
        ThemeHostState {
            configured_mode: widget.selection.mode,
            selection: widget.selection,
            duration: widget.duration,
            curve: widget.curve,
            child: widget.child,
            provided: ProviderStore::new(controller.clone()),
            controller,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        // A mode change is only a request to build again: `build` reads the
        // mode from the controller, which already holds it.
        self.controller
            .bind(move || updater.set_state(|_: &mut Self| {}));
    }

    fn adopt_config_from(&mut self, new: Self) {
        if new.configured_mode != self.configured_mode {
            self.configured_mode = new.configured_mode;
            self.controller.adopt_mode(new.configured_mode);
        }
        self.selection = new.selection;
        self.duration = new.duration;
        self.curve = new.curve;
        self.child = new.child;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let mut selection = this.selection.clone();
        selection.mode = this.controller.mode();
        Provider::new()
            .store(this.provided.clone())
            .child(AdaptiveTheme {
                selection,
                duration: this.duration,
                curve: this.curve.clone(),
                child: this.child.clone(),
                controller: this.controller.clone(),
            })
    }
}

/// Resolves the appearance to one settled theme and hands it to
/// [`ResolvedTheme`] to animate.
struct AdaptiveTheme<T> {
    selection: ThemeSelection<T>,
    duration: Duration,
    curve: AnyCurve,
    child: ChildBuilder,
    controller: ThemeController,
}

impl<T: Clone> Clone for AdaptiveTheme<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            selection: self.selection.clone(),
            duration: self.duration,
            curve: self.curve.clone(),
            child: self.child.clone(),
            controller: self.controller.clone(),
        }
    }
}

impl<T: Theme> AdaptiveTheme<T> {
    /// Reads the appearance to resolve against, subscribing to it only when it
    /// can change the answer.
    ///
    /// A theme that overrides the system resolves the same way whatever the
    /// platform reports, so registering it as a follower would buy a rebuild per
    /// system switch and change nothing. One that follows reads the appearance
    /// from inside the build, so a switch marks that build — and nothing else —
    /// for rebuild.
    #[inline]
    fn system_appearance(&self, ctx: &BuildContext) -> Brightness {
        if self.selection.follows_system() {
            ctx.watch_platform_brightness()
        } else {
            platform_brightness()
        }
    }

    /// Lowers the configuration into the widget that animates one settled
    /// theme.
    #[inline]
    fn resolved(&self, brightness: Brightness) -> ResolvedTheme<T> {
        ResolvedTheme {
            data: self.selection.resolve(brightness),
            duration: self.duration,
            curve: self.curve.clone(),
            child: self.child.clone(),
            key: None,
        }
    }
}

impl<T: Theme> Widget for AdaptiveTheme<T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        hash_selection(&mut hasher, &self.selection);
        self.duration.hash(&mut hasher);
        self.curve.hash(&mut hasher);
        self.controller.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        // Resolving the appearance always happens in this one place, whether the
        // system is followed or overridden. Both answers therefore hang under
        // the same element, and an application that flips between them keeps the
        // animation running underneath instead of being rebuilt from scratch —
        // turning "follow the system" back on is a theme change, and a theme
        // change animates.
        let theme = self.clone();
        StatelessElement::from_builder(
            ctx,
            move |ctx| {
                let system = theme.system_appearance(ctx);
                // Recorded before the subtree builds, so a descendant reading
                // the controller sees the appearance this pass resolved.
                theme
                    .controller
                    .set_brightness(theme.selection.mode.resolve(system));
                theme.resolved(system).to_element(ctx)
            },
            None,
            "AdaptiveTheme",
        )
        .boxed()
    }

    fn name(&self) -> &'static str {
        "AdaptiveTheme"
    }
}

impl<W: Widget + 'static, T: Theme> Widget for AnimatedTheme<W, T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        hash_selection(&mut hasher, &self.selection);
        self.duration.hash(&mut hasher);
        self.curve.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let key = self.key();
        ThemeHost {
            selection: self.selection,
            duration: self.duration,
            curve: self.curve,
            // `W: Widget` on this impl is only satisfiable through `child`, so a
            // theme that reaches this point always carries a subtree.
            child: self.child,
            key,
        }
        .to_element(ctx)
        .created_at(self.created_at)
    }

    fn name(&self) -> &'static str {
        "AdaptiveTheme"
    }
}

struct AnimatedThemeFrame<T: Theme> {
    current: Rc<RefCell<T>>,
    child: ChildBuilder,
    controller: AnimationController,
    transition: Rc<RefCell<ThemeTransition<T>>>,
    store: ProviderStore<T>,
}

impl<T: Theme> Widget for AnimatedThemeFrame<T> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = Provider::new()
            .store(self.store.clone())
            .child(self.child.clone())
            .to_element(ctx);
        AnimatedThemeElement {
            current: self.current.clone(),
            child,
            controller: self.controller.clone(),
            transition: self.transition.clone(),
            store: self.store.clone(),
        }
        .boxed()
    }
}

struct AnimatedThemeElement<T: Theme> {
    current: Rc<RefCell<T>>,
    child: AnyElement,
    controller: AnimationController,
    transition: Rc<RefCell<ThemeTransition<T>>>,
    store: ProviderStore<T>,
}

impl<T: Theme> VisitorElement for AnimatedThemeElement<T> {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl<T: Theme> Element for AnimatedThemeElement<T> {
    fn name(&self) -> &'static str {
        "AnimatedTheme"
    }
}

impl<T: Theme> Drawable for AnimatedThemeElement<T> {
    fn update(&self, ctx: &BuildContext) {
        self.child.update(ctx);

        if self.controller.is_animating() {
            request_next_frame();
        }
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}
}

impl<T: Theme> EventElement for AnimatedThemeElement<T> {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}

impl<T: Theme> Rebuildable for AnimatedThemeElement<T> {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        let progress = self.controller.tick(AnimInstant::now());
        let value = self.transition.borrow().sample(progress);
        if *self.current.borrow() != value {
            *self.current.borrow_mut() = value.clone();
            self.store.update(|theme| *theme = value);
        }
        if self.controller.is_animating() {
            // Nothing marks this element dirty while the transition runs, and a
            // tick that changes nothing visible publishes nothing, so the next
            // pass would skip it and the transition would stall.
            aimer_widget::keep_ticking_elements_reachable();
        }
        self.child.rebuild_if_dirty(ctx);
    }

    fn is_carry_state(&self) -> bool {
        true
    }

    fn mark_needs_rebuild(&self) {
        self.child.mark_needs_rebuild();
    }
}

impl<T: Theme> LayoutElement for AnimatedThemeElement<T> {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }

    fn size(&self) -> Option<Size> {
        self.child.size()
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.layout(ctx)
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }

    fn layer(&self) -> u32 {
        self.child.layer()
    }

    #[inline]
    fn is_absent(&self) -> bool {
        self.child.is_absent()
    }

    fn flex(&self) -> Option<f32> {
        self.child.flex()
    }

    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }

    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.child.pos_start_end()
    }
}

#[cfg(test)]
mod tests {
    use aimer_widget::BuildElement;
    use aimer_widget::CreateState;
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use aimer_animation::Animatable;
    use aimer_color::prelude::Color;
    use aimer_widget::ErrorWidget;
    use aimer_widget::base::WindowHandle;

    use super::*;
    use aimer_animation::curves;

    #[derive(Clone, Debug, PartialEq)]
    struct CustomTheme {
        value: f32,
    }

    impl Animatable for CustomTheme {
        fn lerp(&self, other: &Self, t: f32) -> Self {
            if t <= 0.0 {
                return self.clone();
            }
            if t >= 1.0 {
                return other.clone();
            }
            Self {
                value: self.value.lerp(&other.value, t),
            }
        }
    }

    impl crate::Theme for CustomTheme {}

    /// Resolves a builder the way the theme does at runtime: through the
    /// [`AdaptiveTheme`] the host builds from it, so these tests keep exercising
    /// the production lowering rather than a copy of it.
    trait Resolve<T: Theme> {
        fn resolved(&self, brightness: Brightness, key: Option<Key>) -> ResolvedTheme<T>;
    }

    impl<W, T: Theme> Resolve<T> for AnimatedTheme<W, T> {
        fn resolved(&self, brightness: Brightness, key: Option<Key>) -> ResolvedTheme<T> {
            let adaptive = AdaptiveTheme {
                selection: self.selection.clone(),
                duration: self.duration,
                curve: self.curve.clone(),
                child: self.child.clone(),
                controller: ThemeController::new(self.selection.mode),
            };
            ResolvedTheme {
                key,
                ..adaptive.resolved(brightness)
            }
        }
    }

    struct TestWidget;

    impl Widget for TestWidget {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            panic!("not needed for state lifecycle tests")
        }
    }

    fn theme(value: u8) -> ThemeData {
        ThemeData::new().primary_color(Color::Rgba(value, value, value, 255))
    }

    fn widget(data: ThemeData, duration: Duration) -> ResolvedTheme<ThemeData> {
        AnimatedTheme::new()
            .data(data)
            .duration(duration)
            .child(TestWidget)
            .resolved(Brightness::Light, None)
    }

    fn custom_widget(data: CustomTheme, duration: Duration) -> ResolvedTheme<CustomTheme> {
        AnimatedTheme::new()
            .data(data)
            .duration(duration)
            .child(TestWidget)
            .resolved(Brightness::Light, None)
    }

    #[test]
    fn a_fresh_theme_follows_the_system_appearance() {
        let widget = AnimatedTheme::new().child(TestWidget);

        assert_eq!(
            widget.resolved(Brightness::Light, None).data,
            ThemeData::light()
        );
        assert_eq!(
            widget.resolved(Brightness::Dark, None).data,
            ThemeData::dark()
        );
    }

    #[test]
    fn a_custom_pair_follows_the_system_appearance() {
        let widget = AnimatedTheme::new()
            .adaptive(CustomTheme { value: 1.0 }, CustomTheme { value: 2.0 })
            .child(TestWidget);

        assert_eq!(
            widget.resolved(Brightness::Dark, None).data,
            CustomTheme { value: 2.0 }
        );
        assert_eq!(
            widget.resolved(Brightness::Light, None).data,
            CustomTheme { value: 1.0 }
        );
    }

    #[test]
    fn a_single_theme_ignores_the_system_appearance() {
        let widget = AnimatedTheme::new().data(theme(7)).child(TestWidget);

        assert_eq!(widget.resolved(Brightness::Dark, None).data, theme(7));
    }

    #[test]
    fn an_explicit_mode_ignores_the_system_appearance() {
        let light_only = AnimatedTheme::new()
            .mode(ThemeMode::Light)
            .child(TestWidget);
        let dark_only = AnimatedTheme::new().mode(ThemeMode::Dark).child(TestWidget);

        assert_eq!(
            light_only.resolved(Brightness::Dark, None).data,
            ThemeData::light()
        );
        assert_eq!(
            dark_only.resolved(Brightness::Light, None).data,
            ThemeData::dark()
        );
    }

    #[test]
    fn only_a_theme_following_the_system_watches_the_platform() {
        let following = AnimatedTheme::new().child(TestWidget);
        let pinned = AnimatedTheme::new().mode(ThemeMode::Dark).child(TestWidget);
        let single = AnimatedTheme::new().data(theme(7)).child(TestWidget);

        assert!(following.selection.follows_system());
        assert!(!pinned.selection.follows_system());
        assert!(!single.selection.follows_system());
    }

    #[test]
    fn a_dark_counterpart_restores_following_after_a_single_theme() {
        let widget = AnimatedTheme::new()
            .data(theme(7))
            .dark(theme(9))
            .child(TestWidget);

        assert!(widget.selection.follows_system());
        assert_eq!(widget.resolved(Brightness::Dark, None).data, theme(9));
        assert_eq!(widget.resolved(Brightness::Light, None).data, theme(7));
    }

    #[test]
    fn unchanged_target_does_not_restart() {
        let data = theme(10);
        let mut transition = ThemeTransition::new(data);

        assert!(!transition.retarget(data, 0.5));
        assert_eq!(transition.sample(0.0), data);
    }

    #[test]
    fn interrupted_transition_starts_from_displayed_value() {
        let mut transition = ThemeTransition::new(theme(0));
        assert!(transition.retarget(theme(100), 0.0));

        assert!(transition.retarget(theme(200), 0.5));

        assert_eq!(
            transition.sample(0.0).primary_color,
            Color::Rgba(50, 50, 50, 255)
        );
        assert_eq!(
            transition.sample(1.0).primary_color,
            Color::Rgba(200, 200, 200, 255)
        );
    }

    #[test]
    fn custom_non_copy_theme_retargets_from_displayed_value() {
        let mut transition = ThemeTransition::new(CustomTheme { value: 0.0 });
        assert!(transition.retarget(CustomTheme { value: 100.0 }, 0.0));

        assert!(transition.retarget(CustomTheme { value: 200.0 }, 0.5));

        assert_eq!(transition.sample(0.0), CustomTheme { value: 50.0 });
        assert_eq!(transition.sample(1.0), CustomTheme { value: 200.0 });
    }

    #[test]
    fn zero_duration_uses_exact_target() {
        let mut state = widget(theme(0), Duration::from_millis(200)).create_state();
        let new_state = widget(theme(101), Duration::ZERO).create_state();

        <AnimatedThemeState<ThemeData> as State<ResolvedTheme<ThemeData>>>::adopt_config_from(
            &mut state, new_state,
        );

        assert_eq!(*state.store.read(), theme(101));
        assert_eq!(*state.current.borrow(), theme(101));
        assert!(!state.controller.is_animating());
    }

    #[test]
    fn custom_non_copy_theme_zero_duration_publishes_exact_target() {
        let mut state =
            custom_widget(CustomTheme { value: 0.0 }, Duration::from_millis(200)).create_state();
        let new_state = custom_widget(CustomTheme { value: 101.0 }, Duration::ZERO).create_state();

        <AnimatedThemeState<CustomTheme> as State<ResolvedTheme<CustomTheme>>>::adopt_config_from(
            &mut state, new_state,
        );

        assert_eq!(*state.store.read(), CustomTheme { value: 101.0 });
        assert_eq!(*state.current.borrow(), CustomTheme { value: 101.0 });
        assert!(!state.controller.is_animating());
    }

    #[test]
    fn changed_theme_starts_the_controller() {
        let mut state = widget(theme(0), Duration::from_millis(200)).create_state();
        let new_state = widget(theme(101), Duration::from_millis(400)).create_state();

        <AnimatedThemeState<ThemeData> as State<ResolvedTheme<ThemeData>>>::adopt_config_from(
            &mut state, new_state,
        );

        assert_eq!(state.controller.duration(), Duration::from_millis(400));
        assert!(state.controller.is_animating());
        assert_eq!(*state.current.borrow(), theme(0));
    }

    /// A child that rebuilds itself, the way a derived widget does.
    ///
    /// Conversions and builds are counted apart, because a theme tick reuses the
    /// child's element — so its state and GPU resources survive the transition —
    /// and asks the subtree inside it to build again, which is how the
    /// interpolated theme reaches it.
    struct Probe {
        conversions: Rc<Cell<usize>>,
        builds: Rc<Cell<usize>>,
    }

    impl Widget for Probe {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            self.conversions.set(self.conversions.get() + 1);
            let builds = self.builds;
            aimer_widget::Element::boxed(aimer_widget::StatelessElement::from_builder(
                ctx,
                move |ctx| {
                    builds.set(builds.get() + 1);
                    ErrorWidget::new("probe").to_element(ctx)
                },
                Some(Key::Static("probe")),
                "Probe",
            ))
        }

        fn key(&self) -> Option<Key> {
            Some(Key::Static("probe"))
        }

        fn name(&self) -> &'static str {
            "Probe"
        }
    }

    fn context() -> BuildContext<'static> {
        let canvas = {
            let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
            aimer_canvas::FrameCanvas::new(inner)
        };
        BuildContext::new(
            canvas,
            ResolvedSize::default(),
            1.0,
            Default::default(),
            Default::default(),
            WindowHandle::headless(Default::default(), 1.0),
            tokio::runtime::Handle::current(),
        )
    }

    #[tokio::test]
    async fn animated_theme_element_is_transparent_to_event_routing() {
        let ctx = context();
        let value = theme(42);
        let current = Rc::new(RefCell::new(value.clone()));
        let element = AnimatedThemeElement {
            current,
            child: Probe {
                conversions: Rc::new(Cell::new(0)),
                builds: Rc::new(Cell::new(0)),
            }
            .to_element(&ctx),
            controller: AnimationController::new(Duration::ZERO, curves::LINEAR),
            transition: Rc::new(RefCell::new(ThemeTransition::new(value.clone()))),
            store: ProviderStore::new(value),
        };

        assert_eq!(
            element.event_tree_role(),
            aimer_widget::EventTreeRole::Transparent
        );
    }

    fn frame_of(state: &AnimatedThemeState<ThemeData>, ctx: &BuildContext) {
        let frame = state.build_element(ctx);
        // Drawing is the frame boundary: it ticks the controller, places the
        // retained child again, and rebuilds the marked subtree before paint.
        frame.update(ctx);
    }

    #[tokio::test]
    async fn a_light_dark_flip_animates_and_rebuilds_the_child_on_every_tick() {
        let conversions = Rc::new(Cell::new(0));
        let builds = Rc::new(Cell::new(0));
        let themed = AnimatedTheme::new()
            .adaptive(theme(0), theme(200))
            .duration(Duration::from_millis(200))
            .child(Probe {
                conversions: conversions.clone(),
                builds: builds.clone(),
            });
        let ctx = context();

        let mut state = themed.resolved(Brightness::Light, None).create_state();
        frame_of(&state, &ctx);
        assert_eq!(builds.get(), 1, "the first build reaches the child subtree");

        let flipped = themed.resolved(Brightness::Dark, None).create_state();
        <AnimatedThemeState<ThemeData> as State<ResolvedTheme<ThemeData>>>::adopt_config_from(
            &mut state, flipped,
        );

        assert!(
            state.controller.is_animating(),
            "a light/dark flip crosses into the other theme instead of snapping"
        );
        assert_eq!(
            *state.current.borrow(),
            theme(0),
            "the transition starts from the theme on screen"
        );

        for tick in 2..=4 {
            frame_of(&state, &ctx);
            assert_eq!(
                builds.get(),
                tick,
                "a theme tick rebuilds the child subtree instead of losing it"
            );
        }

        assert_eq!(
            conversions.get(),
            1,
            "the child's element is reused across the whole transition"
        );
    }

    #[test]
    fn active_transition_requests_next_frame_through_animation_scheduler() {
        let requests = Arc::new(AtomicUsize::new(0));
        let observed_requests = requests.clone();
        aimer_events::window::set_redraw_requester(move || {
            observed_requests.fetch_add(1, Ordering::Relaxed);
        });

        request_next_frame();

        assert_eq!(requests.load(Ordering::Relaxed), 1);
    }
}
