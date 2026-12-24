use aimer_widget::{ContentHash, ContentHasher, CreatedAt};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use aimer_attribute::dimension::Dimension;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_decoration::{BoxDecoration, Decoration};
use aimer_events::element::ElementEvent;
use aimer_macro::Rebuildable;
pub use aimer_style::*;
use aimer_widget::InteractionBounds;
use aimer_widget::base::*;
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, EventResult, EventTreeRole, LayoutCache, LayoutElement,
    RequiredChild, VisitorElement, Widget,
};

mod decoration;
pub use decoration::RetainedBoxDecoration;

/// The largest extent handed to the render tree, in logical pixels.
///
/// A scroll view offers an unbounded axis as `f32::MAX`; added to a position
/// that overflows to infinity, which the tree rejects. This is far beyond any
/// viewport, so clamping to it does not change what is visible.
const LOCAL_V2_CONTAINER_EXTENT_LIMIT: f32 = 1_000_000.0;

/// A decorated single-child layout box with optional size, spacing, and color.
///
/// Width and height default to [`Dimension::Auto`] and resolve within the
/// parent's constraints. Margin contributes outside the painted box; padding
/// and decoration borders inset the child. All spacing and pixel dimensions are
/// logical units that are scaled by the build context.
///
/// [`Container::decoration`] accepts any [`Decoration`] without boxing it.
/// The default [`BoxDecoration`] supplies border insets and rounded child
/// clipping. [`crate::Scalable`] may render beyond ancestor clips without
/// changing layout. Custom decorations choose their own insets and optional clip.
///
/// Attach a child with [`Container::child`] to retain its concrete type, or
/// with [`Container::box_child`] when branches need a shared erased type.
pub struct Container<T = RequiredChild, D: Decoration + 'static = BoxDecoration> {
    pub(crate) width: Dimension,
    pub(crate) height: Dimension,
    pub padding: LayoutSpacing,
    pub margin: LayoutSpacing,
    pub box_decoration: D,
    decoration_source: Option<Rc<dyn RetainedBoxDecoration>>,
    fit: bool,
    pub color: Option<Color>,
    pub child: T,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for Container {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl Container {
    /// Creates an automatically sized container with no spacing or decoration.
    ///
    /// Finish the builder with [`Container::child`] or
    /// [`Container::box_child`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            width: Dimension::Auto,
            height: Dimension::Auto,
            padding: LayoutSpacing::default(),
            margin: LayoutSpacing::default(),
            box_decoration: BoxDecoration::default(),
            decoration_source: None,
            fit: false,
            color: None,
            child: RequiredChild,
        }
    }
}

