//! Re-synchronizing the render tree for the subtrees a rebuild replaced.
//!
//! A full synchronization collects every element of the window. That is the
//! right answer when the tree changed in a way no single subtree describes, but
//! the usual cause of a synchronization is far smaller: a stateful element
//! rebuilt its child, and the replacement has the same shape as what it
//! replaced. Everything outside that subtree is where it was.
//!
//! [`WindowRenderTree::sync_scoped`] handles that case. It recomputes the
//! inputs the replaced subtree's root was given by walking down from the root
//! of the window along the ancestor path, with the same helpers the full
//! collector uses, collects the subtree, and compares the result with what the
//! last synchronization stored. Only when the subtree has exactly the same
//! elements in the same arrangement, and its root occupies exactly the same
//! geometry, are the changed nodes updated in place. A subtree that changed
//! shape — nodes added or removed below a root that stayed where it was — is
//! spliced into what the last synchronization stored, and the render tree's
//! structure is brought up to date from that, without collecting the rest of
//! the window.
//!
//! A root that grew or moved has moved its neighbours too, so the
//! synchronization climbs: walking down to the root it computes each
//! ancestor's geometry, and collects the subtree of the nearest ancestor whose
//! geometry stayed. Node bounds are relative to the parent, so nothing outside
//! that subtree moved, and a layout change costs the subtree it actually moved.
//! Only a change that moves the window's root, or an ancestor that cannot be
//! walked, is reported as not handled, and the caller does the full
//! synchronization.

use std::collections::HashMap;

use aimer_cupid::draw_cmd::NodeGeometry;
use aimer_cupid::utilities::IdBuildHasher;

use super::*;

/// What the last synchronization of the window produced, in the preorder it
/// collected the elements.
pub(super) struct SyncCache {
    element_ids: Vec<ElementId>,
    specs: Vec<RenderNodeSpec>,
    clips: Vec<Option<RenderRect>>,
    clip_radii: Vec<[f32; 4]>,
    render_ids: Vec<RenderNodeId>,
    /// Built the first time a scoped synchronization needs it.
    index: Option<SubtreeIndex>,
}

/// What a scoped synchronization may leave as it was: the subtrees below
/// elements that lie outside what their parent paints, unless something in them
/// was logged as changed.
///
/// Such a subtree is copied from what the last synchronization stored, and its
/// root is remembered; [`WindowRenderTree`] synchronizes it again once any of it
/// shows. Its root itself is always collected, so the root's own geometry, the
/// only part that can bring it into view, is current.
pub(super) struct Deferral<'c> {
    cache: &'c SyncCache,
    /// Positions in `cache` of the roots logged as changed, ascending.
    logged: &'c [usize],
    /// The elements whose subtrees were kept.
    postponed: Vec<ElementId>,
    /// The positions, in what was collected, of the nodes kept from the cache.
    kept: Vec<std::ops::Range<usize>>,
}

impl Deferral<'_> {
    /// Appends what the cache holds below `element`, collected at `at`, and
    /// returns whether it could: `element` must be in the cache, have
    /// something below it, and hold no logged change.
    pub(super) fn keep_below(
        &mut self,
        element: ElementId,
        at: usize,
        specs: &mut Vec<RenderNodeSpec>,
        element_ids: &mut Vec<ElementId>,
        clips: &mut Vec<Option<RenderRect>>,
        clip_radii: &mut Vec<[f32; 4]>,
    ) -> bool {
        let index = self.cache.index.as_ref().expect("built before collecting");
        let Some(&position) = index.position.get(&element) else {
            return false;
        };
        let end = index.end[position];
        if end == position + 1 {
            return false;
        }
        let first = self.logged.partition_point(|&logged| logged < position);
        if self.logged.get(first).is_some_and(|&logged| logged < end) {
            return false;
        }
        // Parents come before children, so every parent below `element` is
        // already among what was collected, at the same offset from `at`.
        let moved = |cached: usize| cached - position + at;
        for cached in position + 1..end {
            let spec = &self.cache.specs[cached];
            specs.push(RenderNodeSpec {
                existing_id: Some(self.cache.render_ids[cached]),
                parent_index: spec.parent_index.map(moved),
                bounds: spec.bounds,
            });
        }
        element_ids.extend_from_slice(&self.cache.element_ids[position + 1..end]);
        clips.extend_from_slice(&self.cache.clips[position + 1..end]);
        clip_radii.extend_from_slice(&self.cache.clip_radii[position + 1..end]);
        self.kept.push(moved(position + 1)..moved(end));
        self.postponed.push(element);
        true
    }
}

