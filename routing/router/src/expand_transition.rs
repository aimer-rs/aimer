//! A page opening out of an item by the item's window growing to fill the host
//! while the item dissolves into the page inside it.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use aimer_animation::{
    AnyCurve, Curve, ElementBounds, ExpandSpec, Flight, clear_flight, curves, last_shared_element,
    last_shared_element_bounds, set_flight,
};
use aimer_widget::Key;
use aimer_widget::base::Color;
use aimer_widget::base::{BuildContext, ResolvedSize};

use crate::Route;
use crate::transition::{
    AnchorContent, AnchoredFrame, NavigationAction, NavigationContext, NavigationTransition, NavigationTransitionFrame,
    ResolvedNavigationTransition, TransitionPage, ZoomTransition, blur_veil,
};

/// Opens the destination page out of the item that opened it: the item's window
/// grows to fill the host, and while it grows the item dissolves into the page.
///
/// Wrap the item in an [`aimer_animation::SharedElement`] (with
/// [`child_with`](aimer_animation::SharedElement::child_with), so that the
/// transition can draw a copy of it) and give this transition a `tag` function
/// that names the item a route is opened from. A push starts with a window on
/// the item, with the item's corners, and grows it to the whole host. A pop plays
/// the same motion backwards, shrinking the departing page into the item and
/// painting it above the page that returns.
///
/// A copy of the item is stretched to the window as it grows, so that it is the
/// item itself that expands, and dissolves into the page inside it. The copy's
/// contents stretch with it, so it is best dissolved while it is still close to
/// the item's shape, or behind a [`blur`](Self::blur), which blurs the window
/// and nothing outside it.
///
/// The window and the dissolve each run on a span of the timeline of their own
/// ([`grow`](Self::grow) and [`dissolve`](Self::dissolve)), so they overlap as
/// much as you like: the item can start to go while the window is still
/// opening, and be gone before it has finished. The page is opaque beneath the
/// item's copy from the first frame, so the page behind never shows through the
/// window, and it darkens in step with the window covering it
/// ([`scrim`](Self::scrim)). The page is revealed rather than scaled, so an item
/// as wide as the host, such as a row of a feed, has something to grow into; with
/// [`stretch`](Self::stretch) it is scaled to fill the window instead, as the item's
/// copy is.
/// "Opaque" is the page's opacity, not a background: a page that paints none of
/// its own is see-through, and the page beneath shows in the window, blur and all.
/// Give the window one with [`background`](Self::background).
/// Unlike [`ContainerTransition`](crate::ContainerTransition), nothing here
/// waits for anything.
///
/// The timeline is linear by default, so that the curves of the window and of
/// the dissolve are the only easing; see [`curve`](Self::curve).
///
/// When the route has no tag, or nothing is registered under it, the effect is
/// a [`ZoomTransition`].
///
/// ```
/// use aimer_router::{ExpandTransition, Route};
/// use aimer_widget::Key;
///
/// fn post_transition<R: Route>(post_tag: fn(&R) -> Option<Key>) -> ExpandTransition<R> {
///     // The window opens over the whole transition; the card dissolves into the
///     // post from a fifth of the way to seven tenths.
///     ExpandTransition::new().tag(post_tag).dissolve(0.2..0.7)
/// }
/// ```
pub struct ExpandTransition<R> {
    tag: Option<Rc<dyn Fn(&R) -> Option<Key>>>,
    companions: Option<Rc<dyn Fn(&R) -> Vec<Companion>>>,
    /// Where on the timeline the companions travel.
    companion_span: (f32, f32),
    companion_curve: AnyCurve,
    duration: Duration,
    curve: AnyCurve,
    /// The motion, described once; it is pointed at the item's geometry on every
    /// frame with [`ExpandSpec::retargeted`].
    motion: ExpandSpec,
    blur: f32,
    background: Option<Background>,
    /// Asked of the host's inherited state for every navigation, for a zoom.
    zoom_inset: Option<Rc<dyn Fn(&BuildContext) -> f32>>,
}

/// Where the colour of the window's background comes from.
enum Background {
    Fixed(Color),
    /// Asked of the host's inherited state for every navigation, so that it
    /// follows a theme that changes while the transition lives.
    Resolved(Rc<dyn Fn(&BuildContext) -> Color>),
}

impl Background {
    fn color(&self, ctx: &BuildContext) -> Color {
        match self {
            Self::Fixed(color) => *color,
            Self::Resolved(resolve) => resolve(ctx),
        }
    }
}

