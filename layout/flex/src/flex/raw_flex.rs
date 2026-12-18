use std::ops::Range;
use crate::flex::slot::SlotMemo;
use std::rc::Rc;

use crate::flex::children_source::{ChildrenSource, EagerChildren};
use crate::flex::flex_layout::{FlexLayout, FlexLayoutCache, LayerOrder, takes_no_slot};
use crate::flex::flex_list::FlexList;
use crate::flex::list_items::ListItems;
use crate::flex::layout_transition::{FlexGeometrySnapshot, FlexItemGeometry, FlexSnapshotError};
use crate::flex::{BoxAlignment, FlexDirection, JustifyContent, OverflowBehavior};
use aimer_animation::layout::LayoutGeometry;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::ResolvedSize;
use aimer_attribute::{BoxConstraint, Dimension};
use aimer_style::LayoutSpacing;
use aimer_widget::CreatedAt;
use aimer_widget::base::BuildContext;
use aimer_widget::{ContentHash, ContentHasher};
use std::hash::Hash;
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, EventTreeRole, LayoutCache,
    LayoutElement, Rebuildable, VisitorElement, Widget,
};

/// Arranges a homogeneous collection of children along a configurable main
/// axis.
///
/// [`FlexDirection::Row`] uses a horizontal main axis and
/// [`FlexDirection::Column`] a vertical one. Alignment controls placement on
/// each physical axis, while [`OverflowBehavior`] clips, exposes, or wraps
/// children that exceed the available constraints. Spacing is expressed as
/// logical pixels through [`LayoutSpacing`].
///
/// `Flex::new()` defaults to [`FlexDirection::Inherit`], start alignment on
/// both axes, zero gaps, [`OverflowBehavior::Hidden`], and no children. Supply
/// children with [`Flex::children`] or append to an existing erased collection
/// with [`Flex::add_child`].
#[allow(dead_code)]
pub struct Flex<W: Widget + 'static = AnyWidget> {
    pub(crate) direction: FlexDirection,
    pub(crate) vertical_alignment: BoxAlignment,
    pub(crate) horizontal_alignment: BoxAlignment,
    pub(crate) justify_content: Option<JustifyContent>,
    pub(crate) gaps: LayoutSpacing,
    pub(crate) overflow: OverflowBehavior,
    pub(crate) children: Vec<W>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for Flex {
    /// Creates an empty flex layout with inherited direction.
    ///
    /// Both alignments default to [`BoxAlignment::Start`], gaps to zero, and
    /// overflow to [`OverflowBehavior::Hidden`]. An empty flex is already a
    /// valid [`Widget`].
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl Flex {
    /// Creates an empty flex layout with inherited direction.
    ///
    /// Both alignments default to [`BoxAlignment::Start`], gaps to zero, and
    /// overflow to [`OverflowBehavior::Hidden`]. An empty flex is already a
    /// valid [`Widget`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            direction: FlexDirection::default(),
            vertical_alignment: BoxAlignment::default(),
            horizontal_alignment: BoxAlignment::default(),
            justify_content: None,
            gaps: LayoutSpacing::default(),
            overflow: OverflowBehavior::default(),
            children: Vec::new(),
        }
    }
}

impl<W: Widget + 'static> Flex<W> {
    /// Sets the main-axis direction used to place children.
    ///
    /// The default is [`FlexDirection::Inherit`]. Use
    /// [`FlexDirection::Row`] for left-to-right placement or
    /// [`FlexDirection::Column`] for top-to-bottom placement.
    #[inline]
    pub fn direction(mut self, direction: FlexDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Sets alignment on the physical vertical axis.
    ///
    /// The default is [`BoxAlignment::Start`].
    #[inline]
    pub fn vertical_alignment(mut self, alignment: BoxAlignment) -> Self {
        self.vertical_alignment = alignment;
        self
    }

    /// Sets alignment on the physical horizontal axis.
    ///
    /// The default is [`BoxAlignment::Start`].
    #[inline]
    pub fn horizontal_alignment(mut self, alignment: BoxAlignment) -> Self {
        self.horizontal_alignment = alignment;
        self
    }

    /// Sets placement along the flex container's main axis.
    ///
    /// The default preserves the physical-axis alignment methods. Once set,
    /// this semantic value takes precedence over the old main-axis alignment:
    /// [`FlexDirection::Row`] uses the horizontal axis and
    /// [`FlexDirection::Column`] uses the vertical axis.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use aimer_flex::{Flex, FlexDirection, JustifyContent};
    ///
    /// let flex = Flex::new()
    ///     .direction(FlexDirection::Row)
    ///     .justify_content(JustifyContent::SpaceEvenly);
    /// ```
    #[inline]
    pub fn justify_content(mut self, justify_content: JustifyContent) -> Self {
        self.justify_content = Some(justify_content);
        self
    }

    /// Sets the spacing between adjacent children.
    ///
    /// Values are logical pixels represented by [`LayoutSpacing`]; the default
    /// is zero spacing. Horizontal sides contribute to row gaps and vertical
    /// sides contribute to column gaps.
    #[inline]
    pub fn gaps(mut self, gaps: impl Into<LayoutSpacing>) -> Self {
        self.gaps = gaps.into();
        self
    }

    /// Sets how children exceeding the available constraints are handled.
    ///
    /// [`OverflowBehavior::Hidden`] is the default and clips to the flex
    /// bounds. [`OverflowBehavior::Visible`] paints outside them, while
    /// [`OverflowBehavior::Wrap`] creates additional rows or columns.
    #[inline]
    pub fn overflow(mut self, overflow: OverflowBehavior) -> Self {
        self.overflow = overflow;
        self
    }

    /// Supplies a data source instead of a widget collection.
    ///
    /// The returned [`FlexList`] is not yet a widget: pair it with
    /// [`FlexList::builder`] to map each datum to a child. Prefer this over
    /// [`Flex::children`] for long lists — the container then retains the data
    /// rather than one widget per item. Children supplied earlier are replaced,
    /// exactly as [`Flex::children`] replaces them.
    ///
    /// `items` is anything that converts into [`ListItems`]. Data the caller
    /// already shares — a `ShareRef<[T]>` projected from a provider snapshot, an
    /// `Rc<Vec<T>>` — is adopted by reference, so rebuilding does not copy it. A
    /// `Vec<T>`, an array, or a range is moved in once; collect any other iterator
    /// with `collect::<ListItems<_>>()`.
    ///
    /// # Example
    ///
    /// ```rust
    /// use aimer_container::SizedBox;
    /// use aimer_flex::{Flex, FlexDirection};
    ///
    /// let flex = Flex::new().direction(FlexDirection::Column)
    ///                       .list(0..120_000)
    ///                       .builder(|i| SizedBox::new().height(*i % 40));
    /// ```
    #[inline]
    pub fn list<T: 'static>(self, items: impl Into<ListItems<T>>) -> FlexList<T> {
        FlexList::new(
            self.direction,
            self.vertical_alignment,
            self.horizontal_alignment,
            self.justify_content,
            self.gaps,
            self.overflow,
            items,
            self.created_at,
        )
    }

    /// Replaces all children with the supplied homogeneous collection.
    ///
    /// This is not an append operation. The returned [`Flex`] adopts the item
    /// type of the iterator and is immediately a valid [`Widget`], including
    /// when the iterator is empty.
    #[inline]
    pub fn children<C: Widget>(self, children: impl IntoIterator<Item = C>) -> Flex<C> {
        Flex {
            created_at: self.created_at,
            direction: self.direction,
            vertical_alignment: self.vertical_alignment,
            horizontal_alignment: self.horizontal_alignment,
            justify_content: self.justify_content,
            gaps: self.gaps,
            overflow: self.overflow,
            children: children.into_iter().collect(),
        }
    }

    /// Appends one child to the existing collection.
    ///
    /// The child must have the same type as the collection's existing items.
    /// Use [`Flex::children`] to replace the collection or establish a new item
    /// type.
    #[inline]
    pub fn add_child(mut self, child: W) -> Self {
        self.children.push(child);
        self
    }
}