impl<D: Decoration + 'static> Container<RequiredChild, D> {
    /// Sets the outer width before margin is added.
    ///
    /// The default is [`Dimension::Auto`]. Pixel dimensions use logical pixels,
    /// percentages resolve against the parent's maximum width, and the final
    /// value is clamped to the available constraints.
    #[inline]
    pub fn width(mut self, width: impl Into<Dimension>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the outer height before margin is added.
    ///
    /// The default is [`Dimension::Auto`]. Pixel dimensions use logical pixels,
    /// percentages resolve against the parent's maximum height, and the final
    /// value is clamped to the available constraints.
    #[inline]
    pub fn height(mut self, height: impl Into<Dimension>) -> Self {
        self.height = height.into();
        self
    }

    /// Replaces the spacing between the decoration edge and the child.
    ///
    /// Padding is measured in logical pixels and defaults to zero on every
    /// side. It reduces the constraints available to the child.
    #[inline]
    pub fn padding(mut self, padding: impl Into<LayoutSpacing>) -> Self {
        self.padding = padding.into();
        self
    }

    /// Replaces the transparent spacing outside the decorated box.
    ///
    /// Margin is measured in logical pixels and defaults to zero on every side.
    /// It contributes to the container's layout footprint but is not painted.
    #[inline]
    pub fn margin(mut self, margin: impl Into<LayoutSpacing>) -> Self {
        self.margin = margin.into();
        self
    }

    /// Replaces the complete background, border, and corner decoration.
    ///
    /// The default decoration is empty. Its border width is included when
    /// deriving the child's inset and clipping radius.
    #[inline]
    pub fn box_decoration(self, box_decoration: BoxDecoration) -> Container {
        self.decoration(box_decoration)
    }

    /// Replaces the decoration while retaining its concrete type.
    ///
    /// The decoration paints over the box inside the margin, including padding.
    /// Its content insets reduce child layout; its optional clip confines child
    /// painting.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_container::{Container, ZeroSizedBox};
    /// use aimer_decoration::BackdropFilter;
    ///
    /// let panel = Container::new().width(240).height(80)
    ///     .decoration(BackdropFilter::new().blur_radius(16.0))
    ///     .child(ZeroSizedBox);
    /// ```
    #[inline]
    pub fn decoration<E: Decoration + 'static>(self, decoration: E) -> Container<RequiredChild, E> {
        Container {
            created_at: self.created_at,
            width: self.width,
            height: self.height,
            padding: self.padding,
            margin: self.margin,
            box_decoration: decoration,
            decoration_source: None,
            fit: self.fit,
            color: self.color,
            child: self.child,
        }
    }

    /// Supplies decoration for retained native interaction state.
    ///
    /// The source must publish revisions and notify tree geometry changes as
    /// required by [`RetainedBoxDecoration`].
    #[doc(hidden)]
    #[inline]
    pub fn retained_box_decoration(self, source: Rc<dyn RetainedBoxDecoration>) -> Container {
        let mut container = self.decoration(BoxDecoration::default());
        container.decoration_source = Some(source);
        container
    }

    /// Makes every [`Dimension::Auto`] axis hug the child instead of filling.
    ///
    /// An automatic container normally takes all the room its parent offers,
    /// which is wrong for a control that should be as big as its label: inside
    /// a `Row` it would span the row's height and inside a `Column` its width,
    /// both for painting and for pointer hits. A fitted container is instead
    /// as large as its child plus padding, decoration insets and margin, and
    /// never larger than the constraint. An axis on which the child reports no
    /// extent falls back to 200 x 60 logical pixels (before the same additions
    /// and cap). Pixel and percentage dimensions are unaffected.
    #[inline]
    pub fn fit_content(mut self) -> Self {
        self.fit = true;
        self
    }

    /// Sets a solid background color.
    ///
    /// By default no separate color is painted. Setting a color also makes the
    /// container opaque to scroll-event fall-through within its bounds.
    #[inline]
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Attaches the required child and completes this builder.
    ///
    /// The child is laid out inside padding and decoration borders, and its
    /// concrete type is preserved. Use [`Container::box_child`] when different
    /// branches need one erased return type.
    #[inline]
    pub fn child<W: Widget>(self, child: W) -> Container<W, D> {
        Container {
            created_at: self.created_at,
            width: self.width,
            height: self.height,
            padding: self.padding,
            margin: self.margin,
            box_decoration: self.box_decoration,
            decoration_source: self.decoration_source,
            fit: self.fit,
            color: self.color,
            child,
        }
    }

    /// Attaches `child` and erases the resulting widget's concrete type.
    ///
    /// This is equivalent to calling [`Container::child`] followed by
    /// [`Widget::boxed`]. Use it when different branches must return one
    /// [`AnyWidget`] type.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget, D: Decoration + 'static> Widget for Container<W, D> {
    /// The decoration answers for what it paints; a retained decoration source is
    /// compared by identity, since what it paints is read from the object.
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::named("Container");
        self.width.hash(&mut hasher);
        self.height.hash(&mut hasher);
        self.padding.hash(&mut hasher);
        self.margin.hash(&mut hasher);
        hasher.write_child(self.box_decoration.content_hash());
        hasher.write_u8(u8::from(self.decoration_source.is_some()));
        if let Some(source) = &self.decoration_source {
            hasher.write_identity(Rc::as_ptr(source));
        }
        self.fit.hash(&mut hasher);
        self.color.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.child.to_element(ctx);
        RawContainer {
            width: self.width,
            height: self.height,
            child,
            padding: self.padding,
            margin: self.margin,
            box_decoration: self.box_decoration,
            decoration_source: self.decoration_source.map(decoration::RetainedDecorationState::new),
            cache: LayoutCache::scoped(),
            bounds: InteractionBounds::new(),
            paint_state: std::cell::Cell::new(ContainerPaintState::new(
                self.color,
                if self.color.is_some() { HAS_COLOR } else { 0 } | if self.fit { FIT } else { 0 },
            )),
        }
        .boxed()
        .created_at(self.created_at)
    }
}

/// #### Low level container element.
///
/// - **Container**: safe wrapper for RawContainer
///
/// - **SizedBox**: fixed size container or placeholder
#[derive(Default, Rebuildable)]
#[rebuildable(forwards_marks_only)]
pub struct RawContainer<T: Element, D: Decoration = BoxDecoration> {
    pub padding: LayoutSpacing,
    pub margin: LayoutSpacing,
    pub width: Dimension,
    pub height: Dimension,
    pub box_decoration: D,
    decoration_source: Option<Box<decoration::RetainedDecorationState>>,
    pub child: T,
    pub cache: LayoutCache,
    pub bounds: InteractionBounds,
    paint_state: std::cell::Cell<ContainerPaintState>,
}

