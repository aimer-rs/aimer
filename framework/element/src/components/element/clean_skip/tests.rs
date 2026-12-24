//! A record is built only for a subtree given the same context twice in a row.

use aimer_attribute::size::ResolvedSize;
use aimer_cupid::draw_cmd::RenderTree;

use super::*;
use crate::base::WindowHandle;

#[cfg(not(target_arch = "wasm32"))]
fn async_handle() -> tokio::runtime::Handle {
    use std::sync::OnceLock;

    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime for the test")
        })
        .handle()
        .clone()
}

fn context(width: f32) -> BuildContext<'static> {
    let canvas = {
        let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
        aimer_canvas::FrameCanvas::new(inner)
    };
    BuildContext::new(
        canvas,
        ResolvedSize { width, height: 40.0 },
        1.0,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), 1.0),
        #[cfg(not(target_arch = "wasm32"))]
        async_handle(),
    )
}

/// Walks a subtree of `MIN_SUBTREE` elements that all promised a repeatable walk.
fn walk(element: ElementId, ctx: &BuildContext) {
    let entry = enter();
    for _ in 1..MIN_SUBTREE {
        enter();
    }
    leave(element, ctx, entry);
}

fn records() -> u64 {
    clean_subtree_skip_stats().records
}

#[test]
fn a_record_needs_the_same_context_twice_in_a_row() {
    set_clean_subtree_skip(true);
    reset_clean_subtree_skip_stats();
    let element = ElementId::next();
    let (narrow, wide) = (context(100.0), context(140.0));
    with_v2_render_tree_context(RenderTree::new(), Rc::new(ElementNodeMap::default()), None, || {
        walk(element, &narrow);
        assert_eq!(records(), 0, "the first sight of a subtree is not a record");

        walk(element, &narrow);
        assert_eq!(records(), 1, "the same context twice is");

        // A context that changes every walk never gives it one.
        for context in [&wide, &narrow, &wide, &narrow] {
            walk(element, context);
        }
        assert_eq!(records(), 1, "a subtree that kept changing was recorded");

        // Held still again, it is recorded again.
        walk(element, &narrow);
        assert_eq!(records(), 2);
    });
}

#[test]
fn two_subtrees_that_share_a_slot_do_not_make_each_other_steady() {
    set_clean_subtree_skip(true);
    reset_clean_subtree_skip_stats();
    let first = ElementId::next();
    // Ids are consecutive, so one a whole table length on lands in the same slot.
    let mut second = first;
    for _ in 0..SLOTS {
        second = ElementId::next();
    }
    assert_eq!(slot(first), slot(second));
    let ctx = context(100.0);

    with_v2_render_tree_context(RenderTree::new(), Rc::new(ElementNodeMap::default()), None, || {
        // They take turns with the slot, each with the same context as the other.
        for _ in 0..3 {
            walk(first, &ctx);
            walk(second, &ctx);
        }
        assert_eq!(records(), 0, "one element's walk made the other look steady");
    });
}

fn with_visible(width: f32, visible: (f32, f32, f32, f32)) -> BuildContext<'static> {
    let mut ctx = context(width);
    ctx.set_visible_rect(Some(visible));
    ctx
}

/// A 100 by 40 subtree has a margin of its own extent along each axis: it is wholly
/// inside a visible rectangle that reaches from -100 to 200 across and from -40 to
/// 80 down.
const INSIDE: (f32, f32, f32, f32) = (-500.0, -500.0, 2000.0, 2000.0);
const INSIDE_SHIFTED: (f32, f32, f32, f32) = (-520.0, -480.0, 2100.0, 1900.0);
const AT_THE_EDGE: (f32, f32, f32, f32) = (-60.0, -500.0, 2000.0, 2000.0);
/// Wide enough across to be inside, a vertical scroll away from being so down.
const SAME_ACROSS: (f32, f32, f32, f32) = (-500.0, -500.0, 2000.0, 2000.0);
const MOVED_DOWN: (f32, f32, f32, f32) = (-500.0, -300.0, 2000.0, 2000.0);
const CUT_BELOW: (f32, f32, f32, f32) = (-500.0, -500.0, 2000.0, 520.0);

#[test]
fn a_subtree_wholly_inside_the_visible_rectangle_does_not_depend_on_its_edges() {
    set_clean_subtree_skip(true);
    reset_clean_subtree_skip_stats();
    let element = ElementId::next();
    let (a, b) = (with_visible(100.0, INSIDE), with_visible(100.0, INSIDE_SHIFTED));

    // The same key by every route a skip asks it.
    assert!(ContextKey::of(&a, Reads::NONE).matches(&b, Reads::NONE));
    assert!(ContextKey::of(&b, Reads::NONE).matches(&a, Reads::NONE));
    assert_eq!(context_hash(&a, Reads::NONE), context_hash(&b, Reads::NONE));

    with_v2_render_tree_context(RenderTree::new(), Rc::new(ElementNodeMap::default()), None, || {
        walk(element, &a);
        walk(element, &b);
        assert_eq!(
            records(),
            1,
            "a window that only moved was taken for a different context"
        );
    });
}