impl<W: Widget + 'static> Widget for Flex<W> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.direction.hash(&mut hasher);
        self.vertical_alignment.hash(&mut hasher);
        self.horizontal_alignment.hash(&mut hasher);
        self.justify_content.hash(&mut hasher);
        self.gaps.hash(&mut hasher);
        self.overflow.hash(&mut hasher);
        crate::flex::hash_children(&mut hasher, &self.children);
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let elements = self
            .children
            .into_iter()
            .map(|c| c.to_element(ctx))
            .collect();
        RawFlex {
            direction: self.direction,
            vertical_alignment: self.vertical_alignment,
            horizontal_alignment: self.horizontal_alignment,
            justify_content: self.justify_content,
            gaps: self.gaps,
            children: Box::new(EagerChildren::new(elements)),
            cache: LayoutCache::scoped(),
            layout: FlexLayoutCache::new(),
            item_extent: None,
            overflow_behavior: self.overflow,
            slots: Default::default(),
            debug_name: "Flex",
        }
        .boxed()
        .created_at(self.created_at)
    }
}

/// #### lower level flex container also the base of the flex layout such as
///
/// - Flex: layout that aligns children in horizontal and vertical
///
/// - Column: layout that always aligns children in a vertical direction
///
/// - Row: layout that always aligns children in a horizontal direction
#[allow(dead_code)]
pub struct RawFlex {
    pub(crate) direction: FlexDirection,
    pub(crate) vertical_alignment: BoxAlignment,
    pub(crate) horizontal_alignment: BoxAlignment,
    pub(crate) justify_content: Option<JustifyContent>,
    pub(crate) gaps: LayoutSpacing,
    /// Supplies the children by index.
    ///
    /// A widget collection produces
    /// [`EagerChildren`](crate::flex::children_source::EagerChildren), which
    /// simply owns the vector. A data source with a declared item extent
    /// produces a windowed one that materializes a viewport at a time — see the
    /// [sparse-children contract](crate::flex::children_source).
    pub(crate) children: Box<dyn ChildrenSource>,
    pub(crate) cache: LayoutCache,
    pub(crate) layout: FlexLayoutCache,
    /// Main-axis extent every child is declared to occupy, when known.
    ///
    /// Set through [`FlexList::item_extent`], it replaces the measuring pass
    /// with arithmetic.
    pub(crate) item_extent: Option<Dimension>,
    pub(crate) overflow_behavior: OverflowBehavior,
    pub(crate) slots: SlotMemo,
    pub(crate) debug_name: &'static str,
}

impl RawFlex {
    /// Creates a low-level flex element with default alignment, spacing, and
    /// clipping.
    #[doc(hidden)]
    #[inline]
    pub fn new(
        direction: FlexDirection,
        children: Vec<AnyElement>,
        debug_name: &'static str,
    ) -> Self {
        Self {
            direction,
            vertical_alignment: Default::default(),
            horizontal_alignment: Default::default(),
            justify_content: None,
            gaps: Default::default(),
            children: Box::new(EagerChildren::new(children)),
            cache: LayoutCache::scoped(),
            layout: Default::default(),
            item_extent: None,
            overflow_behavior: Default::default(),
            slots: Default::default(),
            debug_name,
        }
    }

    pub(crate) fn render_child(widget: &dyn Element, ctx: &BuildContext) {
        ctx.canvas.save();
        widget.update(ctx);
        ctx.canvas.restore();
    }

    /// Captures the geometry this Flex engine resolved for its materialized
    /// children.
    ///
    /// The adapter deliberately follows the normal painting window. A lazy
    /// [`FlexList`] therefore contributes only its visible/overscanned rows,
    /// while a wrapped layout follows the existing eager wrapping contract.
    /// Every captured child must publish a stable reconciliation key; an
    /// unkeyed child is reported instead of being guessed by index.
    pub fn layout_transition_snapshot(
        &self,
        ctx: &BuildContext,
    ) -> Result<FlexGeometrySnapshot, FlexSnapshotError> {
        let (gap_x, gap_y) = self.resole_gaps(ctx);
        let is_row = self.is_row();

        if self.overflow_behavior == OverflowBehavior::Wrap {
            let (sizes, layout) = self.wrapped_layout(ctx, gap_x, gap_y);
            let extra_width = (ctx.box_constraint.max_width - layout.size.width).max(0.0);
            let extra_height = (ctx.box_constraint.max_height - layout.size.height).max(0.0);
            let base_x = if matches!(self.direction, FlexDirection::Column) {
                align_offset(self.horizontal_alignment, extra_width)
            } else {
                0.0
            };
            let base_y = if matches!(self.direction, FlexDirection::Column) {
                0.0
            } else {
                align_offset(self.vertical_alignment, extra_height)
            };

            let children = sizes
                .into_iter()
                .enumerate()
                .map(|(index, size)| {
                    let offset = layout.offset(index);
                    let geometry = LayoutGeometry::try_new(
                        offset.0 + base_x,
                        offset.1 + base_y,
                        size.width,
                        size.height,
                    )
                    .map_err(|error| FlexSnapshotError::Keyed(error.into()))?;
                    let child = self
                        .children
                        .get(index)
                        .ok_or(FlexSnapshotError::MissingKey)?;
                    Ok(child
                        .reconciliation_key()
                        .cloned()
                        .map(|key| FlexItemGeometry::new(key, geometry)))
                })
                .collect::<Result<Vec<_>, FlexSnapshotError>>()?;
            return FlexGeometrySnapshot::try_new_optional(
                LayoutGeometry::try_new(0.0, 0.0, layout.size.width, layout.size.height)
                    .map_err(|error| FlexSnapshotError::Keyed(error.into()))?,
                children,
            );
        }

        let (layout, distribution) = self
            .prepare_paint_partition(ctx)
            .expect("a non-wrapping Flex always has a paint partition");
        let range = self
            .layout
            .painted()
            .unwrap_or_else(|| self.painted_range(ctx, &layout, distribution));
        let max_w = ctx.box_constraint.max_width;
        let max_h = ctx.box_constraint.max_height;
        let children = range
            .map(
                |index| -> Result<Option<FlexItemGeometry>, FlexSnapshotError> {
                    let child = self
                        .children
                        .get(index)
                        .ok_or(FlexSnapshotError::MissingKey)?;
                    let size = layout.size(index);
                    let main = layout.position(index, distribution);
                    let (x, y) = if is_row {
                        (
                            main,
                            align_offset(self.vertical_alignment, (max_h - size.height).max(0.0)),
                        )
                    } else {
                        (
                            align_offset(self.horizontal_alignment, (max_w - size.width).max(0.0)),
                            main,
                        )
                    };
                    let geometry = LayoutGeometry::try_new(x, y, size.width, size.height)
                        .map_err(|error| FlexSnapshotError::Keyed(error.into()))?;
                    Ok(child
                        .reconciliation_key()
                        .cloned()
                        .map(|key| FlexItemGeometry::new(key, geometry)))
                },
            )
            .collect::<Result<Vec<_>, FlexSnapshotError>>()?;

        FlexGeometrySnapshot::try_new_optional(
            LayoutGeometry::try_new(0.0, 0.0, layout.total().width, layout.total().height)
                .map_err(|error| FlexSnapshotError::Keyed(error.into()))?,
            children,
        )
    }
}

impl RawFlex {
    /// Prepares the same layout table used by ordinary painting, without
    /// tying the result to one visible rectangle. Dynamic-island painting is
    /// only enabled for eager children, so the complete order can be reused
    /// for the static prefix while the live context still culls dynamic rows.
    fn prepare_paint_partition(&self, ctx: &BuildContext) -> Option<(Rc<FlexLayout>, (f32, f32))> {
        let mut layout = self.flex_layout(ctx);
        let mut distribution = self.main_distribution(ctx, layout.total(), layout.present_len());
        let mut range = self.painted_range(ctx, &layout, distribution);

        // Only make the rows exist. The paint that follows decides which rows
        // leave: if both passes dropped rows and they disagreed by one, that row
        // would be dropped and rebuilt on every frame.
        self.children.reach(range.clone(), ctx);

        for _ in 0..RECONCILE_PASSES {
            let outcome = self.reconcile(ctx, &layout, &range, distribution);
            if matches!(outcome, Reconciled::Matched) {
                break;
            }
            let rebuilt = matches!(outcome, Reconciled::Stale);
            if rebuilt {
                layout = self.measure_layout(ctx);
            } else {
                ctx.window().request_redraw();
            }
            distribution = self.main_distribution(ctx, layout.total(), layout.present_len());
            range = self.painted_range(ctx, &layout, distribution);
            self.children.reach(range.clone(), ctx);
            if rebuilt {
                break;
            }
        }

        self.cache
            .set_computed(ctx.box_constraint, scale_bits_of(ctx), layout.total());
        self.layout.set_painted(&range);
        Some((layout, distribution))
    }
}

