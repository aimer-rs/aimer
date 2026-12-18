//! Data-driven children for the flex containers.
//!
//! [`Column::children`](crate::Column::children) takes a collection of widgets,
//! which forces the caller to materialize one widget per item — usually through
//! a `Vec<AnyWidget>` and a `.boxed()` per element:
//!
//! ```ignore
//! let items: Vec<AnyWidget> = (0..120_000)
//!     .map(|i| Container::new().child(Text::new(format!("Item {i}"))).boxed())
//!     .collect();
//! Column::new().children(items)
//! ```
//!
//! [`Column::list`](crate::Column::list) keeps the *data* instead and maps it to
//! children only while the element tree is built:
//!
//! ```ignore
//! Column::new()
//!     .horizontal_alignment(BoxAlignment::Start)
//!     .list(0..120_000)
//!     .builder(|i| Container::new().child(Text::new(format!("Item {i}"))))
//! ```
//!
//! Two costs disappear. The mapper's return type is one concrete widget, so no
//! item is type-erased, and the retained widget tree holds `Vec<T>` — four bytes
//! per item for a range of `u32` — instead of a vector of boxed containers, each
//! carrying decoration, borders, and an owned string.
//!
//! The data source is a shared slice, [`ListItems`], rather than an
//! [`Iterator`](core::iter::Iterator) on purpose: [`Widget::to_element`] takes
//! `&self` and runs again on every rebuild, so the source has to be replayable
//! and indexable, and — because it runs on every rebuild — must not copy the data
//! each time. Anything an application already shares (a `ShareRef<[T]>` projected
//! from a provider snapshot, an `Rc<Vec<T>>`) is adopted by reference; ranges,
//! arrays, and vectors convert directly, and any other iterator is passed through
//! `collect::<ListItems<_>>()`.

use aimer_widget::CreatedAt;
use std::rc::Rc;

use aimer_attribute::Dimension;
use aimer_rubick::ShareRef;
use aimer_style::LayoutSpacing;
use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, Element, Key, Widget};

use crate::flex::list_items::ListItems;
use crate::flex::children_source::{ChildrenSource, EagerChildren, KeyMapper, WindowedChildren};
use crate::flex::raw_flex::RawFlex;
use crate::flex::{BoxAlignment, FlexDirection, JustifyContent, OverflowBehavior};

/// Debug name reported by the element a list produces.
#[inline]
fn debug_name_of(direction: FlexDirection) -> &'static str {
    match direction {
        FlexDirection::Column => "Column",
        FlexDirection::Row => "Row",
        FlexDirection::Inherit => "Flex",
    }
}

/// A flex container that has a data source but no mapper yet.
///
/// This is an intermediate builder produced by
/// [`Column::list`](crate::Column::list), [`Row::list`](crate::Row::list), or
/// [`Flex::list`](crate::Flex::list). It is not a [`Widget`]; complete it with
/// [`FlexList::builder`].
pub struct FlexList<T: 'static> {
    direction: FlexDirection,
    vertical_alignment: BoxAlignment,
    horizontal_alignment: BoxAlignment,
    justify_content: Option<JustifyContent>,
    gaps: LayoutSpacing,
    overflow: OverflowBehavior,
    item_extent: Option<Dimension>,
    keyed: Option<KeyMapper<T>>,
    items: ListItems<T>,
    /// Where the row, column or flex this came from was created, for an
    /// inspector.
    created_at: CreatedAt,
}

impl<T: 'static> FlexList<T> {
    /// Creates a list source for `direction` over `items`, which is shared rather
    /// than copied whenever the caller supplied it shared.
    #[doc(hidden)]
    #[inline]
    pub fn new(
        direction: FlexDirection,
        vertical_alignment: BoxAlignment,
        horizontal_alignment: BoxAlignment,
        justify_content: Option<JustifyContent>,
        gaps: LayoutSpacing,
        overflow: OverflowBehavior,
        items: impl Into<ListItems<T>>,
        created_at: CreatedAt,
    ) -> Self {
        Self {
            created_at,
            direction,
            vertical_alignment,
            horizontal_alignment,
            justify_content,
            gaps,
            overflow,
            item_extent: None,
            keyed: None,
            items: items.into(),
        }
    }

    /// Derives a stable identity for every datum.
    ///
    /// Rows are materialized on demand and rebuilt whenever anything above the
    /// container rebuilds, so a row's live state — a ticked checkbox, a caret, a
    /// hover flag — is carried from the old row into the new one. Without a key
    /// the two are matched by position, which is exactly wrong once the data is
    /// inserted into, removed from, or reordered: state stays on index 3 while the
    /// datum that owned it moves to index 4.
    ///
    /// Supply a key derived from whatever identifies the datum — a database id, a
    /// path, a name — and the state follows the datum instead. Keys must be
    /// unique within one list; duplicates make the first match win.
    ///
    /// # Example
    ///
    /// ```rust
    /// use aimer_container::SizedBox;
    /// use aimer_flex::Column;
    /// use aimer_widget::Key;
    ///
    /// let column = Column::new()
    ///     .list([7u32, 4, 9])
    ///     .key(|id| Key::Value(id.to_string()))
    ///     .builder(|_| SizedBox::new().height(40.0));
    /// ```
    #[inline]
    pub fn key(mut self, key: impl Fn(&T) -> Key + 'static) -> Self {
        self.keyed = Some(Rc::new(key));
        self
    }

    /// Declares the main-axis extent every child occupies.
    ///
    /// The container needs its total extent before anything can be painted,
    /// because that is what a scroll view derives its scroll range from.
    /// Declaring it replaces the measuring pass with arithmetic: the total is
    /// `(extent + gap) * len - gap`, so a list of a hundred thousand rows
    /// resolves its extent in constant time and the first frame only touches the
    /// children it paints.
    ///
    /// Leaving it unset is not the slow path it used to be: inside a scroll view
    /// the container predicts the same table from a single probed row, which is
    /// exact for a uniform list, and records the exact extent of every row it
    /// paints, so a list whose rows *do* vary converges on its true extent as it
    /// is scrolled. Declaring the extent is still the stronger statement — it is
    /// exact from the very first frame, and it is never verified, so the total
    /// never moves under a scroll bar.
    ///
    /// The extent is the child's *outer* main-axis size, margins included, and
    /// resolves like every other [`Dimension`]: `Px` is scaled by the device
    /// scale factor, `Percent` is taken from the container's main-axis maximum.
    /// Children are laid out across the container's full cross-axis maximum,
    /// since nothing measured them.
    ///
    /// A child that ends up a different size is *not* re-measured — the
    /// declaration wins, and the child is clipped or leaves a gap. Leave the
    /// extent unset for genuinely variable rows, and do not combine it with
    /// [`Expanded`](crate::Expanded) children, whose size is decided by
    /// distribution rather than declaration.
    ///
    /// # Example
    ///
    /// ```rust
    /// use aimer_attribute::Dimension;
    /// use aimer_container::SizedBox;
    /// use aimer_flex::Column;
    ///
    /// let column = Column::new()
    ///     .list(0..120_000)
    ///     .item_extent(Dimension::Px(200.0))
    ///     .builder(|_| SizedBox::new().height(200.0));
    /// ```
    #[inline]
    pub fn item_extent(mut self, extent: impl Into<Dimension>) -> Self {
        self.item_extent = Some(extent.into());
        self
    }

    /// Sets alignment on the physical vertical axis.
    ///
    /// The default is inherited from the container the list came from.
    #[inline]
    pub fn vertical_alignment(mut self, alignment: BoxAlignment) -> Self {
        self.vertical_alignment = alignment;
        self
    }

    /// Sets alignment on the physical horizontal axis.
    #[inline]
    pub fn horizontal_alignment(mut self, alignment: BoxAlignment) -> Self {
        self.horizontal_alignment = alignment;
        self
    }

    /// Sets placement along the list's main axis.
    ///
    /// The default preserves the physical-axis alignment inherited from the
    /// [`Row`] or [`Column`] that created this list. Use any of the six
    /// [`JustifyContent`] variants to place or distribute its children.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use aimer_flex::{Column, JustifyContent};
    ///
    /// let list = Column::new()
    ///     .list([1, 2, 3])
    ///     .justify_content(JustifyContent::SpaceEvenly)
    ///     .builder(|_| aimer_container::SizedBox::new().height(20.0));
    /// ```
    #[inline]
    pub fn justify_content(mut self, justify_content: JustifyContent) -> Self {
        self.justify_content = Some(justify_content);
        self
    }

    /// Sets the spacing inserted between adjacent children.
    #[inline]
    pub fn gaps(mut self, gaps: impl Into<LayoutSpacing>) -> Self {
        self.gaps = gaps.into();
        self
    }

    /// Sets how children exceeding the available constraints are handled.
    #[inline]
    pub fn overflow(mut self, overflow: OverflowBehavior) -> Self {
        self.overflow = overflow;
        self
    }

    /// Maps every datum to a child and completes the builder.
    ///
    /// The mapper takes `&T` so it works with data that is neither `Copy` nor
    /// cheap to clone, and it is `Fn` because [`Widget::to_element`] receives
    /// `&self` and runs again on every rebuild.
    ///
    /// # Example
    ///
    /// ```rust
    /// use aimer_container::SizedBox;
    /// use aimer_flex::Column;
    ///
    /// let column = Column::new()
    ///     .list([40, 60, 80])
    ///     .builder(|width| SizedBox::new().width(*width));
    /// ```
    #[inline]
    pub fn builder<W, F>(self, builder: F) -> ListFlex<T, F>
    where
        W: Widget + 'static,
        F: Fn(&T) -> W + 'static,
    {
        ListFlex {
            created_at: self.created_at,
            direction: self.direction,
            vertical_alignment: self.vertical_alignment,
            horizontal_alignment: self.horizontal_alignment,
            justify_content: self.justify_content,
            gaps: self.gaps,
            overflow: self.overflow,
            item_extent: self.item_extent,
            keyed: self.keyed,
            items: self.items.into_shared(),
            builder: Rc::new(builder),
            rows_follow_items: false,
        }
    }
}