#[test]
fn a_subtree_near_the_edge_of_the_visible_rectangle_does_depend_on_it() {
    let (inside, at_the_edge) = (with_visible(100.0, INSIDE), with_visible(100.0, AT_THE_EDGE));

    assert!(!ContextKey::of(&inside, Reads::NONE).matches(&at_the_edge, Reads::NONE));
    assert!(!ContextKey::of(&at_the_edge, Reads::NONE).matches(&inside, Reads::NONE));
    assert_ne!(
        context_hash(&inside, Reads::NONE),
        context_hash(&at_the_edge, Reads::NONE)
    );

    // Two windows that both cut across the subtree differ when their edges do.
    let (cut, cut_elsewhere) = (
        with_visible(100.0, (10.0, 0.0, 50.0, 40.0)),
        with_visible(100.0, (20.0, 0.0, 50.0, 40.0)),
    );
    assert!(!ContextKey::of(&cut, Reads::NONE).matches(&cut_elsewhere, Reads::NONE));
}

#[test]
fn an_unbounded_window_is_not_a_wholly_visible_one() {
    // No rectangle at all means nothing limits it, which is not the same as a
    // rectangle that happens to contain it: the two are told apart.
    let (none, inside) = (context(100.0), with_visible(100.0, INSIDE));
    assert!(!ContextKey::of(&none, Reads::NONE).matches(&inside, Reads::NONE));
}

/// A list scrolls along one axis, and its viewport may be exactly as wide as its
/// rows: along that axis the rows may move wholly inside the window, and across it
/// they need no room.
#[test]
fn the_axes_are_told_apart() {
    // Moved down, still wholly inside along both axes: the same.
    let (a, moved) = (with_visible(100.0, SAME_ACROSS), with_visible(100.0, MOVED_DOWN));
    assert!(ContextKey::of(&a, Reads::NONE).matches(&moved, Reads::NONE));

    // A window exactly as wide as the subtree has no margin across, so its edges
    // across stay exact; moving it down still changes nothing.
    let exact_across_a = with_visible(100.0, (0.0, -500.0, 100.0, 2000.0));
    let exact_across_b = with_visible(100.0, (0.0, -300.0, 100.0, 2000.0));
    assert!(ContextKey::of(&exact_across_a, Reads::NONE).matches(&exact_across_b, Reads::NONE));

    // Moved sideways across the same window, it is not the same.
    let sideways = with_visible(100.0, (10.0, -500.0, 100.0, 2000.0));
    assert!(!ContextKey::of(&exact_across_a, Reads::NONE).matches(&sideways, Reads::NONE));

    // A window that stops short below the subtree cuts across it along that axis.
    let cut = with_visible(100.0, CUT_BELOW);
    assert!(!ContextKey::of(&a, Reads::NONE).matches(&cut, Reads::NONE));
}

fn moved(width: f32, by: (f32, f32)) -> BuildContext<'static> {
    let ctx = context(width);
    ctx.canvas
        .translate(aimer_attribute::position::Vec2d { x: by.0, y: by.1 });
    ctx
}

/// A scrolled list moves its rows on the canvas and changes nothing else about
/// them: a row that never looked at where it is drawn is the same row.
#[test]
fn a_subtree_that_never_reads_the_canvas_transform_may_move() {
    let (here, there) = (moved(100.0, (0.0, 0.0)), moved(100.0, (0.0, 240.0)));
    assert!(ContextKey::of(&here, Reads::NONE).matches(&there, Reads::NONE));
    assert!(ContextKey::of(&there, Reads::NONE).matches(&here, Reads::NONE));
    assert_eq!(context_hash(&here, Reads::NONE), context_hash(&there, Reads::NONE));
}

#[test]
fn a_subtree_that_reads_the_canvas_transform_may_not() {
    let reads = Reads {
        cursor: false,
        region: None,
        transform: true,
        window: false,
    };
    let (here, there) = (moved(100.0, (0.0, 0.0)), moved(100.0, (0.0, 240.0)));
    assert!(!ContextKey::of(&here, reads).matches(&there, reads));
    assert_ne!(context_hash(&here, reads), context_hash(&there, reads));
    // Where it is drawn is the same, so is the subtree.
    let again = moved(100.0, (0.0, 0.0));
    assert!(ContextKey::of(&here, reads).matches(&again, reads));
}

