use aimer_attribute::dimension::Dimension;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_cupid::draw_cmd::Rect;
use aimer_macro::{Rebuildable};
use aimer_widget::base::{Color, *};
use std::hash::{Hash, Hasher};

use aimer_widget::{
    AnyElement, AnyWidget, ContentHash, ContentHasher, Drawable, Element, EventElement,
    EventTreeRole, InteractionBounds, LayoutCache, LayoutElement, VisitorElement, Widget,
};

use crate::ZeroSizedBox;
use aimer_widget::CreatedAt;

/// A single-child box with optional explicit dimensions and background color.
///
/// Attach a child with [`SizedBox::child`] to retain its concrete type, or with
/// [`SizedBox::box_child`] when branches need a shared erased type.
pub struct SizedBox<W: Widget + 'static = ZeroSizedBox> {
    width: Dimension,
    height: Dimension,
    color: Color,
    child: Option<W>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for SizedBox {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl SizedBox {
    /// Creates a transparent, automatically sized box without a child.
    ///
    /// The box is already a valid widget; use [`SizedBox::child`] or
    /// [`SizedBox::box_child`] to attach content.
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            width: Dimension::Auto,
            height: Dimension::Auto,
            color: Color::Transparent,
            child: None,
        }
    }

    /// Sets the preferred width.
    ///
    /// The default is [`Dimension::Auto`], which derives width from the child
    /// or zero when no child exists. Pixel values are logical pixels,
    /// percentages resolve against the parent's maximum width, and
    /// constraints still apply.
    #[inline]
    pub fn width(mut self, width: impl Into<Dimension>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the preferred height.
    ///
    /// The default is [`Dimension::Auto`], which derives height from the child
    /// or zero when no child exists. Pixel values are logical pixels,
    /// percentages resolve against the parent's maximum height, and
    /// constraints still apply.
    #[inline]
    pub fn height(mut self, height: impl Into<Dimension>) -> Self {
        self.height = height.into();
        self
    }

    /// Sets the box's fill color.
    ///
    /// The default is [`Color::Transparent`]. The color fills the box's
    /// resolved bounds before its child is drawn.
    #[inline]
    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.color = color.into();
        self
    }

    /// Attaches or replaces the optional child.
    ///
    /// `SizedBox::new()` is already valid without content. This operation
    /// preserves the concrete child type; use [`SizedBox::box_child`] when
    /// branches need an erased type.
    #[inline]
    pub fn child<W: Widget>(self, child: W) -> SizedBox<W> {
        SizedBox {
            created_at: self.created_at,
            width: self.width,
            height: self.height,
            color: self.color,
            child: Some(child),
        }
    }

    /// Attaches `child` and erases the resulting widget's concrete type.
    ///
    /// This is equivalent to calling [`SizedBox::child`] followed by
    /// [`Widget::boxed`]. Use it when different branches must return one
    /// [`AnyWidget`] type.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl SizedBox {
    pub const PLACE_HOLDER: Option<ZeroSizedBox> = Some(ZeroSizedBox);
}

impl<W: Widget + 'static> Widget for SizedBox<W> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.width.hash(&mut hasher);
        self.height.hash(&mut hasher);
        self.color.hash(&mut hasher);
        // A box without a child is built over a `ZeroSizedBox`, which has no
        // configuration of its own, so absence is all there is to say.
        hasher.write_u8(u8::from(self.child.is_some()));
        if let Some(child) = &self.child {
            hasher.write_child(child.hash());
        }
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self
            .child
            .map(|child| child.to_element(ctx))
            .unwrap_or_else(|| ZeroSizedBox.to_element(ctx));
        RawSizedBox {
            width: self.width,
            height: self.height,
            child,
            color: self.color,
            cache: LayoutCache::scoped(),
            bounds: InteractionBounds::new(),
            debug_name: "SizedBox",
        }
        .boxed()
        .created_at(self.created_at)
    }
}

#[derive(Rebuildable)]
#[rebuildable(forwards_marks_only)]
pub struct RawSizedBox<E: Element> {
    pub(crate) width: Dimension,
    pub(crate) height: Dimension,
    pub(crate) color: Color,
    pub(crate) child: E,
    pub(crate) cache: LayoutCache,
    pub(crate) bounds: InteractionBounds,
    pub(crate) debug_name: &'static str,
}