/// How the synchronization of one subtree ended.
enum Scoped {
    /// The subtree is up to date.
    Done,
    /// The subtree's root occupies other geometry, and this ancestor of it is
    /// the nearest that does not; nothing was changed.
    Moved(usize),
    /// The subtree cannot be synchronized on its own.
    Failed,
}

/// Where each element is, and where its subtree ends.
struct SubtreeIndex {
    /// Exclusive end of the preorder range of each element's subtree.
    end: Vec<usize>,
    position: HashMap<ElementId, usize, IdBuildHasher>,
}

impl SyncCache {
    pub(super) fn new(
        element_ids: Vec<ElementId>,
        specs: Vec<RenderNodeSpec>,
        clips: Vec<Option<RenderRect>>,
        clip_radii: Vec<[f32; 4]>,
        render_ids: Vec<RenderNodeId>,
    ) -> Self {
        Self {
            element_ids,
            specs,
            clips,
            clip_radii,
            render_ids,
            index: None,
        }
    }

    fn index(&mut self) -> &SubtreeIndex {
        self.index.get_or_insert_with(|| {
            let count = self.element_ids.len();
            let mut size = vec![1usize; count];
            for node in (1..count).rev() {
                if let Some(parent) = self.specs[node].parent_index {
                    size[parent] += size[node];
                }
            }
            let end = (0..count).map(|node| node + size[node]).collect();
            let mut position = HashMap::with_capacity_and_hasher(count, IdBuildHasher::default());
            position.extend(self.element_ids.iter().copied().zip(0..));
            SubtreeIndex { end, position }
        })
    }
}

impl WindowRenderTree {
    /// Synchronizes just the subtrees rooted at `dirty`, if that is enough.
    ///
    /// Returns `true` when every subtree was brought up to date, and `false`
    /// when the caller must synchronize the whole window instead. A `false`
    /// result may follow some subtrees already having been updated; those
    /// updates are correct, and the full synchronization that follows
    /// rewrites everything anyway.
    pub(super) fn sync_scoped<'element, 'context>(
        &mut self,
        root: &'element AnyElement,
        ctx: &BuildContext<'context>,
        scale: f32,
        dirty: &[ElementId],
        added: &mut Vec<AddedRenderNode<'element, 'context>>,
    ) -> bool {
        if self.scoped_sync_disabled || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let Some(mut cache) = self.sync_cache.take() else {
            return false;
        };
        let handled = self.sync_scoped_with(&mut cache, root, ctx, scale, dirty, added);
        if handled {
            self.sync_cache = Some(cache);
        }
        handled
    }

    fn sync_scoped_with<'element, 'context>(
        &mut self,
        cache: &mut SyncCache,
        root: &'element AnyElement,
        ctx: &BuildContext<'context>,
        scale: f32,
        dirty: &[ElementId],
        added: &mut Vec<AddedRenderNode<'element, 'context>>,
    ) -> bool {
        let logged;
        let targets = {
            let index = cache.index();
            let mut found = Vec::with_capacity(dirty.len());
            for id in dirty {
                let Some(&node) = index.position.get(id) else {
                    // A replacement whose root has no node yet is a new element.
                    return false;
                };
                found.push(node);
            }
            found.sort_unstable();
            found.dedup();
            logged = found.clone();
            // A replacement inside another replaced subtree is covered by it.
            let mut kept = Vec::with_capacity(found.len());
            let mut covered_until = 0;
            for node in found {
                if node >= covered_until {
                    kept.push(node);
                    covered_until = index.end[node];
                }
            }
            kept
        };

        // Last first: splicing a subtree moves everything after it, never what
        // comes before.
        let mut pending = targets;
        while let Some(mut target) = pending.pop() {
            loop {
                match self.sync_scoped_subtree(cache, root, ctx, scale, target, &logged, added) {
                    Scoped::Done => break,
                    Scoped::Failed => return false,
                    Scoped::Moved(ancestor) => {
                        // Targets still pending between the ancestor and this
                        // one are inside the ancestor's subtree, which is
                        // collected whole; the earlier ones keep their positions.
                        while pending.last().is_some_and(|&node| node >= ancestor) {
                            pending.pop();
                        }
                        target = ancestor;
                        self.sync_counts.climbed += 1;
                    }
                }
            }
        }
        true
    }