/// How many rows a prediction looks at for a present one to stand for the rest.
const PROBE_ATTEMPTS: usize = 8;

/// How often one frame reconciles its table with the children it is about to
/// paint.
///
/// Correcting a prediction moves the children after the correction, which can
/// bring another one into the viewport, and that one has to be checked too. Two
/// rounds settle any single correction; the third only exists so a cascade
/// terminates rather than being chased forever.
const RECONCILE_PASSES: usize = 3;

/// Outcome of comparing the children about to be painted with the cached table.
enum Reconciled {
    /// The table describes them, so the frame can paint straight away.
    Matched,
    /// A prediction absorbed their exact extents. Offsets after the first
    /// correction moved, so the painted range has to be resolved again.
    Refined,
    /// The table cannot be corrected in place and has to be rebuilt.
    Stale,
}

/// The row a viewport anchors to in a predicted table: the one it begins in.
#[derive(Clone, Copy)]
struct AnchorRow {
    /// The row; the table's length when the viewport begins past its end, so
    /// that every row is before it.
    index: usize,
    /// Where the viewport begins in the table, after `moved`.
    line: f32,
    /// How far bringing back a remembered row moved the viewport.
    moved: f32,
    /// Whether this is a remembered row, held until it is measured.
    held: bool,
}

/// Finds the row the viewport anchors to, `line` being where it begins in this
/// table. A viewport built again at a remembered position names the row it
/// began in; it is brought back to it, however far the prediction of the rows
/// before it puts it from the remembered offset.
fn anchor_row(
    layout: &FlexLayout,
    held: Option<aimer_widget::AnchorItem>,
    line: f32,
    distribution: (f32, f32),
    is_row: bool,
) -> Option<AnchorRow> {
    let len = layout.len();
    if len == 0 {
        return None;
    }
    if let Some(item) = held.filter(|item| item.index < len) {
        let target = layout.position(item.index, distribution) + item.into;
        if target.is_finite() {
            return Some(AnchorRow {
                index: item.index,
                line: target,
                moved: target - line,
                held: true,
            });
        }
    }
    // Space distributed between the rows is not in the offsets searched below;
    // such a list is laid out whole, so nothing in it is predicted.
    if distribution.1 != 0.0 || line < layout.position(0, distribution) {
        return None;
    }
    let index = if line >= following_start(layout, len - 1, distribution, is_row) {
        len
    } else {
        let at = f64::from(line - distribution.0);
        layout.visible_range(at, at).start.min(len - 1)
    };
    Some(AnchorRow {
        index,
        line,
        moved: 0.0,
        held: false,
    })
}

/// Main-axis position at which what follows child `index` begins: the next
/// child, or the end of the last.
#[inline]
fn following_start(layout: &FlexLayout, index: usize, distribution: (f32, f32), is_row: bool) -> f32 {
    if index + 1 < layout.len() {
        layout.position(index + 1, distribution)
    } else {
        let total = layout.total();
        layout.position(0, distribution) + if is_row { total.width } else { total.height }
    }
}

/// Whether `value` is a real extent rather than an "unbounded" sentinel.
#[inline]
fn is_bounded(value: f32) -> bool {
    value.is_finite() && value < f32::MAX
}

/// Cache key component derived from the context's device scale.
#[inline]
fn scale_bits_of(ctx: &BuildContext) -> u32 {
    ctx.scale.to_bits()
}

/// Distance a child is pushed along one axis to satisfy `alignment`.
///
/// `extra` is the unused space on that axis and is never negative.
#[inline]
fn align_offset(alignment: BoxAlignment, extra: f32) -> f32 {
    match alignment {
        BoxAlignment::Start => 0.0,
        BoxAlignment::Center => extra / 2.0,
        BoxAlignment::End => extra,
    }
}

/// Returns the leading space and additional space between adjacent children.
///
/// `free_space` excludes the gaps already recorded in the layout table. A
/// non-positive or unbounded amount cannot be distributed, so children remain
/// at their measured positions.
#[inline]
pub(crate) fn justify_distribution(
    justify_content: JustifyContent,
    free_space: f32,
    child_count: usize,
) -> (f32, f32) {
    if child_count == 0 || !free_space.is_finite() || free_space <= 0.0 {
        return (0.0, 0.0);
    }

    match justify_content {
        JustifyContent::Start => (0.0, 0.0),
        JustifyContent::Center => (free_space / 2.0, 0.0),
        JustifyContent::End => (free_space, 0.0),
        JustifyContent::SpaceBetween if child_count > 1 => {
            (0.0, free_space / (child_count - 1) as f32)
        }
        JustifyContent::SpaceAround => {
            let between = free_space / child_count as f32;
            (between / 2.0, between)
        }
        JustifyContent::SpaceEvenly => {
            let space = free_space / (child_count + 1) as f32;
            (space, space)
        }
        JustifyContent::SpaceBetween => (0.0, 0.0),
    }
}

impl RawFlex {
    #[inline]
    pub(crate) fn resole_gaps(&self, ctx: &BuildContext) -> (f32, f32) {
        let max_width = ctx.box_constraint.max_width;
        let max_height = ctx.box_constraint.max_height;
        let gap_x = self.gaps.left.resolve_inset(max_width, ctx.scale)
            + self.gaps.right.resolve_inset(max_width, ctx.scale);
        let gap_y = self.gaps.top.resolve_inset(max_height, ctx.scale)
            + self.gaps.bottom.resolve_inset(max_height, ctx.scale);

        (gap_x, gap_y)
    }

    /// `true` when children run along the horizontal axis.
    #[inline]
    fn is_row(&self) -> bool {
        !matches!(self.direction, FlexDirection::Column)
    }

    /// Picks the gap that separates two adjacent children.
    #[inline]
    fn gap_main(&self, gap_x: f32, gap_y: f32) -> f32 {
        if self.is_row() { gap_x } else { gap_y }
    }

    /// Returns the main-axis table for `ctx`, measuring the children only when
    /// the constraint or the scale changed since the last pass.
    ///
    /// Measuring and painting share the result, so a scroll — which changes the
    /// visible rectangle and nothing else — never re-measures the child list.
    fn flex_layout(&self, ctx: &BuildContext) -> Rc<FlexLayout> {
        if let Some(layout) = self.layout.get(ctx.box_constraint, scale_bits_of(ctx)) {
            return layout;
        }
        if let Some(layout) = self
            .layout
            .get_stale_stable(ctx.box_constraint, scale_bits_of(ctx))
            && layout.stable_children_match(self.children.as_ref())
        {
            self.layout
                .set(ctx.box_constraint, scale_bits_of(ctx), Rc::clone(&layout));
            return layout;
        }
        // Most of a list is usually untouched by the rebuild that advanced the
        // generation, so ask only the children that cannot vouch for themselves.
        if let Some(layout) = self
            .layout
            .get_stale_measured(ctx.box_constraint, scale_bits_of(ctx))
            && layout.revalidate_measured(self.children.as_ref(), ctx)
        {
            self.layout
                .set(ctx.box_constraint, scale_bits_of(ctx), Rc::clone(&layout));
            return layout;
        }
        self.measure_layout(ctx)
    }

    /// Rebuilds the cached table, measuring the children only when their extent
    /// can be neither declared nor predicted.
    ///
    /// The three sources are tried in order of what they cost: a declared extent
    /// is free, a prediction costs one child, and measuring costs all of them.
    ///
    /// Measuring is the one pass that needs every child at once, so a windowed
    /// source is asked to materialize its whole range first. That is the escape
    /// hatch for a declared extent that cannot be resolved under the current
    /// constraints — the container reports an honest size instead of a total
    /// derived from the handful of rows it happens to hold.
    fn measure_layout(&self, ctx: &BuildContext) -> Rc<FlexLayout> {
        let (gap_x, gap_y) = self.resole_gaps(ctx);
        let gap_main = self.gap_main(gap_x, gap_y);
        let known = self
            .declared_layout(ctx, gap_main)
            .or_else(|| self.estimated_layout(ctx, gap_main));
        let layout = Rc::new(match known {
            Some(table) => table,
            None => {
                self.materialize_all(ctx);
                FlexLayout::build(self.direction, self.children.as_ref(), ctx, gap_main)
            }
        });
        self.layout
            .set(ctx.box_constraint, scale_bits_of(ctx), Rc::clone(&layout));
        layout
    }