/// A part of an item that travels into the page it opens, such as the item's
/// title, which moves to where the page puts its own instead of fading out with
/// the rest of the item.
///
/// The part is named twice, by a tag where it sits on the item (a
/// [`SharedElement`](aimer_animation::SharedElement)) and by one where it rests
/// on the page (a [`FlightPaint`](aimer_animation::FlightPaint)). The part on
/// the page is what moves: it starts at the item's part, as small as `scale_from`
/// of its own size, and ends where the page laid it out. Going back plays the same
/// travel in reverse.
#[derive(Clone, Debug)]
pub struct Companion {
    from: Key,
    to: Key,
    scale_from: f32,
}

impl Companion {
    /// A part that sits under `from` on the item and rests under `to` on the page.
    pub fn new(from: impl Into<Key>, to: impl Into<Key>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            scale_from: 1.0,
        }
    }
    /// How big the part is on the item, as a fraction of its size on the page. The
    /// default is `1.0`. Text on an item is usually smaller than on the page.
    pub fn scale_from(mut self, scale: f32) -> Self {
        self.scale_from = scale;
        self
    }
}

/// A companion found on the item, with where it started.
struct Traveller {
    companion: Companion,
    /// Where the part was when the transition was resolved, which stands in while
    /// the item is not on screen, as when going back before the feed is rebuilt.
    start: ElementBounds,
}

impl std::ops::Deref for Traveller {
    type Target = Companion;
    fn deref(&self) -> &Companion {
        &self.companion
    }
}

impl Traveller {
    /// Tells the page's part how far it has travelled. The item's part is looked
    /// up again each time, since the feed may have scrolled or been rebuilt.
    fn publish(&self, progress: f32) {
        let from = last_shared_element_bounds(&self.from).unwrap_or(self.start);
        set_flight(
            &self.to,
            Flight {
                from,
                progress,
                scale_from: self.scale_from,
            },
        );
    }
}

/// How far the companions have travelled when the window is `expansion` of the
/// way open, on `span` of the timeline and the curve within it.
fn companion_progress(expansion: f32, span: (f32, f32), curve: &AnyCurve) -> f32 {
    let (start, end) = span;
    let width = end - start;
    if !(expansion.is_finite() && width.is_finite() && width > f32::EPSILON) {
        return if expansion.is_finite() && expansion < start {
            0.0
        } else {
            1.0
        };
    }
    curve.transform(((expansion - start) / width).clamp(0.0, 1.0))
}