    fn sync_scoped_subtree<'element, 'context>(
        &mut self,
        cache: &mut SyncCache,
        root: &'element AnyElement,
        ctx: &BuildContext<'context>,
        scale: f32,
        target: usize,
        logged: &[usize],
        added: &mut Vec<AddedRenderNode<'element, 'context>>,
    ) -> Scoped {
        let end = cache.index().end[target];

        // The ancestors of `target`, outermost first, ending with `target`.
        let mut chain = vec![target];
        while let Some(parent) =
            cache.specs[*chain.last().expect("chain starts non-empty")].parent_index
        {
            chain.push(parent);
        }
        chain.reverse();

        // Walk down to the target, deriving its inputs exactly as the full
        // collector derived them for its parent's children.
        let mut element: &'element dyn Element = root.as_ref();
        let mut current_ctx = ctx.clone();
        let mut geometry = None;
        let mut clip_radius = [0.0; 4];
        let mut origin_shift = (0.0, 0.0);
        let mut element_path = Vec::with_capacity(chain.len());
        // The deepest element of the chain whose node keeps its geometry. Bounds
        // are relative to the parent, so below it only its own subtree moved;
        // the subtree to collect is the one rooted there.
        let mut settled = None;
        for (depth, &node) in chain.iter().enumerate() {
            if element.id() != cache.element_ids[node] {
                return Scoped::Failed;
            }
            let frame = node_frame(element, &current_ctx, scale, geometry, origin_shift);
            let node_clip_radius = if geometry.is_some() && frame.clip.is_some() {
                clip_radius
            } else {
                [0.0; 4]
            };
            if frame.bounds == cache.specs[node].bounds
                && frame.clip == cache.clips[node]
                && node_clip_radius == cache.clip_radii[node]
            {
                settled = Some(node);
            }
            let Some(&next) = chain.get(depth + 1) else {
                break;
            };
            let mut base = ChildBaseContext::new(element, &current_ctx, frame.size, frame.position);
            let wanted = cache.element_ids[next];
            let mut child = None;
            element.visit_retained_children(&mut |index, candidate| {
                if child.is_none() && candidate.id() == wanted {
                    child = Some((index, candidate));
                }
            });
            let Some((index, child)) = child else {
                return Scoped::Failed;
            };
            let input = child_input(element, &current_ctx, &mut base, child, index);
            element_path.push(element.id());
            geometry = input.geometry;
            clip_radius = input.clip_radius;
            current_ctx = input.ctx;
            origin_shift = frame.own_outset;
            element = child;
        }
        match settled {
            Some(node) if node == target => {}
            // Checked before collecting anything, so moving up costs one walk
            // down the chain, not a collection of each subtree on the way.
            Some(node) => return Scoped::Moved(node),
            None => return Scoped::Failed,
        }

        let mut specs = Vec::with_capacity(end - target);
        let mut element_ids = Vec::with_capacity(end - target);
        let mut clips = Vec::with_capacity(end - target);
        let mut clip_radii = Vec::with_capacity(end - target);
        let mut invalid_bounds = Vec::new();
        let mut new_elements = Vec::new();
        let mut interactive = Vec::new();
        cache.index();
        let mut deferral = Deferral {
            cache,
            logged,
            postponed: Vec::new(),
            kept: Vec::new(),
        };
        collect_render_tree_nodes(
            element,
            Some(&mut deferral),
            false,
            None,
            &current_ctx,
            scale,
            &self.element_nodes,
            &mut specs,
            &mut element_ids,
            &mut clips,
            &mut clip_radii,
            &mut invalid_bounds,
            &mut new_elements,
            &mut interactive,
            geometry,
            clip_radius,
            origin_shift,
            &mut element_path,
        );

        let Deferral { postponed, kept, .. } = deferral;

        if !invalid_bounds.is_empty() {
            return Scoped::Failed;
        }
        // The walk down found the root's geometry unchanged, computed the same
        // way the collector computes it.
        debug_assert!(
            specs[0].bounds == cache.specs[target].bounds
                && clips[0] == cache.clips[target]
                && clip_radii[0] == cache.clip_radii[target]
        );
        // A replacement of another shape — elements added, removed or moved
        // within it — is spliced in.
        let range = target..end;
        if !new_elements.is_empty()
            || element_ids != cache.element_ids[range.clone()]
            || specs.iter().enumerate().skip(1).any(|(offset, spec)| {
                spec.parent_index
                    != cache.specs[target + offset]
                        .parent_index
                        .map(|parent| parent - target)
            })
        {
            // What was kept is what the cache stored, but the tree may hold
            // newer geometry for it (a viewport moves its content during the
            // walk), and a splice writes what it is given.
            let mut specs = specs;
            let (mut clips, mut clip_radii) = (clips, clip_radii);
            for offset in kept.iter().cloned().flatten() {
                let node = specs[offset].existing_id.expect("kept nodes exist");
                let Ok(state) = self.tree.node_state(node) else {
                    return Scoped::Failed;
                };
                specs[offset].bounds = state.bounds;
                clips[offset] = state.clip;
                clip_radii[offset] = state.clip_radius;
            }
            let Some(render_ids) =
                self.splice_subtree(cache, target, end, specs, element_ids, clips, clip_radii)
            else {
                return Scoped::Failed;
            };
            self.note_postponed(postponed);
            self.adopt_interaction_bounds(&interactive, &render_ids[target..], scale);
            added.extend(new_elements.into_iter().map(|(index, element, context, element_path)| {
                AddedRenderNode {
                    element,
                    render_node: render_ids[target + index],
                    context,
                    element_path,
                }
            }));
            return Scoped::Done;
        }

        let updates = (0..specs.len())
            .filter(|&offset| {
                let node = target + offset;
                specs[offset].bounds != cache.specs[node].bounds
                    || clips[offset] != cache.clips[node]
                    || clip_radii[offset] != cache.clip_radii[node]
            })
            .map(|offset| NodeGeometry {
                node: cache.render_ids[target + offset],
                bounds: specs[offset].bounds,
                clip: clips[offset],
                clip_radius: clip_radii[offset],
            })
            .collect::<Vec<_>>();
        if self.tree.sync_geometry(&updates).is_err() {
            return Scoped::Failed;
        }

        // Elements of the replacement are new instances, and each interactive
        // one must be handed its render node again.
        self.adopt_interaction_bounds(&interactive, &cache.render_ids[range], scale);
        self.note_postponed(postponed);

        for (offset, spec) in specs.iter().enumerate() {
            let node = target + offset;
            cache.specs[node].bounds = spec.bounds;
            cache.clips[node] = clips[offset];
            cache.clip_radii[node] = clip_radii[offset];
        }
        Scoped::Done
    }

