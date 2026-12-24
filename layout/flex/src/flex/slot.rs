//! The context a flex lays out and draws one child in.
//!
//! A child is measured against the flex's whole extent across its direction (the
//! width of a column, the height of a row) and then drawn with its measured size
//! as its room. A child that sizes itself from its room, as a percentage does,
//! would take its share a second time there. So a child that would come out
//! another size across that direction is given the extent it was measured in.
//! Along the flex's direction the slot always stands.

use std::cell::RefCell;
use std::collections::HashMap;

use aimer_attribute::BoxConstraint;
use aimer_widget::base::{BuildContext, ResolvedSize};
use aimer_widget::{Element, ElementId};

/// Sizes this close, in device pixels, are the same size.
const SAME_SIZE: f32 = 0.5;

/// How many answers are kept before starting over, so that a long list scrolled
/// from end to end does not keep one for every row it ever showed.
const REMEMBERED: usize = 1024;

/// What an answer was worked out from. Any of it changing asks again.
#[derive(Clone, Copy, PartialEq)]
struct Asked {
    generation: u64,
    size: ResolvedSize,
    extent: f32,
}

/// Which children of one flex need its extent as their room.
///
/// Finding out means measuring the child in its slot. The answer is kept, since
/// the same child is placed several times a frame, and measuring one that does
/// use its room alternates with measuring it in the extent, which its own cache
/// cannot hold both of.
#[derive(Default)]
pub(crate) struct SlotMemo(RefCell<HashMap<ElementId, (Asked, bool)>>);

