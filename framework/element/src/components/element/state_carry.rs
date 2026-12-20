//! Moves live state from a replaced subtree into the subtree that replaces it.
//!
//! A rebuild produces a fresh subtree. Before it takes the old one's place, the
//! walk here pairs the two and hands over whatever the old elements were
//! holding: the state of stateful elements, and the runtime state other
//! elements keep beside their children.
//!
//! The walk is generic over the elements; what it hands over is reached through
//! [`StateCarrier`], which the layer that defines stateful elements implements.

use std::any::Any;

use super::*;

/// What the positional (unkeyed) walk hands over for a pair of stateful elements.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Carry {
    /// Adopt the live state of every pair that describes the same widget.
    Live,
    /// The old tree was just built from fresh state, so there is no live state in
    /// its unkeyed elements to adopt; see [`carry_candidate_child_state`].
    Candidate,
}

/// The state-owning part of an element, as the state carry sees it.
///
/// Reached through [`Rebuildable::state_carrier`]. Two carriers describe the
/// same state when their name and key agree.
#[doc(hidden)]
pub trait StateCarrier {
    /// The key the state is looked up by wherever it reappears, if it has one.
    fn carrier_key(&self) -> Option<&Key>;

    /// The name of the widget the state belongs to.
    fn carrier_name(&self) -> &'static str;

    /// How many times the state has been updated; the larger one is the newer.
    fn carrier_revision(&self) -> u64;

    /// Takes over the live state of `old`, a carrier of the same kind.
    fn adopt_state_from(&self, old: &dyn StateCarrier, ctx: &BuildContext);

    /// This carrier as the element it is.
    fn as_element(&self) -> &dyn Element;

    /// This carrier as `Any`, so an implementation can reach its concrete type.
    fn as_any(&self) -> &dyn Any;

    /// The old carrier the elements below this one were last carried from, and the tree
    /// generation that happened in, or `None`; see [`carry_state_below_keyed`].
    ///
    /// A carrier that does not remember is carried below every time it is asked to be.
    #[inline]
    fn carried_below_from(&self) -> Option<(usize, u64)> {
        None
    }

    /// Remembers that the elements below this one were carried from `old` during `generation`.
    #[inline]
    fn set_carried_below_from(&self, _old: usize, _generation: u64) {}

    /// The old carrier whose child this one's child was just carried from by the adoption
    /// itself, keyed states included, and the tree generation that happened in, or `None`.
    ///
    /// An adoption that builds the child from the live state carries it from the old child
    /// right away; see [`carry_state_below_keyed`], which then has no keyed states left to
    /// find.
    #[inline]
    fn keyed_carried_below_from(&self) -> Option<(usize, u64)> {
        None
    }

    /// Remembers that the adoption carried the keyed states of the child from `old`.
    #[inline]
    fn set_keyed_carried_below_from(&self, _old: usize, _generation: u64) {}
}

/// If both elements are stateful with the same `debug_name`, adopt
/// the live state from `old` into `new`. This is the rescue path that runs
/// even when the element tree shape changed, it ensures nested stateful
/// widgets (e.g. tab buttons, form inputs) keep their runtime state across
/// a parent rebuild.
///
/// Safe to call on any pair: when both sides aren't matching
/// `StatefulElement`s, it's a no-op.
#[doc(hidden)]
pub fn carry_stateful(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    if !old.is_stateful_element() && !new.is_stateful_element() {
        return;
    }

    let Some(old_ele) = old.state_carrier() else {
        return;
    };
    let Some(new_ele) = new.state_carrier() else {
        return;
    };
    if old_ele.carrier_name() != new_ele.carrier_name()
        || old_ele.carrier_key() != new_ele.carrier_key()
    {
        return;
    }
    new_ele.adopt_state_from(old_ele, ctx);
}

struct KeyedStateIndex<'a> {
    states: HashMap<(&'a Key, &'static str), &'a dyn StateCarrier>,
}

impl<'a> KeyedStateIndex<'a> {
    fn from_subtree(root: &'a dyn Element) -> Self {
        let mut states = HashMap::new();
        Self::index(root, &mut states);
        Self { states }
    }

    /// Adds the keyed states of `element` and everything below it, in preorder.
    ///
    /// Children are visited in place: nothing here needs a list of them, and a
    /// list costs a copy of every node's children for the whole subtree. The state
    /// of the highest revision wins, and of equal ones the first in preorder.
    fn index(
        element: &'a dyn Element,
        states: &mut HashMap<(&'a Key, &'static str), &'a dyn StateCarrier>,
    ) {
        if let Some(stateful) = element.state_carrier()
            && let Some(key) = stateful.carrier_key()
        {
            let identity = (key, stateful.carrier_name());
            let should_replace = states
                .get(&identity)
                .is_none_or(|existing: &&dyn StateCarrier| {
                    existing.carrier_revision() < stateful.carrier_revision()
                });
            if should_replace {
                states.insert(identity, stateful);
            }
        }
        element.structural_children(&mut |child| Self::index(child, states));
    }