// The flags share a word with the recorded revision: a byte of their own costs
// eight after alignment, which spills ordinary containers beyond the pool's
// 512-byte class once identity/provenance headers are included.
const RAW: u8 = 1;
const HAS_COLOR: u8 = 2;
const RECORDED: u8 = 4;
const FIT: u8 = 8;
/// What a fitted container assumes, in logical pixels, for an axis on which its
/// child reports no extent at all (a placeholder, or a box with no content).
/// Collapsing to nothing would leave a control that cannot be seen or pressed.
const FIT_FALLBACK_WIDTH: f32 = 200.0;
const FIT_FALLBACK_HEIGHT: f32 = 60.0;

#[derive(Clone, Copy, Default)]
struct ContainerPaintState {
    /// The flags in the top byte, the recorded decoration revision below it.
    flags_and_revision: u64,
    color: Color,
    background: Color,
}

const FLAGS_SHIFT: u32 = 56;
/// Revisions are colors or change counters, so the bits above this are spare.
const REVISION_MASK: u64 = (1 << FLAGS_SHIFT) - 1;

impl ContainerPaintState {
    #[inline]
    fn new(color: Option<Color>, flags: u8) -> Self {
        Self {
            flags_and_revision: (flags as u64) << FLAGS_SHIFT,
            color: color.unwrap_or(Color::Transparent),
            background: Color::Transparent,
        }
    }

    #[inline(always)]
    fn has(self, flag: u8) -> bool {
        self.flags_and_revision & ((flag as u64) << FLAGS_SHIFT) != 0
    }

    /// Whether `revision` is the one last recorded.
    #[inline(always)]
    fn recorded_revision_is(self, revision: u64) -> bool {
        self.flags_and_revision & REVISION_MASK == revision & REVISION_MASK
    }