impl SlotMemo {
    /// The context for a child of size `size` inside the flex laid out in `ctx`,
    /// where `is_row` says which way the flex runs.
    #[inline]
    pub(crate) fn context<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        size: ResolvedSize,
        is_row: bool,
    ) -> BuildContext<'a> {
        let mut slot = ctx.clone();
        slot.parent_size = size;
        slot.box_constraint = BoxConstraint {
            min_width: 0.0,
            min_height: 0.0,
            max_width: size.width,
            max_height: size.height,
        };

        let (across, extent) = if is_row {
            (size.height, ctx.box_constraint.max_height)
        } else {
            (size.width, ctx.box_constraint.max_width)
        };
        // A child as large as the extent already has it as its room.
        if across != extent && self.needs_extent(&slot, child, size, extent, is_row) {
            if is_row {
                slot.box_constraint.max_height = extent;
            } else {
                slot.box_constraint.max_width = extent;
            }
        }
        slot
    }

    fn needs_extent(
        &self,
        slot: &BuildContext,
        child: &dyn Element,
        size: ResolvedSize,
        extent: f32,
        is_row: bool,
    ) -> bool {
        let id = child.id();
        let asked = Asked {
            generation: child.subtree_generation(),
            size,
            extent,
        };
        if let Some(&(before, answer)) = self.0.borrow().get(&id)
            && before == asked
        {
            return answer;
        }
        // Not borrowed while the child is measured: it may be another flex.
        let again = child.computed_size(slot);
        let (again, across) = if is_row {
            (again.height, size.height)
        } else {
            (again.width, size.width)
        };
        let answer = (again - across).abs() * slot.device_scale > SAME_SIZE;
        let mut answers = self.0.borrow_mut();
        if answers.len() >= REMEMBERED {
            answers.clear();
        }
        answers.insert(id, (asked, answer));
        answer
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use aimer_widget::base::{BuildContext, ResolvedSize};
    use aimer_widget::{AnyElement, Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement};

    use crate::flex::raw_flex::RawFlex;
    use crate::flex::slot::SlotMemo;
    use crate::flex::test_support::dummy_build_context;
    use crate::flex::{FlexDirection, OverflowBehavior};

    /// A fixed length, or a share of the room, as a percentage size is.
    #[derive(Clone, Copy)]
    enum Length {
        Fixed(f32),
        Share(f32),
    }

    impl Length {
        fn within(self, room: f32) -> f32 {
            match self {
                Length::Fixed(value) => value,
                Length::Share(share) => room * share,
            }
        }
    }

    /// What a child was last drawn at: its size, and the room it was given.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct Drawn {
        size: (f32, f32),
        room: (f32, f32),
    }

    struct Probe {
        width: Length,
        height: Length,
        drawn: Rc<Cell<Drawn>>,
    }

    impl Drawable for Probe {
        fn update(&self, ctx: &BuildContext) {
            let size = self.computed_size(ctx);
            self.drawn.set(Drawn {
                size: (size.width, size.height),
                room: (ctx.box_constraint.max_width, ctx.box_constraint.max_height),
            });
        }
    }
    impl EventElement for Probe {}
    impl Rebuildable for Probe {}
    impl VisitorElement for Probe {}
    impl Element for Probe {
        fn name(&self) -> &'static str {
            "Probe"
        }
    }
    impl LayoutElement for Probe {
        fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
            ResolvedSize {
                width: self.width.within(ctx.box_constraint.max_width),
                height: self.height.within(ctx.box_constraint.max_height),
            }
        }
    }

    /// A leaf 30 by 10 that counts how often it is measured.
    struct Counted(Rc<Cell<usize>>);

    impl Drawable for Counted {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl EventElement for Counted {}
    impl Rebuildable for Counted {}
    impl VisitorElement for Counted {}
    impl Element for Counted {
        fn name(&self) -> &'static str {
            "Counted"
        }
    }
    impl LayoutElement for Counted {
        fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
            self.0.set(self.0.get() + 1);
            ResolvedSize {
                width: 30.0,
                height: 10.0,
            }
        }
    }

    /// Draws one child in an 800 by 600 flex, and reports how it was drawn, both
    /// by a full draw and by what the render tree is handed.
    fn draw(
        direction: FlexDirection,
        overflow: OverflowBehavior,
        width: Length,
        height: Length,
    ) -> (Drawn, (f32, f32)) {
        let drawn = Rc::new(Cell::new(Drawn::default()));
        let child: AnyElement = Element::boxed(Probe {
            width,
            height,
            drawn: drawn.clone(),
        });
        let mut flex = RawFlex::new(direction, vec![child], "Flex");
        flex.overflow_behavior = overflow;
        let ctx = dummy_build_context(800.0, 600.0, None);

        ctx.canvas.begin_frame();
        flex.update(&ctx);

        let mut retained = (0.0, 0.0);
        flex.visit_children(&mut |child| {
            let slot = flex
                .child_context_at(&ctx, child, 0)
                .expect("a child of the flex has a context");
            let size = child.computed_size(&slot);
            retained = (size.width, size.height);
        });
        (drawn.get(), retained)
    }

    use Length::{Fixed, Share};

    #[tokio::test]
    async fn a_child_placed_again_is_not_measured_again_to_find_its_room() {
        let ctx = dummy_build_context(800.0, 600.0, None);
        let measured = Rc::new(Cell::new(0));
        let child: AnyElement = Element::boxed(Counted(measured.clone()));
        let memo = SlotMemo::default();
        let size = ResolvedSize {
            width: 30.0,
            height: 10.0,
        };

        for _ in 0..5 {
            memo.context(&ctx, child.as_ref(), size, false);
        }
        assert_eq!(measured.get(), 1);

        let resized = ResolvedSize {
            width: 40.0,
            height: 10.0,
        };
        let slot = memo.context(&ctx, child.as_ref(), resized, false);
        assert_eq!(measured.get(), 2);
        // It stays 30 wide in a slot 40 wide, so it is given the extent.
        assert_eq!(slot.box_constraint.max_width, 800.0);
    }

    #[tokio::test]
    async fn a_share_of_a_columns_width_is_taken_once() {
        let (drawn, retained) = draw(
            FlexDirection::Column,
            OverflowBehavior::default(),
            Share(0.5),
            Fixed(10.0),
        );

        assert_eq!(drawn.size, (400.0, 10.0));
        assert_eq!(retained, (400.0, 10.0));
    }

    #[tokio::test]
    async fn a_share_of_a_rows_height_is_taken_once() {
        let (drawn, retained) = draw(FlexDirection::Row, OverflowBehavior::default(), Fixed(10.0), Share(0.5));

        assert_eq!(drawn.size, (10.0, 300.0));
        assert_eq!(retained, (10.0, 300.0));
    }

    #[tokio::test]
    async fn a_share_across_a_wrapping_row_is_taken_once() {
        let (drawn, retained) = draw(FlexDirection::Row, OverflowBehavior::Wrap, Fixed(10.0), Share(0.5));

        assert_eq!(drawn.size, (10.0, 300.0));
        assert_eq!(retained, (10.0, 300.0));
    }

    #[tokio::test]
    async fn a_child_of_a_fixed_size_is_given_its_slot_as_its_room() {
        for direction in [FlexDirection::Column, FlexDirection::Row] {
            let (drawn, retained) = draw(direction, OverflowBehavior::default(), Fixed(30.0), Fixed(10.0));

            assert_eq!(
                drawn,
                Drawn {
                    size: (30.0, 10.0),
                    room: (30.0, 10.0)
                }
            );
            assert_eq!(retained, (30.0, 10.0));
        }
    }
}