/// A flex container whose children are built from data on demand.
///
/// Produced by [`FlexList::builder`] and immediately a valid [`Widget`]. No
/// intermediate collection of widgets is ever retained.
///
/// The mapper runs only for the rows a frame needs, as long as the container can
/// state its total main-axis size without walking the list. That holds when
/// [`FlexList::item_extent`] declares the extent, and — inside a scroll view,
/// where the main axis is unbounded — when the extent can be predicted from a
/// single probed row. The prediction is verified against every row that is
/// painted, and a row that disagrees has its exact extent recorded: rows already
/// on screen keep the position they were painted at, and the reported total moves
/// by the difference. A genuinely variable list therefore stays windowed and its
/// scroll extent converges as it is scrolled; declaring the extent is what makes
/// the total exact from the first frame instead.
///
/// Per-row state survives what a caller expects it to survive: a scroll that
/// takes the row off screen, and a rebuild of anything above the container. Both
/// rely on the row being recognised again, so supply [`FlexList::key`] whenever
/// the data can be inserted into, removed from, or reordered — index identity is
/// only correct for a list that never changes shape. Read the
/// [sparse-children contract](crate::flex::children_source) for the limits: a row
/// scrolled a long way out of view is eventually dropped, and one that has no
/// element cannot receive a broadcast.
pub struct ListFlex<T: 'static, F> {
    direction: FlexDirection,
    vertical_alignment: BoxAlignment,
    horizontal_alignment: BoxAlignment,
    justify_content: Option<JustifyContent>,
    gaps: LayoutSpacing,
    overflow: OverflowBehavior,
    item_extent: Option<Dimension>,
    /// Identity of each datum, when the caller supplied one — see
    /// [`FlexList::key`].
    keyed: Option<KeyMapper<T>>,
    /// Shared so [`Widget::to_element`], which only borrows `self`, can hand the
    /// data to a source that outlives the call.
    items: ShareRef<[T]>,
    builder: Rc<F>,
    /// Declared by [`ListFlex::rows_follow_items`].
    rows_follow_items: bool,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<T, F> ListFlex<T, F> {
    /// Declares the main-axis extent every child occupies.
    ///
    /// See [`FlexList::item_extent`]; declaring it after the mapper is
    /// equivalent to declaring it before.
    #[inline]
    pub fn item_extent(mut self, extent: impl Into<Dimension>) -> Self {
        self.item_extent = Some(extent.into());
        self
    }

    /// Derives a stable identity for every datum.
    ///
    /// See [`FlexList::key`]; declaring it after the mapper is equivalent to
    /// declaring it before.
    #[inline]
    pub fn key(mut self, key: impl Fn(&T) -> Key + 'static) -> Self {
        self.keyed = Some(Rc::new(key));
        self
    }

    /// Sets placement along the list's main axis.
    ///
    /// The default is inherited from the source [`FlexList`].
    #[inline]
    pub fn justify_content(mut self, justify_content: JustifyContent) -> Self {
        self.justify_content = Some(justify_content);
        self
    }

    /// Declares that a row is a function of its datum and nothing else, so a
    /// rebuild over unchanged data keeps the rows it has.
    ///
    /// A list is rebuilt whenever anything above it rebuilds, and by default
    /// every row on screen is then built again from the builder and has the state
    /// of its predecessor carried into it. With this declaration, a rebuild whose
    /// data is the very same allocation — [`ListItems::ptr_eq`], with the same
    /// length — hands the rows already built to the replacement as they are: the
    /// builder does not run, and the rows keep their elements, state, and layout
    /// caches. Any other rebuild behaves as it does without the declaration.
    ///
    /// The declaration is a promise by the caller, because the builder is a new
    /// closure on every rebuild and cannot be compared. Make it only when the
    /// builder reads nothing but the datum it is given: no selection, theme, or
    /// callback captured from the surrounding build, and no inherited state read
    /// while a row is built. A row that does read such state rebuilds itself when
    /// it changes only if it is a stateful widget that tracks the read; every
    /// other kind would keep showing what it was built with. State the rows need
    /// belongs in the data, so that changing it is a change of the allocation.
    ///
    /// The data must also not change *in place* behind the handle, which a
    /// `Cell`, `RefCell` or signal inside a datum can do; identity cannot see it.
    /// The replacement must not have been measured, and so have built rows,
    /// before the rebuild reaches it; if it was, it claims the old rows by
    /// identity as usual. Wrapping lists, which build every row up front, and
    /// lists of zero-sized data never reuse rows.
    ///
    /// # Example
    ///
    /// ```rust
    /// use std::rc::Rc;
    /// use aimer_container::SizedBox;
    /// use aimer_flex::Column;
    /// use aimer_rubick::RcProjectExt;
    ///
    /// let widths = Rc::new(vec![40, 60, 80]);
    /// let column = Column::new()
    ///     .list(widths.project(|widths| widths.as_slice()))
    ///     .builder(|width| SizedBox::new().width(*width))
    ///     .rows_follow_items();
    /// ```
    #[inline]
    pub fn rows_follow_items(mut self) -> Self {
        self.rows_follow_items = true;
        self
    }

    /// Number of children this container will produce.
    #[inline]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the data source is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl<T, W, F> ListFlex<T, F>
where
    T: 'static,
    W: Widget + 'static,
    F: Fn(&T) -> W + 'static,
{
    /// Picks the child storage that matches what the container can know.
    ///
    /// Children are materialized a viewport at a time whenever the container can
    /// state its total main-axis size without walking the list: either from a
    /// declared [`FlexList::item_extent`], or by predicting it from a single
    /// probed row. A source that turns out to be wrong about the prediction
    /// materializes everything and stays that way, so nothing is built twice.
    ///
    /// [`OverflowBehavior::Wrap`] is the one exception: a line break depends on
    /// every preceding child, so wrapping is eager by construction and never has
    /// a window to speak of.
    fn children_source(&self, ctx: &BuildContext) -> Box<dyn ChildrenSource> {
        if self.overflow != OverflowBehavior::Wrap {
            return Box::new(
                WindowedChildren::new(
                    self.items.clone(),
                    Rc::clone(&self.builder),
                    self.keyed.clone(),
                )
                .reusing_rows(self.rows_follow_items),
            );
        }

        Box::new(EagerChildren::new(
            self.items
                .iter()
                .map(|item| (self.builder)(item).to_element(ctx))
                .collect(),
        ))
    }
}

impl<T, W, F> Widget for ListFlex<T, F>
where
    T: 'static,
    W: Widget + 'static,
    F: Fn(&T) -> W + 'static,
{
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        RawFlex {
            direction: self.direction,
            vertical_alignment: self.vertical_alignment,
            horizontal_alignment: self.horizontal_alignment,
            justify_content: self.justify_content,
            gaps: self.gaps,
            overflow_behavior: self.overflow,
            slots: Default::default(),
            children: self.children_source(ctx),
            cache: aimer_widget::LayoutCache::scoped(),
            layout: Default::default(),
            item_extent: self.item_extent,
            debug_name: debug_name_of(self.direction),
        }
        .boxed()
        .created_at(self.created_at)
    }

    fn name(&self) -> &'static str {
        debug_name_of(self.direction)
    }
}

