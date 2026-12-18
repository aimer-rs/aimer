use aimer_attribute::{Dimension, ResolvedSize, Size, Vec2d};

use crate::base::BuildContext;
use crate::components::element::VisitorElement;

/// The sizing and placement half of an element.
///
/// Layout in Aimer is constraint-driven: a parent gives each child a
/// [`BuildContext`] whose `box_constraint` and `parent_size` describe the room
/// available, and the child answers with a [`ResolvedSize`]. This trait is how
/// an element answers.
///
/// Every method has a default, so a purely decorative element can implement it
/// with an empty `impl`. The defaults resolve the element's declared
/// [`size`](LayoutElement::size) against the constraint and fall back to the
/// parent's size when none is declared. An element with real layout work (a
/// flex container, a scroll view) overrides
/// [`computed_size`](LayoutElement::computed_size) or
/// [`layout`](LayoutElement::layout).
///
/// Measuring can be expensive, so containers cache what they measure. An
/// element whose size can change must say so by being invalidated
/// ([`invalidate_layout`](LayoutElement::invalidate_layout)); one whose size
/// provably cannot opts in to retention with
/// [`is_layout_stable`](LayoutElement::is_layout_stable).
pub trait LayoutElement: VisitorElement {
    /// Returning the position of the element inside their parent
    fn pos(&self) -> Option<Vec2d> {
        None
    }

    /// size of the element
    fn size(&self) -> Option<Size> {
        None
    }