impl<E: Element> RawSizedBox<E> {
    fn local_v2_paint_size(&self, ctx: &BuildContext) -> Option<(f32, f32)> {
        let scale = ctx.scale;
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }

        let size = self.computed_size(ctx);
        let width = size.width / scale;
        let height = size.height / scale;
        (width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0)
            .then_some((width, height))
    }
}

impl<E: Element> EventElement for RawSizedBox<E> {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }
}

impl<E: Element> Drawable for RawSizedBox<E> {
    // A fixed box lays its child out from the context and its own size.
    fn reusable_walk(&self) -> bool {
        true
    }

    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.computed_size(ctx))
    }

    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.bounds.adopt(source);
    }

    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("SizedBox")
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        if ctx.scale.is_finite() && ctx.scale > 0.0 {
            let size = self.computed_size(ctx);
            self.bounds
                .measure(&ctx.canvas, ctx.scale, size.width, size.height);
        }
    }

    fn update(&self, ctx: &BuildContext) {
        self.sync_paint_geometry(ctx);
        let size = self.computed_size(ctx);
        let width = size.width;
        let height = size.height;

        let mut child_ctx = ctx.clone();
        child_ctx.parent_size = ResolvedSize { width, height };
        child_ctx.box_constraint.max_width = width;
        child_ctx.box_constraint.max_height = height;
        self.child.update(&child_ctx);
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        self.local_v2_paint_size(ctx).is_some()
    }

    fn paint(&self, ctx: &BuildContext) {
        let (width, height) = self
            .local_v2_paint_size(ctx)
            .expect("SizedBox v2 support must be checked before painting");
        let canvas = aimer_canvas::Canvas::of(ctx);

        let (red, green, blue, alpha) = self.color.to_rgba();
        if alpha != 0 {
            // SizedBox layout sizes are device-scaled; v2 commands use local logical pixels.
            canvas.fill_rect(
                Rect::new(0.0, 0.0, width, height),
                [red, green, blue, alpha],
            );
        }
        canvas.finish();
    }
}

impl<E: Element> VisitorElement for RawSizedBox<E> {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(&self.child);
    }
}

impl<E: Element + 'static> Element for RawSizedBox<E> {
    #[cfg(debug_assertions)]
    fn inspect(&self, properties: &mut aimer_widget::InspectProperties) {
        for (name, length) in [("width", self.width), ("height", self.height)] {
            if length != Dimension::Auto {
                properties.length(name, length);
            }
        }
        if self.color.to_rgba().3 != 0 {
            properties.color("color", self.color);
        }
    }

    fn name(&self) -> &'static str {
        self.debug_name
    }
}

impl<E: Element> LayoutElement for RawSizedBox<E> {
    fn size(&self) -> Option<Size> {
        match (self.width, self.height) {
            (Dimension::Px(w), Dimension::Px(h)) => Some(Size {
                width: Dimension::Px(w),
                height: Dimension::Px(h),
            }),
            _ => None,
        }
    }

    fn is_layout_stable(&self) -> bool {
        matches!(
            (self.width, self.height),
            (Dimension::Px(_), Dimension::Px(_))
        )
    }

    /// Only an automatic axis asks the child.
    #[inline]
    fn is_relayout_boundary(&self) -> bool {
        !matches!(self.width, Dimension::Auto) && !matches!(self.height, Dimension::Auto)
    }

    #[inline]
    fn invalidate_own_layout(&self) {
        self.cache.invalidate();
        // An erased child retires its own; a concrete one has no node to.
        self.child.invalidate_own_layout();
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let scale_bits = ctx.scale.to_bits();
        if let Some(cached) = self.cache.get_computed(ctx.box_constraint, scale_bits) {
            return cached;
        }

        let scale = ctx.scale;

        let mut child_ctx = ctx.clone();

        child_ctx.box_constraint.max_width =
            self.width.resolve(ctx.box_constraint.max_width, scale);
        child_ctx.box_constraint.max_height =
            self.height.resolve(ctx.box_constraint.max_height, scale);

        let width = match self.width {
            Dimension::Px(w) => w * scale,
            Dimension::Percent(p) => ctx.box_constraint.max_width * (p / 100.0),
            Dimension::Auto => self.child.computed_size(&child_ctx).width,
        };

        let height = match self.height {
            Dimension::Px(h) => h * scale,
            Dimension::Percent(p) => ctx.box_constraint.max_height * (p / 100.0),
            Dimension::Auto => self.child.computed_size(&child_ctx).height,
        };

        let result = ResolvedSize { width, height };
        self.cache
            .set_computed(ctx.box_constraint, scale_bits, result);
        result
    }