impl<R> Default for ExpandTransition<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R> ExpandTransition<R> {
    /// Creates a 450 ms transition on a linear timeline, with no tag.
    ///
    /// Without a [`tag`](Self::tag) function it only ever zooms.
    #[inline]
    pub fn new() -> Self {
        // The geometry is a placeholder: it is replaced by the item's on every
        // frame, and only the settings are kept.
        let motion = ExpandSpec::new(
            ElementBounds::new(0.0, 0.0, 1.0, 1.0),
            ResolvedSize {
                width: 1.0,
                height: 1.0,
            },
        )
        .expect("a unit item in a unit host has an area");
        Self {
            tag: None,
            companions: None,
            companion_span: (0.0, 0.85),
            companion_curve: curves::FAST_OUT_SLOW_IN.into_any(),
            duration: Duration::from_millis(450),
            curve: curves::LINEAR.into_any(),
            motion,
            blur: 0.0,
            background: None,
            zoom_inset: None,
        }
    }
    /// Names the item a route is opened from, or `None` for a route that has no
    /// item. A push asks about the destination, a pop about the departing page.
    #[inline]
    pub fn tag(mut self, tag: impl Fn(&R) -> Option<Key> + 'static) -> Self {
        self.tag = Some(Rc::new(tag));
        self
    }
    /// Names the parts of the item that travel into the page instead of fading
    /// with the rest of it, for the route that is being opened or closed.
    ///
    /// See [`Companion`]. A route that has none, or whose parts are nowhere on
    /// screen, is as if the function was not given.
    #[inline]
    pub fn companions(mut self, companions: impl Fn(&R) -> Vec<Companion> + 'static) -> Self {
        self.companions = Some(Rc::new(companions));
        self
    }
    /// Places the companions' travel on the timeline, as fractions in
    /// `0.0..=1.0`: they are on the item before the start of it and at rest on the
    /// page after its end. The default is the first 85%, so that they have
    /// settled a little before the window is full.
    #[inline]
    pub fn companion_span(mut self, span: Range<f32>) -> Self {
        self.companion_span = (span.start, span.end);
        self
    }
    /// Sets the easing of the companions' travel within their span. The default
    /// is `FAST_OUT_SLOW_IN`. An invalid curve (a non-finite Bézier control
    /// point) disables the effect.
    #[inline]
    pub fn companion_curve(mut self, curve: impl Curve) -> Self {
        self.companion_curve = curve.into_any();
        self
    }
    /// Sets the duration. Zero performs an immediate swap.
    #[inline]
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }
    /// Sets the easing of the whole timeline, which the window's and the
    /// dissolve's own curves are applied on top of. The default is linear, so
    /// that those are the only easing. An invalid curve (a non-finite Bézier
    /// control point) disables the effect.
    #[inline]
    pub fn curve(mut self, curve: impl Curve) -> Self {
        self.curve = curve.into_any();
        self
    }
    /// Sets the corner radius of the window while it sits on the item. The
    /// default is 12 logical pixels. See [`ExpandSpec::source_radius`].
    #[inline]
    pub fn source_radius(mut self, radius: f32) -> Self {
        self.motion = self.motion.source_radius(radius);
        self
    }
    /// Sets the corner radius of the window once it fills the host. The default
    /// is zero. See [`ExpandSpec::page_radius`].
    #[inline]
    pub fn page_radius(mut self, radius: f32) -> Self {
        self.motion = self.motion.page_radius(radius);
        self
    }
    /// Sets how dark the page behind is when the window has filled the host, in
    /// `0.0..=1.0`. The default is `0.35`. It darkens along the window's growth.
    /// See [`ExpandSpec::scrim`].
    #[inline]
    pub fn scrim(mut self, scrim: f32) -> Self {
        self.motion = self.motion.scrim(scrim);
        self
    }
    /// Places the window's growth on the timeline, as fractions in `0.0..=1.0`.
    /// The default is all of it. See [`ExpandSpec::grow`].
    #[inline]
    pub fn grow(mut self, span: Range<f32>) -> Self {
        self.motion = self.motion.grow(span);
        self
    }
    /// Places the item's dissolve into the page on the timeline, as fractions in
    /// `0.0..=1.0`. The default is `0.2..0.7`. See [`ExpandSpec::dissolve`].
    #[inline]
    pub fn dissolve(mut self, span: Range<f32>) -> Self {
        self.motion = self.motion.dissolve(span);
        self
    }
    /// Has the page fade in as the item fades out, instead of lying opaque beneath
    /// it. Off by default. The page then rises on the dissolve's curve exactly as
    /// far as the item falls, so a little of the page behind shows through the
    /// window at the crossing; it is dimmed, and a [`blur`](Self::blur) hides most
    /// of it, or a [`background`](Self::background) hides all of it. See
    /// [`ExpandSpec::crossfade`].
    #[inline]
    pub fn crossfade(mut self, crossfade: bool) -> Self {
        self.motion = self.motion.crossfade(crossfade);
        self
    }
    /// Has the page scaled to fill the window, as the copy of the item is, instead
    /// of revealed through it. Off by default.
    ///
    /// The whole page is shown at the window's size and moved to its corner, so
    /// the page is squeezed into the item's shape and stretches back to its own as
    /// the window grows. It is only presented that way: the page is laid out for
    /// the host throughout, so nothing about its layout changes. See
    /// [`ExpandSpec::stretch`].
    #[inline]
    pub fn stretch(mut self, stretch: bool) -> Self {
        self.motion = self.motion.stretch(stretch);
        self
    }
    /// Has the page scaled evenly to the window's width and clipped to it, so
    /// that it seems to zoom out of the item. See [`ExpandSpec::zoom`].
    #[inline]
    pub fn zoom(mut self, zoom: bool) -> Self {
        self.motion = self.motion.zoom(zoom);
        self
    }
    /// Sets how much room the page keeps clear before its content on the left, for
    /// a [`zoom`](Self::zoom), as `resolve` finds it for every navigation: it can
    /// follow a sidebar that changes width. See [`ExpandSpec::zoom_inset`].
    #[inline]
    pub fn zoom_inset_with(mut self, resolve: impl Fn(&BuildContext) -> f32 + 'static) -> Self {
        self.zoom_inset = Some(Rc::new(resolve));
        self
    }
    /// Keeps the page where it rests and has the window uncover it there, instead
    /// of carrying the page's top-left corner along with the window. See
    /// [`ExpandSpec::pinned`].
    #[inline]
    pub fn pinned(mut self, pinned: bool) -> Self {
        self.motion = self.motion.pinned(pinned);
        self
    }
    /// Sets the easing of the window's growth over its span. The default is
    /// linear. See [`ExpandSpec::grow_curve`].
    #[inline]
    pub fn grow_curve(mut self, curve: impl Curve) -> Self {
        self.motion = self.motion.grow_curve(curve);
        self
    }
    /// Sets the easing of the item's dissolve over its span. The default is
    /// linear. See [`ExpandSpec::dissolve_curve`].
    #[inline]
    pub fn dissolve_curve(mut self, curve: impl Curve) -> Self {
        self.motion = self.motion.dissolve_curve(curve);
        self
    }
    /// Eases the window's corners on the open's own timeline instead of with the
    /// window's growth, so they stay round while a quick window is big enough to
    /// show them. See [`ExpandSpec::radius_curve`].
    #[inline]
    pub fn radius_curve(mut self, curve: impl Curve) -> Self {
        self.motion = self.motion.radius_curve(curve);
        self
    }
    /// Blurs the window while the item dissolves into the page, up to `radius`
    /// logical pixels. The default is `0.0`, no blur.
    ///
    /// The blur swells through the [dissolve](Self::dissolve), sharp before it
    /// and after, over the item's copy and the page inside the window. It is
    /// clipped to the window and its corners as it grows, so the rest of the
    /// screen stays sharp. It is clamped to the renderer's maximum, 96 pixels.
    #[inline]
    pub fn blur(mut self, radius: f32) -> Self {
        self.blur = if radius.is_finite() { radius.max(0.0) } else { 0.0 };
        self
    }
    /// Fills the window with `color` beneath the page, from the first frame to
    /// the last. The default is no fill.
    ///
    /// The page is revealed through the window, and a page that paints no
    /// background of its own is see-through: the page it grows over, the other
    /// items of a grid or feed, would show in the window, and a [`blur`](Self::blur)
    /// would blur them along with it. The fill is the page's missing background:
    /// it is moved, clipped and rounded exactly as the window is, and is opaque
    /// from the first frame, also with a [`crossfade`](Self::crossfade), so the
    /// page behind never shows in the window while the item and the page cross
    /// over. Give it the colour the page paints, so that the page replaces it
    /// unseen. It applies to the growing window only; a route with nothing to grow
    /// from still zooms without it.
    #[inline]
    pub fn background(mut self, color: impl Into<Color>) -> Self {
        self.background = Some(Background::Fixed(color.into()));
        self
    }
    /// Like [`background`](Self::background), with the colour asked of `resolve`
    /// for every navigation instead of fixed when the transition is built.
    ///
    /// A transition is built once and lives as long as the route's policy does,
    /// which can be much longer than the theme: a colour read from the theme at
    /// that point is the old theme's after a change, and the window would open in
    /// it. `resolve` is given the host's inherited state as the navigation starts,
    /// so it reads the theme that is on screen. The last of this and
    /// [`background`](Self::background) wins.
    ///
    /// ```
    /// use aimer_router::{ExpandTransition, Route};
    /// use aimer_widget::base::Color;
    ///
    /// fn post<R: Route>() -> ExpandTransition<R> {
    ///     // Read the surface of the theme in effect, not the one at construction.
    ///     ExpandTransition::new().background_with(|_ctx| Color::Rgb(250, 248, 240))
    /// }
    /// ```
    #[inline]
    pub fn background_with(mut self, resolve: impl Fn(&BuildContext) -> Color + 'static) -> Self {
        self.background = Some(Background::Resolved(Rc::new(resolve)));
        self
    }
    /// Holds the blur at its peak through the middle of the dissolve, by
    /// `fraction` of it in `0.0..=0.95`, instead of a single swell. See
    /// [`ExpandSpec::blur_held`].
    #[inline]
    pub fn blur_held(mut self, fraction: f32) -> Self {
        self.motion = self.motion.blur_held(fraction);
        self
    }

    /// The geometry for a host `size` big whose top-left is at `origin` in the
    /// window, or `None` if the item is nowhere to be found.
    ///
    /// The item is looked up now rather than when the motion was resolved: a
    /// grid that scrolled, or was rebuilt after going back, has moved it since.
    fn spec_for(
        motion: &ExpandSpec,
        tag: &Key,
        resolved: ElementBounds,
        anchored: bool,
        size: ResolvedSize,
        origin: (f32, f32),
    ) -> Option<ExpandSpec> {
        let item = last_shared_element_bounds(tag).unwrap_or(resolved);
        // A copy of the item is laid out at the size the item had when the
        // motion was resolved, wherever the item is now.
        let (width, height) = if anchored {
            (resolved.width, resolved.height)
        } else {
            (item.width, item.height)
        };
        let item = ElementBounds::new(item.x - origin.0, item.y - origin.1, width, height);
        Some(motion.retargeted(item, size)?.anchored(anchored))
    }

    /// `effect` with the blur over the window, if one was asked for.
    fn veiled(&self, effect: ResolvedNavigationTransition, reverse: bool) -> ResolvedNavigationTransition {
        let blur = self.blur;
        if blur <= 0.0 {
            return effect;
        }
        let motion = self.motion.clone();
        // Over everything, so the copy of the item and the page, which cross over
        // in the dissolve, are both in it; and shown as the page is, so that it
        // covers the window they are in and nothing else. The page grows on a
        // push and is the departing one on a pop.
        effect
            .with_veil_above(move |progress| {
                let expansion = if reverse { 1.0 - progress } else { progress };
                blur_veil(blur * motion.blur(expansion))
            })
            .veil_follows(if reverse {
                TransitionPage::Outgoing
            } else {
                TransitionPage::Incoming
            })
    }

    /// `effect` with the background of the window, if one was set. The window is
    /// the page painted on top: the arriving one on a push, the departing one on
    /// a pop.
    fn backed(
        &self,
        effect: ResolvedNavigationTransition,
        reverse: bool,
        ctx: &BuildContext,
    ) -> ResolvedNavigationTransition {
        match &self.background {
            Some(background) => effect.with_backing(
                background.color(ctx),
                if reverse {
                    TransitionPage::Outgoing
                } else {
                    TransitionPage::Incoming
                },
            ),
            None => effect,
        }
    }

    /// The companions of `owner` that can be found on the item, each already
    /// showing where it starts: a page that is built after this is resolved reads
    /// it on its first frame.
    fn travellers(&self, owner: &R, reverse: bool) -> Vec<Rc<Traveller>> {
        let Some(companions) = &self.companions else {
            return Vec::new();
        };
        companions(owner)
            .into_iter()
            .filter_map(|companion| {
                let start = last_shared_element_bounds(&companion.from)?;
                let traveller = Rc::new(Traveller { companion, start });
                traveller.publish(if reverse { 1.0 } else { 0.0 });
                Some(traveller)
            })
            .collect()
    }

    /// A zoom with the blur, for a route with nothing to grow from.
    fn zoomed(&self, effect: ResolvedNavigationTransition, reverse: bool) -> ResolvedNavigationTransition {
        let blur = self.blur;
        if blur <= 0.0 {
            return effect;
        }
        // The blur leads the page, easing out: a page that grows quickly covers
        // most of what is behind it within the first few frames.
        effect.with_veil(move |progress| {
            let expansion = if reverse { 1.0 - progress } else { progress }.clamp(0.0, 1.0);
            blur_veil(blur * (1.0 - (1.0 - expansion).powi(3)))
        })
    }
}