    /// Lays the element out under `ctx` and returns the size it occupies.
    ///
    /// This is the entry point a parent calls on each child. The default
    /// returns [`computed_size`](LayoutElement::computed_size); override this
    /// instead when laying out has effects beyond measuring, such as placing
    /// the element's own children.
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.computed_size(ctx)
    }

    /// calculate the size after apply layout
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.size()
            .map(|s| {
                s.resolve(
                    &ResolvedSize {
                        width: ctx.box_constraint.max_width,
                        height: ctx.box_constraint.max_height,
                    },
                    ctx.scale,
                )
            })
            .unwrap_or(ctx.parent_size)
    }

    /// i don't know why this appear here :) just for the shorter ?
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.computed_size(ctx)
    }

    /// get the layer of the element (used for z-index ordering)
    fn layer(&self) -> u32 {
        0
    }

    /// The flex factor of this element when it lives inside a flex container
    /// (`Row`, `Column`, `Flex`).
    ///
    /// Returning `Some(factor)` marks the element as *flexible*: the flex
    /// parent gives it a share of the remaining main-axis space
    /// proportional to `factor` (see `Expanded`). Regular elements return
    /// `None` and are laid out according to their own size.
    fn flex(&self) -> Option<f32> {
        None
    }

    /// Whether this element stands for no content at all, as the one an
    /// [`Option`] widget builds for `None` does.
    ///
    /// A container that spaces its children (`Row`, `Column`, `Flex`) gives an
    /// absent child no slot: it adds no gap and is not counted when
    /// justification hands out free space. This is not the same as measuring
    /// nothing, since an empty box of zero size keeps its slot.
    ///
    /// # Invariants
    ///
    /// An element returning `true` must also report a zero
    /// [`computed_size`](LayoutElement::computed_size); containers ask only
    /// those children. A wrapper that adds nothing of its own to layout must
    /// forward its child's answer.
    #[inline]
    fn is_absent(&self) -> bool {
        false
    }

    /// Returns whether this element's resolved size is independent of its
    /// descendants and runtime state for the same constraint and scale.
    ///
    /// Layout containers use this opt-in to retain a measured child size when
    /// an unrelated generated subtree advances the global element-tree
    /// generation. Implementations must return `true` only when the answer to
    /// [`LayoutElement::computed_size`] cannot change without replacing the
    /// element itself.
    #[inline]
    fn is_layout_stable(&self) -> bool {
        false
    }

    /// Returns whether this element sizes itself without asking any descendant.
    ///
    /// A relayout boundary answers [`computed_size`](LayoutElement::computed_size)
    /// and [`content_size`](LayoutElement::content_size) from its own
    /// configuration, the constraint and the scale alone, so a subtree replaced
    /// below it cannot change what its ancestors measured: the retirement of
    /// measurements that a [`rebuild_layout_root`](crate::rebuild_layout_root)
    /// pass carries up the tree stops here.
    ///
    /// Unlike [`is_layout_stable`](LayoutElement::is_layout_stable), which may
    /// depend on a child that vouches for itself, this must hold whatever the
    /// descendants are. A wrapper that adds nothing of its own to layout must
    /// return `false`.
    #[inline]
    fn is_relayout_boundary(&self) -> bool {
        false
    }

    /// Whether this element sticks to the edge of a scroll viewport.
    ///
    /// A sticky element is laid out in normal flow but painted shifted, so its
    /// natural slot can be outside the area a container paints while the shifted
    /// element is inside it. A container that skips children outside its visible
    /// window must still visit a sticky one, or it would vanish exactly when it
    /// has something to do. A wrapper that adds nothing of its own to layout and
    /// paint must forward its child's answer.
    #[inline]
    fn is_sticky(&self) -> bool {
        false
    }

    /// How far a sticky element is painted from its slot in `ctx`, in physical
    /// pixels; `(0, 0)` for an element that is not
    /// [sticky](LayoutElement::is_sticky) or has nothing to stick to.
    ///
    /// `ctx` is the context the container laid the element out in, its slot's.
    /// A container that places the element's render node adds this to the slot's
    /// position, so the node is where the element shows: a node left at its slot
    /// would be clipped away with the slot while its content is on screen.
    #[inline]
    fn sticky_offset(&self, _ctx: &BuildContext) -> (f32, f32) {
        (0.0, 0.0)
    }

    /// Drops the measurements this element memoized of its own descendants.
    ///
    /// Called on each ancestor of a subtree replaced during a
    /// [`rebuild_layout_root`](crate::rebuild_layout_root) pass, as the pass
    /// returns through it. An element whose cache is
    /// [scoped](crate::LayoutCache::scoped) must clear it here, together with
    /// any other memo of what its children measured, and forward the call to a
    /// child it holds as a concrete element rather than an erased one. Only this
    /// element is concerned: erased children clear themselves.
    ///
    /// The default does nothing, which is right for an element that memoizes
    /// nothing or keys its memos by [`element_tree_generation`](crate::element_tree_generation).
    #[inline]
    fn invalidate_own_layout(&self) {}

    /// get the size from the child when parent has no size explicit
    fn get_size_from_child(&self) -> Option<Size> {
        if let Some(s) = self.size() {
            return Some(s);
        }

        let mut result_w = Dimension::Auto;
        let mut result_h = Dimension::Auto;
        let mut found = false;

        self.visit_children(&mut |item| {
            if let Some(child_size) = item.size().or_else(|| item.get_size_from_child()) {
                // For Px values, take the max; otherwise keep what we have
                result_w = match (result_w, child_size.width) {
                    (Dimension::Px(a), Dimension::Px(b)) => Dimension::Px(a.max(b)),
                    (Dimension::Auto, w) => w,
                    (w, _) => w,
                };
                result_h = match (result_h, child_size.height) {
                    (Dimension::Px(a), Dimension::Px(b)) => Dimension::Px(a.max(b)),
                    (Dimension::Auto, h) => h,
                    (h, _) => h,
                };
                found = true;
            }
        });

        if found {
            Some(Size {
                width: result_w,
                height: result_h,
            })
        } else {
            None
        }
    }

    /// Invalidate cached layout data for this element and all children.
    /// Called at the start of each frame to ensure fresh layout.
    fn invalidate_layout(&self) {
        self.visit_children(&mut |child| {
            child.invalidate_layout();
        });
    }

    /// Returns the element's top-left and bottom-right corners, from its
    /// declared [`pos`](LayoutElement::pos) and [`size`](LayoutElement::size).
    ///
    /// `None` when either is missing. Only a fixed (`Px`) dimension contributes
    /// to the extent: an `Auto` or relative dimension counts as zero here, since
    /// resolving it needs a constraint this method does not have.
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        if self.size().is_none() || self.pos().is_none() {
            return None;
        }
        let start = self.pos().unwrap();
        let size = self.size().unwrap();
        let resolved = ResolvedSize {
            width: match size.width {
                Dimension::Px(v) => v,
                _ => 0.0,
            },
            height: match size.height {
                Dimension::Px(v) => v,
                _ => 0.0,
            },
        };
        let end = start.get_end(resolved);
        Some((start, end))
    }

    /// Returns stable bounds that the sparse event tree can cache for this
    /// element. The default uses [`Self::pos_start_end`]. Return `None` when
    /// screen-space bounds can move during painting without invalidating
    /// layout; the event tree will retain the target as a candidate and live
    /// hit testing can still reject events during dispatch.
    #[inline]
    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        self.pos_start_end()
    }
    // fn layer(&self) -> u32;
}