    /// Builds the main-axis table from [`RawFlex::item_extent`] alone.
    ///
    /// A declared extent turns the whole pass into arithmetic: the total is
    /// `(extent + gap) * len - gap`, so a list of a hundred thousand rows
    /// reports its scroll extent without a single child being measured, and the
    /// first frame only touches the handful of children it paints. Children are
    /// laid out across the container's full cross-axis maximum, since nothing
    /// measured them.
    ///
    /// Returns `None` — falling back to measuring — when the extent states
    /// nothing ([`Dimension::Auto`]) or cannot be resolved, which happens for a
    /// percentage extent under an unbounded main axis and when the cross axis
    /// itself is unbounded.
    fn declared_layout(&self, ctx: &BuildContext, gap_main: f32) -> Option<FlexLayout> {
        let is_row = self.is_row();
        let extent = self.item_extent?;

        let (max_main, max_cross) = if is_row {
            (ctx.box_constraint.max_width, ctx.box_constraint.max_height)
        } else {
            (ctx.box_constraint.max_height, ctx.box_constraint.max_width)
        };

        let main = match extent {
            // `Auto` declares nothing, so there is no table to build.
            Dimension::Auto => return None,
            Dimension::Px(value) => value * ctx.scale,
            // A share of an unbounded axis is not a size.
            Dimension::Percent(_) if !is_bounded(max_main) => return None,
            percent => percent.resolve(max_main, ctx.scale),
        };
        if !is_bounded(main) || main < 0.0 || !is_bounded(max_cross) {
            return None;
        }

        Some(FlexLayout::declared(
            self.children.len(),
            main,
            max_cross.max(0.0),
            is_row,
            gap_main,
        ))
    }

    /// Predicts the main-axis table from a single probed child.
    ///
    /// Without a declared extent the container would have to measure every child
    /// before it could report its own size, which is what makes a long list hang
    /// on its first frame. Measuring *one* child and assuming the rest match it
    /// costs one measure instead of `len`, and it is exact for the shape a long
    /// scrolled list almost always has: uniform rows. The guess is not taken on
    /// faith — [`RawFlex::reconcile`] re-measures the children each frame paints,
    /// and a child that disagrees has its exact extent recorded in the table, so
    /// a list of varying rows converges on its true extent as it is scrolled
    /// without ever having to be measured whole.
    ///
    /// Returns `None`, leaving the exact measuring pass in charge, when:
    ///
    /// - the children are not built on demand, so measuring them is what the
    ///   container already paid for, and a wrong guess would only add a visible
    ///   correction to an ordinary [`Row`](crate::Row) or
    ///   [`Column`](crate::Column);
    /// - the main axis is bounded and the source has not been windowed yet,
    ///   which means the container is not inside a scroll viewport and its total
    ///   is not what a scroll extent is derived from — there is nothing to win
    ///   and a correction to lose. A source that *has* been windowed under an
    ///   unbounded axis keeps predicting under a bounded one: the render-tree
    ///   synchronization measures a child again with the finite extent its
    ///   parent resolved, and giving up there would build every row of a long
    ///   list on every rebuild;
    /// - the probe is a flex child, whose size comes from distributing the
    ///   leftover space rather than from the child itself.
    ///
    /// The probe is taken from the live window rather than from index zero: at a
    /// deep scroll offset row zero does not exist, so probing it would build a
    /// row only to drop it, and a first row is often the atypical one.
    fn estimated_layout(&self, ctx: &BuildContext, gap_main: f32) -> Option<FlexLayout> {
        let len = self.children.len();
        if len == 0 || !self.children.is_windowed() {
            return None;
        }

        let is_row = self.is_row();
        let (max_main, max_cross) = if is_row {
            (ctx.box_constraint.max_width, ctx.box_constraint.max_height)
        } else {
            (ctx.box_constraint.max_height, ctx.box_constraint.max_width)
        };
        if is_bounded(max_main) && self.children.probe_index().is_none() {
            return None;
        }

        // A prediction already held for this cross-axis extent keeps the size it
        // assumed: probing anew would pick the first row of the live window, and
        // that depends on the extent the last guess reported, so rows of unequal
        // height would flip the total between two guesses frame after frame.
        let probed = match self
            .layout
            .prediction_for_cross(max_cross, scale_bits_of(ctx), is_row)
            .and_then(|held| held.assumed_size())
        {
            Some(assumed) => assumed,
            None => {
            // Prefer the representative row retained by a previous window. If a
            // list is starting cold at a deep offset, row zero is not a useful
            // representative either: it may carry one-off leading spacing. The
            // first viewport row is therefore the fallback in that case.
            let cold_probe = || {
                let main_start = ctx
                    .visible_rect()
                    .map(|(x, y, _, _)| if is_row { x } else { y });
                (main_start.is_some_and(|start| start > 0.0) && len > 1).then_some(1)
            };
            let first = self
                .children
                .probe_index()
                .or_else(cold_probe)
                .unwrap_or(0)
                .min(len - 1);
            self.probe_present_child(ctx, first, is_row, max_cross)?
            }
        };

        let layout = FlexLayout::estimated(len, probed, is_row, gap_main);
        // Asked under another constraint than the one the held table was made
        // for, which a layout pass and the render-tree synchronization do to one
        // container in the same frame, the held table cannot answer. What it
        // learned still stands, so the replacement starts from it.
        if let Some((previous, made_under)) = self.layout.learned() {
            let previous_cross = if is_row {
                made_under.max_height
            } else {
                made_under.max_width
            };
            layout.inherit_learned(&previous, previous_cross == max_cross);
        }
        Some(layout)
    }

    /// Measures one child to stand for all of them, starting at `first` and
    /// passing over absent ones, whose size says nothing about the others.
    ///
    /// Returns `None`, after materializing every child so they can be measured,
    /// when the child reached is a flex child or none of [`PROBE_ATTEMPTS`] is
    /// present.
    fn probe_present_child(
        &self,
        ctx: &BuildContext,
        first: usize,
        is_row: bool,
        max_cross: f32,
    ) -> Option<ResolvedSize> {
        // Measured exactly as `FlexLayout::build` would, so a later
        // revalidation compares like with like.
        let mut child_ctx = ctx.clone();
        if is_row {
            child_ctx.box_constraint.max_width = f32::MAX;
            child_ctx.box_constraint.max_height = max_cross;
        } else {
            child_ctx.box_constraint.max_height = f32::MAX;
            child_ctx.box_constraint.max_width = max_cross;
        }

        let end = first.saturating_add(PROBE_ATTEMPTS).min(self.children.len());
        for index in first..end {
            if self.children.get(index).is_none() {
                self.children.window(index..index + 1, ctx);
            }
            let probe = self.children.get(index)?;
            // Distribution decides the size of a flex child, so there is nothing
            // to extrapolate from — and every share depends on the other children
            // anyway.
            if probe.flex().is_some() {
                break;
            }
            let size = probe.computed_size(&child_ctx);
            if !takes_no_slot(probe, size) {
                return Some(size);
            }
        }
        self.children.materialize_all(ctx);
        None
    }