#[cfg(test)]
mod tests {
    //! Tests for the data-driven flex containers built in
    //! [`flex_list`](super).
    //!
    //! They stay beside the implementation so they can exercise its private
    //! retained-child and layout state directly.

    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;

    use aimer_attribute::size::ResolvedSize;
    use aimer_widget::{
        Drawable, Key, LayoutElement, State, StateView, StateUpdater, StatefulElement, VisitorElement, Widget, carry_element_state,
    };

    use super::*;
    use crate::flex::test_support::{
        CountingChild, dummy_build_context, replace_a_generated_subtree,
    };
    use crate::flex::{Column, Row};

    /// Main-axis extent shared by the declared-extent tests.
    const ROW_EXTENT: f32 = 200.0;

    /// Rows a viewport of `VIEWPORT` logical pixels can expose, generously
    /// rounded up to cover the overscan a windowed source materializes.
    const VISIBLE_BUDGET: usize = 32;

    /// Viewport height shared by the declared-extent tests.
    const VIEWPORT: f32 = 600.0;

    /// How many rows a pass touched, split by the kind of work.
    #[derive(Clone, Default)]
    struct Counters {
        built: Rc<Cell<usize>>,
        measured: Rc<Cell<usize>>,
        drawn: Rc<Cell<usize>>,
    }

    /// A widget whose element counts every build, measure, and paint.
    struct Counting {
        counters: Counters,
        extent: f32,
    }

    impl Counting {
        /// A row of the extent every uniform test list uses.
        fn new(counters: &Counters) -> Self {
            Self {
                counters: counters.clone(),
                extent: ROW_EXTENT,
            }
        }
    }