    #[inline]
    fn get(&self, key: &Key, debug_name: &'static str) -> Option<&'a dyn StateCarrier> {
        self.states.get(&(key, debug_name)).copied()
    }
}

/// Reports whether two element references name the same element.
///
/// Compares the data addresses only: a retained child is reached through two
/// different proxies, so the vtable halves of the two fat pointers are the ones
/// that may differ while the element behind them is one and the same.
#[inline]
fn same_element(left: &dyn Element, right: &dyn Element) -> bool {
    std::ptr::eq(
        left as *const dyn Element as *const (),
        right as *const dyn Element as *const (),
    ) || crate::components::element::same_retained_child(left, right)
}

/// Recurse into the matched children of an old and new element tree, letting
/// each nested `StatefulElement` carry its runtime state from the old subtree
/// into the new one.
///
/// Children are enumerated through the canonical structural-child accessor so
/// elements such as scrollable containers can expose their layout children
/// even when those children are hidden from event dispatch.
#[doc(hidden)]
pub fn carry_child_state(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    carry_child_state_as(old, new, ctx, Carry::Live);
}

/// [`carry_child_state`] for an `old` tree that was just built from fresh state.
///
/// A stateful element builds its child when it is created, from the state it was
/// created with. When the live state of an older element then replaces that
/// state, the child is built again from the live one, and the two children are
/// paired so that what only the first one holds is not lost.
///
/// The unkeyed stateful elements of the first child hold fresh state, the same
/// fresh state the second child's own elements were just created with, so
/// adopting it changes nothing. Each adoption still builds again and carries
/// again below it, and the real old subtree is walked right after by the caller,
/// which is what carries live state. Doing both made every nested stateful level
/// double the work of the levels beneath it, so this walk leaves those pairs
/// alone.
///
/// Everything else is carried as [`carry_child_state`] does: keyed states, found
/// by key wherever they are, the careful walk below a keyed element (which the
/// collapsed-list tests in `aimer_quiver` depend on), and the runtime state
/// elements keep beside their children.
#[doc(hidden)]
pub fn carry_candidate_child_state(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    carry_child_state_as(old, new, ctx, Carry::Candidate);
}

/// What an adoption that has just built its child from the live state carries into it from
/// the old child: the keyed states, and nothing else.
///
/// The positional carry that follows, which every adoption is followed by, pairs the same two
/// children and hands over the runtime state and the unkeyed states. Doing that here as well
/// walked every adopted subtree one more time, and, for a keyed element, did it without the
/// care [`carry_state_below_keyed`] takes to descend only into pairs that agree on what they
/// are.
#[doc(hidden)]
pub fn carry_candidate_keyed_state(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    if same_element(old, new) {
        return;
    }
    carry_keyed_child_state(old, new, ctx);
}

/// [`carry_child_state`] for a `new` subtree that holds no keyed stateful element.
///
/// The keyed pass looks for the live state of each keyed element of `new`, so over a subtree
/// without one it only walks, once per node, to find nothing. This carries the rest, the
/// positional pairs and the runtime state beside the children, and leaves that walk out.
///
/// The caller must know the precondition: a build that made no keyed element did not put one in
/// `new`, except by placing again a retained one, which is never paired with a different element.
#[doc(hidden)]
pub fn carry_child_state_skipping_keyed(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    if same_element(old, new) {
        return;
    }
    carry_unkeyed_child_state(old, new, ctx, Carry::Live);
}

/// [`carry_candidate_child_state`] for a `new` subtree that holds no keyed stateful element; see
/// [`carry_child_state_skipping_keyed`].
#[doc(hidden)]
pub fn carry_candidate_child_state_skipping_keyed(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    if same_element(old, new) {
        return;
    }
    carry_unkeyed_child_state(old, new, ctx, Carry::Candidate);
}

fn carry_child_state_as(old: &dyn Element, new: &dyn Element, ctx: &BuildContext, carry: Carry) {
    if same_element(old, new) {
        return;
    }
    carry_keyed_child_state(old, new, ctx);
    carry_unkeyed_child_state(old, new, ctx, carry);
}

fn carry_keyed_child_state(old_root: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    new.with_rebuild_context(ctx, &mut |ctx| {
        let mut keyed_states = None;
        carry_keyed_child_state_in_context(old_root, Some(old_root), new, ctx, &mut keyed_states)
    });
}

/// Finds, for every keyed stateful element at or below `new`, the live state it
/// stands for in the subtree of `old_root`, and carries it over.
///
/// `old_hint` is the element at the position of `new` in the old subtree, when
/// the two trees still have the same shape down to here. A rebuild that changed
/// nothing about which keyed elements exist leaves each one where it was, so the
/// element at the same position with the same key is the state to take, and it
/// is found without indexing the old subtree. That index costs a walk of
/// everything below `old_root`, and every keyed element that adopts a state
/// carries the elements below it in turn: the walks added up to the size of
/// each subtree, once for every level of keyed elements above it. The index is
/// built only for a keyed element whose position holds something else, which is
/// one that moved.
fn carry_keyed_child_state_in_context<'a>(
    old_root: &'a dyn Element,
    old_hint: Option<&'a dyn Element>,
    new: &dyn Element,
    ctx: &BuildContext,
    keyed_states: &mut Option<KeyedStateIndex<'a>>,
) {
    if new.is_stateful_element()
        && let Some(new_stateful) = new.state_carrier()
        && let Some(key) = new_stateful.carrier_key()
    {
        let in_place = old_hint.and_then(|hint| hint.state_carrier()).filter(|old| {
            old.carrier_key() == Some(key) && old.carrier_name() == new_stateful.carrier_name()
        });
        let old_stateful = match in_place {
            Some(old_stateful) => Some(old_stateful),
            None => keyed_states
                .get_or_insert_with(|| KeyedStateIndex::from_subtree(old_root))
                .get(key, new_stateful.carrier_name()),
        };
        if let Some(old_stateful) = old_stateful
            && old_stateful.carrier_revision() >= new_stateful.carrier_revision()
        {
            new_stateful.adopt_state_from(old_stateful, ctx);
            carry_state_below_keyed(old_stateful, new_stateful, ctx);
        }
        return;
    }

    // The old children are listed only when there is an old element at this
    // position to take them from, and then only to pair them by position.
    let old_children = old_hint
        .filter(|hint| identities_are_compatible(*hint, new))
        .map(ChildList::of);
    let mut position = 0;
    // Children are visited in place: the carry changes what is below a child, never
    // the list this element keeps of them, and a copy of that list is a cost of
    // every node of the walk.
    new.structural_children(&mut |child| {
        let hint = old_children
            .as_ref()
            .and_then(|children| children.get(position));
        position += 1;
        // A descendant may publish inherited state (for example, a provider).
        // Keep entering each element's rebuild scope while sharing the keyed
        // index, otherwise a keyed state rebuild can see the bare frame context.
        child.with_rebuild_context(ctx, &mut |ctx| {
            carry_keyed_child_state_in_context(old_root, hint, child, ctx, keyed_states);
        });
    });
}

