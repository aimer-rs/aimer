//! A drag that resizes the box retires what the elements above it measured,
//! and nothing else.

use aimer_widget::{
    AnyElement, LayoutCache, layout_invalidation_generation, layout_reset_generation,
    rebuild_layout_root,
};

use super::*;

/// A parent that memoizes the sum of its children's widths in a scoped cache
/// and counts how often it really measured.
struct Row {
    children: Vec<AnyElement>,
    cache: LayoutCache,
    measured: Cell<usize>,
}

impl VisitorElement for Row {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        for child in &self.children {
            visitor(child.as_ref());
        }
    }
}
impl Element for Row {
    fn name(&self) -> &'static str {
        "Row"
    }
}
impl EventElement for Row {}
impl Rebuildable for Row {}
impl Drawable for Row {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for Row {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let scale_bits = ctx.device_scale.to_bits();
        if let Some(cached) = self.cache.get_computed(ctx.box_constraint, scale_bits) {
            return cached;
        }
        self.measured.set(self.measured.get() + 1);
        let width = self
            .children
            .iter()
            .map(|child| child.computed_size(ctx).width)
            .sum();
        let size = ResolvedSize {
            width,
            height: 100.0,
        };
        self.cache.set_computed(ctx.box_constraint, scale_bits, size);
        size
    }

    fn invalidate_own_layout(&self) {
        self.cache.invalidate();
    }
}

fn row(children: Vec<AnyElement>) -> Row {
    Row {
        children,
        cache: LayoutCache::scoped(),
        measured: Cell::new(0),
    }
}

fn context() -> BuildContext<'static> {
    let mut ctx = draw_context(None);
    ctx.box_constraint.max_width = 1000.0;
    ctx.box_constraint.max_height = 1000.0;
    ctx
}

fn drag_wider(element: &dyn Element) {
    let _ = element.on_event(&ElementEvent::PointerDown(mouse_at(198.0, 50.0)));
    let _ = element.on_event(&ElementEvent::PointerMove(mouse_at(238.0, 50.0)));
}

#[tokio::test]
async fn a_drag_retires_what_the_row_above_measured() {
    let ctx = context();
    let row = row(vec![resizable(Callback::default()).boxed()]);
    rebuild_layout_root(&row, &ctx);
    assert_eq!(row.computed_size(&ctx).width, 200.0);

    drag_wider(row.children[0].as_ref());
    rebuild_layout_root(&row, &ctx);

    assert_eq!(row.computed_size(&ctx).width, 240.0);
}

#[tokio::test]
async fn a_drag_retires_nothing_beside_the_box() {
    let ctx = context();
    let beside = row(vec![StubChild.boxed()]);
    let outer = row(vec![resizable(Callback::default()).boxed()]);
    rebuild_layout_root(&outer, &ctx);
    beside.computed_size(&ctx);
    let signal = layout_invalidation_generation();
    let reset = layout_reset_generation();

    drag_wider(outer.children[0].as_ref());
    rebuild_layout_root(&outer, &ctx);
    beside.computed_size(&ctx);

    assert_ne!(layout_invalidation_generation(), signal, "layout changed");
    assert_eq!(layout_reset_generation(), reset, "every measurement was retired");
    assert_eq!(beside.measured.get(), 1, "a row beside the box measured again");
}