    fn get_size_from_child(&self) -> Option<Size> {
        let mut size = self.child.get_size_from_child().unwrap_or_default();
        if let Dimension::Px(_) = self.width {
            size.width = self.width;
        }
        if let Dimension::Px(_) = self.height {
            size.height = self.height;
        }
        Some(size)
    }

    fn invalidate_layout(&self) {
        self.cache.invalidate();
        self.child.invalidate_layout();
    }

    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        // These bounds follow paint transforms such as scroll offsets, so the
        // cached event index keeps the box as a candidate and dispatch checks
        // the live ones.
        None
    }

    /// The box itself, grown to take in whatever its child reaches outside it,
    /// which would otherwise be out of the pointer's reach.
    ///
    /// `None` until the box has been drawn once.
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        with_child_reach(&self.bounds, &self.child)
    }
}

/// A box's own bounds, grown to take in whatever its child reaches outside them.
pub(super) fn with_child_reach(
    bounds: &InteractionBounds,
    child: &impl LayoutElement,
) -> Option<(Vec2d, Vec2d)> {
    let (start, end) = bounds.pos_start_end()?;
    let Some((child_start, child_end)) = child.pos_start_end() else {
        return Some((start, end));
    };
    Some((
        Vec2d {
            x: start.x.min(child_start.x),
            y: start.y.min(child_start.y),
        },
        Vec2d {
            x: end.x.max(child_end.x),
            y: end.y.max(child_end.y),
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use aimer_color::prelude::Color;
    use aimer_cupid::draw_cmd::{
        DrawCommand, Rect as RenderRect, RenderPaintSource, RenderTree,
    };
    use aimer_widget::base::WindowHandle;
    use aimer_widget::{Drawable, EventElement, EventTreeRole, Rebuildable, VisitorElement};

    struct FixedChild;

    impl Drawable for FixedChild {
        fn update(&self, _ctx: &BuildContext) {}
    }

    struct DrawChild {
        draws: Rc<Cell<usize>>,
    }

    impl Drawable for DrawChild {
        fn update(&self, _ctx: &BuildContext) {
            self.draws.set(self.draws.get() + 1);
        }
    }

    impl EventElement for DrawChild {}
    impl Rebuildable for DrawChild {}

    impl VisitorElement for DrawChild {}

    impl Element for DrawChild {
        fn name(&self) -> &'static str {
            "DrawChild"
        }
    }

    impl LayoutElement for DrawChild {
        fn size(&self) -> Option<Size> {
            Some(Size {
                width: Dimension::Px(24.0),
                height: Dimension::Px(12.0),
            })
        }
    }

    impl Widget for DrawChild {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            Element::boxed(self)
        }
    }

    impl EventElement for FixedChild {}
    impl Rebuildable for FixedChild {}

    impl VisitorElement for FixedChild {}

    impl Element for FixedChild {
        fn name(&self) -> &'static str {
            "FixedChild"
        }
    }

    impl LayoutElement for FixedChild {
        fn size(&self) -> Option<Size> {
            Some(Size {
                width: Dimension::Px(24.0),
                height: Dimension::Px(12.0),
            })
        }
    }

    impl Widget for FixedChild {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            Element::boxed(self)
        }
    }

    fn context() -> BuildContext<'static> {
        context_with_scale(1.0)
    }

    fn context_with_scale(scale: f32) -> BuildContext<'static> {
        let canvas = {
            let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
            aimer_canvas::FrameCanvas::new(inner)
        };
        BuildContext::new(
            canvas,
            ResolvedSize::default(),
            scale,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(Default::default(), f64::from(scale)),
            tokio::runtime::Handle::current(),
        )
    }

    #[tokio::test]
    async fn sized_box_without_explicit_dimensions_uses_child_size() {
        let ctx = context();
        let element = SizedBox::new().child(FixedChild).to_element(&ctx);

        assert_eq!(
            element.computed_size(&ctx),
            ResolvedSize {
                width: 24.0,
                height: 12.0,
            }
        );
    }

    #[tokio::test]
    async fn sized_box_draws_its_child() {
        let draws = Rc::new(Cell::new(0));
        let ctx = context();
        let element = SizedBox::new()
            .child(DrawChild {
                draws: draws.clone(),
            })
            .to_element(&ctx);

        element.update(&ctx);

        assert_eq!(draws.get(), 1);
    }

    #[tokio::test]
    async fn sized_box_background_records_and_invalidates_only_its_local_v2_list() {
        let ctx = context_with_scale(2.0);
        let background = SizedBox::new()
            .width(24.0)
            .height(12.0)
            .color(Color::RED)
            .to_element(&ctx);
        let sibling = SizedBox::new()
            .width(16.0)
            .height(10.0)
            .color(Color::BLUE)
            .to_element(&ctx);
        let background_id = background.id();
        let sibling_id = sibling.id();
        let tree = RenderTree::new();
        let background_node = tree
            .add_root(RenderRect::new(0.0, 0.0, 24.0, 12.0))
            .unwrap();
        let sibling_node = tree
            .add_root(RenderRect::new(40.0, 0.0, 16.0, 10.0))
            .unwrap();
        let element_nodes = Rc::new([
            (background_id, background_node),
            (sibling_id, sibling_node),
        ]
        .into_iter()
        .collect::<aimer_widget::ElementNodeMap>());

        ctx.canvas.begin_frame();
        aimer_widget::begin_paint_frame(100, 80);
        aimer_widget::with_v2_render_tree_context(
            tree.clone(),
            element_nodes.clone(),
            Some(background_id),
            || {
                background.update(&ctx);
                sibling.update(&ctx);
            },
        );

        let background_commands = tree.draw_list_snapshot(background_node).unwrap();
        let sibling_commands = tree.draw_list_snapshot(sibling_node).unwrap();
        assert_eq!(background_commands.revision, 1);
        assert_eq!(sibling_commands.revision, 1);
        assert!(matches!(
            background_commands.commands.as_ref(),
            [DrawCommand::FillRect { rect, color, .. }]
                if *rect == RenderRect::new(0.0, 0.0, 24.0, 12.0)
                    && (color.r, color.g, color.b, color.a) == (255, 0, 0, 255)
        ));
        assert_eq!(
            tree.paint_source(background_node).unwrap(),
            RenderPaintSource::LocalV2
        );

        tree.take_damage();
        tree.invalidate_paint(background_node).unwrap();
        ctx.canvas.begin_frame();
        aimer_widget::begin_paint_frame(100, 80);
        aimer_widget::with_v2_render_tree_context(tree.clone(), element_nodes, None, || {
            background.update(&ctx);
            sibling.update(&ctx);
        });

        assert_eq!(tree.draw_list_revision(background_node).unwrap(), 2);
        assert_eq!(tree.draw_list_revision(sibling_node).unwrap(), 1);
        assert_eq!(
            tree.take_damage(),
            vec![RenderRect::new(0.0, 0.0, 24.0, 12.0)]
        );
    }

    /// A page whose outer box is a `SizedBox` is measured through these bounds,
    /// by the swipe back among others.
    #[tokio::test]
    async fn sized_box_reports_where_it_is_once_drawn() {
        let ctx = context_with_scale(2.0);
        let element = SizedBox::new()
            .width(24.0)
            .height(12.0)
            .to_element(&ctx);
        assert!(element.pos_start_end().is_none());

        ctx.canvas.begin_frame();
        element.update(&ctx);

        let (start, end) = element.pos_start_end().expect("a drawn box has bounds");
        assert_eq!((end.x - start.x, end.y - start.y), (24.0, 12.0));
    }

    #[tokio::test]
    async fn sized_box_keeps_its_layout_bounds_in_indexed_event_routing() {
        let ctx = context();
        let element = SizedBox::new().child(FixedChild).to_element(&ctx);

        assert_eq!(element.event_tree_role(), EventTreeRole::IndexedTarget);
    }

    #[cfg(debug_assertions)]
    /// What the elements under `element` say of themselves.
    fn said(element: &aimer_widget::AnyElement) -> Vec<(String, String)> {
        aimer_widget::inspect::collect_inspect_tree(&**element, &mut |_, _| None)
            .nodes
            .into_iter()
            .flat_map(|node| node.properties)
            .filter(|(name, _)| name != "source")
            .collect()
    }

    #[cfg(debug_assertions)]
    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    }

    #[cfg(debug_assertions)]
    fn source(element: &aimer_widget::AnyElement) -> Option<String> {
        let mut properties = aimer_widget::InspectProperties::default();
        element.inspect(&mut properties);
        properties.entries().iter().find(|(name, _)| name == "source").map(|(_, place)| place.clone())
    }

    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn a_sized_box_says_where_it_was_created() {
        let (sized_box, line) = (SizedBox::new(), line!());

        let element = sized_box.width(8).child(FixedChild).to_element(&context());

        assert_eq!(source(&element), Some(format!("{}:{line}", file!())));
    }

    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn a_sized_box_says_the_size_and_color_it_was_given() {
        let element = SizedBox::new()
            .width(8)
            .height(Dimension::Percent(50.0))
            .color(Color::Rgb(1, 2, 3))
            .to_element(&context());
        assert_eq!(said(&element), pairs(&[("width", "8px"), ("height", "50%"), ("color", "#010203")]));
        assert_eq!(said(&SizedBox::new().to_element(&context())), []);
    }
}