    /// Compares the children about to be painted with the cached table, and
    /// corrects the table where it can.
    ///
    /// Nothing invalidates a flex container when a descendant resizes itself —
    /// an implicitly animated child rebuilds inside its own `draw` — so the
    /// children that are about to be painted are re-measured and compared. That
    /// keeps the check proportional to what is on screen: a child that changed
    /// size while off-screen cannot be seen to be mispositioned, and it is
    /// picked up as soon as it scrolls into range.
    ///
    /// A *predicted* table absorbs a disagreement instead of being thrown away:
    /// [`FlexLayout::refine`] records the child's exact extent, the children
    /// before it keep the offsets they were painted at, and the container stays
    /// windowed. A long list of genuinely varying rows therefore converges on its
    /// true extent as it is scrolled, rather than paying for measuring all of it
    /// the moment one row disagrees.
    ///
    /// A table containing flex children is never trusted across frames, because
    /// each share depends on what every other child consumed.
    ///
    /// Correcting a row that lies wholly above the viewport around the list
    /// moves the rows on screen; how far is reported to that viewport, which
    /// moves its offset to match (see `aimer_widget::with_scroll_anchor`).
    fn reconcile(
        &self,
        ctx: &BuildContext,
        layout: &FlexLayout,
        range: &Range<usize>,
        distribution: (f32, f32),
    ) -> Reconciled {
        // A declared extent is authoritative, so nothing is re-measured.
        if layout.is_declared() {
            return Reconciled::Matched;
        }

        if layout.has_flex() {
            return Reconciled::Stale;
        }

        let is_row = self.is_row();
        let mut child_ctx = ctx.clone();
        if is_row {
            child_ctx.box_constraint.max_width = f32::MAX;
            child_ctx.box_constraint.max_height = ctx.box_constraint.max_height;
        } else {
            child_ctx.box_constraint.max_height = f32::MAX;
            child_ctx.box_constraint.max_width = ctx.box_constraint.max_width;
        }

        let predicted = layout.is_estimated();
        let axis = if is_row {
            aimer_widget::AnchorAxis::Horizontal
        } else {
            aimer_widget::AnchorAxis::Vertical
        };
        // Only a predicted table can move the rows on screen by correcting a row
        // above them, or put a remembered offset in another row. A measured one,
        // such as a column holding a header and a list, leaves both to the list
        // inside it.
        let anchor = if predicted {
            ctx.visible_rect()
                .and_then(|(x, y, _, _)| aimer_widget::scroll_anchor_line(axis, if is_row { x } else { y }))
                .and_then(|line| {
                    if let Some(item) = aimer_widget::take_scroll_anchor_restore(axis) {
                        self.layout.hold_anchor(item);
                    }
                    anchor_row(layout, self.layout.held_anchor(), line, distribution, is_row)
                })
        } else {
            None
        };
        let held = anchor.filter(|anchor| anchor.held);
        let mut held_measured = false;
        // How far the viewport moves: to the row it remembered, and then with
        // the rows before the anchored one as they are corrected.
        let mut shifted = anchor.map_or(0.0, |anchor| anchor.moved);
        let mut refined = false;
        for index in range.clone() {
            let Some(child) = self.children.get(index) else {
                continue;
            };
            held_measured |= held.is_some_and(|held| held.index == index);
            // A flex child's size comes from distributing the leftover space, so
            // no per-child correction can describe it and the whole list has to
            // be measured together.
            if child.flex().is_some() {
                self.materialize_all(ctx);
                return Reconciled::Stale;
            }
            let size = child.computed_size(&child_ctx);
            let absent = takes_no_slot(child, size);
            if size == layout.size(index) && absent == layout.is_absent(index) {
                continue;
            }
            if !predicted {
                return Reconciled::Stale;
            }
            // The anchored row keeps the viewport where it is inside it; only
            // the rows before it move it.
            let above = anchor
                .filter(|anchor| index < anchor.index)
                .map(|_| following_start(layout, index, distribution, is_row));
            layout.refine(index, size, absent);
            if let Some(after) = above {
                shifted += following_start(layout, index, distribution, is_row) - after;
            }
            refined = true;
        }
        if held_measured {
            self.layout.release_anchor();
        }
        if let Some(anchor) = anchor
            && anchor.index < layout.len()
        {
            aimer_widget::report_scroll_anchor_item(aimer_widget::AnchorItem {
                index: anchor.index,
                into: anchor.line - anchor.moved + shifted - layout.position(anchor.index, distribution),
            });
        }
        aimer_widget::shift_scroll_anchor(shifted);

        if refined {
            Reconciled::Refined
        } else {
            Reconciled::Matched
        }
    }

    /// Forces the source to hold every child, permanently.
    ///
    /// Only the measuring and wrapping passes need this: both derive a result
    /// from the whole list, so a partial window would produce a wrong size. The
    /// source stops windowing rather than merely widening its range, so the next
    /// frame cannot drop what the measured table describes — and a container
    /// that had to measure once never goes back to predicting.
    pub(crate) fn materialize_all(&self, ctx: &BuildContext) {
        self.children.materialize_all(ctx);
    }

    /// Main-axis leading and inter-child space added by the container's
    /// justification.
    #[inline]
    fn main_distribution(
        &self,
        ctx: &BuildContext,
        total: ResolvedSize,
        child_count: usize,
    ) -> (f32, f32) {
        let (max_main, total_main, legacy_alignment) = if self.is_row() {
            (
                ctx.box_constraint.max_width,
                total.width,
                self.horizontal_alignment,
            )
        } else {
            (
                ctx.box_constraint.max_height,
                total.height,
                self.vertical_alignment,
            )
        };
        let justify_content = self.justify_content.unwrap_or(match legacy_alignment {
            BoxAlignment::Start => JustifyContent::Start,
            BoxAlignment::Center => JustifyContent::Center,
            BoxAlignment::End => JustifyContent::End,
        });
        justify_distribution(
            justify_content,
            (max_main - total_main).max(0.0),
            child_count,
        )
    }

    fn retained_child_layout<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        child_ordinal: usize,
    ) -> Option<(Vec2d, BuildContext<'a>)> {
        if self.overflow_behavior == OverflowBehavior::Wrap {
            return self.retained_wrapped_child_layout(ctx, child, child_ordinal);
        }
        let index = self
            .children
            .live_start()
            .unwrap_or(0)
            .checked_add(child_ordinal)?;
        if self.children.get(index)?.id() != child.id() {
            return None;
        }

        let layout = self.flex_layout(ctx);
        if index >= layout.len() {
            return None;
        }
        let child_size = layout.size(index);
        let distribution = self.main_distribution(ctx, layout.total(), layout.present_len());
        let main = layout.position(index, distribution);
        let (offset_x, offset_y) = if self.is_row() {
            (
                main,
                align_offset(
                    self.vertical_alignment,
                    (ctx.box_constraint.max_height - child_size.height).max(0.0),
                ),
            )
        } else {
            (
                align_offset(
                    self.horizontal_alignment,
                    (ctx.box_constraint.max_width - child_size.width).max(0.0),
                ),
                main,
            )
        };
        let scale = ctx.scale.max(1.0);
        let offset = Vec2d {
            x: (offset_x * scale).round() / scale,
            y: (offset_y * scale).round() / scale,
        };
        let mut child_ctx = self.slots.context(ctx, child, child_size, self.is_row());
        child_ctx.set_visible_rect(
            ctx.visible_rect()
                .map(|(vx, vy, vw, vh)| (vx - offset.x, vy - offset.y, vw, vh)),
        );
        if child.is_sticky() {
            child_ctx.set_container_rect(self.container_rect_from(
                layout.total(),
                (offset.x, offset.y),
            ));
        }
        Some((offset, child_ctx))
    }

    /// Resolves the children that `ctx.visible_rect()` exposes.
    ///
    /// `base_main` is the main-axis shift the container's own alignment applies.
    /// Without a visible rectangle every child is in range, which keeps an
    /// unclipped flex behaving exactly as before.
    fn painted_range(
        &self,
        ctx: &BuildContext,
        layout: &FlexLayout,
        distribution: (f32, f32),
    ) -> Range<usize> {
        let range = self.visible_range(ctx, layout, distribution);
        // A sticky child is painted away from its slot, so the range that
        // reaches it is the one that covers it as well as the screen. Without a
        // scroll viewport nothing sticks and the range is the screen's.
        let Some(hull) = self.children.sticky_hull() else {
            return range;
        };
        if ctx.scroll_viewport().is_none() {
            return range;
        }
        let hull = hull.start..hull.end.min(layout.len());
        if hull.is_empty() {
            return range;
        }
        if range.is_empty() {
            return hull;
        }
        range.start.min(hull.start)..range.end.max(hull.end)
    }

    /// This flex's own box as seen from a child placed at `offset`, in the
    /// child's space: the box a sticky child stays inside.
    ///
    /// The size is the content's, since the constraint along the main axis may
    /// be unbounded under a scroll view.
    #[inline]
    fn container_rect_from(
        &self,
        total: ResolvedSize,
        offset: (f32, f32),
    ) -> (f32, f32, f32, f32) {
        (-offset.0, -offset.1, total.width, total.height)
    }

    /// The children whose slots are on screen.
    fn visible_range(
        &self,
        ctx: &BuildContext,
        layout: &FlexLayout,
        distribution: (f32, f32),
    ) -> Range<usize> {
        let (start, extent) = match ctx.visible_rect() {
            Some((vx, vy, vw, vh)) => {
                if self.is_row() {
                    (vx, vw)
                } else {
                    (vy, vh)
                }
            }
            None if self.overflow_behavior == OverflowBehavior::Hidden => {
                // Hidden overflow establishes a finite painting box even at
                // the root, where no ancestor has supplied visible_rect. Keep
                // the child window aligned with that box so painting and hit
                // testing do not walk eager children that the clip discards.
                let extent = if self.is_row() {
                    ctx.box_constraint.max_width
                } else {
                    ctx.box_constraint.max_height
                };
                (0.0, extent)
            }
            None => return 0..layout.len(),
        };
        let (leading, between) = distribution;
        if between == 0.0 {
            let start = (start - leading) as f64;
            return layout.visible_range(start, start + extent as f64);
        }
        layout.visible_range_with_extra_space(
            start as f64,
            (start + extent) as f64,
            leading as f64,
            between as f64,
        )
    }
}