/// The framework compares transforms to build a key; that must not look like the
/// subtree asked for it.
#[test]
fn building_a_key_does_not_read_the_transform() {
    let ctx = moved(100.0, (3.0, 4.0));
    let before = aimer_canvas::transform_reads();
    let reads = Reads {
        cursor: false,
        region: None,
        transform: true,
        window: false,
    };
    let key = ContextKey::of(&ctx, reads);
    let _ = key.matches(&ctx, reads);
    let _ = context_hash(&ctx, reads);
    assert_eq!(aimer_canvas::transform_reads(), before);
    let _ = ctx.canvas.get_transform();
    assert_eq!(aimer_canvas::transform_reads(), before + 1);
}

/// What a walk that read the transform leaves in its record, and what a walk that
/// did not leaves.
#[test]
fn a_record_remembers_whether_its_walk_read_the_transform() {
    set_clean_subtree_skip(true);
    reset_clean_subtree_skip_stats();
    let (reading, blind) = (ElementId::next(), ElementId::next());
    let ctx = context(100.0);
    with_v2_render_tree_context(RenderTree::new(), Rc::new(ElementNodeMap::default()), None, || {
        for _ in 0..2 {
            let entry = enter();
            let _ = ctx.canvas.get_transform_translation();
            for _ in 1..MIN_SUBTREE {
                enter();
            }
            leave(reading, &ctx, entry);
            walk(blind, &ctx);
        }
        let transform_read = |element: ElementId| {
            RECORDS.with(|records| {
                records.borrow()[slot(element)]
                    .as_ref()
                    .filter(|record| record.element == element.get())
                    .map(|record| record.reads.transform)
            })
        };
        assert_eq!(transform_read(reading), Some(true));
        assert_eq!(transform_read(blind), Some(false));
    });
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Option<[u32; 4]> {
    Some([x.to_bits(), y.to_bits(), width.to_bits(), height.to_bits()])
}

/// A pointer that is outside the subtree's place before and after it moved is told
/// nothing either time: the hover it decided, it decides again.
#[test]
fn a_pointer_outside_both_places_does_not_tell_them_apart() {
    let (before, after) = (rect(0.0, 100.0, 80.0, 40.0), rect(0.0, 60.0, 80.0, 40.0));
    assert!(same_for_the_pointer(before, after, (400.0, 300.0)));
    assert!(same_for_the_pointer(before, after, (-1.0, -1.0)));
    // Not moving is the same whatever the pointer does.
    assert!(same_for_the_pointer(before, before, (40.0, 120.0)));
}

#[test]
fn a_pointer_inside_either_place_does_tell_them_apart() {
    let (before, after) = (rect(0.0, 100.0, 80.0, 40.0), rect(0.0, 60.0, 80.0, 40.0));
    assert!(
        !same_for_the_pointer(before, after, (40.0, 120.0)),
        "inside where it was"
    );
    assert!(!same_for_the_pointer(before, after, (40.0, 70.0)), "inside where it is");
    // The edges count as inside, as they do for a hit test.
    assert!(!same_for_the_pointer(before, after, (80.0, 140.0)));
    // Appearing or vanishing is a difference.
    assert!(!same_for_the_pointer(before, None, (400.0, 300.0)));
    assert!(!same_for_the_pointer(None, after, (400.0, 300.0)));
    assert!(same_for_the_pointer(None, None, (400.0, 300.0)));
}

/// A subtree that is left alone reads nothing, but what contains it depends on
/// what it would have read: a container walked on its own, with a child skipped,
/// must not be recorded as if it had not looked at the pointer or at its place.
#[test]
fn leaving_a_subtree_alone_counts_as_reading_what_its_last_walk_read() {
    set_clean_subtree_skip(true);
    set_clean_skip_verify(false);
    reset_clean_subtree_skip_stats();
    let element = ElementId::next();
    let ctx = context(100.0);
    with_v2_render_tree_context(RenderTree::new(), Rc::new(ElementNodeMap::default()), None, || {
        for _ in 0..2 {
            crate::components::element::animation_only::begin_full_traversal();
            let entry = enter();
            let _ = ctx.canvas.get_transform_translation();
            let _ = ctx.cursor_pos();
            for _ in 1..MIN_SUBTREE {
                enter();
            }
            leave(element, &ctx, entry);
        }
        crate::components::element::animation_only::begin_full_traversal();

        let (transform, cursor) = (aimer_canvas::transform_reads(), CURSOR_READS.with(Cell::get));
        assert!(
            matches!(try_skip(element, &ctx), Decision::Skip),
            "the subtree was not left alone"
        );
        assert_eq!(
            aimer_canvas::transform_reads(),
            transform + 1,
            "its place was not counted"
        );
        assert_eq!(CURSOR_READS.with(Cell::get), cursor + 1, "the pointer was not counted");
    });
}

/// A tree of `branches` chains `depth` deep under one root, an element for each node, and the element
/// of the deepest node of each chain.
fn forked_tree(
    branches: usize,
    depth: usize,
) -> (
    RenderTree,
    ElementNodeMap,
    ElementId,
    Vec<ElementId>,
    Vec<Vec<ElementId>>,
) {
    let tree = RenderTree::new();
    let mut map = ElementNodeMap::default();
    let bounds = aimer_cupid::draw_cmd::Rect::default();
    let root_element = ElementId::next();
    let root = tree.add_root(bounds).expect("a root");
    map.insert(root_element, root);
    let (mut leaves, mut chains) = (Vec::new(), Vec::new());
    for _ in 0..branches {
        let (mut parent, mut chain) = (root, Vec::new());
        for _ in 0..depth {
            let element = ElementId::next();
            parent = tree.add_child(parent, bounds).expect("a child");
            map.insert(element, parent);
            chain.push(element);
        }
        leaves.push(*chain.last().expect("a chain"));
        chains.push(chain);
    }
    (tree, map, root_element, leaves, chains)
}

fn pending_visits() -> usize {
    PENDING_VISITS.with(Cell::get)
}

#[test]
fn asking_whether_a_subtree_is_invalidated_does_not_walk_every_pending_invalidation_each_time() {
    let (tree, map, root, leaves, chains) = forked_tree(100, 6);
    // One branch has an invalidation, the other ninety-nine are only pending.
    for leaf in &leaves {
        mark_paint_element_invalidated(*leaf);
    }
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        let before = pending_visits();
        let answers: Vec<bool> = chains
            .iter()
            .flat_map(|chain| chain.iter().map(|element| invalidated_within(*element)))
            .collect();
        assert!(
            answers.iter().all(|answer| *answer),
            "each chain has its leaf pending below it"
        );
        assert!(invalidated_within(root), "and so does the root");
        let visits = pending_visits() - before;
        assert!(
            visits <= leaves.len() * 2,
            "{} questions looked at {visits} pending invalidations, which is each of them each time",
            answers.len() + 1
        );
    });
    for leaf in &leaves {
        take_local_paint_invalidated(*leaf);
    }
}