    /// Learns where the walk moved the nodes of `moved`.
    ///
    /// Later synchronizations write what differs from the stored geometry. A node that was moved
    /// without one and then goes back to where the last one left it would otherwise not be written.
    pub(super) fn note_moved(&mut self, moved: Vec<ElementId>) {
        if moved.is_empty() {
            return;
        }
        let Some(cache) = &mut self.sync_cache else {
            return;
        };
        for element in moved {
            let Some(&position) = cache.index().position.get(&element) else {
                continue;
            };
            if let Ok(state) = self.tree.node_state(cache.render_ids[position]) {
                cache.specs[position].bounds = state.bounds;
                cache.clips[position] = state.clip;
                cache.clip_radii[position] = state.clip_radius;
            }
        }
    }

    /// Remembers the elements a synchronization left the subtrees of, to bring
    /// them up to date when they show.
    fn note_postponed(&mut self, postponed: Vec<ElementId>) {
        if postponed.is_empty() {
            return;
        }
        self.sync_counts.postponed += postponed.len() as u64;
        self.postponed.extend(postponed);
        // What is new has not been checked against the current geometry.
        self.postponed_checked = None;
    }

    /// Replaces the stored subtree at `target..end` with one collected afresh,
    /// synchronizes the render tree's structure from the result and makes it
    /// the stored state. Returns the render node of every stored element, or
    /// `None` when the render tree refused the structure.
    #[allow(clippy::too_many_arguments)]
    fn splice_subtree(
        &mut self,
        cache: &mut SyncCache,
        target: usize,
        end: usize,
        specs: Vec<RenderNodeSpec>,
        element_ids: Vec<ElementId>,
        clips: Vec<Option<RenderRect>>,
        clip_radii: Vec<[f32; 4]>,
    ) -> Option<Vec<RenderNodeId>> {
        let removed = end - target;
        let inserted = specs.len();
        let total = cache.specs.len() - removed + inserted;
        // Positions after the subtree move by the difference in its size;
        // positions before it stay, and nothing after it has a parent inside it.
        let moved = |position: usize| {
            if position >= end {
                position - removed + inserted
            } else {
                position
            }
        };
        // Every stored node keeps its render node, and the geometry the render
        // tree holds for it now. That is not always what was stored: a viewport
        // moves its content during the walk (see
        // `aimer_widget::update_v2_render_node_geometry`), which no
        // synchronization records, so a stored scroll offset may be stale.
        let mut all_specs = Vec::with_capacity(total);
        let mut all_clips = Vec::with_capacity(total);
        let mut all_radii = Vec::with_capacity(total);
        let live = |position: usize| {
            let node = cache.render_ids[position];
            self.tree.node_state(node).ok().map(|state| (node, state))
        };
        for (position, spec) in cache.specs[..target].iter().enumerate() {
            let (node, state) = live(position)?;
            all_specs.push(RenderNodeSpec {
                existing_id: Some(node),
                bounds: state.bounds,
                ..*spec
            });
            all_clips.push(state.clip);
            all_radii.push(state.clip_radius);
        }
        // Only the new subtree names elements the render tree may not have yet.
        let root_parent = cache.specs[target].parent_index;
        all_clips.extend(clips);
        all_radii.extend(clip_radii);
        for (offset, spec) in specs.into_iter().enumerate() {
            all_specs.push(RenderNodeSpec {
                parent_index: if offset == 0 {
                    root_parent
                } else {
                    spec.parent_index.map(|parent| parent + target)
                },
                ..spec
            });
        }
        for (position, spec) in cache.specs.iter().enumerate().skip(end) {
            let (node, state) = live(position)?;
            all_specs.push(RenderNodeSpec {
                existing_id: Some(node),
                parent_index: spec.parent_index.map(moved),
                bounds: state.bounds,
            });
            all_clips.push(state.clip);
            all_radii.push(state.clip_radius);
        }
        let mut all_ids = Vec::with_capacity(total);
        all_ids.extend_from_slice(&cache.element_ids[..target]);
        all_ids.extend(element_ids);
        all_ids.extend_from_slice(&cache.element_ids[end..]);
        let render_ids = self
            .tree
            .sync_structure_with_clip_radii(&all_specs, &all_clips, &all_radii)
            .ok()?;
        self.element_nodes = Rc::new(all_ids.iter().copied().zip(render_ids.iter().copied()).collect());
        *cache = SyncCache::new(all_ids, all_specs, all_clips, all_radii, render_ids.clone());
        Some(render_ids)
    }
}