/// The render bounds and clip of `child`, laid out at `offset` in
/// `child_ctx`, local to the flex.
fn retained_child_geometry(
    ctx: &BuildContext,
    child: &dyn Element,
    offset: Vec2d,
    child_ctx: &BuildContext,
) -> (aimer_cupid::draw_cmd::Rect, Option<aimer_cupid::draw_cmd::Rect>) {
    let size = child
        .paint_bounds(child_ctx)
        .unwrap_or_else(|| child.content_size(child_ctx));
    let position = child.pos().unwrap_or_default();
    let scale = ctx.scale;
    // A sticky child's node sits where the child shows, not in its slot.
    let offset = if child.is_sticky() {
        let (x, y) = child.sticky_offset(child_ctx);
        Vec2d {
            x: offset.x + x,
            y: offset.y + y,
        }
    } else {
        offset
    };
    (
        aimer_cupid::draw_cmd::Rect::new(
            (offset.x + position.x) / scale,
            (offset.y + position.y) / scale,
            size.width / scale,
            size.height / scale,
        ),
        child.retained_clip(child_ctx),
    )
}

impl Drawable for RawFlex {
    // What a flex walks is a function of the context, the retained window the
    // context key carries, and its own children and layout tables. A table that
    // is a prediction is the exception: painting refines it one child at a time,
    // so a second walk can report a different extent than the first. Only a
    // container whose tables are exact is repeatable. Anything it asks for that
    // is not at rest (a redraw while its table catches up) is counted against it
    // by the caller.
    fn reusable_walk(&self) -> bool {
        !self.layout.holds_estimate()
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.scale.is_finite()
            && ctx.scale > 0.0
            && ctx.box_constraint.max_width.is_finite()
            && ctx.box_constraint.max_height.is_finite()
            && ctx.box_constraint.max_width >= 0.0
            && ctx.box_constraint.max_height >= 0.0
    }

    fn paint(&self, _ctx: &BuildContext) {}

    fn retained_clip(&self, ctx: &BuildContext) -> Option<aimer_cupid::draw_cmd::Rect> {
        if !self.can_paint(ctx) || self.overflow_behavior != OverflowBehavior::Hidden {
            return None;
        }

        Some(aimer_cupid::draw_cmd::Rect::new(
            0.0,
            0.0,
            ctx.box_constraint.max_width / ctx.scale,
            ctx.box_constraint.max_height / ctx.scale,
        ))
    }

    fn child_context_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        child_index: usize,
    ) -> Option<BuildContext<'a>> {
        self.retained_child_layout(ctx, child, child_index)
            .map(|(_, child_ctx)| child_ctx)
    }

    fn child_geometry_at(
        &self,
        ctx: &BuildContext,
        child: &dyn Element,
        child_index: usize,
    ) -> Option<(
        aimer_cupid::draw_cmd::Rect,
        Option<aimer_cupid::draw_cmd::Rect>,
    )> {
        let (offset, child_ctx) = self.retained_child_layout(ctx, child, child_index)?;
        Some(retained_child_geometry(ctx, child, offset, &child_ctx))
    }

    /// The children of the painted window: [`Drawable::update`] draws no other.
    #[doc(hidden)]
    fn retained_children_painted(&self, ctx: &BuildContext) -> Option<Range<usize>> {
        if self.overflow_behavior == OverflowBehavior::Wrap {
            return None;
        }
        let layout = self.flex_layout(ctx);
        let distribution = self.main_distribution(ctx, layout.total(), layout.present_len());
        let painted = self.painted_range(ctx, &layout, distribution);
        // Visit indices count from the first live child.
        let start = self.children.live_start().unwrap_or(0);
        Some(painted.start.saturating_sub(start)..painted.end.saturating_sub(start))
    }

    /// The context and the geometry come from the same slot layout; the
    /// retained tree asks for both of every child, so they are answered at once.
    #[doc(hidden)]
    fn child_placement_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        child_index: usize,
    ) -> Option<aimer_widget::ChildPlacement<'a>> {
        let (offset, child_ctx) = self.retained_child_layout(ctx, child, child_index)?;
        let geometry = retained_child_geometry(ctx, child, offset, &child_ctx);
        Some(aimer_widget::ChildPlacement {
            context: child_ctx,
            geometry: Some(geometry),
            clip_radius: self.child_clip_radius(ctx, child),
        })
    }

    #[doc(hidden)]
    fn prepare_layout(&self, ctx: &BuildContext) -> bool {
        if self.overflow_behavior != OverflowBehavior::Wrap {
            self.prepare_paint_partition(ctx).is_some()
        } else {
            false
        }
    }

    fn update(&self, ctx: &BuildContext) {
        self.layout.invalidate_hit_test_index();
        let (gap_x, gap_y) = self.resole_gaps(ctx);
        let max_w = ctx.box_constraint.max_width;
        let max_h = ctx.box_constraint.max_height;

        ctx.canvas.save();

        if self.overflow_behavior == OverflowBehavior::Wrap {
            self.draw_wrapped(ctx, gap_x, gap_y);
            ctx.canvas.restore();
            return;
        }

        let is_row = self.is_row();
        let mut layout = self.flex_layout(ctx);
        // The container's justification distributes free space along the main
        // axis; the cross axis is aligned per child.
        let mut distribution = self.main_distribution(ctx, layout.total(), layout.present_len());
        let mut range = self.painted_range(ctx, &layout, distribution);
        let reported = layout.total();

        // Bring the slice about to be painted into existence before anything
        // borrows a child. A windowed source drops what left the range here, so
        // this must stay the last point at which children can be dropped.
        self.children.window(range.clone(), ctx);

        for _ in 0..RECONCILE_PASSES {
            let outcome = self.reconcile(ctx, &layout, &range, distribution);
            if matches!(outcome, Reconciled::Matched) {
                break;
            }
            let rebuilt = matches!(outcome, Reconciled::Stale);
            if rebuilt {
                layout = self.measure_layout(ctx);
            } else {
                // The container's own size changed underneath a parent that has
                // already asked for it this frame — a scroll view reads
                // `content_size` before it draws its child. Asking for another
                // frame is what lets the scroll range catch up. It cannot loop:
                // a recorded child agrees with the table from now on.
                ctx.window().request_redraw();
            }
            distribution = self.main_distribution(ctx, layout.total(), layout.present_len());
            range = self.painted_range(ctx, &layout, distribution);
            self.children.window(range.clone(), ctx);
            if rebuilt {
                // A rebuilt table measured every child, so there is nothing left
                // to disagree with.
                break;
            }
        }

        // Painting corrected the size this container reported. The containers
        // above it measured it before it was painted and keep what they were
        // told for as long as the layout generation stands, so a scroll view
        // that asks again through them would read the prediction back and never
        // learn that its content got shorter. Retire their measurements; this
        // container's own table is stored again under the new generation: it is
        // the one that was just corrected against what is painted, and a table
        // made anew would guess again from another probe and forget the rows
        // that agreed with this one.
        let retired = self.layout.retire_outdated_predictions(
            ctx.box_constraint,
            scale_bits_of(ctx),
            is_row,
            layout.total(),
        );
        if retired || layout.total() != reported {
            // Only the extent moved: no text anywhere wraps differently.
            aimer_widget::notify_extent_changed();
            self.layout
                .set(ctx.box_constraint, scale_bits_of(ctx), Rc::clone(&layout));
        }

        // Painting resolved the whole table, so let a later `computed_size`
        // read the result straight back.
        self.cache
            .set_computed(ctx.box_constraint, scale_bits_of(ctx), layout.total());
        self.layout.set_painted(&range);

        // Children paint in layer order. The order is structural for this
        // element generation and the current painted range, so cached frames
        // reuse it without rebuilding or sorting a vector.
        let order = self.layout.cached_layer_order(range.clone(), |index| {
            self.children.get(index).map(|child| child.layer())
        });

        // Round child positions to device pixels so that adjacent backgrounds
        // always tile without sub-pixel seams.  Without this, a fractional
        // scroll offset combined with a float main-axis offset can place two
        // sibling rectangles on fractional device-pixel boundaries, and the
        // GPU anti-aliasing blends the gap with the parent background (white).
        let scale = ctx.scale.max(1.0);

        // A frame requested by scrolling alone cannot have changed any child
        // that was already recorded, so the ones the cache window prepared
        // beyond the screen are left until they reach it. Everything else, and
        // every other kind of frame, visits exactly as before.
        let on_screen = if aimer_widget::may_skip_settled_offscreen() {
            aimer_widget::retained_visible_window_of_current(ctx.scale)
        } else {
            None
        };
        order.visit(range.clone(), |index| {
            let Some(child) = self.children.get(index) else {
                return;
            };
            let child_size = layout.size(index);
            let c_w = child_size.width;
            let c_h = child_size.height;
            let main = layout.position(index, distribution);

            let (offset_x, offset_y) = if is_row {
                (
                    main,
                    align_offset(self.vertical_alignment, (max_h - c_h).max(0.0)),
                )
            } else {
                (
                    align_offset(self.horizontal_alignment, (max_w - c_w).max(0.0)),
                    main,
                )
            };

            // The index range only bounds the main axis, so a child can still
            // sit outside the viewport across it.
            // A sticky child is painted away from its slot: where the slot is
            // says nothing about whether it shows.
            let sticky = child.is_sticky();
            if !sticky && !ctx.is_rect_visible(offset_x, offset_y, c_w, c_h) {
                return;
            }
            if let Some(window) = &on_screen
                && !sticky
                && !window.intersects(offset_x, offset_y, c_w, c_h)
                && aimer_widget::retained_element_settled(child.id())
            {
                return;
            }

            let mut draw_ctx = self.slots.context(ctx, child, child_size, is_row);
            draw_ctx.set_visible_rect(
                ctx.visible_rect()
                    .map(|(vx, vy, vw, vh)| (vx - offset_x, vy - offset_y, vw, vh)),
            );
            if sticky {
                // The box a sticky child stays inside, in the child's own space.
                draw_ctx.set_container_rect(self.container_rect_from(
                    layout.total(),
                    (offset_x, offset_y),
                ));
            }

            let rx = (offset_x * scale).round() / scale;
            let ry = (offset_y * scale).round() / scale;

            if sticky && aimer_widget::has_active_v2_render_tree() {
                // A scroll-only frame does not synchronize geometry, and the
                // shift follows the scroll offset: move the node to where the
                // child shows now.
                let (bounds, clip) =
                    retained_child_geometry(ctx, child, Vec2d { x: rx, y: ry }, &draw_ctx);
                aimer_widget::update_v2_render_node_geometry(child.id(), bounds, clip);
            }

            draw_ctx.canvas.save();
            draw_ctx.canvas.translate(Vec2d { x: rx, y: ry });
            Self::render_child(child, &draw_ctx);
            draw_ctx.canvas.restore();
        });

        self.rebuild_hit_test_index(range);

        ctx.canvas.restore();
    }
}