    /// Records a paint of `revision` and raises [`RECORDED`].
    #[inline]
    fn record(&mut self, revision: u64) {
        self.flags_and_revision = (self.flags_and_revision & !REVISION_MASK)
            | (revision & REVISION_MASK)
            | ((RECORDED as u64) << FLAGS_SHIFT);
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a container's geometry was derived, for tests that bound it.
    static GEOMETRY_PASSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn geometry_passes() -> u64 {
    GEOMETRY_PASSES.with(std::cell::Cell::get)
}

#[cfg(test)]
fn reset_geometry_passes() {
    GEOMETRY_PASSES.with(|passes| passes.set(0));
}

#[derive(Clone, Copy)]
struct LocalV2ContainerGeometry {
    clip_origin: Vec2d,
    clip_size: ResolvedSize,
    child_origin: Vec2d,
    content_size: ResolvedSize,
    /// Corner radii of the child clip in logical pixels (top-left, top-right,
    /// bottom-right, bottom-left): the outer radii shrunk by the border, as
    /// the live path computes them.
    clip_radii: [f32; 4],
    clips_child: bool,
    /// What the margins, the padding and the border take of both axes.
    insets: (f32, f32),
}

impl<E: Element, D: Decoration> RawContainer<E, D> {
    /// Returns whether this container only forwards layout and a rectangular
    /// clip. Such a wrapper can expose the child's paint islands without
    /// recording its own decoration or translating an inset.
    #[inline]
    fn can_delegate_paint_islands(&self) -> bool {
        self.decoration_source.is_none()
            && !self.fits_content()
            && self.width == Dimension::Auto
            && self.height == Dimension::Auto
            && self.padding == LayoutSpacing::default()
            && self.margin == LayoutSpacing::default()
            && self.fallback_background().is_none()
            && self.decoration().is_empty()
    }

    /// Narrows the box a container paints to what it measured, on the automatic
    /// axes of a fitted container.
    ///
    /// `width` and `height` are the box as the constraint alone gives it, margin
    /// already taken out. An automatic container normally paints all of that,
    /// but a fitted one answers pointer events in, and tells its parent it
    /// occupies, only what hugs its child. Painting the whole constraint as
    /// well made a button visibly larger than the area that reacts to it
    /// wherever the slot it was handed was roomier than its content. The
    /// measured size is cached per constraint, so this adds no layout work.
    #[inline]
    fn fit_paint_box(&self, ctx: &BuildContext, margin: (f32, f32, f32, f32), width: f32, height: f32) -> (f32, f32) {
        let hug_width = self.width == Dimension::Auto;
        let hug_height = self.height == Dimension::Auto;
        if !self.fits_content() || !(hug_width || hug_height) {
            return (width, height);
        }
        let (m_left, m_top, m_right, m_bottom) = margin;
        let computed = self.computed_size(ctx);
        (
            if hug_width {
                (computed.width - m_left - m_right).max(0.0)
            } else {
                width
            },
            if hug_height {
                (computed.height - m_top - m_bottom).max(0.0)
            } else {
                height
            },
        )
    }

    /// Replaces an extent the child failed to report on a fitted container.
    #[inline]
    fn fit_fallback(&self, size: ResolvedSize) -> ResolvedSize {
        if !self.fits_content() {
            return size;
        }
        ResolvedSize {
            width: if size.width > 0.0 {
                size.width
            } else {
                FIT_FALLBACK_WIDTH
            },
            height: if size.height > 0.0 {
                size.height
            } else {
                FIT_FALLBACK_HEIGHT
            },
        }
    }

    /// Whether automatic axes hug the child; see [`Container::fit_content`].
    #[inline]
    fn fits_content(&self) -> bool {
        self.paint_state.get().has(FIT)
    }

    /// A container is *opaque* when it paints a background — either an explicit
    /// `color` or a `box_decoration.background_color`. An opaque container
    /// visually covers whatever sits behind it in a `Stack`, so it must also
    /// occlude it for hit-testing (Flutter's `HitTestBehavior::opaque`).
    fn is_opaque(&self) -> bool {
        self.decoration()
            .background_color()
            .or(self.fallback_background())
            .is_some()
    }

    fn local_v2_paint_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        let parent_width = ctx.box_constraint.max_width;
        let parent_height = ctx.box_constraint.max_height;
        if !ctx.device_scale.is_finite()
            || ctx.device_scale <= 0.0
            || !parent_width.is_finite()
            || !parent_height.is_finite()
            || parent_width < 0.0
            || parent_height < 0.0
        {
            return None;
        }

        let (margin_left, margin_top, margin_right, margin_bottom) = self.margin(ctx);
        let width = match self.width {
            Dimension::Px(width) => width,
            Dimension::Percent(percent) => parent_width * (percent / 100.0) - margin_left - margin_right,
            Dimension::Auto => parent_width - margin_left - margin_right,
        };
        let height = match self.height {
            Dimension::Px(height) => height,
            Dimension::Percent(percent) => parent_height * (percent / 100.0) - margin_top - margin_bottom,
            Dimension::Auto => parent_height - margin_top - margin_bottom,
        };
        let (width, height) = self.fit_paint_box(
            ctx,
            (margin_left, margin_top, margin_right, margin_bottom),
            width,
            height,
        );
        // An unbounded axis (a scroll view offers `f32::MAX`) stays huge here,
        // exactly as in the live `render`: children size themselves to their
        // content only while their constraint stays unbounded. Rectangles handed
        // to the render tree are clamped separately with `render_extent`.
        if !width.is_finite() || !height.is_finite() {
            return None;
        }

        Some(ResolvedSize {
            width: at_least_zero(width),
            height: at_least_zero(height),
        })
    }

    fn margin(&self, ctx: &BuildContext) -> (f32, f32, f32, f32) {
        let parent_width = ctx.box_constraint.max_width;
        let parent_height = ctx.box_constraint.max_height;

        let m_left = self.margin.left.resolve_inset(parent_width);
        let m_top = self.margin.top.resolve_inset(parent_height);
        let m_right = self.margin.right.resolve_inset(parent_width);
        let m_bottom = self.margin.bottom.resolve_inset(parent_height);

        (m_left, m_top, m_right, m_bottom)
    }

    fn local_v2_geometry(&self, ctx: &BuildContext) -> Option<LocalV2ContainerGeometry> {
        #[cfg(test)]
        GEOMETRY_PASSES.with(|passes| passes.set(passes.get() + 1));
        let size = self.local_v2_paint_size(ctx)?;
        let (margin_left, margin_top, margin_right, margin_bottom) = self.margin(ctx);
        let width = size.width;
        let height = size.height;
        let padding_left = self.padding.left.resolve_inset(width);
        let padding_top = self.padding.top.resolve_inset(height);
        let padding_right = self.padding.right.resolve_inset(width);
        let padding_bottom = self.padding.bottom.resolve_inset(height);
        let [border_left, border_top, border_right, border_bottom] =
            self.decoration_insets(width, height, ctx.device_scale);
        let clip_size = ResolvedSize {
            width: at_least_zero(width - border_left - border_right),
            height: at_least_zero(height - border_top - border_bottom),
        };
        let child_origin = Vec2d {
            x: margin_left + padding_left + border_left,
            y: margin_top + padding_top + border_top,
        };
        let content_size = ResolvedSize {
            width: at_least_zero(clip_size.width - padding_left - padding_right),
            height: at_least_zero(clip_size.height - padding_top - padding_bottom),
        };
        let clip = self
            .decoration()
            .child_clip_radius(ResolvedSize { width, height }, ctx.device_scale);
        // Written out rather than `[f32; 4]::map`: a debug build compiles the
        // array `map` into a chain of non-inlined calls, and this runs for every
        // container on every geometry query.
        let [r0, r1, r2, r3] = clip.unwrap_or([0.0; 4]);
        let clip_radii = [
            finite_nonnegative(r0),
            finite_nonnegative(r1),
            finite_nonnegative(r2),
            finite_nonnegative(r3),
        ];
        Some(LocalV2ContainerGeometry {
            clip_origin: Vec2d {
                x: margin_left + border_left,
                y: margin_top + border_top,
            },
            clip_size,
            child_origin,
            content_size,
            clip_radii,
            clips_child: clip.is_some(),
            insets: (
                margin_left + margin_right + border_left + border_right + padding_left + padding_right,
                margin_top + margin_bottom + border_top + border_bottom + padding_top + padding_bottom,
            ),
        })
    }

    #[inline]
    fn fallback_background(&self) -> Option<Color> {
        let state = self.paint_state.get();
        state.has(HAS_COLOR).then_some(state.color)
    }

    #[inline]
    fn child_paint_background(&self, ctx: &BuildContext) -> Color {
        aimer_canvas::composite_background(
            self.decoration().background_color().or(self.fallback_background()),
            ctx.paint_background(),
        )
    }

    fn local_v2_child_context<'a>(&self, ctx: &BuildContext<'a>) -> Option<BuildContext<'a>> {
        let geometry = self.local_v2_geometry(ctx)?;
        Some(self.local_v2_child_context_in(ctx, &geometry))
    }

    /// The child's render bounds and clip, local to this container, and the radii
    /// of that clip, from geometry and a child context the caller already derived.
    fn placed_child_geometry(
        &self,
        child: &dyn Element,
        geometry: &LocalV2ContainerGeometry,
        child_ctx: &BuildContext<'_>,
    ) -> (
        aimer_cupid::draw_cmd::Rect,
        Option<aimer_cupid::draw_cmd::Rect>,
        [f32; 4],
    ) {
        let child_size = child.content_size(child_ctx);
        let position = child.pos().unwrap_or_default();
        let x = geometry.child_origin.x + position.x;
        let y = geometry.child_origin.y + position.y;
        let bounds = aimer_cupid::draw_cmd::Rect::new(x, y, child_size.width, child_size.height);
        let clip = aimer_cupid::draw_cmd::Rect::new(
            geometry.clip_origin.x - x,
            geometry.clip_origin.y - y,
            geometry.clip_size.width.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
            geometry.clip_size.height.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
        );
        let radii = logical_clip_radii(geometry);
        match (geometry.clips_child.then_some(clip), child.retained_clip(child_ctx)) {
            (Some(clip), Some(child_clip)) => {
                let narrowed = intersect_retained_clip(clip, child_clip);
                (
                    bounds,
                    Some(narrowed),
                    aimer_decoration::narrowed_clip_radii(clip, narrowed, radii),
                )
            }
            (clip, child_clip) => (bounds, clip.or(child_clip), radii),
        }
    }

    /// The child's context from geometry the caller already derived.
    fn local_v2_child_context_in<'a>(
        &self,
        ctx: &BuildContext<'a>,
        geometry: &LocalV2ContainerGeometry,
    ) -> BuildContext<'a> {
        let mut child_ctx = ctx.clone();
        child_ctx.set_paint_background(self.child_paint_background(ctx));
        constrain_child(
            &mut child_ctx,
            geometry.insets,
            (geometry.content_size.width, geometry.content_size.height),
        );
        child_ctx.parent_size = geometry.content_size;
        child_ctx
            .set_visible_rect(ctx.visible_rect().map(|(x, y, width, height)| {
                (x - geometry.child_origin.x, y - geometry.child_origin.y, width, height)
            }));
        child_ctx
    }
}