/// Hands the subtree below a keyed stateful element over to the element that
/// replaced it.
///
/// A keyed element keeps its own state wherever it reappears, it is looked up
/// by key, not by position, but the subtree it rebuilds from that state is
/// constructed anew, and everything below it is ordinary unkeyed state: a
/// request an `AsyncBuilder` already completed, a scroll offset, an animation
/// halfway through. Without this hand-over all of it starts over whenever an
/// ancestor rebuilds, which for a route transition wrapping a page means every
/// tick of an unrelated animation above it.
///
/// Unlike the walk below an unkeyed element, this one cannot assume the two
/// subtrees line up. A keyed element deliberately outlives changes to what it
/// contains, one route transition keeps its identity while the page inside it
/// is replaced, so a pair is only descended into once both sides agree on what
/// they are. Everything else keeps the state it was built with, which is how a
/// navigation still gets its new page.
///
/// Keys nested below this one are resolved first, and by key rather than by
/// position: the walk that follows deliberately steps over keyed elements, and
/// the pass that would otherwise claim them stopped at this element. A section
/// that names itself inside a page inside a keyed route transition, the shape
/// `website/src/screen/home_screen.rs` builds, would otherwise be the one
/// thing an ancestor's rebuild resets.
fn carry_state_below_keyed(old: &dyn StateCarrier, new: &dyn StateCarrier, ctx: &BuildContext) {
    if std::ptr::eq(
        old as *const dyn StateCarrier as *const (),
        new as *const dyn StateCarrier as *const (),
    ) {
        return;
    }
    // A keyed element inside what was just carried is reached again by the walk of every
    // keyed element above it, as the pair it already is. Carrying that pair a second time
    // changes nothing, since the lookups only look below `old`, but each level of keyed
    // elements did it for the levels below, and the walks grew with the square of the depth.
    // The memory is good for one generation of the tree, so a later rebuild carries again.
    let pair = (
        old as *const dyn StateCarrier as *const () as usize,
        element_tree_generation(),
    );
    if new.carried_below_from() == Some(pair) {
        return;
    }
    new.set_carried_below_from(pair.0, pair.1);
    let keyed_already_carried = new.keyed_carried_below_from() == Some(pair);
    let (old, new) = (old.as_element(), new.as_element());

    // The adoption that built this element's child from the live state has already carried
    // the keyed states of that child from the old one, pair for pair, and what this pass
    // would look for again is found already.
    if keyed_already_carried {
        carry_matching_child_state(old, new, ctx);
        return;
    }

    let mut keyed_states = None;
    let old_children = ChildList::of(old);
    let mut position = 0;
    new.structural_children(&mut |child| {
        let hint = old_children.get(position);
        position += 1;
        child.with_rebuild_context(ctx, &mut |ctx| {
            carry_keyed_child_state_in_context(old, hint, child, ctx, &mut keyed_states);
        });
    });

    carry_matching_child_state(old, new, ctx);
}