impl VisitorElement for RawFlex {
    /// Visits the children that exist.
    ///
    /// An eager container holds all of them. A windowed one holds the rows the
    /// last frame needed, which is the [sparse-children
    /// contract](crate::flex::children_source): a row outside the window has no
    /// element yet, so there is nothing to visit.
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        self.children.visit(visitor);
    }


    /// Paint order for the retained tree, each child with its source index.
    ///
    /// A sticky child is painted above its siblings, wherever its slot is, so it
    /// comes last; the index it is reported with does not change.
    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        let hull = self.children.sticky_hull();
        let mut index = 0;
        self.children.visit(&mut |child| {
            if hull.is_none() || !child.is_sticky() {
                visitor(index, child);
            }
            index += 1;
        });
        if let Some(hull) = hull {
            for index in hull {
                if let Some(child) = self.children.get(index)
                    && child.is_sticky()
                {
                    visitor(index, child);
                }
            }
        }
    }

    /// The event and visual child views are the same retained source.
    #[inline]
    fn structural_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        self.children.visit(visitor);
    }

    /// Offers every child that exists, painted or not.
    ///
    /// Focus and broadcast delivery use this, so an off-screen input field of an
    /// eager container still receives keys. A windowed container can only offer
    /// its live window — see the [sparse-children
    /// contract](crate::flex::children_source).
    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        let Some(hull) = self.children.sticky_hull() else {
            return self.children.visit(visitor);
        };
        // A sticky child is painted above its siblings, so it is offered last,
        // as a layered container does.
        self.children.visit(&mut |child| {
            if !child.is_sticky() {
                visitor(child);
            }
        });
        self.visit_sticky(hull, false, visitor);
    }

    /// Offers only the children the last frame actually painted.
    ///
    /// A pointer can only land on something that was drawn, so a clipped list
    /// hit-tests its viewport slice instead of its whole child vector — the
    /// difference between a few dozen and a few hundred thousand visits per
    /// pointer move. Keyboard focus and broadcasts keep using
    /// [`VisitorElement::event_children`], so an off-screen field still receives
    /// them.
    fn hit_test_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        let Some(range) = self.layout.painted() else {
            return self.event_children(visitor);
        };
        let range = range.start..range.end.min(self.children.len());
        let hull = self.children.sticky_hull();
        for index in range {
            if let Some(child) = self.children.get(index)
                && (hull.is_none() || !child.is_sticky())
            {
                visitor(child);
            }
        }
        if let Some(hull) = hull {
            self.visit_sticky(hull, false, visitor);
        }
    }

    /// Visits the painted range in the order pointer routing consumes it, so a
    /// large sibling group does not materialize a temporary reverse-order
    /// buffer for every event.
    #[inline]
    fn hit_test_children_reversed<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        let Some(range) = self.layout.painted() else {
            return self.children.visit_reversed(visitor);
        };
        let hull = self.children.sticky_hull();
        if let Some(hull) = hull.clone() {
            self.visit_sticky(hull, true, visitor);
        }
        for index in (range.start..range.end.min(self.children.len())).rev() {
            if let Some(child) = self.children.get(index)
                && (hull.is_none() || !child.is_sticky())
            {
                visitor(child);
            }
        }
    }

    /// Visits painted children whose retained bounds contain `pos` in forward
    /// paint order. Unknown bounds remain candidates so a child that has not
    /// published geometry cannot be accidentally made non-interactive.
    #[inline]
    fn hit_test_children_at<'a>(&'a self, pos: Vec2d, visitor: &mut dyn FnMut(&'a dyn Element)) {
        self.visit_painted_children_at(pos, false, visitor);
    }

    /// Visits painted children whose retained bounds contain `pos` in routed
    /// topmost-first order.
    #[inline]
    fn hit_test_children_at_reversed<'a>(
        &'a self,
        pos: Vec2d,
        visitor: &mut dyn FnMut(&'a dyn Element),
    ) {
        self.visit_painted_children_at(pos, true, visitor);
    }
}

impl Element for RawFlex {
    fn name(&self) -> &'static str {
        self.debug_name
    }

    #[cfg(debug_assertions)]
    fn inspect(&self, properties: &mut aimer_widget::InspectProperties) {
        properties
            .add("horizontal_alignment", format_args!("{:?}", self.horizontal_alignment))
            .add("vertical_alignment", format_args!("{:?}", self.vertical_alignment));
        if let Some(justify) = self.justify_content {
            properties.add("justify_content", format_args!("{justify:?}"));
        }
        let gaps = self.gaps;
        if gaps != LayoutSpacing::default() {
            properties.sides("gaps", [gaps.top, gaps.right, gaps.bottom, gaps.left]);
        }
    }
}

impl EventElement for RawFlex {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedHitTestBoundary
    }
}