#[test]
fn an_invalidation_made_after_the_answer_was_known_is_seen_and_one_resolved_is_not_missed() {
    let (tree, map, root, leaves, chains) = forked_tree(4, 3);
    mark_paint_element_invalidated(leaves[0]);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        assert!(invalidated_within(chains[0][0]), "the branch with the pending leaf");
        assert!(!invalidated_within(chains[1][0]), "a branch with none");
        assert!(!invalidated_within(chains[1][2]));
        // Something is invalidated in the branch that was clean, after it was asked about.
        mark_paint_element_invalidated(leaves[1]);
        assert!(invalidated_within(chains[1][0]), "the new one is seen at once");
        assert!(invalidated_within(chains[1][2]), "down to itself");
        assert!(!invalidated_within(chains[2][1]), "and a third branch is still clean");
        // One that is resolved may still be answered as pending, which only walks a subtree that
        // could have been left alone; it never leaves one that is stale.
        assert!(take_local_paint_invalidated(leaves[0]));
        assert!(invalidated_within(root), "the root still holds the second");
        assert!(take_local_paint_invalidated(leaves[1]));
        assert!(!invalidated_within(root), "nothing pending is nothing invalidated");
    });
}

#[test]
fn an_invalidated_element_without_a_node_and_an_empty_set_are_not_invalidation() {
    let (tree, map, root, _, chains) = forked_tree(2, 2);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        assert!(!invalidated_within(root), "nothing is pending");
        let unmapped = ElementId::next();
        mark_paint_element_invalidated(unmapped);
        assert!(
            !invalidated_within(chains[0][0]),
            "an element with no node has no paint to be stale"
        );
        assert!(!invalidated_within(root));
        take_local_paint_invalidated(unmapped);
    });
}

#[test]
fn a_change_of_the_trees_structure_makes_the_ancestors_be_collected_again() {
    let (tree, map, root, leaves, chains) = forked_tree(3, 3);
    mark_paint_element_invalidated(leaves[0]);
    let handle = tree.clone();
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        assert!(invalidated_within(chains[0][1]));
        let collected = pending_visits();
        assert!(invalidated_within(root));
        assert_eq!(
            pending_visits(),
            collected,
            "nothing changed, so nothing is collected again"
        );
        // A node added to the tree moves its topology, so what was collected from the parents is no
        // longer trusted, whatever the new node is.
        handle
            .add_root(aimer_cupid::draw_cmd::Rect::default())
            .expect("another root");
        assert!(invalidated_within(chains[0][1]), "still right");
        assert!(!invalidated_within(chains[1][1]), "and still clean where it was");
        assert!(pending_visits() > collected, "but worked out again");
    });
    take_local_paint_invalidated(leaves[0]);
}