/// The child clip's corner radii in logical pixels, as the render tree takes them.
///
/// Written out rather than `[f32; 4]::map`, which a debug build compiles into a
/// chain of calls.
#[inline]
fn logical_clip_radii(geometry: &LocalV2ContainerGeometry) -> [f32; 4] {
    let [r0, r1, r2, r3] = geometry.clip_radii;
    [
        r0.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
        r1.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
        r2.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
        r3.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
    ]
}

/// `value.max(0.0)` without the call a debug build makes for `f32::max`.
///
/// A NaN fails the comparison and so becomes `0.0`, exactly as `f32::max` returns
/// its non-NaN operand.
#[inline(always)]
fn at_least_zero(value: f32) -> f32 {
    if value > 0.0 { value } else { 0.0 }
}

/// Returns `value` when it is a finite, positive number, and `0.0` for zero,
/// negatives, infinities and NaN.
///
/// Spelled as comparisons because `f32::is_finite` and `f32::max` are real calls
/// in a debug build, and this runs several times per container per geometry
/// query. A NaN fails both comparisons, so it lands on `0.0` as before.
#[inline(always)]
fn finite_nonnegative(value: f32) -> f32 {
    if value > 0.0 && value < f32::INFINITY {
        value
    } else {
        0.0
    }
}