impl RawFlex {
    /// Rebuilds the sparse main-axis index from the bounds children retained
    /// while painting. Bounds are read once per painted child here, instead of
    /// once per pointer event in the routed walk.
    #[inline]
    fn rebuild_hit_test_index(&self, range: Range<usize>) {
        let children = self.children.as_ref();
        self.layout
            .rebuild_hit_test_index(range, self.is_row(), |index| {
                children.get(index).and_then(|child| child.pos_start_end())
            });
    }

    /// The painted children that contain `pos`, topmost first when `reversed`.
    ///
    /// A sticky child is painted above its siblings, so it is offered first when
    /// the order is topmost-first and last otherwise, wherever its slot is.
    #[inline]
    fn visit_painted_children_at<'a>(
        &'a self,
        pos: Vec2d,
        reversed: bool,
        visitor: &mut dyn FnMut(&'a dyn Element),
    ) {
        let hull = if self.layout.painted().is_some() {
            self.children.sticky_hull()
        } else {
            None
        };
        let Some(hull) = hull else {
            return self.visit_painted_plain(pos, reversed, visitor);
        };
        if reversed {
            self.visit_sticky(hull.clone(), true, &mut |child| {
                if hit_test_contains(child, pos) {
                    visitor(child);
                }
            });
        }
        self.visit_painted_plain(pos, reversed, &mut |child| {
            if !child.is_sticky() {
                visitor(child);
            }
        });
        if !reversed {
            self.visit_sticky(hull, false, &mut |child| {
                if hit_test_contains(child, pos) {
                    visitor(child);
                }
            });
        }
    }

    /// Offers the sticky children within `hull`, in index order or reversed.
    #[inline]
    fn visit_sticky<'a>(
        &'a self,
        hull: Range<usize>,
        reversed: bool,
        visitor: &mut dyn FnMut(&'a dyn Element),
    ) {
        let mut offer = |index: usize| {
            if let Some(child) = self.children.get(index)
                && child.is_sticky()
            {
                visitor(child);
            }
        };
        if reversed {
            hull.rev().for_each(&mut offer);
        } else {
            hull.for_each(&mut offer);
        }
    }

    #[inline]
    fn visit_painted_plain<'a>(
        &'a self,
        pos: Vec2d,
        reversed: bool,
        visitor: &mut dyn FnMut(&'a dyn Element),
    ) {
        let Some(range) = self.layout.painted() else {
            if reversed {
                return self.children.visit_reversed(visitor);
            }
            return self.event_children(visitor);
        };

        let range = range.start..range.end.min(self.children.len());
        if let Some(candidates) = self.layout.hit_test_candidates(&range, pos) {
            if reversed {
                for &index in candidates.iter().rev() {
                    if let Some(child) = self.children.get(index)
                        && hit_test_contains(child, pos)
                    {
                        visitor(child);
                    }
                }
            } else {
                for &index in candidates {
                    if let Some(child) = self.children.get(index)
                        && hit_test_contains(child, pos)
                    {
                        visitor(child);
                    }
                }
            }
            return;
        }

        if reversed {
            for index in range.rev() {
                if let Some(child) = self.children.get(index)
                    && hit_test_contains(child, pos)
                {
                    visitor(child);
                }
            }
        } else {
            for index in range {
                if let Some(child) = self.children.get(index)
                    && hit_test_contains(child, pos)
                {
                    visitor(child);
                }
            }
        }
    }
}

#[inline]
fn hit_test_contains(element: &dyn Element, pos: Vec2d) -> bool {
    element.pos_start_end().is_none_or(|(start, end)| {
        pos.x >= start.x && pos.x <= end.x && pos.y >= start.y && pos.y <= end.y
    })
}

impl Rebuildable for RawFlex {
    /// Only hands a mark on to its child, so placing it again leaves the
    /// dirty-path index as it was; see [`Rebuildable::forwards_marks_only`].
    #[inline]
    fn forwards_marks_only(&self) -> bool {
        true
    }

    fn option_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    /// Reaches only the children a dirty path runs through, by position.
    ///
    /// A list of hundreds of rows with one animating row would otherwise enter
    /// every row on every frame just to prune it.
    fn rebuild_indexed_children(&self, ctx: &BuildContext) -> bool {
        aimer_widget::rebuild_dirty_children(
            self.children.len(),
            |index| self.children.get(index),
            ctx,
        )
    }

    /// Takes over the rows and the measured table of the container being
    /// replaced.
    ///
    /// Both escape ordinary reconciliation. A windowed container starts life
    /// empty, so the positional walk finds no rows to pair — see the
    /// [sparse-children contract](crate::flex::children_source). The table is not
    /// a child at all, and it holds every extent the list learned by painting, so
    /// dropping it would snap a predicted scroll extent back to its prediction.
    ///
    /// The rows are claimed by identity, so they transfer even when the data
    /// changed. The table describes positions, so it only transfers when nothing
    /// that decides them did: the same number of children, laid out under the
    /// same rules.
    ///
    /// The rows the replacement builds are new elements either way, so only the
    /// part of the table that never described a particular child survives the
    /// handover — see [`FlexLayoutCache::adopt`].
    fn adopt_runtime_state_from(&self, old: &dyn Element) {
        let Some(old) = old
            .option_any()
            .and_then(|any| any.downcast_ref::<RawFlex>())
        else {
            return;
        };

        // A list declared to build its rows from its data alone, over the very same
        // data, keeps its rows as they are: nothing is rebuilt, so nothing has to
        // be carried. The replacement must not have rows of its own yet, which a
        // measurement before this hand-off can have given it; it then claims the
        // old rows by identity like any other rebuilt list.
        let rows = match (old.children.items_identity(), self.children.items_identity()) {
            (Some(held), Some(wanted))
                if held == wanted && self.children.live_start().is_none() =>
            {
                old.children.take_window()
            }
            _ => None,
        };
        match rows {
            Some(rows) => self.children.adopt_window(rows),
            None => self.children.adopt_retained(old.children.take_retained()),
        }

        let same_rules = old.direction == self.direction
            && old.gaps == self.gaps
            && old.overflow_behavior == self.overflow_behavior
            && old.item_extent == self.item_extent;
        if same_rules && old.children.len() < self.children.len() {
            // The list grew. Its table no longer describes it, but what the old
            // one learned seeds the new prediction.
            self.layout.invalidate();
            self.layout.adopt_history(&old.layout);
        } else if same_rules && old.children.len() == self.children.len() {
            // The replacement may already have been measured before this
            // handoff. Drop that provisional table so the learned table from
            // the old container can be adopted instead of being ignored by
            // `FlexLayoutCache::adopt`'s empty-slot guard.
            self.layout.invalidate();
            self.layout.adopt(&old.layout);
        }

        // A replacement can be measured once before reconciliation reaches
        // this element. That measurement describes the replacement's initial
        // window, not the retained rows/table adopted above, so keeping it
        // would make the next scrollable preflight report the stale extent.
        // Retain the flex table itself, but force computed_size to consult it.
        self.cache.invalidate();
    }
}

impl LayoutElement for RawFlex {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let scale_bits = ctx.scale.to_bits();
        if let Some(cached) = self.cache.get_computed(ctx.box_constraint, scale_bits) {
            return cached;
        }

        if self.overflow_behavior == OverflowBehavior::Wrap {
            return self.wrapped_layout_cached(ctx).1.size;
        }

        let layout = self.flex_layout(ctx);
        let result = layout.total();
        self.cache
            .set_computed(ctx.box_constraint, scale_bits, result);
        result
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.computed_size(ctx)
    }

    /// Only a size this flex was given: its extent follows from all of its
    /// children laid out along an axis, which the default — the largest child —
    /// would understate, and a window of lazy children has no elements to ask.
    fn get_size_from_child(&self) -> Option<aimer_attribute::size::Size> {
        self.size()
    }

    /// Retires what this container measured of its children, which are erased
    /// and retire their own.
    fn invalidate_own_layout(&self) {
        self.cache.invalidate();
        self.layout.retire_measured();
    }

    /// Drops this container's tables and those of every child that exists.
    ///
    /// The live window itself is kept: a resize invalidates layout on every
    /// frame it produces, and rebuilding the visible rows each time would reset
    /// their state while the user is still dragging the window edge.
    fn invalidate_layout(&self) {
        self.cache.invalidate();
        self.layout.invalidate();
        self.children.visit(&mut |child| child.invalidate_layout());
    }
}