#[test]
fn an_invalidation_made_after_a_collection_costs_what_it_adds_not_what_is_pending() {
    let (tree, map, _, leaves, chains) = forked_tree(100, 4);
    // Ninety-nine are pending when the first question is asked, and stay pending: rows that are
    // not on screen are never drawn, so nothing resolves them.
    for leaf in &leaves[..99] {
        mark_paint_element_invalidated(*leaf);
    }
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        assert!(invalidated_within(chains[0][0]));
        assert!(!invalidated_within(chains[99][0]), "the hundredth is clean");
        let collected = pending_visits();
        // A hover invalidates one more; the next question must not look at the ninety-nine again.
        mark_paint_element_invalidated(leaves[99]);
        assert!(invalidated_within(chains[99][0]), "the new one is seen at once");
        assert!(invalidated_within(chains[99][3]), "down to itself");
        assert!(invalidated_within(chains[5][0]), "and the old ones still hold");
        let visits = pending_visits() - collected;
        assert!(
            visits <= 2,
            "one new invalidation made the next answer look at {visits} pending ones"
        );
    });
    for leaf in &leaves {
        take_local_paint_invalidated(*leaf);
    }
}

#[test]
fn a_log_that_was_trimmed_past_what_was_collected_is_collected_again_in_full() {
    let (tree, map, _, leaves, chains) = forked_tree(3, 3);
    mark_paint_element_invalidated(leaves[0]);
    let mut unmapped = Vec::new();
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        assert!(invalidated_within(chains[0][0]));
        assert!(!invalidated_within(chains[1][0]));
        // More insertions than the log keeps, none of them a node, then the one that matters.
        for _ in 0..(PENDING_LOG_CAPACITY * 2) {
            let element = ElementId::next();
            mark_paint_element_invalidated(element);
            unmapped.push(element);
        }
        mark_paint_element_invalidated(leaves[1]);
        assert!(invalidated_within(chains[1][0]), "the log forgot it, the sets did not");
        assert!(invalidated_within(chains[0][2]), "and the first one still holds");
        assert!(!invalidated_within(chains[2][0]), "a branch with nothing is clean");
    });
    for element in unmapped.iter().chain(&leaves) {
        take_local_paint_invalidated(*element);
    }
}

#[test]
fn what_was_collected_stands_through_the_next_frames_scope() {
    let (tree, map, _, leaves, chains) = forked_tree(50, 4);
    for leaf in &leaves {
        mark_paint_element_invalidated(*leaf);
    }
    // A window keeps one map, and makes a scope of it for each draw.
    let map = Rc::new(map);
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(invalidated_within(chains[0][0]));
    });
    let collected = pending_visits();
    with_v2_render_tree_context(tree, map, None, || {
        assert!(invalidated_within(chains[7][1]), "still pending below");
        assert!(invalidated_within(chains[49][3]));
    });
    assert_eq!(
        pending_visits(),
        collected,
        "the next frame asked, and nothing was collected again"
    );
    for leaf in &leaves {
        take_local_paint_invalidated(*leaf);
    }
}

#[test]
fn an_invalidation_that_is_resolved_stops_holding_its_ancestors_at_once() {
    let (tree, map, root, leaves, chains) = forked_tree(3, 3);
    mark_paint_element_invalidated(leaves[0]);
    mark_paint_element_invalidated(leaves[1]);
    let map = Rc::new(map);
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(invalidated_within(chains[0][0]));
        assert!(invalidated_within(chains[1][0]));
        assert!(invalidated_within(root));
    });
    assert!(take_local_paint_invalidated(leaves[0]));
    let collected = pending_visits();
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(
            !invalidated_within(chains[0][0]),
            "nothing is pending below it any more"
        );
        assert!(!invalidated_within(chains[0][2]));
        assert!(invalidated_within(chains[1][0]), "the other branch still is");
        assert!(invalidated_within(root), "and so is what they share");
    });
    assert_eq!(
        pending_visits() - collected,
        1,
        "one resolution was read, not everything pending"
    );
    assert!(take_local_paint_invalidated(leaves[1]));
    with_v2_render_tree_context(tree, map, None, || {
        assert!(!invalidated_within(root), "nothing pending is nothing invalidated");
    });
}