#[cfg(test)]
mod hash_tests {
    use aimer_widget::base::Color;
    use aimer_widget::{AnyElement, ContentHash, Widget};
    use aimer_widget::base::BuildContext;

    use super::SizedBox;

    fn hash_of(widget: impl Widget + 'static) -> Option<ContentHash> {
        Widget::hash(&widget)
    }

    /// A widget that cannot be hashed, as one holding a closure would be.
    struct Unhashable;

    impl Widget for Unhashable {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            unreachable!("the hash tests never build elements")
        }
    }

    #[test]
    fn a_box_has_a_hash_and_equal_boxes_share_it() {
        let hash = hash_of(SizedBox::new().width(10.0).height(20.0));
        assert!(hash.is_some(), "a box must be hashable");
        assert_eq!(hash, hash_of(SizedBox::new().width(10.0).height(20.0)));
    }

    #[test]
    fn every_field_changes_the_hash() {
        let base = hash_of(SizedBox::new().width(10.0).height(20.0));
        let changed = [
            hash_of(SizedBox::new().width(11.0).height(20.0)),
            hash_of(SizedBox::new().width(10.0).height(21.0)),
            hash_of(SizedBox::new().width(10.0).height(20.0).color(Color::RED)),
            // The same number under another unit is another size.
            hash_of(SizedBox::new().width(aimer_attribute::Dimension::Percent(10.0)).height(20.0)),
            hash_of(SizedBox::new().width(10.0).height(20.0).child(SizedBox::new())),
        ];
        for (index, hash) in changed.iter().enumerate() {
            assert!(hash.is_some(), "variant {index} has no hash");
            assert_ne!(*hash, base, "variant {index} left the hash unchanged");
        }
    }

    #[test]
    fn the_childs_hash_is_part_of_the_boxs() {
        let a = hash_of(SizedBox::new().child(SizedBox::new().width(1.0)));
        let b = hash_of(SizedBox::new().child(SizedBox::new().width(2.0)));
        assert!(a.is_some() && b.is_some());
        assert_ne!(a, b);
    }

    #[test]
    fn a_child_without_a_hash_leaves_the_box_without_one() {
        assert_eq!(hash_of(SizedBox::new().child(Unhashable)), None);
    }

    /// A box and a different widget over the same child must not agree.
    #[test]
    fn the_same_child_under_another_widget_type_differs() {
        use crate::{Center, Padding};
        let child = || SizedBox::new().width(5.0);
        assert_ne!(hash_of(Center::new().child(child())), hash_of(SizedBox::new().child(child())));
        let _ = Padding::new();
    }
}