/// Gives the child at most `max`, and at least what the container was to have
/// at least, less its own `insets`.
///
/// Left as it was, the least would be more than the most in every padded
/// container whose parent sets its size, such as a stretched cell of a grid.
#[inline]
fn constrain_child(child_ctx: &mut BuildContext<'_>, insets: (f32, f32), max: (f32, f32)) {
    let constraint = &mut child_ctx.box_constraint;
    constraint.min_width = least(constraint.min_width, insets.0, max.0);
    constraint.min_height = least(constraint.min_height, insets.1, max.1);
    constraint.max_width = max.0;
    constraint.max_height = max.1;
}

#[inline(always)]
fn least(min: f32, inset: f32, max: f32) -> f32 {
    // Most parents ask for nothing.
    if min <= 0.0 {
        return 0.0;
    }
    let min = at_least_zero(min - inset);
    if min > max { max } else { min }
}

#[inline]
fn intersect_retained_clip(
    left: aimer_cupid::draw_cmd::Rect,
    right: aimer_cupid::draw_cmd::Rect,
) -> aimer_cupid::draw_cmd::Rect {
    let x = left.x.max(right.x);
    let y = left.y.max(right.y);
    let right_edge = (left.x + left.width).min(right.x + right.width);
    let bottom_edge = (left.y + left.height).min(right.y + right.height);
    aimer_cupid::draw_cmd::Rect::new(x, y, (right_edge - x).max(0.0), (bottom_edge - y).max(0.0))
}

mod painting;

impl<T: Element, D: Decoration> Drawable for RawContainer<T, D> {
    // A container lays its child out from the context and its own size, and its
    // paint depends on its decoration and the background it is given, which
    // `paint_needs_recording` compares. Nothing in its update reads the clock.
    #[inline]
    fn reusable_walk(&self) -> bool {
        true
    }