#[test]
fn an_element_pending_in_both_sets_holds_until_it_is_out_of_both() {
    let (tree, map, root, leaves, chains) = forked_tree(2, 3);
    mark_paint_element_invalidated(leaves[0]);
    mark_event_paint_invalidated(leaves[0]);
    let map = Rc::new(map);
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(invalidated_within(chains[0][1]));
    });
    assert!(take_local_paint_invalidated(leaves[0]));
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(
            invalidated_within(chains[0][1]),
            "the event invalidation is still pending"
        );
        assert!(invalidated_within(root));
    });
    assert!(take_event_paint_invalidated(leaves[0]));
    with_v2_render_tree_context(tree, map, None, || {
        assert!(!invalidated_within(chains[0][1]));
        assert!(!invalidated_within(root));
    });
}

#[test]
fn a_node_that_gains_pending_children_one_by_one_is_clean_only_after_the_last_is_resolved() {
    let (tree, map, root, leaves, chains) = forked_tree(1, 2);
    let _ = leaves;
    let map = Rc::new(map);
    // Both elements of one chain are pending, the deeper one is resolved first, then the other.
    mark_paint_element_invalidated(chains[0][0]);
    mark_paint_element_invalidated(chains[0][1]);
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(invalidated_within(root));
    });
    assert!(take_local_paint_invalidated(chains[0][1]));
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(invalidated_within(chains[0][0]), "itself is still pending");
        assert!(invalidated_within(root));
        assert!(!invalidated_within(chains[0][1]));
    });
    assert!(take_local_paint_invalidated(chains[0][0]));
    with_v2_render_tree_context(tree, map, None, || {
        assert!(!invalidated_within(chains[0][0]));
        assert!(!invalidated_within(root));
    });
}

#[test]
fn a_map_that_gains_an_element_forgets_what_it_worked_out() {
    let (tree, mut map, _, leaves, chains) = forked_tree(2, 3);
    // An element with no node is pending, which is nothing yet.
    let late = ElementId::next();
    mark_paint_element_invalidated(late);
    let node = map.get(&leaves[1]).expect("the leaf has a node");
    let map = Rc::new(map);
    with_v2_render_tree_context(tree.clone(), map.clone(), None, || {
        assert!(!invalidated_within(chains[1][0]), "no node, no paint to be stale");
    });
    // The map is made again with the element mapped: a full synchronization does that.
    let mut remade = Rc::try_unwrap(map).unwrap_or_else(|_| panic!("the only handle"));
    remade.insert(late, node);
    with_v2_render_tree_context(tree, Rc::new(remade), None, || {
        assert!(invalidated_within(chains[1][0]), "it has a node now, and is pending");
        assert!(invalidated_within(chains[1][2]));
    });
    take_local_paint_invalidated(late);
}

/// What `DirtySource::mark` does when an element with a known path is marked, and the rebuild that
/// follows it: the element is pending, a subtree is replaced under it, and both generations move.
fn rebuilt_with_a_known_path(element: ElementId) {
    with_rebuild_invalidation(|| mark_paint_element_invalidated(element));
    advance_element_tree_generation_scoped(Some(element));
}

/// A subtree walked twice with the same context, so that it has a record, and a new traversal started.
fn recorded(element: ElementId, ctx: &BuildContext) {
    set_clean_subtree_skip(true);
    set_clean_skip_verify(false);
    for _ in 0..2 {
        crate::components::element::animation_only::begin_full_traversal();
        walk(element, ctx);
    }
    crate::components::element::animation_only::begin_full_traversal();
}

#[test]
fn a_rebuild_elsewhere_does_not_retire_the_record_of_a_subtree_it_did_not_touch() {
    let (tree, map, _, leaves, chains) = forked_tree(2, 3);
    let ctx = context(100.0);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        recorded(chains[0][0], &ctx);
        // Something in the other branch rebuilt, which moved the tree and rebuild generations.
        rebuilt_with_a_known_path(leaves[1]);
        assert!(
            matches!(try_skip(chains[0][0], &ctx), Decision::Skip),
            "a rebuild in a branch that is not this one retired its record"
        );
    });
    take_local_paint_invalidated(leaves[1]);
}

#[test]
fn a_rebuild_below_a_subtree_retires_its_record() {
    let (tree, map, _, leaves, chains) = forked_tree(2, 3);
    let ctx = context(100.0);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        recorded(chains[0][0], &ctx);
        rebuilt_with_a_known_path(leaves[0]);
        assert!(
            matches!(try_skip(chains[0][0], &ctx), Decision::Walk),
            "the subtree has a rebuilt element in it and was left alone"
        );
    });
    take_local_paint_invalidated(leaves[0]);
}