    impl Widget for Counting {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            self.counters.built.set(self.counters.built.get() + 1);
            CountingChild::boxed_new(
                10.0,
                self.extent,
                &self.counters.measured,
                &self.counters.drawn,
            )
        }
    }

    /// A hundred-thousand-row column whose extent is declared rather than
    /// measured.
    fn declared_column(counters: &Counters) -> impl Widget + use<> {
        let counters = counters.clone();
        Column::new()
            .list(0..100_000u32)
            .item_extent(Dimension::Px(ROW_EXTENT))
            .builder(move |_| Counting::new(&counters))
    }

    /// The same column with nothing declared, so its extent has to be predicted.
    fn undeclared_column(counters: &Counters) -> impl Widget + use<> {
        let counters = counters.clone();
        Column::new()
            .list(0..100_000u32)
            .builder(move |_| Counting::new(&counters))
    }

    /// A short column of uniform rows in which `tall` is twice as tall as the
    /// rest, so a prediction taken from row zero is wrong.
    fn varying_column(counters: &Counters, tall: u32, len: u32) -> impl Widget + use<> {
        let counters = counters.clone();
        Column::new()
            .list(0..len)
            .builder(move |index: &u32| Counting {
                counters: counters.clone(),
                extent: if *index == tall {
                    2.0 * ROW_EXTENT
                } else {
                    ROW_EXTENT
                },
            })
    }

    /// A column whose first row is three times as tall as every other, so a
    /// prediction taken from row zero is wrong for all the rest.
    fn tall_first_row_column(counters: &Counters, len: u32) -> impl Widget + use<> {
        let counters = counters.clone();
        Column::new()
            .list(0..len)
            .builder(move |index: &u32| Counting {
                counters: counters.clone(),
                extent: if *index == 0 {
                    3.0 * ROW_EXTENT
                } else {
                    ROW_EXTENT
                },
            })
    }

    /// The context a `Scrollable` hands its child: an unbounded main axis, plus
    /// the viewport it exposes at `offset`.
    fn scrolled_context(offset: f32) -> BuildContext<'static> {
        let mut ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, offset, 400.0, VIEWPORT)));
        ctx.box_constraint.max_height = f32::MAX;
        ctx
    }

    /// A leaf widget with a fixed size, standing in for a real row.
    struct Leaf(f32);

    impl Widget for Leaf {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            LeafElement { height: self.0 }.boxed()
        }
    }

    struct LeafElement {
        height: f32,
    }

    impl VisitorElement for LeafElement {}

    impl Element for LeafElement {
        fn name(&self) -> &'static str {
            "Leaf"
        }
    }
    impl aimer_widget::EventElement for LeafElement {}
    impl aimer_widget::Rebuildable for LeafElement {}
    impl aimer_widget::Drawable for LeafElement {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl LayoutElement for LeafElement {
        fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
            ResolvedSize {
                width: 10.0,
                height: self.height,
            }
        }
    }

    /// State a row owns, standing in for a checkbox, a caret, or a hover flag.
    struct RowState {
        /// The datum the row was built from, which is what the observations are
        /// keyed by.
        item: u32,
        counter: usize,
        seen: Rc<RefCell<HashMap<u32, usize>>>,
        updaters: Rc<RefCell<HashMap<u32, StateUpdater<RowState>>>>,
    }

    struct StatefulRowWidget {
        item: u32,
        seen: Rc<RefCell<HashMap<u32, usize>>>,
        updaters: Rc<RefCell<HashMap<u32, StateUpdater<RowState>>>>,
    }

    impl Widget for StatefulRowWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, RowState>(self, ctx, "StatefulRowWidget", None)
        }
    }

    impl State<StatefulRowWidget> for RowState {
        fn create(widget: StatefulRowWidget) -> Self {
            RowState {
                item: widget.item,
                counter: 0,
                seen: widget.seen.clone(),
                updaters: widget.updaters.clone(),
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.seen.borrow_mut().insert(this.item, this.counter);
            this.updaters.borrow_mut().insert(this.item, this.updater());
            Leaf(ROW_EXTENT)
        }
    }

    /// A row that owns state, so losing its element is observable.
    struct StatefulRow {
        item: u32,
        seen: Rc<RefCell<HashMap<u32, usize>>>,
        updaters: Rc<RefCell<HashMap<u32, StateUpdater<RowState>>>>,
    }

    impl Widget for StatefulRow {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            let (element, _) = StatefulElement::new_with_name::<StatefulRowWidget, RowState>(
                StatefulRowWidget {
                    item: self.item,
                    seen: self.seen.clone(),
                    updaters: self.updaters.clone(),
                },
                ctx,
                "StatefulRow",
                None,
            );
            element.boxed()
        }
    }

    /// Everything a stateful row publishes about itself, by datum.
    #[derive(Clone, Default)]
    struct Observed {
        seen: Rc<RefCell<HashMap<u32, usize>>>,
        updaters: Rc<RefCell<HashMap<u32, StateUpdater<RowState>>>>,
    }

    impl Observed {
        /// Counter the row built from `item` reported the last time it was built.
        fn counter_of(&self, item: u32) -> Option<usize> {
            self.seen.borrow().get(&item).copied()
        }

        /// Mutates the state of the row built from `item`.
        fn bump(&self, item: u32, counter: usize) {
            self.updaters
                .borrow()
                .get(&item)
                .expect("the row has to have been built")
                .set_state(move |state| state.counter = counter);
        }

        /// A list of `items` whose rows each own state.
        fn column(&self, items: Vec<u32>) -> impl Widget + use<> {
            let observed = self.clone();
            Column::new()
                .list(items)
                .builder(move |item: &u32| StatefulRow {
                    item: *item,
                    seen: observed.seen.clone(),
                    updaters: observed.updaters.clone(),
                })
        }

        /// The same list, with the datum itself as the reconciliation key.
        fn keyed_column(&self, items: Vec<u32>) -> impl Widget + use<> {
            let observed = self.clone();
            Column::new()
                .list(items)
                .key(|item: &u32| Key::Value(item.to_string()))
                .builder(move |item: &u32| StatefulRow {
                    item: *item,
                    seen: observed.seen.clone(),
                    updaters: observed.updaters.clone(),
                })
        }
    }

    /// A windowed list is rebuilt from scratch whenever anything above it rebuilds,
    /// so without a hand-off every visible row would lose its state on an unrelated
    /// `set_state` — a checkbox would untick itself, a caret would jump home.
    #[test]
    fn row_state_survives_a_rebuild_of_the_container() {
        let ctx = scrolled_context(0.0);
        let observed = Observed::default();
        let items: Vec<u32> = (0..100).collect();

        let old = observed.column(items.clone()).to_element(&ctx);
        old.update(&ctx);
        observed.bump(1, 7);
        old.update(&ctx);
        assert_eq!(
            observed.counter_of(1),
            Some(7),
            "the row kept no state at all"
        );

        // Exactly what a rebuild above the list does: build the replacement, hand
        // the live state over, then drop the old tree.
        let new = observed.column(items).to_element(&ctx);
        observed.seen.borrow_mut().clear();
        carry_element_state(old.as_ref(), new.as_ref(), &ctx);
        new.update(&ctx);

        assert_eq!(
            observed.counter_of(1),
            Some(7),
            "row 1 lost its state across the rebuild"
        );
    }

    /// Everything the list learned by painting lives in its layout table, and a
    /// rebuild builds a new container. Losing the table would snap the scroll extent
    /// back to the prediction on an unrelated `set_state`, which a scroll view sees
    /// as its content shrinking under the viewport.
    #[test]
    fn a_corrected_extent_survives_a_rebuild_of_the_container() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);
        let exact = 21.0 * ROW_EXTENT;

        let old = varying_column(&counters, 1, 20).to_element(&ctx);
        old.update(&ctx);
        assert_eq!(old.computed_size(&ctx).height, exact);

        let new = varying_column(&counters, 1, 20).to_element(&ctx);
        let predicted_before_state_handoff = new.computed_size(&ctx).height;
        assert_ne!(
            predicted_before_state_handoff, exact,
            "the replacement must be measured before state handoff to cover the stale-cache path"
        );
        carry_element_state(old.as_ref(), new.as_ref(), &ctx);

        assert_eq!(
            new.computed_size(&ctx).height,
            exact,
            "the rebuilt container forgot the extents it had measured"
        );
    }

    /// Without keys a row's identity is its index, so inserting an item at the front
    /// shifts everybody's state down by one. A key mapper makes the state follow the
    /// datum instead.
    #[test]
    fn a_keyed_list_follows_its_data_across_an_insertion() {
        let ctx = scrolled_context(0.0);
        let observed = Observed::default();

        let old = observed.keyed_column((0..100).collect()).to_element(&ctx);
        old.update(&ctx);
        observed.bump(2, 7);
        old.update(&ctx);

        let mut shifted: Vec<u32> = vec![900];
        shifted.extend(0..100);
        let new = observed.keyed_column(shifted).to_element(&ctx);
        observed.seen.borrow_mut().clear();
        carry_element_state(old.as_ref(), new.as_ref(), &ctx);
        new.update(&ctx);

        assert_eq!(
            observed.counter_of(2),
            Some(7),
            "the state stayed on the index instead of following the datum"
        );
        assert_eq!(
            observed.counter_of(900),
            Some(0),
            "the inserted row must start fresh"
        );
    }

    #[test]
    fn builder_runs_once_per_item() {
        let calls = Rc::new(Cell::new(0));
        let counted = calls.clone();
        let column = Column::new().list(0..5).builder(move |index: &i32| {
            counted.set(counted.get() + 1);
            Leaf(*index as f32)
        });

        let ctx = dummy_build_context(100.0, 100.0, None);
        let element = column.to_element(&ctx);
        // A bounded main axis has to be measured, which is what materializes the
        // rows; nothing is built before the container is asked for a size.
        element.computed_size(&ctx);

        assert_eq!(calls.get(), 5);
        let mut children = 0;
        element.visit_children(&mut |_| children += 1);
        assert_eq!(children, 5);
    }

    #[test]
    fn list_lays_out_like_an_equivalent_children_call() {
        let ctx = dummy_build_context(100.0, 100.0, None);

        let listed = Column::new()
            .list([20.0_f32, 30.0, 40.0])
            .builder(|height| Leaf(*height))
            .to_element(&ctx);
        let explicit = Column::new()
            .children([Leaf(20.0), Leaf(30.0), Leaf(40.0)])
            .to_element(&ctx);

        assert_eq!(listed.computed_size(&ctx), explicit.computed_size(&ctx));
    }

    #[test]
    fn row_list_keeps_the_row_direction() {
        let ctx = dummy_build_context(100.0, 100.0, None);

        let row = Row::new()
            .list([20.0_f32, 30.0])
            .builder(|height| Leaf(*height))
            .to_element(&ctx);

        assert_eq!(row.name(), "Row");
        // A row accumulates the cross axis as a maximum, not a sum.
        assert_eq!(row.computed_size(&ctx).height, 30.0);
        assert_eq!(row.computed_size(&ctx).width, 20.0);
    }

    /// The whole point of a declared extent: the container reports its scroll
    /// extent without a single child being measured.
    #[test]
    fn item_extent_reports_the_total_without_measuring_children() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));

        let element = declared_column(&counters).to_element(&ctx);

        assert_eq!(
            element.computed_size(&ctx).height,
            100_000.0 * ROW_EXTENT,
            "a declared extent has to be exact, not estimated"
        );
        assert_eq!(counters.measured.get(), 0, "no child may be measured");
    }

    /// Painting resolves the viewport slice only, and still measures nothing.
    #[test]
    fn item_extent_paints_only_the_visible_slice() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));

        let element = declared_column(&counters).to_element(&ctx);
        element.update(&ctx);

        // Three 200px rows fill a 600px viewport, plus the row that starts
        // exactly on its bottom edge.
        assert_eq!(counters.drawn.get(), 4);
        assert_eq!(
            counters.measured.get(),
            0,
            "painting must not measure either"
        );
    }

    /// The cold-start freeze: building the element tree must not create one
    /// element per item.
    #[test]
    fn item_extent_builds_no_child_before_the_first_frame() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));

        let element = declared_column(&counters).to_element(&ctx);
        // Reporting the scroll extent is arithmetic, so it needs no rows either.
        element.computed_size(&ctx);

        assert_eq!(
            counters.built.get(),
            0,
            "built {} of 100 000 rows before the first frame",
            counters.built.get()
        );
    }

    /// The first frame materializes the viewport slice and nothing more.
    #[test]
    fn item_extent_builds_only_the_windowed_rows() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));

        let element = declared_column(&counters).to_element(&ctx);
        element.update(&ctx);

        assert!(
            counters.built.get() <= VISIBLE_BUDGET,
            "built {} rows for a {VIEWPORT}px viewport",
            counters.built.get()
        );
    }

    /// Scrolling deep into the list must stay proportional to the viewport, both
    /// in what is built and in what is painted.
    #[test]
    fn a_deep_scroll_builds_only_its_own_window() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let element = declared_column(&counters).to_element(&ctx);
        element.update(&ctx);

        let offset = 50_000.0 * ROW_EXTENT;
        let scrolled = dummy_build_context(400.0, VIEWPORT, Some((0.0, offset, 400.0, VIEWPORT)));
        counters.built.set(0);
        counters.drawn.set(0);
        element.update(&scrolled);

        assert!(counters.drawn.get() > 0, "nothing was painted");
        assert!(
            counters.built.get() <= VISIBLE_BUDGET,
            "built {} rows after scrolling to row 50 000",
            counters.built.get()
        );
    }

    /// Sliding by a single row must not rebuild the rows that stayed on screen —
    /// that is what keeps their state and layout caches alive.
    #[test]
    fn scrolling_one_row_rebuilds_one_row() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let element = declared_column(&counters).to_element(&ctx);
        element.update(&ctx);

        let nudged = dummy_build_context(400.0, VIEWPORT, Some((0.0, ROW_EXTENT, 400.0, VIEWPORT)));
        counters.built.set(0);
        element.update(&nudged);

        assert_eq!(
            counters.built.get(),
            1,
            "built {} rows for a one-row scroll",
            counters.built.get()
        );
    }

    /// The sparse half of the contract: a windowed container exposes the rows it
    /// holds, not the rows it describes.
    #[test]
    fn a_windowed_container_visits_only_its_live_rows() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let element = declared_column(&counters).to_element(&ctx);
        element.update(&ctx);

        let mut visited = 0;
        element.visit_children(&mut |_| visited += 1);

        assert_eq!(visited, counters.built.get());
        assert!(visited <= VISIBLE_BUDGET);
    }

    /// A uniform list without a declared extent must derive its total from one
    /// probed row. Predicting is what removes the requirement to declare an
    /// extent for the shape a scrolled list almost always has.
    #[test]
    fn an_undeclared_list_predicts_its_total_from_one_probe() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);

        let element = undeclared_column(&counters).to_element(&ctx);

        assert_eq!(
            element.computed_size(&ctx).height,
            100_000.0 * ROW_EXTENT,
            "a uniform list is exact even when its extent is predicted"
        );
        assert!(
            counters.measured.get() <= 2,
            "measured {} rows to predict one extent",
            counters.measured.get()
        );
        assert!(
            counters.built.get() <= VISIBLE_BUDGET,
            "built {} rows to predict one extent",
            counters.built.get()
        );
    }

    /// A leading row may carry one-off spacing (for example, a list's top inset),
    /// so it must not become the representative extent for every row when a list
    /// is first measured at a deep scroll offset.
    #[test]
    fn a_deep_list_does_not_use_a_special_first_row_as_its_probe() {
        let counters = Counters::default();
        let ctx = scrolled_context(14.0 * ROW_EXTENT);

        let element = varying_column(&counters, 0, 20).to_element(&ctx);

        assert_eq!(
            element.computed_size(&ctx).height,
            20.0 * ROW_EXTENT,
            "the first row's one-off height must not be extrapolated to every row"
        );
    }

    /// The prediction has to carry the whole lazy path, not just the extent: a
    /// predicted list paints and builds a viewport's worth of rows.
    #[test]
    fn an_undeclared_list_paints_only_the_visible_slice() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);

        let element = undeclared_column(&counters).to_element(&ctx);
        element.update(&ctx);

        // Three 200px rows fill a 600px viewport, plus the row that starts
        // exactly on its bottom edge.
        assert_eq!(counters.drawn.get(), 4);
        assert!(
            counters.built.get() <= VISIBLE_BUDGET,
            "built {} rows for a {VIEWPORT}px viewport",
            counters.built.get()
        );
    }

    /// A row on screen that disagrees with the probe is recorded exactly, and the
    /// rest of the list is left alone. Correcting in place is what keeps a list of
    /// varying rows windowed instead of making one odd row cost a full measure.
    #[test]
    fn a_disagreeing_painted_row_corrects_the_table_in_place() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);
        let element = varying_column(&counters, 1, 20).to_element(&ctx);
        let exact = 21.0 * ROW_EXTENT;

        element.update(&ctx);

        assert_eq!(
            element.computed_size(&ctx).height,
            exact,
            "the correction has to land in the reported extent"
        );
        assert!(
            counters.built.get() <= VISIBLE_BUDGET,
            "built {} rows to correct one of them",
            counters.built.get()
        );
        let mut visited = 0;
        element.visit_children(&mut |_| visited += 1);
        assert!(visited < 20, "the list stopped being windowed");

        let built = counters.built.get();
        counters.measured.set(0);
        element.update(&ctx);

        assert_eq!(
            element.computed_size(&ctx).height,
            exact,
            "a recorded row must not fall back to the prediction"
        );
        assert_eq!(
            counters.built.get(),
            built,
            "an unchanged frame must not rebuild its rows"
        );
        assert!(
            counters.measured.get() < 20,
            "re-measured {} rows on an unchanged frame",
            counters.measured.get()
        );
    }

    /// A prediction can only be corrected against rows that were painted, so a
    /// taller row further down leaves the total predicted until it is reached.
    /// That is the honest limit of predicting, and the reason
    /// [`FlexList::item_extent`] still earns its place.
    #[test]
    fn an_undeclared_list_is_honest_only_about_the_rows_it_painted() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);

        let element = varying_column(&counters, 15, 20).to_element(&ctx);
        element.update(&ctx);

        assert_eq!(element.computed_size(&ctx).height, 20.0 * ROW_EXTENT);
    }

    /// Scrolling onto the row that disagrees has to correct the extent, and the
    /// correction must survive scrolling away again — otherwise the scroll range
    /// would oscillate for the rest of the session.
    #[test]
    fn a_scrolled_undeclared_list_converges_on_the_exact_extent() {
        let counters = Counters::default();
        let element = varying_column(&counters, 15, 20).to_element(&scrolled_context(0.0));
        let predicted = 20.0 * ROW_EXTENT;
        let exact = 21.0 * ROW_EXTENT;

        let top = scrolled_context(0.0);
        element.update(&top);
        assert_eq!(element.computed_size(&top).height, predicted);

        let onto_row_15 = scrolled_context(14.0 * ROW_EXTENT);
        element.update(&onto_row_15);

        assert_eq!(
            element.computed_size(&onto_row_15).height,
            exact,
            "reaching the taller row has to correct the extent"
        );
        assert!(
            counters.built.get() <= 2 * VISIBLE_BUDGET,
            "built {} rows across two viewports",
            counters.built.get()
        );

        element.update(&top);

        assert_eq!(
            element.computed_size(&top).height,
            exact,
            "scrolling away must not discard what was already corrected"
        );
    }

    /// A windowed list hands its rows to the container replacing it, so the table
    /// taken from them still describes them and must survive the rebuild.
    ///
    /// The table is the only place the exact extent of every painted row lives.
    /// Dropping it would send the list back to its prediction, which a scroll view
    /// sees as its content changing size for no reason, and would re-measure a list
    /// the windowing exists to avoid touching.
    #[test]
    fn a_windowed_list_keeps_its_corrected_extent_across_a_rebuild() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);
        let exact = 21.0 * ROW_EXTENT;

        let old = varying_column(&counters, 1, 20).to_element(&ctx);
        old.update(&ctx);
        assert_eq!(old.computed_size(&ctx).height, exact);

        // What reconciliation does: the replacement claims the runtime state of the
        // container it stands in for, and the swap advances the generation.
        let new = varying_column(&counters, 1, 20).to_element(&ctx);
        new.adopt_runtime_state_from(old.as_ref());
        replace_a_generated_subtree(&ctx);

        counters.measured.set(0);

        assert_eq!(
            new.computed_size(&ctx).height,
            exact,
            "the rebuilt list fell back to its prediction"
        );
        assert!(
            counters.measured.get() < 20,
            "re-measured {} rows that came across untouched",
            counters.measured.get()
        );
    }

    /// The render-tree synchronization measures a container's child under the
    /// container's own constraint, which is wider than the child's when the
    /// container pads it. That measure reaches a list whose table is keyed by the
    /// constraint layout used, misses it, and used to answer with a fresh
    /// prediction from one probed row — discarding every correction, and with them
    /// the scroll extent a scroll view had learned, for the frame the structure
    /// changed in.
    #[test]
    fn a_windowed_list_keeps_its_corrected_extent_when_measured_under_another_width() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);
        let exact = 21.0 * ROW_EXTENT;

        let old = varying_column(&counters, 1, 20).to_element(&ctx);
        old.update(&ctx);
        assert_eq!(old.computed_size(&ctx).height, exact);

        let new = varying_column(&counters, 1, 20).to_element(&ctx);
        new.adopt_runtime_state_from(old.as_ref());
        replace_a_generated_subtree(&ctx);

        // The synchronization's measure: the same list, a wider constraint.
        let mut wider = scrolled_context(0.0);
        wider.box_constraint.max_width += 144.0;
        assert_eq!(
            new.computed_size(&wider).height,
            exact,
            "measuring under another width threw the corrected extent away"
        );

        // Layout then asks again under its own constraint.
        assert_eq!(
            new.computed_size(&ctx).height,
            exact,
            "the correction did not survive the round trip"
        );
    }

    /// The same collapse from the other side: what the list had learned was not a
    /// correction but an exact measure of every row, which a bounded pass takes
    /// of a windowed list. A prediction made anew must start from those extents
    /// too, not from one probed row.
    #[test]
    fn a_windowed_list_keeps_its_measured_extent_when_remeasured_under_another_width() {
        let counters = Counters::default();
        let exact = 21.0 * ROW_EXTENT;

        // Bounded main axis: every row is built and measured, so the table is exact.
        let bounded = dummy_build_context(400.0, 8.0 * VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let old = varying_column(&counters, 1, 20).to_element(&bounded);
        assert_eq!(old.computed_size(&bounded).height, exact);

        let new = varying_column(&counters, 1, 20).to_element(&bounded);
        new.adopt_runtime_state_from(old.as_ref());
        replace_a_generated_subtree(&bounded);

        // A scroll viewport's unbounded main axis, under a different width.
        let mut unbounded = scrolled_context(0.0);
        unbounded.box_constraint.max_width += 144.0;
        assert_eq!(
            new.computed_size(&unbounded).height,
            exact,
            "the exact extents the list had measured were replaced by a guess"
        );
    }

    /// A bounded main axis means the container is not sizing itself for a scroll
    /// view, so there is nothing to win by predicting: it measures every child
    /// and reports the exact total.
    #[test]
    fn a_bounded_list_measures_every_child() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));

        let element = varying_column(&counters, 1, 20).to_element(&ctx);

        assert_eq!(element.computed_size(&ctx).height, 21.0 * ROW_EXTENT);
        assert_eq!(counters.built.get(), 20);
        let mut visited = 0;
        element.visit_children(&mut |_| visited += 1);
        assert_eq!(visited, 20);
    }

    /// Inside a scroll viewport a list is laid out under an unbounded main axis,
    /// but the render-tree synchronization then measures it again under the
    /// extent its parent resolved, which is finite. That second measure must
    /// neither build every row nor report another total: a list of a few hundred
    /// comments paid for all of them on every rebuild, and once the second answer
    /// came from a freshly probed row the total flipped between two guesses every
    /// frame, each one moving the window that chose the next probe.
    #[test]
    fn a_windowed_list_measured_under_the_extent_it_resolved_stays_windowed_and_reports_it() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);
        let element = tall_first_row_column(&counters, 2_000).to_element(&ctx);
        element.computed_size(&ctx);

        // Painting deep in the list corrects the prediction made from row zero.
        let offset = 1_000.0 * ROW_EXTENT;
        let deep = scrolled_context(offset);
        element.update(&deep);
        let reported = element.computed_size(&deep).height;
        assert!(
            reported < 2_000.0 * 3.0 * ROW_EXTENT,
            "painting did not correct the prediction"
        );

        let mut resolved = scrolled_context(offset);
        resolved.box_constraint.max_height = reported;
        assert_eq!(
            element.computed_size(&resolved).height,
            reported,
            "the measure under the resolved extent reported another total"
        );
        assert!(
            counters.built.get() <= 2 * VISIBLE_BUDGET,
            "built {} rows when measured under the extent it resolved",
            counters.built.get()
        );
    }

    /// A row that fills the width it is given, as a feed card does.
    struct Filling {
        height: f32,
    }

    impl Widget for Filling {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            FillingElement { height: self.height }.boxed()
        }
    }

    struct FillingElement {
        height: f32,
    }

    impl VisitorElement for FillingElement {}

    impl Element for FillingElement {
        fn name(&self) -> &'static str {
            "Filling"
        }
    }
    impl aimer_widget::EventElement for FillingElement {}
    impl aimer_widget::Rebuildable for FillingElement {}
    impl aimer_widget::Drawable for FillingElement {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl LayoutElement for FillingElement {
        fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
            ResolvedSize {
                width: ctx.box_constraint.max_width,
                height: self.height,
            }
        }
    }

    /// A window that gets narrower narrows the list with it.
    ///
    /// Painting corrects the prediction with the exact size of the rows it
    /// shows, and a prediction made anew inherits those corrections. The width
    /// they were measured at belongs to the constraint they were measured
    /// under, so inheriting it left the list as wide as the window it came from,
    /// and the right-hand side of every row was clipped away.
    #[test]
    fn a_windowed_list_follows_a_narrower_width_after_painting_corrected_it() {
        let ctx = scrolled_context(0.0);
        let list = || {
            Column::new().list(0..20u32).builder(|index: &u32| Filling {
                height: if *index == 1 { 2.0 * ROW_EXTENT } else { ROW_EXTENT },
            })
        };

        let element = list().to_element(&ctx);
        element.update(&ctx);
        assert_eq!(element.computed_size(&ctx).width, 400.0);

        let mut narrow = scrolled_context(0.0);
        narrow.box_constraint.max_width = 300.0;
        narrow.parent_size.width = 300.0;
        replace_a_generated_subtree(&narrow);
        assert_eq!(
            element.computed_size(&narrow).width,
            300.0,
            "the list kept the width the window used to have"
        );
        element.update(&narrow);
        assert_eq!(
            element.computed_size(&narrow).width,
            300.0,
            "painting under the new width brought the old width back"
        );

        // And widening again grows it back.
        let mut wide = scrolled_context(0.0);
        wide.box_constraint.max_width = 500.0;
        wide.parent_size.width = 500.0;
        replace_a_generated_subtree(&wide);
        element.update(&wide);
        assert_eq!(element.computed_size(&wide).width, 500.0);
    }

    /// A chunk appended to a list replaces its element with one that has more
    /// rows. What the old one learned about the rows it had still holds, and
    /// dropping it made the scroll extent jump under the reader on every chunk,
    /// because the new prediction started from whichever row it probed.
    #[test]
    fn a_list_that_grew_keeps_what_it_learned_about_the_rows_it_had() {
        let counters = Counters::default();
        let ctx = scrolled_context(0.0);

        let old = varying_column(&counters, 1, 20).to_element(&ctx);
        old.update(&ctx);
        assert_eq!(old.computed_size(&ctx).height, 21.0 * ROW_EXTENT);

        let new = varying_column(&counters, 1, 30).to_element(&ctx);
        new.adopt_runtime_state_from(old.as_ref());
        replace_a_generated_subtree(&ctx);

        assert_eq!(
            new.computed_size(&ctx).height,
            31.0 * ROW_EXTENT,
            "the grown list forgot the extent of the tall row it had learned"
        );
    }

    /// Wrapping resolves line breaks from every preceding child, so it cannot be
    /// windowed even when an extent is declared.
    #[test]
    fn a_wrapping_list_stays_eager() {
        let counters = Counters::default();
        let counted = counters.clone();
        let ctx = dummy_build_context(400.0, VIEWPORT, None);

        Column::new()
            .list(0..50u32)
            .overflow(OverflowBehavior::Wrap)
            .item_extent(Dimension::Px(ROW_EXTENT))
            .builder(move |_| Counting::new(&counted))
            .to_element(&ctx);

        assert_eq!(counters.built.get(), 50);
    }

    /// A declared extent has to place children exactly where the stride says,
    /// whatever the children themselves would report.
    #[test]
    fn item_extent_overrides_the_measured_child_size() {
        let ctx = dummy_build_context(100.0, 100.0, None);

        let element = Column::new()
            .list([1_u8, 2, 3])
            .item_extent(Dimension::Px(50.0))
            .builder(|_| Leaf(20.0))
            .to_element(&ctx);

        assert_eq!(element.computed_size(&ctx).height, 150.0);
        // Nothing measured the children, so they span the cross axis.
        assert_eq!(element.computed_size(&ctx).width, 100.0);
    }

    /// A percentage extent cannot be resolved without a bounded main axis, so
    /// the container falls back to measuring instead of reporting nonsense.
    #[test]
    fn unresolvable_item_extent_falls_back_to_measuring() {
        let mut ctx = dummy_build_context(100.0, 100.0, None);
        ctx.box_constraint.max_height = f32::MAX;

        let element = Column::new()
            .list([1_u8, 2])
            .item_extent(Dimension::Percent(50.0))
            .builder(|_| Leaf(20.0))
            .to_element(&ctx);

        assert_eq!(element.computed_size(&ctx).height, 40.0);
    }

    #[test]
    fn empty_list_with_a_declared_extent_has_no_extent() {
        let ctx = dummy_build_context(100.0, 100.0, None);

        let element = Column::new()
            .list(Vec::<f32>::new())
            .item_extent(Dimension::Px(200.0))
            .builder(|height| Leaf(*height))
            .to_element(&ctx);

        assert_eq!(element.computed_size(&ctx), ResolvedSize::default());
    }

    #[test]
    fn empty_list_is_a_valid_widget() {
        let ctx = dummy_build_context(100.0, 100.0, None);

        let column = Column::new()
            .list(Vec::<f32>::new())
            .builder(|height| Leaf(*height));

        assert!(column.is_empty());
        assert_eq!(column.len(), 0);
        assert_eq!(
            column.to_element(&ctx).computed_size(&ctx),
            ResolvedSize::default()
        );
    }

    /// A datum that is not `Clone`, so a list that accepts it can only have been
    /// handed the data by sharing.
    struct Datum(#[allow(dead_code)] u32);

    /// `len` data held by one owner, the way a provider holds them.
    fn shared_data(len: u32) -> (Rc<Vec<Datum>>, aimer_rubick::ShareRef<[Datum]>) {
        use aimer_rubick::RcProjectExt;

        let owner = Rc::new((0..len).map(Datum).collect::<Vec<_>>());
        let shared = owner.project(|owner| owner.as_slice());
        (owner, shared)
    }

    /// The point of [`ListItems`]: handing a list the data an application already
    /// shares must not copy it, and the list must still be windowed over it.
    #[test]
    fn a_shared_list_is_windowed_without_copying_its_data() {
        let counters = Counters::default();
        let (owner, shared) = shared_data(100_000);
        let first_row = Rc::new(Cell::new(0_usize));
        let mapper_counters = counters.clone();
        let mapper_first_row = Rc::clone(&first_row);
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));

        let element = Column::new()
            .list(shared)
            .item_extent(Dimension::Px(ROW_EXTENT))
            .builder(move |datum: &Datum| {
                if mapper_counters.built.get() == 0 {
                    mapper_first_row.set(datum as *const Datum as usize);
                }
                Counting::new(&mapper_counters)
            })
            .to_element(&ctx);
        element.update(&ctx);

        assert!(counters.drawn.get() > 0, "nothing was painted");
        assert!(
            counters.built.get() <= VISIBLE_BUDGET,
            "built {} rows of a shared list",
            counters.built.get()
        );
        assert_eq!(
            first_row.get(),
            owner.as_ptr() as usize,
            "the mapper must read the owner's elements, not a copy"
        );
    }

    /// Every data-driven container takes the shared form, not only `Column`, and
    /// lays out exactly as it does when handed the same data as a `Vec`.
    #[test]
    fn row_and_flex_lists_accept_shared_data() {
        let ctx = scrolled_context(0.0);
        let (_owner, shared) = shared_data(10);
        let moved = || (0..10).map(Datum).collect::<Vec<_>>();

        let row = Row::new().list(shared.clone()).builder(|_: &Datum| Leaf(10.0));
        let row_from_vec = Row::new().list(moved()).builder(|_: &Datum| Leaf(10.0));
        let flex = crate::flex::Flex::new().list(shared).builder(|_: &Datum| Leaf(10.0));
        let flex_from_vec = crate::flex::Flex::new().list(moved()).builder(|_: &Datum| Leaf(10.0));

        assert_eq!(
            row.to_element(&ctx).computed_size(&ctx),
            row_from_vec.to_element(&ctx).computed_size(&ctx)
        );
        assert_eq!(
            flex.to_element(&ctx).computed_size(&ctx),
            flex_from_vec.to_element(&ctx).computed_size(&ctx)
        );
    }

    /// `len` numbers held by one owner, shared the way a provider shares them.
    fn numbers(len: u32) -> (Rc<Vec<u32>>, ShareRef<[u32]>) {
        use aimer_rubick::RcProjectExt;

        let owner = Rc::new((0..len).collect::<Vec<_>>());
        let shared = owner.project(|owner| owner.as_slice());
        (owner, shared)
    }

    /// A declared-extent column over `items` whose rows count their builds.
    fn shared_column(counters: &Counters, items: ShareRef<[u32]>, follow: bool) -> impl Widget + use<> {
        let counters = counters.clone();
        let list = Column::new()
            .list(items)
            .item_extent(Dimension::Px(ROW_EXTENT))
            .builder(move |_: &u32| Counting::new(&counters));
        if follow { list.rows_follow_items() } else { list }
    }

    /// What a rebuild above the list does: build the replacement, hand the live
    /// state over, paint it. Returns the replacement.
    fn rebuilt(old: &AnyElement, new: impl Widget, ctx: &BuildContext) -> AnyElement {
        let new = new.to_element(ctx);
        carry_element_state(old.as_ref(), new.as_ref(), ctx);
        new.update(ctx);
        new
    }

    fn row_ids(element: &AnyElement) -> Vec<aimer_widget::ElementId> {
        let mut ids = Vec::new();
        element.visit_children(&mut |row| ids.push(row.id()));
        ids
    }

    /// The point of the opt-in: the same data, declared to be all a row depends on,
    /// means the rows already built are still right, so the rebuild builds none.
    #[test]
    fn unchanged_items_skip_the_row_builder_when_rows_follow_items() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let (_owner, items) = numbers(1_000);

        let old = shared_column(&counters, items.clone(), true).to_element(&ctx);
        old.update(&ctx);
        let built = counters.built.get();
        let ids = row_ids(&old);
        assert!(built > 0 && !ids.is_empty(), "the first frame built nothing");
        counters.drawn.set(0);

        let new = rebuilt(&old, shared_column(&counters, items, true), &ctx);

        assert_eq!(counters.built.get(), built, "the rebuild ran the row builder again");
        assert_eq!(row_ids(&new), ids, "the rows were not handed over as they were");
        assert!(counters.drawn.get() > 0, "the handed-over rows were not painted");
    }

    /// Without the declaration nothing may be assumed about what the builder
    /// captured, so a rebuild builds its rows again, as it always did.
    #[test]
    fn unchanged_items_still_rebuild_rows_without_the_declaration() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let (_owner, items) = numbers(1_000);

        let old = shared_column(&counters, items.clone(), false).to_element(&ctx);
        old.update(&ctx);
        let built = counters.built.get();

        rebuilt(&old, shared_column(&counters, items, false), &ctx);

        assert!(counters.built.get() > built, "an undeclared list skipped its builder");
    }

    /// Equal data in another allocation is a changed list as far as identity can
    /// tell, so the declaration alone does not skip it.
    #[test]
    fn another_allocation_of_equal_items_rebuilds_the_rows() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let (_first_owner, first) = numbers(1_000);
        let (_second_owner, second) = numbers(1_000);

        let old = shared_column(&counters, first, true).to_element(&ctx);
        old.update(&ctx);
        let built = counters.built.get();

        rebuilt(&old, shared_column(&counters, second, true), &ctx);

        assert!(counters.built.get() > built, "a different allocation was treated as unchanged");
    }

    /// A list that changed shape must show the new data, declaration or not.
    #[test]
    fn a_shorter_slice_of_the_same_allocation_is_a_changed_list() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let (owner, items) = numbers(1_000);
        let shorter = {
            use aimer_rubick::RcProjectExt;
            owner.project(|owner| &owner[..999])
        };

        let old = shared_column(&counters, items, true).to_element(&ctx);
        old.update(&ctx);
        let built = counters.built.get();

        let new = rebuilt(&old, shared_column(&counters, shorter, true), &ctx);

        assert!(counters.built.get() > built, "a slice of another length was treated as unchanged");
        assert_eq!(new.computed_size(&ctx).height, 999.0 * ROW_EXTENT);
    }

    /// Zero-sized data all share one dangling address, so address equality says
    /// nothing about them.
    #[test]
    fn zero_sized_items_are_never_treated_as_unchanged() {
        let counters = Counters::default();
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let column = |items: Vec<()>| {
            let counters = counters.clone();
            Column::new()
                .list(items)
                .item_extent(Dimension::Px(ROW_EXTENT))
                .builder(move |_: &()| Counting::new(&counters))
                .rows_follow_items()
        };

        let old = column(vec![(); 50]).to_element(&ctx);
        old.update(&ctx);
        let built = counters.built.get();

        rebuilt(&old, column(vec![(); 50]), &ctx);

        assert!(counters.built.get() > built);
    }

    /// Cost of one rebuild of an unchanged list, with and without the declaration.
    ///
    /// A measurement, not a check: run it with `--run-ignored only`. The rows are
    /// the cheapest element there is, so the saving is a floor; a row that is a
    /// tree of containers saves proportionally more.
    #[test]
    #[ignore = "profile harness"]
    fn rebuild_cost_of_an_unchanged_list_profile() {
        use std::time::Instant;

        const ROUNDS: u32 = 200;
        let ctx = dummy_build_context(400.0, VIEWPORT, Some((0.0, 0.0, 400.0, VIEWPORT)));
        let (_owner, items) = numbers(100_000);

        for follow in [false, true] {
            let counters = Counters::default();
            let mut live = shared_column(&counters, items.clone(), follow).to_element(&ctx);
            live.update(&ctx);
            let mut samples = Vec::new();
            for _ in 0..ROUNDS {
                let started = Instant::now();
                live = rebuilt(&live, shared_column(&counters, items.clone(), follow), &ctx);
                samples.push(started.elapsed());
            }
            samples.sort();
            eprintln!(
                "rows_follow_items={follow}: p50 {:?}, p95 {:?}, rows built {}",
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100],
                counters.built.get(),
            );
        }
    }

    /// Handing the rows over keeps what they hold: a stateful row keeps its state.
    #[test]
    fn a_handed_over_row_keeps_its_state() {
        let ctx = scrolled_context(0.0);
        let observed = Observed::default();
        let (_owner, items) = numbers(100);
        let column = |observed: &Observed, items: ShareRef<[u32]>| {
            let observed = observed.clone();
            Column::new()
                .list(items)
                .builder(move |item: &u32| StatefulRow {
                    item: *item,
                    seen: observed.seen.clone(),
                    updaters: observed.updaters.clone(),
                })
                .rows_follow_items()
        };

        let old = column(&observed, items.clone()).to_element(&ctx);
        old.update(&ctx);
        observed.bump(1, 7);
        old.update(&ctx);

        let new = rebuilt(&old, column(&observed, items), &ctx);
        assert_eq!(observed.counter_of(1), Some(7), "row 1 lost its state");

        // The row is the one the old list built, so its updater still drives it.
        observed.bump(1, 9);
        new.update(&ctx);
        assert_eq!(observed.counter_of(1), Some(9), "the handed-over row is no longer live");
    }

    struct Mounting(std::rc::Rc<std::cell::Cell<usize>>);
    struct MountingState(std::rc::Rc<std::cell::Cell<usize>>);
    struct MountingLeaf;

    impl aimer_widget::Widget for Mounting {
        fn to_element(self, ctx: &aimer_widget::base::BuildContext) -> aimer_widget::AnyElement {
            aimer_widget::StatefulElement::new_with_name::<Self, MountingState>(self, ctx, "Mounting", None).0.boxed()
        }
    }

    impl aimer_widget::State<Mounting> for MountingState {
        fn create(widget: Mounting) -> Self {
            MountingState(widget.0)
        }

        fn on_mount(&mut self, _updater: aimer_widget::StateUpdater<Self>) {
            self.0.set(self.0.get() + 1);
        }

        fn build(_this: aimer_widget::StateView<Self>, _ctx: &aimer_widget::base::BuildContext) -> impl aimer_widget::Widget {
            MountingLeaf
        }
    }

    impl Widget for MountingLeaf {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            Counting::new(&Counters::default()).to_element(ctx)
        }
    }

    #[test]
    fn a_rebuilt_list_mounts_no_row_state_it_discards() {
        let ctx = scrolled_context(0.0);
        let mounts = Rc::new(Cell::new(0));
        let column = || {
            let mounts = mounts.clone();
            Column::new()
                .list(0..100u32)
                .item_extent(Dimension::Px(ROW_EXTENT))
                .builder(move |_| Mounting(mounts.clone()))
        };
        let old = column().to_element(&ctx);
        old.update(&ctx);
        let rows = mounts.get();
        assert!(rows > 1, "the list materialized rows");

        let _new = rebuilt(&old, column(), &ctx);

        assert_eq!(mounts.get(), rows);
    }
}