    /// Hit-tested over the box that is drawn: the computed size less the
    /// margins, which start `interaction_offset` in from the node.
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        let (m_left, m_top, m_right, m_bottom) = self.margin(ctx);
        let computed = self.computed_size(ctx);
        Some(ResolvedSize {
            width: (computed.width - m_left - m_right).max(0.0),
            height: (computed.height - m_top - m_bottom).max(0.0),
        })
    }

    #[inline]
    fn interaction_offset(&self, ctx: &BuildContext) -> (f32, f32) {
        let (m_left, m_top, _, _) = self.margin(ctx);
        (m_left, m_top)
    }

    #[inline]
    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("Container")
    }

    fn update(&self, ctx: &BuildContext) {
        self.render(ctx);
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        self.local_v2_paint_size(ctx).is_some()
    }

    fn paint(&self, ctx: &BuildContext) {
        let Some(size) = self.local_v2_paint_size(ctx) else {
            unreachable!("RawContainer v2 support must be checked before painting")
        };

        let canvas = aimer_canvas::Canvas::of(ctx);
        let (margin_left, margin_top, _, _) = self.margin(ctx);
        // The render node starts where its paint starts, which is the shadow's or
        // outline's outer corner and not the layout box. The list is recorded
        // relative to the node, so the decorated box sits that far inside it;
        // otherwise a shadowed panel is drawn up and to the left of where it was
        // laid out, under children that are in the right place.
        let [outset_left, outset_top, _, _] = self.paint_outsets(ctx).unwrap_or([0.0; 4]);
        canvas.add_background_color(self.decoration().background_color().or(self.fallback_background()));
        self.decoration().paint_with_background(
            &canvas,
            Vec2d {
                x: margin_left + outset_left,
                y: margin_top + outset_top,
            },
            ResolvedSize {
                width: size.width.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
                height: size.height.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
            },
            ctx.device_scale,
            self.fallback_background(),
        );
        canvas.finish();
        self.mark_decoration_recorded();
        let mut state = self.paint_state.get();
        state.record(self.decoration().revision());
        state.background = ctx.paint_background();
        self.paint_state.set(state);
    }

    fn paint_needs_recording(&self, ctx: &BuildContext) -> bool {
        let state = self.paint_state.get();
        !state.has(RECORDED)
            || state.background != ctx.paint_background()
            || self.retained_decoration_needs_recording()
            || !state.recorded_revision_is(self.decoration().revision())
    }

    fn retained_clip(&self, ctx: &BuildContext) -> Option<aimer_cupid::draw_cmd::Rect> {
        let _ = ctx;
        None
    }

    fn paint_outsets(&self, ctx: &BuildContext) -> Option<[f32; 4]> {
        let size = self.local_v2_paint_size(ctx)?;
        let [o0, o1, o2, o3] = self.decoration().paint_outsets(
            ResolvedSize {
                width: size.width.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
                height: size.height.min(LOCAL_V2_CONTAINER_EXTENT_LIMIT),
            },
            ctx.device_scale,
        );
        let mut outsets = [
            finite_nonnegative(o0),
            finite_nonnegative(o1),
            finite_nonnegative(o2),
            finite_nonnegative(o3),
        ];

        // The render node is as large as the container's content, but the
        // decoration is painted over the whole box: padding, border and the
        // margin it is offset by included. Damage comes from the node, so
        // without this a repaint stopped short of the box's right and bottom
        // edges and left the old border color there. The left and top are
        // already covered, since the node starts at the layout box.
        let (margin_left, margin_top, _, _) = self.margin(ctx);
        let content = self.content_size(ctx);
        let overshoot_right = (margin_left + size.width - content.width).max(0.0);
        let overshoot_bottom = (margin_top + size.height - content.height).max(0.0);
        if overshoot_right.is_finite() {
            outsets[2] += overshoot_right;
        }
        if overshoot_bottom.is_finite() {
            outsets[3] += overshoot_bottom;
        }
        Some(outsets)
    }

    fn child_context<'a>(&self, ctx: &BuildContext<'a>, child: &dyn Element) -> Option<BuildContext<'a>> {
        if !std::ptr::eq(child, &self.child as &dyn Element) {
            return None;
        }
        self.local_v2_child_context(ctx)
    }

    fn child_clip_radius(&self, ctx: &BuildContext, child: &dyn Element) -> [f32; 4] {
        if !std::ptr::eq(child, &self.child as &dyn Element) {
            return [0.0; 4];
        }
        let Some(geometry) = self.local_v2_geometry(ctx) else {
            return [0.0; 4];
        };
        if !geometry.clips_child {
            return logical_clip_radii(&geometry);
        }
        let child_ctx = self.local_v2_child_context_in(ctx, &geometry);
        self.placed_child_geometry(child, &geometry, &child_ctx).2
    }

    fn child_placement_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        _child_index: usize,
    ) -> Option<aimer_widget::ChildPlacement<'a>> {
        if !std::ptr::eq(child, &self.child as &dyn Element) {
            return None;
        }
        // One derivation of the geometry serves the context, the bounds and the
        // clip radius, which the three separate hooks each derive again. The
        // context comes first because measuring the child below reads it.
        let geometry = self.local_v2_geometry(ctx)?;
        let context = self.local_v2_child_context_in(ctx, &geometry);
        let (bounds, clip, clip_radius) = self.placed_child_geometry(child, &geometry, &context);
        Some(aimer_widget::ChildPlacement {
            context,
            geometry: Some((bounds, clip)),
            clip_radius,
        })
    }

    fn child_geometry(
        &self,
        ctx: &BuildContext,
        child: &dyn Element,
    ) -> Option<(aimer_cupid::draw_cmd::Rect, Option<aimer_cupid::draw_cmd::Rect>)> {
        if !std::ptr::eq(child, &self.child as &dyn Element) {
            return None;
        }
        let geometry = self.local_v2_geometry(ctx)?;
        let child_ctx = self.local_v2_child_context_in(ctx, &geometry);
        let (bounds, clip, _) = self.placed_child_geometry(child, &geometry, &child_ctx);
        Some((bounds, clip))
    }

    #[inline]
    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        let constraint = ctx.box_constraint;
        let (m_left, m_top, m_right, m_bottom) = self.margin(ctx);
        let box_width = match self.width {
            Dimension::Px(width) => width,
            Dimension::Percent(percent) => constraint.max_width * (percent / 100.0) - (m_left + m_right),
            Dimension::Auto => constraint.max_width - m_left - m_right,
        }
        .max(0.0);
        let box_height = match self.height {
            Dimension::Px(height) => height,
            Dimension::Percent(percent) => constraint.max_height * (percent / 100.0) - (m_top + m_bottom),
            Dimension::Auto => constraint.max_height - m_top - m_bottom,
        }
        .max(0.0);
        let (box_width, box_height) =
            self.fit_paint_box(ctx, (m_left, m_top, m_right, m_bottom), box_width, box_height);
        let computed = self.computed_size(ctx);
        let draw_width = (computed.width - m_left - m_right).max(0.0);
        let draw_height = (computed.height - m_top - m_bottom).max(0.0);
        if ctx.device_scale.is_finite() && ctx.device_scale > 0.0 {
            self.bounds
                .measure_offset(&ctx.canvas, (m_left, m_top), draw_width, draw_height);
        }

        let padding_left = self.padding.left.resolve_inset(box_width);
        let padding_top = self.padding.top.resolve_inset(box_height);
        let [border_left, border_top, border_right, border_bottom] =
            self.decoration_insets(box_width, box_height, ctx.device_scale);
        let inset_width = padding_left + border_left + self.padding.right.resolve_inset(box_width) + border_right;
        let inset_height = padding_top + border_top + self.padding.bottom.resolve_inset(box_height) + border_bottom;
        let content_width = (box_width - inset_width).max(0.0);
        let content_height = (box_height - inset_height).max(0.0);
        let inset_x = m_left + padding_left + border_left;
        let inset_y = m_top + padding_top + border_top;

        let mut child_ctx = ctx.clone();
        child_ctx.set_paint_background(self.child_paint_background(ctx));
        constrain_child(
            &mut child_ctx,
            (m_left + m_right + inset_width, m_top + m_bottom + inset_height),
            (content_width, content_height),
        );
        child_ctx.parent_size = ResolvedSize {
            width: content_width,
            height: content_height,
        };
        child_ctx.set_visible_rect(
            ctx.visible_rect()
                .map(|(x, y, width, height)| (x - inset_x, y - inset_y, width, height)),
        );

        ctx.canvas.save();
        ctx.canvas.translate(Vec2d { x: inset_x, y: inset_y });
        self.child.forward_paint_geometry(&child_ctx);
        ctx.canvas.restore();
    }
}