#[test]
fn a_change_of_the_tree_that_no_subtree_describes_retires_every_record() {
    let (tree, map, _, _, chains) = forked_tree(2, 3);
    let ctx = context(100.0);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        recorded(chains[0][0], &ctx);
        notify_element_tree_changed();
        assert!(matches!(try_skip(chains[0][0], &ctx), Decision::Walk));
    });
}

#[test]
fn a_rebuild_that_names_no_element_retires_every_record() {
    let (tree, map, _, _, chains) = forked_tree(2, 3);
    let ctx = context(100.0);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        recorded(chains[0][0], &ctx);
        // An opaque producer, or an async setter: there is no path to mark, so nothing is pending.
        advance_rebuild_invalidation_generation();
        assert!(matches!(try_skip(chains[0][0], &ctx), Decision::Walk));
    });
}

#[test]
fn a_layout_change_retires_every_record_whatever_else_moved() {
    let (tree, map, _, leaves, chains) = forked_tree(2, 3);
    let ctx = context(100.0);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        recorded(chains[0][0], &ctx);
        rebuilt_with_a_known_path(leaves[1]);
        advance_layout_invalidation_generation();
        assert!(matches!(try_skip(chains[0][0], &ctx), Decision::Walk));
    });
    take_local_paint_invalidated(leaves[1]);
}

#[test]
fn a_rebuilt_element_with_no_node_cannot_say_where_it_is_so_no_stale_record_is_trusted() {
    let (tree, map, _, _, chains) = forked_tree(2, 3);
    let ctx = context(100.0);
    let unplaced = ElementId::next();
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        recorded(chains[0][0], &ctx);
        rebuilt_with_a_known_path(unplaced);
        assert!(
            matches!(try_skip(chains[0][0], &ctx), Decision::Walk),
            "an element that could be anywhere was rebuilt"
        );
    });
    take_local_paint_invalidated(unplaced);
}

#[test]
fn a_record_that_survived_a_rebuild_elsewhere_still_notices_a_later_one_below_it() {
    let (tree, map, _, leaves, chains) = forked_tree(2, 3);
    let ctx = context(100.0);
    with_v2_render_tree_context(tree, Rc::new(map), None, || {
        recorded(chains[0][0], &ctx);
        rebuilt_with_a_known_path(leaves[1]);
        assert!(matches!(try_skip(chains[0][0], &ctx), Decision::Skip));
        // The next frame: the earlier one is resolved, and this time it is the subtree's own.
        take_local_paint_invalidated(leaves[1]);
        crate::components::element::animation_only::begin_full_traversal();
        rebuilt_with_a_known_path(leaves[0]);
        assert!(matches!(try_skip(chains[0][0], &ctx), Decision::Walk));
    });
    take_local_paint_invalidated(leaves[0]);
}

fn pointer_at(x: f32, y: f32) -> BuildContext<'static> {
    let mut ctx = context(100.0);
    ctx.set_cursor_pos(Vec2d { x, y });
    ctx
}

/// The one rectangle the subtrees below compare the pointer with: a row's bounds.
const ROW: (f32, f32, f32, f32) = (0.0, 0.0, 100.0, 40.0);

/// A walk of `MIN_SUBTREE` elements, one of which compares the pointer with `region` and does nothing else.
fn walk_reading_region(element: ElementId, ctx: &BuildContext, region: (f32, f32, f32, f32)) {
    let entry = enter();
    for _ in 1..MIN_SUBTREE {
        enter();
    }
    let _ = ctx.cursor_pos_in(region);
    leave(element, ctx, entry);
}

/// The same, reading the pointer's position.
fn walk_reading_pointer(element: ElementId, ctx: &BuildContext) {
    let entry = enter();
    for _ in 1..MIN_SUBTREE {
        enter();
    }
    let _ = ctx.cursor_pos();
    leave(element, ctx, entry);
}

fn in_scope(body: impl FnOnce()) {
    set_clean_subtree_skip(true);
    set_clean_skip_verify(false);
    reset_clean_subtree_skip_stats();
    with_v2_render_tree_context(RenderTree::new(), Rc::new(ElementNodeMap::default()), None, body);
}

fn traversal() {
    crate::components::element::animation_only::begin_full_traversal();
}

#[test]
fn a_pointer_that_only_moves_outside_the_region_read_keeps_a_subtree_steady() {
    in_scope(|| {
        let region_reader = ElementId::next();
        let pointer_reader = ElementId::next();
        for (x, y) in [(500.0, 500.0), (510.0, 505.0), (520.0, 512.0)] {
            traversal();
            walk_reading_region(region_reader, &pointer_at(x, y), ROW);
            walk_reading_pointer(pointer_reader, &pointer_at(x, y));
        }
        // The pointer moved every walk. What looked at where it is was never the same walk twice; what
        // only asked whether it was in the row was, from the second walk on.
        assert_eq!(
            records(),
            2,
            "the region reader is recorded from its second and third walk, the other never"
        );
    });
}