impl<R: Route> NavigationTransition<R> for ExpandTransition<R> {
    fn resolve(&self, navigation: &NavigationContext<'_, '_, R>) -> Option<ResolvedNavigationTransition> {
        let reverse = navigation.action == NavigationAction::Pop;
        // Same owner rule as the route's own policy: the destination opens an
        // item, and the departing page is what closes back into it.
        let owner = if reverse { navigation.from } else { navigation.to };
        let tag = self.tag.as_ref().and_then(|tag| tag(owner));
        // The item may not be measurable yet when going back, but it must be
        // known now for the effect to be this one rather than a zoom.
        let snapshot = tag.as_ref().and_then(last_shared_element);
        let (Some(tag), Some(snapshot)) = (tag.clone(), snapshot) else {
            match &tag {
                Some(tag) => aimer_utils::warn!(
                    "expand transition: nothing is registered under {tag:?} ({owner}), falling back to a zoom",
                    owner = if reverse { "going back" } else { "opening" },
                ),
                None => aimer_utils::debug!("expand transition: the route has no item, zooming"),
            }
            return ZoomTransition::new()
                .duration(self.duration)
                .curve(self.curve.clone())
                .resolve(navigation)
                .map(|effect| self.zoomed(effect, reverse));
        };
        let resolved = snapshot.bounds;
        let anchored = snapshot.content.is_some();
        let motion = match &self.zoom_inset {
            Some(inset) => self.motion.clone().zoom_inset(inset(navigation.build_context)),
            None => self.motion.clone(),
        };
        let sample = move |p: f32, size: ResolvedSize, origin: (f32, f32)| {
            let Some(spec) = Self::spec_for(&motion, &tag, resolved, anchored, size, origin) else {
                return AnchoredFrame::FINISHED;
            };
            let frame = spec.sample(if reverse { 1.0 - p } else { p });
            // A pop plays the expansion backwards: the page that grew is now the
            // departing one, and the page behind it is the one returning.
            let pages = if reverse {
                NavigationTransitionFrame {
                    outgoing: frame.page,
                    incoming: frame.backdrop,
                }
            } else {
                NavigationTransitionFrame {
                    outgoing: frame.backdrop,
                    incoming: frame.page,
                }
            };
            AnchoredFrame {
                frame: pages,
                anchor: frame.anchor,
            }
        };
        let travellers = self.travellers(owner, reverse);
        let sample = {
            let travellers = travellers.clone();
            let (span, curve) = (self.companion_span, self.companion_curve.clone());
            move |p: f32, size: ResolvedSize, origin: (f32, f32)| {
                let expansion = if reverse { 1.0 - p } else { p };
                let travelled = companion_progress(expansion, span, &curve);
                for traveller in &travellers {
                    traveller.publish(travelled);
                }
                sample(p, size, origin)
            }
        };
        let effect = match snapshot.content {
            Some(content) => ResolvedNavigationTransition::anchored(
                self.duration,
                self.curve.clone(),
                AnchorContent::new(
                    content,
                    ResolvedSize {
                        width: resolved.width,
                        height: resolved.height,
                    },
                ),
                sample,
            ),
            None => {
                ResolvedNavigationTransition::positioned(self.duration, self.curve.clone(), move |p, size, origin| {
                    sample(p, size, origin).frame
                })
            }
        };
        effect.map(|effect| {
            let effect = self.backed(
                self.veiled(effect.outgoing_on_top(reverse), reverse),
                reverse,
                navigation.build_context,
            );
            if travellers.is_empty() {
                return effect;
            }
            // The page's parts rest where it laid them out once the travel is over,
            // however it ended.
            effect.on_finish(move || {
                for traveller in &travellers {
                    clear_flight(&traveller.to);
                }
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_companions_travel_on_their_own_span_of_the_timeline() {
        let curve = curves::LINEAR.into_any();
        let span = (0.2, 0.8);

        assert_eq!(companion_progress(0.0, span, &curve), 0.0);
        assert_eq!(companion_progress(0.2, span, &curve), 0.0);
        assert!((companion_progress(0.5, span, &curve) - 0.5).abs() < 1e-6);
        assert_eq!(companion_progress(0.8, span, &curve), 1.0);
        assert_eq!(companion_progress(1.0, span, &curve), 1.0);
    }

    #[test]
    fn a_span_that_is_nothing_is_a_jump_and_bad_input_is_at_rest() {
        let curve = curves::LINEAR.into_any();

        // No span to speak of: on the item before it, at rest from it on.
        assert_eq!(companion_progress(0.4, (0.5, 0.5), &curve), 0.0);
        assert_eq!(companion_progress(0.6, (0.5, 0.5), &curve), 1.0);
        assert_eq!(companion_progress(0.6, (0.9, 0.1), &curve), 0.0);
        assert_eq!(companion_progress(f32::NAN, (0.0, 1.0), &curve), 1.0);
        assert_eq!(companion_progress(0.5, (f32::NAN, 1.0), &curve), 1.0);
    }

    #[test]
    fn a_companion_with_nothing_on_the_item_does_not_travel() {
        let transition = ExpandTransition::<()>::new()
            .companions(|_| vec![Companion::new("expand-test-nothing-here", "expand-test-page-part")]);

        assert!(transition.travellers(&(), false).is_empty());
        assert_eq!(aimer_animation::flight(&Key::from("expand-test-page-part")), None);
    }
}