/// Pairs the children of `old` and `new` by position and hands over the state of
/// every pair that describes the same widget.
fn carry_matching_child_state(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    let old_children = ChildList::of(old);
    if old_children.is_empty() {
        return;
    }

    // Paired by position; the new side is visited in place and stops pairing once
    // the old side has no child left.
    let mut index = 0;
    new.structural_children(&mut |new_child| {
        if let Some(old_child) = old_children.get(index)
            && identities_are_compatible(old_child, new_child)
        {
            carry_matching_state(old_child, new_child, ctx);
        }
        index += 1;
    });
}

/// Hands one compatible pair over, then continues into their children.
fn carry_matching_state(old: &dyn Element, new: &dyn Element, ctx: &BuildContext) {
    // A retained child appears in both trees, so a pair can be one element
    // twice over; it has nothing to hand to itself.
    if same_element(old, new) {
        return;
    }
    new.with_rebuild_context(ctx, &mut |ctx| {
        adopt_runtime_state(old, new);

        if old.is_stateful_element()
            && new.is_stateful_element()
            && let Some(new_stateful) = new.state_carrier()
        {
            // A keyed element is the keyed pass's business, not this walk's.
            if new_stateful.carrier_key().is_some() {
                return;
            }

            carry_stateful(old, new, ctx);
        }

        carry_matching_child_state(old, new, ctx);
    });
}

/// Lets `new` take over the runtime state `old` was holding beside its children.
///
/// The positional walk below reaches every child an element owns, which covers
/// almost everything. What it cannot reach is a container that materializes its
/// children on demand, a freshly built one has none, so there is no pair to walk
///, or state a container keeps beside them, such as a measurement of a list too
/// long to measure again. Both are handed over here instead; see
/// [`Rebuildable::adopt_runtime_state_from`].
///
/// Restricted to elements of the same concrete type, so an element is never
/// offered state it cannot interpret.
fn adopt_runtime_state(old: &dyn Element, new: &dyn Element) {
    if old.element_type_id() != new.element_type_id() || old.name() != new.name() {
        return;
    }

    new.adopt_runtime_state_from(old);
}

fn carry_unkeyed_child_state(old: &dyn Element, new: &dyn Element, ctx: &BuildContext, carry: Carry) {
    // A retained child is placed into the old and the new tree alike, so the
    // pairing walk can arrive with the same element on both sides. Nothing can
    // be carried from an element into itself, and descending would carry
    // everything below it twice.
    if same_element(old, new) || different_retained_children(old, new)
    {
        return;
    }
    new.with_rebuild_context(ctx, &mut |ctx| {
        carry_unkeyed_child_state_in_context(old, new, ctx, carry)
    });
}

fn carry_unkeyed_child_state_in_context(old: &dyn Element, new: &dyn Element, ctx: &BuildContext, carry: Carry) {
    adopt_runtime_state(old, new);

    if old.is_stateful_element() && new.is_stateful_element() {
        if new
            .state_carrier()
            .is_some_and(|stateful| stateful.carrier_key().is_some())
        {
            return;
        }

        if carry == Carry::Live {
            carry_stateful(old, new, ctx);
        }
    }

    let old_children = ChildList::of(old);
    if old_children.is_empty() {
        return;
    }

    let mut index = 0;
    new.structural_children(&mut |new_child| {
        if let Some(old_child) = old_children.get(index) {
            carry_unkeyed_child_state(old_child, new_child, ctx, carry);
        }
        index += 1;
    });
}