impl<T: Element, D: Decoration> VisitorElement for RawContainer<T, D> {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(&self.child);
    }

    /// The opaque container has one child in both structural views.
    #[inline]
    fn structural_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(&self.child);
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(&self.child);
    }
}

impl<T: Element + 'static, D: Decoration> Element for RawContainer<T, D> {
    #[cfg(debug_assertions)]
    fn inspect(&self, properties: &mut aimer_widget::InspectProperties) {
        for (name, length) in [("width", self.width), ("height", self.height)] {
            if length != Dimension::Auto {
                properties.length(name, length);
            }
        }
        if self.padding != LayoutSpacing::default() {
            let room = self.padding;
            properties.sides("padding", [room.top, room.right, room.bottom, room.left]);
        }
        if self.margin != LayoutSpacing::default() {
            let room = self.margin;
            properties.sides("margin", [room.top, room.right, room.bottom, room.left]);
        }
        if let Some(color) = self.fallback_background() {
            properties.color("color", color);
        }
        self.box_decoration.inspect(properties);
    }

    fn name(&self) -> &'static str {
        if self.paint_state.get().has(RAW) {
            "RawContainer"
        } else {
            "Container"
        }
    }
}

impl<T: Element, D: Decoration> EventElement for RawContainer<T, D> {
    fn event_tree_role(&self) -> EventTreeRole {
        // A dynamic background must keep its routing role when it becomes transparent.
        if self.decoration_source.is_some() || self.is_opaque() {
            EventTreeRole::IndexedTarget
        } else {
            EventTreeRole::Transparent
        }
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        // An opaque container occludes lower `Stack` layers: a wheel / trackpad
        // `Scroll` that lands on it must not fall through to a `Scrollable`
        // behind it. `dispatch_event` only calls `on_event` once the event
        // position is already inside our bounds and after our children had a
        // chance to consume it (deepest-first), so returning `true` here simply
        // absorbs a scroll that nothing in front of us wanted — this is exactly
        // why the website's scrollable used to scroll while the pointer was on
        // the opaque header. Non-scroll events keep falling through so existing
        // click/drag routing is unchanged.
        if matches!(event, ElementEvent::Scroll { .. }) && self.is_opaque() {
            return EventResult::consumed();
        }
        EventResult::ignored()
    }

    /// An opaque container covers the layers behind it in a `Stack` for the
    /// pointer as well as for the eye: a press or a hover on its box belongs to
    /// it and what it holds, not to a card painted underneath. Only the box it
    /// paints counts, so a padding-only wrapper around a pill leaves the
    /// pointer free where nothing is drawn.
    #[inline]
    fn occludes_pointer_at(&self, pos: Vec2d) -> bool {
        self.is_opaque() && self.bounds.is_inside(pos.x, pos.y)
    }
}

mod layout;

#[cfg(test)]
mod tests;

impl<E: Element> RawContainer<E> {
    #[allow(dead_code)]
    pub(crate) fn new(child: E) -> Self {
        Self {
            margin: LayoutSpacing::default(),
            padding: LayoutSpacing::default(),
            width: Dimension::Auto,
            height: Dimension::Auto,
            box_decoration: BoxDecoration::default(),
            decoration_source: None,
            child,
            cache: LayoutCache::default(),
            bounds: InteractionBounds::new(),
            paint_state: std::cell::Cell::new(ContainerPaintState::new(None, RAW)),
        }
    }
}