#[test]
fn a_record_made_with_the_pointer_outside_is_left_alone_for_any_pointer_outside_and_not_inside() {
    in_scope(|| {
        let element = ElementId::next();
        let ctx = pointer_at(500.0, 500.0);
        for _ in 0..2 {
            traversal();
            walk_reading_region(element, &ctx, ROW);
        }
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(300.0, 900.0)), Decision::Skip),
            "elsewhere outside"
        );
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(50.0, 20.0)), Decision::Walk),
            "inside it now"
        );
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(100.0, 40.0)), Decision::Walk),
            "on its edge, which is inside"
        );
    });
}

#[test]
fn a_record_made_with_the_pointer_inside_is_only_left_alone_for_that_pointer() {
    in_scope(|| {
        let element = ElementId::next();
        let inside = pointer_at(50.0, 20.0);
        for _ in 0..2 {
            traversal();
            walk_reading_region(element, &inside, ROW);
        }
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(50.0, 20.0)), Decision::Skip),
            "where it was"
        );
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(51.0, 20.0)), Decision::Walk),
            "elsewhere inside"
        );
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(500.0, 500.0)), Decision::Walk),
            "it left"
        );
    });
}

#[test]
fn a_subtree_that_read_the_pointers_position_is_still_a_different_walk_for_every_position() {
    in_scope(|| {
        let element = ElementId::next();
        for _ in 0..2 {
            traversal();
            walk_reading_pointer(element, &pointer_at(500.0, 500.0));
        }
        traversal();
        assert!(matches!(try_skip(element, &pointer_at(500.0, 500.0)), Decision::Skip));
        traversal();
        assert!(matches!(try_skip(element, &pointer_at(501.0, 500.0)), Decision::Walk));
    });
}

#[test]
fn the_regions_of_everything_below_are_what_a_subtree_compares_the_pointer_with() {
    in_scope(|| {
        let element = ElementId::next();
        let (first, second) = ((0.0, 0.0, 100.0, 40.0), (0.0, 100.0, 100.0, 40.0));
        let walk = |ctx: &BuildContext| {
            let entry = enter();
            for _ in 1..MIN_SUBTREE {
                enter();
            }
            let _ = ctx.cursor_pos_in(first);
            let _ = ctx.cursor_pos_in(second);
            leave(element, ctx, entry);
        };
        for _ in 0..2 {
            traversal();
            walk(&pointer_at(500.0, 500.0));
        }
        // A record is only left alone in the traversal after the one that last walked or skipped it, so
        // what is left alone comes first.
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(600.0, 700.0)), Decision::Skip),
            "beyond both"
        );
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(50.0, 120.0)), Decision::Walk),
            "in the second only"
        );
        // The regions are held as the one rectangle that contains them, so the gap between two of them
        // counts as inside: it is walked where it did not have to be, and never the other way round.
        traversal();
        assert!(
            matches!(try_skip(element, &pointer_at(50.0, 70.0)), Decision::Walk),
            "in the gap between them"
        );
    });
}

#[test]
fn leaving_a_subtree_alone_counts_as_reading_the_regions_its_last_walk_read() {
    in_scope(|| {
        let (child, parent) = (ElementId::next(), ElementId::next());
        let outside = pointer_at(500.0, 500.0);
        for _ in 0..2 {
            traversal();
            walk_reading_region(child, &outside, ROW);
        }
        // The parent's walks leave the child alone, and read nothing themselves.
        for _ in 0..2 {
            traversal();
            let entry = enter();
            assert!(matches!(try_skip(child, &outside), Decision::Skip));
            for _ in 1..MIN_SUBTREE {
                enter();
            }
            leave(parent, &outside, entry);
        }
        traversal();
        assert!(
            matches!(try_skip(parent, &pointer_at(50.0, 20.0)), Decision::Walk),
            "the pointer is in a region read below the parent, by a subtree that was left alone"
        );
    });
}

#[test]
fn more_region_reads_than_the_log_keeps_are_read_as_the_pointer_itself() {
    in_scope(|| {
        let element = ElementId::next();
        for step in 0..3 {
            traversal();
            let ctx = pointer_at(500.0 + step as f32, 500.0);
            let entry = enter();
            for _ in 1..MIN_SUBTREE {
                enter();
            }
            for _ in 0..(REGION_LOG_CAPACITY + 2) {
                let _ = ctx.cursor_pos_in(ROW);
            }
            leave(element, &ctx, entry);
        }
        assert_eq!(
            records(),
            0,
            "the regions were not all kept, so the pointer's position is what was read"
        );
    });
}
