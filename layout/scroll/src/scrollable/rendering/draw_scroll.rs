use aimer_attribute::position::Vec2d;
use aimer_attribute::size::ResolvedSize;
use aimer_canvas::Canvas;
use aimer_cupid::draw_cmd::Rect;
use aimer_events::element::ElementEvent;
use aimer_events::pointer::{PointerButton, PointerInfo};
use aimer_utils::AnimInstant;
use aimer_widget::base::BuildContext;
use aimer_widget::{Drawable, Element, LayoutElement};
use aimer_widget::{request_mouse_region_hover_reconciliation, with_deferred_mouse_region_hover_reconciliation};

use crate::raw_scroll::{DragMode, RawScrollableContainer};
use crate::scrollable::cache_extent::cache_rect;
use crate::scrollable::constants::{FRAME_REF_120, MAX_FRAME_DT, SNAP_EPSILON};
use crate::scrollable::recovery_end::finish_overscroll_recovery;

/// One pixel the way `velocity` goes, and none where it is zero.
#[inline]
fn axis_step(velocity: f32) -> f32 {
    if velocity == 0.0 { 0.0 } else { velocity.signum() }
}

/// Logical pixels kept between a revealed caret and the edge of the view.
const CARET_MARGIN: f32 = 16.0;
/// How much of a viewport has to show over the keyboard to reveal a field in it.
const ROOM_TO_REVEAL: f32 = 80.0;

fn snap_scroll_offset(offset: Vec2d, device_scale: f32) -> Vec2d {
    Vec2d {
        x: aimer_widget::snap_to_device_pixel(offset.x, device_scale),
        y: aimer_widget::snap_to_device_pixel(offset.y, device_scale),
    }
}

/// How far the visible content moved since the previous drawn frame, in the
/// child's coordinates.
///
/// The content is translated by the negated scroll offset, so the visible
/// rectangle travels opposite to it. `None` — the first frame — is no travel:
/// there is nothing yet to measure against, and a viewport that has never
/// moved has no direction to lead toward.
fn visible_travel(previous: Option<Vec2d>, offset: Vec2d) -> Vec2d {
    match previous {
        Some(previous) => Vec2d {
            x: previous.x - offset.x,
            y: previous.y - offset.y,
        },
        None => Vec2d::ZERO,
    }
}

fn intersect_rect(left: Rect, right: Rect) -> Rect {
    let x = left.x.max(right.x);
    let y = left.y.max(right.y);
    let right_edge = (left.x + left.width).min(right.x + right.width);
    let bottom_edge = (left.y + left.height).min(right.y + right.height);
    Rect::new(x, y, (right_edge - x).max(0.0), (bottom_edge - y).max(0.0))
}

impl<E: Element> Drawable for RawScrollableContainer<E> {
    /// Hit-tested over the scroll viewport as laid out.
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.layout_size(ctx))
    }

    #[inline]
    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.ctrl.scope_view.adopt(source.clone());
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("Scrollable")
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        let size = self.layout_size(ctx);
        ctx.device_scale.is_finite()
            && ctx.device_scale > 0.0
            && size.width.is_finite()
            && size.height.is_finite()
            && size.width >= 0.0
            && size.height >= 0.0
    }

    fn paint(&self, ctx: &BuildContext) {
        Canvas::of(ctx).finish();
    }

    fn paint_bounds(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.layout_size(ctx))
    }

    fn child_context<'a>(&self, ctx: &BuildContext<'a>, child: &dyn Element) -> Option<BuildContext<'a>> {
        let (viewport_w, viewport_h) = self.viewport_size(ctx);
        let viewport_w = viewport_w.min(1e7_f32);
        let viewport_h = viewport_h.min(1e7_f32);

        if child.id() == self.child.id() {
            let mut child_ctx = ctx.clone();
            child_ctx.box_constraint.min_width = child_ctx.box_constraint.min_width.min(viewport_w);
            child_ctx.box_constraint.min_height = child_ctx.box_constraint.min_height.min(viewport_h);
            child_ctx.box_constraint.max_width = viewport_w;
            child_ctx.box_constraint.max_height = viewport_h;
            child_ctx.parent_size = ResolvedSize {
                width: viewport_w,
                height: viewport_h,
            };
            self.ctrl.axis.unbound(&mut child_ctx.box_constraint);
            let offset = snap_scroll_offset(self.ctrl.visual_offset(self.ctrl.scroll_offset.get()), ctx.device_scale);
            let origin = ctx.parent_pos();
            child_ctx.set_parent_pos(Vec2d {
                x: origin.x + offset.x,
                y: origin.y + offset.y,
            });
            child_ctx.set_visible_rect(Some(cache_rect(
                self.ctrl.axis,
                Vec2d {
                    x: -offset.x,
                    y: -offset.y,
                },
                (viewport_w, viewport_h),
                Vec2d::ZERO,
            )));
            // The window above is larger than what is shown; a sticky descendant
            // follows the viewport itself.
            child_ctx.set_scroll_viewport((-offset.x, -offset.y, viewport_w, viewport_h));
            return Some(child_ctx);
        }

        let mut bar_ctx = ctx.clone();
        if self
            .vertical_scroll_bar
            .as_ref()
            .is_some_and(|bar| bar.id() == child.id())
        {
            let bar_h = self.ctrl.vertical_bar_length(viewport_h);
            bar_ctx.box_constraint.max_width = self.vertical_bar_width;
            bar_ctx.box_constraint.max_height = bar_h;
            bar_ctx.parent_size = ResolvedSize {
                width: self.vertical_bar_width,
                height: bar_h,
            };
            let origin = ctx.parent_pos();
            let across = self
                .ctrl
                .scroll_bar_placement
                .cross_offset(viewport_w, self.vertical_bar_width);
            bar_ctx.set_parent_pos(Vec2d {
                x: origin.x + across,
                y: origin.y,
            });
            return Some(bar_ctx);
        }
        if self
            .horizontal_scroll_bar
            .as_ref()
            .is_some_and(|bar| bar.id() == child.id())
        {
            let bar_w = self.ctrl.horizontal_bar_length(viewport_w);
            bar_ctx.box_constraint.max_width = bar_w;
            bar_ctx.box_constraint.max_height = self.horizontal_bar_height;
            bar_ctx.parent_size = ResolvedSize {
                width: bar_w,
                height: self.horizontal_bar_height,
            };
            let origin = ctx.parent_pos();
            let down = self
                .ctrl
                .scroll_bar_placement
                .cross_offset(viewport_h, self.horizontal_bar_height);
            bar_ctx.set_parent_pos(Vec2d {
                x: origin.x,
                y: origin.y + down,
            });
            return Some(bar_ctx);
        }
        None
    }

    fn child_geometry(&self, ctx: &BuildContext, child: &dyn Element) -> Option<(Rect, Option<Rect>)> {
        if !ctx.device_scale.is_finite() || ctx.device_scale <= 0.0 {
            return None;
        }
        let (viewport_w, viewport_h) = self.viewport_size(ctx);
        let viewport_w = viewport_w.min(1e7_f32);
        let viewport_h = viewport_h.min(1e7_f32);
        if !viewport_w.is_finite() || !viewport_h.is_finite() {
            return None;
        }

        if child.id() == self.child.id() {
            let child_ctx = self.child_context(ctx, child)?;
            let size = child.content_size(&child_ctx);
            let position = child.pos().unwrap_or_default();
            let offset = snap_scroll_offset(self.ctrl.visual_offset(self.ctrl.scroll_offset.get()), ctx.device_scale);
            let x = position.x + offset.x;
            let y = position.y + offset.y;
            let bounds = Rect::new(x, y, size.width, size.height);
            let viewport_clip = Rect::new(-x, -y, viewport_w, viewport_h);
            let clip = child
                .retained_clip(&child_ctx)
                .map(|child_clip| intersect_rect(viewport_clip, child_clip))
                .unwrap_or(viewport_clip);
            return Some((bounds, Some(clip)));
        }

        if self
            .vertical_scroll_bar
            .as_ref()
            .is_some_and(|bar| bar.id() == child.id())
        {
            let bar_ctx = self.child_context(ctx, child)?;
            let size = child.content_size(&bar_ctx);
            let bounds = if self.ctrl.axis.scrolls_vertically() {
                Rect::new(
                    self.ctrl
                        .scroll_bar_placement
                        .cross_offset(viewport_w, self.vertical_bar_width),
                    0.0,
                    size.width,
                    size.height,
                )
            } else {
                Rect::new(0.0, 0.0, 0.0, 0.0)
            };
            return Some((bounds, child.retained_clip(&bar_ctx)));
        }

        if self
            .horizontal_scroll_bar
            .as_ref()
            .is_some_and(|bar| bar.id() == child.id())
        {
            let bar_ctx = self.child_context(ctx, child)?;
            let size = child.content_size(&bar_ctx);
            let bounds = if self.ctrl.axis.scrolls_horizontally() {
                Rect::new(
                    0.0,
                    self.ctrl
                        .scroll_bar_placement
                        .cross_offset(viewport_h, self.horizontal_bar_height),
                    size.width,
                    size.height,
                )
            } else {
                Rect::new(0.0, 0.0, 0.0, 0.0)
            };
            return Some((bounds, child.retained_clip(&bar_ctx)));
        }
        None
    }

    fn update(&self, ctx: &BuildContext) {
        // println!("Scrollable drawing child: {})", self.child.name() );

        // The thumb highlight is resolved from the cursor below, in viewport terms.
        self.sync_viewport_origin();

        let scrolling_before_draw = self.ctrl.session.active.get();

        let (raw_viewport_w, raw_viewport_h) = self.viewport_size(ctx);
        // debug!("View port size: {:?} x {:?}", raw_viewport_w, raw_viewport_h);
        // Cap viewport size to avoid precision issues with f32::MAX in
        // shaders/transforms
        let max_dim = 1e7_f32;
        let viewport_w = raw_viewport_w.min(max_dim);
        let viewport_h = raw_viewport_h.min(max_dim);
        let previous_content_size = self.ctrl.cached_content_size.get();
        let previous_max_scroll = self.ctrl.cached_max_scroll.get();
        let previous_offset = self.ctrl.scroll_offset.get();
        // A viewport that scrolls both ways pins the bottom edge only.
        let preserve_content_end = self.ctrl.cached_content_size_valid.get()
            && if self.ctrl.axis.scrolls_vertically() {
                previous_max_scroll.y > SNAP_EPSILON
                    && (previous_offset.y + previous_max_scroll.y).abs() <= SNAP_EPSILON
            } else {
                previous_max_scroll.x > SNAP_EPSILON
                    && (previous_offset.x + previous_max_scroll.x).abs() <= SNAP_EPSILON
            };
        // Materialize and refine the visible window before physics can clamp
        // against its estimate and before any commands enter retained paint.
        let mut prepare_ctx = ctx.clone();
        prepare_ctx.box_constraint.min_width = prepare_ctx.box_constraint.min_width.min(viewport_w);
        prepare_ctx.box_constraint.min_height = prepare_ctx.box_constraint.min_height.min(viewport_h);
        prepare_ctx.box_constraint.max_width = viewport_w;
        prepare_ctx.box_constraint.max_height = viewport_h;
        prepare_ctx.parent_size = ResolvedSize {
            width: viewport_w,
            height: viewport_h,
        };
        self.ctrl.axis.unbound(&mut prepare_ctx.box_constraint);
        let initial_offset = self.ctrl.scroll_offset.get();
        let visible = Vec2d {
            x: -initial_offset.x,
            y: -initial_offset.y,
        };
        let window = cache_rect(self.ctrl.axis, visible, (viewport_w, viewport_h), Vec2d::ZERO);
        prepare_ctx.set_visible_rect(Some(window));
        prepare_ctx.set_scroll_viewport((visible.x, visible.y, viewport_w, viewport_h));
        let mut prepared_extent = self
            .anchored(visible, window, || self.child.prepare_layout(&prepare_ctx))
            .0;
        let initial_content_size = self.content_size(ctx);
        let mut content_size = initial_content_size;
        // Refining the end anchor can expose another window. Bound the work
        // just as the windowed flex layout bounds its own reconciliation.
        for _ in 0..3 {
            let offset = self.ctrl.scroll_offset.get();
            let visible = Vec2d {
                x: -offset.x,
                y: -offset.y,
            };
            let window = cache_rect(self.ctrl.axis, visible, (viewport_w, viewport_h), Vec2d::ZERO);
            prepare_ctx.set_visible_rect(Some(window));
            prepare_ctx.set_scroll_viewport((visible.x, visible.y, viewport_w, viewport_h));
            prepared_extent |= self
                .anchored(visible, window, || self.child.prepare_layout(&prepare_ctx))
                .0;
            let refined = self.child.computed_size(&prepare_ctx);
            if refined == content_size {
                break;
            }
            self.refresh_content_size_after_draw(ctx, viewport_w, viewport_h, content_size, true, preserve_content_end);
            content_size = refined;
        }
        if content_size != initial_content_size && self.ctrl.drag_mode.get() == DragMode::None && !scrolling_before_draw
        {
            // A layout shrink is not a user overscroll gesture. Settle an idle
            // viewport immediately instead of painting a spring-back frame.
            let offset = self.ctrl.clamp_offset(self.ctrl.scroll_offset.get());
            self.ctrl.set_scroll_offset(offset);
        }
        // A newly built scroll element can briefly report a predicted extent
        // before its windowed child paints and refines that prediction. Keep the
        // last known range for physics during that frame so a preserved offset
        // is not clamped toward the prediction before the child can correct it.
        let provisional_extent = !prepared_extent
            && self.ctrl.cached_content_size_valid.get()
            && self.ctrl.device_scale.get() == ctx.device_scale
            && previous_content_size != content_size
            && initial_content_size == content_size;
        let range_content_size = if provisional_extent {
            previous_content_size
        } else {
            self.ctrl.cached_content_size.set(content_size);
            self.ctrl.cached_content_size_valid.set(true);
            content_size
        };
        let transform = ctx.canvas.get_transform_translation();
        let layout_size = self.layout_size(ctx);
        let max_x = (range_content_size.width - viewport_w).max(0.0);
        // A keyboard floating over the bottom of the viewport hides that strip of content, so
        // the strip counts as range: what would end up under the keyboard can be scrolled above it.
        let covered = self.keyboard_cover(ctx, transform.1, viewport_h);
        let max_y = (range_content_size.height - (viewport_h - covered)).max(0.0);

        self.bounds
            .save(transform.0, transform.1, layout_size.width, layout_size.height);
        self.ctrl.cached_viewport.set((viewport_w, viewport_h));
        self.ctrl.cursor_pos.set(Some(ctx.cursor_pos()));

        let mut final_max = Vec2d { x: max_x, y: max_y };
        let user_max = self.ctrl.scroll_behavior.max_scroll;
        if user_max.x != f32::MAX {
            final_max.x = final_max.x.max(user_max.x);
        }
        if user_max.y != f32::MAX {
            final_max.y = final_max.y.max(user_max.y);
        }

        let range_before = self.ctrl.cached_max_scroll.get();
        self.ctrl.cached_max_scroll.set(final_max);
        // A reverse engine keeps its distance from the end through any change
        // of range: a prediction that is later corrected moves the offset by the
        // same amount, so rows between the viewport and the end do not shift.
        self.ctrl.follow_range_change(range_before, final_max);

        if prepared_extent && preserve_content_end {
            let mut offset = self.ctrl.scroll_offset.get();
            if self.ctrl.axis.scrolls_vertically() {
                offset.y = -final_max.y;
            } else {
                offset.x = -final_max.x;
            }
            self.ctrl.set_scroll_offset(offset);
        }

        if prepared_extent
            && content_size != previous_content_size
            && self.ctrl.drag_mode.get() == DragMode::None
            && !scrolling_before_draw
        {
            let offset = self.ctrl.clamp_offset(self.ctrl.scroll_offset.get());
            self.ctrl.set_scroll_offset(offset);
        }

        // Bars that float over one corner give it up to each other, which needs
        // to be known before either paints.
        self.ctrl
            .set_bar_corner(final_max, self.vertical_bar_width, self.horizontal_bar_height);

        let user_min = self.ctrl.scroll_behavior.min_scroll;
        self.ctrl.cached_min_scroll.set(Vec2d {
            x: user_min.x,
            y: user_min.y,
        });

        self.ctrl.device_scale.set(ctx.device_scale);

        self.ctrl.scope_view.publish(
            self.caret_scope(),
            aimer_attribute::Bounds::new(transform.0, transform.1, layout_size.width, layout_size.height),
            aimer_attribute::Bounds::new(transform.0, transform.1, viewport_w, viewport_h),
        );
        self.reveal_caret(ctx, transform, (viewport_w, viewport_h));
        if let Some(drag) = aimer_widget::edge_scroll::pending_for(self.caret_scope()) {
            let since_last_frame = self
                .ctrl
                .last_frame_time
                .get()
                .map_or(FRAME_REF_120, |last| AnimInstant::now().duration_since(last).as_secs_f32())
                .min(MAX_FRAME_DT);
            self.scroll_at_edge(ctx, transform, (viewport_w, viewport_h), drag, since_last_frame);
        }

        let mut offset = self.ctrl.scroll_offset.get();

        // A finger resting on the thumb takes it once the hold completes, and
        // that needs a frame because a finger at rest produces no events.
        if self.ctrl.thumb_holding() {
            self.settle_thumb_hold(
                aimer_utils::AnimInstant::now(),
                crate::scrollable::input::thumb_grab::HoldTrigger::Frame,
            );
        }

        if self.ctrl.drag_mode.get() == DragMode::None {
            // let vel = self.ctrl.pointer_velocity.get();
            // let vel_mag = (vel.x * vel.x + vel.y * vel.y).sqrt();
            // if vel_mag > VELOCITY_EPSILON {
            //     info!("[scroll] DRAW momentum vel_mag={:.2} offset=({:.1},{:.1})",
            // vel_mag, offset.x, offset.y); }
            let (new_offset, needs_redraw) = self.ctrl.update_momentum(offset);
            offset = new_offset;

            // A platform that cannot report a finger lift keeps its gesture
            // open through the browser's own momentum tail. Landing the
            // recovered edge is the last moment that gesture is still about
            // what the user did, so it is terminated here and the distance it
            // still owes is dropped — otherwise the queued tail stretches the
            // edge a second time. A no-op everywhere the platform reports the
            // lift itself.
            finish_overscroll_recovery(&self.ctrl, offset);

            if needs_redraw {
                self.ctrl.request_animation_frame();
            } else {
                // Not dragging and momentum/fling/spring-back have fully settled:
                // this is where a scroll session ends. `end_scroll` is edge-
                // triggered, so it fires the callback only once (on the actual
                // scrolling → idle transition) and is a no-op on later idle frames.
                self.ctrl.end_scroll();
            }
        }

        self.ctrl.set_scroll_offset(offset);

        // Level-triggered per-frame notification: fires `on_scroll` only when the
        // logical offset actually moved since the last frame (epsilon-guarded), so
        // it covers drags, wheel/keyboard, momentum, spring-back and programmatic
        // scrolls without emitting on idle frames.
        let moved = self.ctrl.notify_scroll();
        self.ctrl.record_draw_frame(scrolling_before_draw, moved);

        // Write-back: persist the live position so a full teardown/re-create can
        // restore it (see `scroll_storage`). Stored in logical (unscaled) pixels
        // to survive a scale change. Only when the user opted in via `storage_key`.
        if self.ctrl.remember_scroll_offset {
            crate::scrollable::scroll_storage::save_offset(&self.ctrl.storage_key, self.ctrl.persisted_offset(offset));
        }

        let offset = self.ctrl.visual_offset(offset);
        let snapped_offset = snap_scroll_offset(offset, ctx.device_scale);
        let travel = visible_travel(self.ctrl.last_drawn_offset.get(), snapped_offset);
        if travel != Vec2d::ZERO && ctx.is_rect_visible(0.0, 0.0, layout_size.width, layout_size.height) {
            // Moving retained content changes the pixels in the fixed
            // viewport even though no widget state or layout bounds changed.
            // Report that viewport before child hover reconciliation can add
            // smaller damage rectangles and accidentally promote them all to
            // a full-target repaint.
            aimer_widget::PaintDamageTracker::new().mark_current_bounds_clipped(
                ctx,
                layout_size,
                ResolvedSize {
                    width: aimer_widget::snap_to_device_pixel(viewport_w, ctx.device_scale),
                    height: aimer_widget::snap_to_device_pixel(viewport_h, ctx.device_scale),
                },
                true,
            );
        }
        let content_moved = travel != Vec2d::ZERO;
        self.ctrl.last_drawn_offset.set(Some(snapped_offset));

        // Clip to viewport
        ctx.canvas.save();

        // The offset is snapped to whole device pixels so text keeps a stable rasterization phase while
        // moving and adjacent child edges cannot develop sub-pixel seams.
        let offset_x = snapped_offset.x;
        let offset_y = snapped_offset.y;

        ctx.canvas.translate(Vec2d {
            x: offset_x,
            y: offset_y,
        });

        let mut child_ctx = ctx.clone();
        child_ctx.box_constraint.min_width = child_ctx.box_constraint.min_width.min(viewport_w);
        child_ctx.box_constraint.min_height = child_ctx.box_constraint.min_height.min(viewport_h);
        child_ctx.box_constraint.max_width = viewport_w;
        child_ctx.box_constraint.max_height = viewport_h;
        child_ctx.parent_size = ResolvedSize {
            width: viewport_w,
            height: viewport_h,
        };
        self.ctrl.axis.unbound(&mut child_ctx.box_constraint);
        // The child is asked to materialize more than fits on screen. Handing
        // down the exact viewport makes every consumer of `visible_rect` cull
        // to it, which puts a line's whole cost — build, layout, shaping,
        // highlighting, glyph rasterization — on the single frame its edge
        // crosses the boundary, and that frame is the pause the user feels.
        // The extra content is still clipped on the GPU by the viewport clip
        // set above, so it costs nothing to draw.
        let visible = Vec2d {
            x: -offset_x,
            y: -offset_y,
        };
        let child_window = cache_rect(self.ctrl.axis, visible, (viewport_w, viewport_h), travel);
        child_ctx.set_visible_rect(Some(child_window));
        child_ctx.set_scroll_viewport((visible.x, visible.y, viewport_w, viewport_h));

        if aimer_widget::has_active_v2_render_tree() {
            self.place_content(&child_ctx, (offset_x, offset_y), content_size, (viewport_w, viewport_h));

            if let Some(vertical_bar) = &self.vertical_scroll_bar {
                let active = self.ctrl.axis.scrolls_vertically();
                let bounds = if active {
                    Rect::new(
                        self.ctrl
                            .scroll_bar_placement
                            .cross_offset(viewport_w, self.vertical_bar_width),
                        0.0,
                        self.vertical_bar_width,
                        self.ctrl.vertical_bar_length(viewport_h),
                    )
                } else {
                    Rect::new(0.0, 0.0, 0.0, 0.0)
                };
                let _ = aimer_widget::update_v2_render_node_geometry(vertical_bar.id(), bounds, None);
            }
            if let Some(horizontal_bar) = &self.horizontal_scroll_bar {
                let active = self.ctrl.axis.scrolls_horizontally();
                let bounds = if active {
                    Rect::new(
                        0.0,
                        self.ctrl
                            .scroll_bar_placement
                            .cross_offset(viewport_h, self.horizontal_bar_height),
                        self.ctrl.horizontal_bar_length(viewport_w),
                        self.horizontal_bar_height,
                    )
                } else {
                    Rect::new(0.0, 0.0, 0.0, 0.0)
                };
                let _ = aimer_widget::update_v2_render_node_geometry(horizontal_bar.id(), bounds, None);
            }
        }

        // The viewport clip makes the content rectangle a known paint bound.
        // Check it before entering the erased child so an off-screen scrollable
        // still updates its physics and bounds without walking its content.
        if ctx.is_rect_visible(0.0, 0.0, viewport_w, viewport_h) {
            let draw_content = || {
                // A focused field painted in here reports its caret to this scrollable.
                let _caret_scope = aimer_widget::caret_reveal::enter_scope(self.caret_scope());
                let _keyboard =
                    aimer_widget::caret_reveal::enter_scrollable(self.clears_keyboard(ctx, transform.1, viewport_h));
                // Rows above the viewport that the content corrects while it
                // updates move the rows on screen. Follow them in this frame:
                // the content is placed again before anything is presented.
                let restoring = self.ctrl.restore_item.get().is_some();
                let ((), mut shift) = self.anchored(visible, child_window, || {
                    if aimer_widget::has_active_v2_render_tree() {
                        self.child.rebuild_if_dirty(&child_ctx);
                    }
                    // The position is left as the viewport's: where the content is drawn is in the canvas
                    // transform. A position that moved with the scroll would be another context for every
                    // row in every frame, and none could be left alone while it only moves.
                    self.child.update(&child_ctx);
                });
                // Content brought a remembered item back during its update, as a
                // list nested below other content does: the viewport moved
                // further than the window the content was just updated for, so
                // update it once more for the window it shows now. Only the frame
                // a viewport is built again pays for it.
                let restored = restoring && self.ctrl.restore_item.get().is_none();
                if restored && shift != 0.0 && aimer_widget::has_active_v2_render_tree() {
                    let moved =
                        snap_scroll_offset(self.ctrl.visual_offset(self.ctrl.scroll_offset.get()), ctx.device_scale);
                    let visible = Vec2d {
                        x: -moved.x,
                        y: -moved.y,
                    };
                    let window = cache_rect(self.ctrl.axis, visible, (viewport_w, viewport_h), Vec2d::ZERO);
                    let mut v2_child_ctx = child_ctx.clone();
                    v2_child_ctx.set_visible_rect(Some(window));
                    v2_child_ctx.set_scroll_viewport((visible.x, visible.y, viewport_w, viewport_h));
                    shift += self.anchored(visible, window, || self.child.update(&v2_child_ctx)).1;
                }
                // A remembered item has one frame to be brought back; content
                // that did not take it by now is not the content it was seen in.
                self.ctrl.restore_item.set(None);
                if shift != 0.0 && aimer_widget::has_active_v2_render_tree() {
                    let followed =
                        snap_scroll_offset(self.ctrl.visual_offset(self.ctrl.scroll_offset.get()), ctx.device_scale);
                    self.ctrl.last_drawn_offset.set(Some(followed));
                    self.place_content(
                        &child_ctx,
                        (followed.x, followed.y),
                        content_size,
                        (viewport_w, viewport_h),
                    );
                }

                if provisional_extent || !self.child.is_layout_stable() {
                    self.refresh_content_size_after_draw(
                        ctx,
                        viewport_w,
                        viewport_h,
                        content_size,
                        provisional_extent,
                        preserve_content_end,
                    );
                }
            };
            let should_dispatch_hover = if content_moved
                && self.ctrl.drag_mode.get() == DragMode::None
                && self.event_dispatcher.borrow().capture_count() == 0
            {
                let (_, needs_reconciliation) = with_deferred_mouse_region_hover_reconciliation(|| {
                    request_mouse_region_hover_reconciliation();
                    draw_content();
                });
                needs_reconciliation
            } else {
                draw_content();
                false
            };
            if should_dispatch_hover {
                // `draw_content` may have just rebuilt dirty descendants (such
                // as a row whose hover state changed on the previous frame)
                // within the same event frame that already checked this
                // dispatcher during pre-paint input (e.g. a wheel event).
                // Advance the event frame so `dispatch` refreshes its path
                // index against the post-rebuild tree instead of silently
                // failing to resolve the previous hover chain and dropping
                // its exits.
                aimer_widget::begin_event_frame();
                let event = ElementEvent::PointerMove(PointerInfo::mouse(ctx.cursor_pos(), PointerButton::Primary));
                let _ = self
                    .event_dispatcher
                    .borrow_mut()
                    .dispatch(&self.child, ctx.cursor_pos(), &event);
            }
        }

        // Restore before the scrollbars, which are separate nodes from the
        // clipped content whether they overlay it or reserve inline space.
        ctx.canvas.restore();

        if let Some(vertical_bar) = &self.vertical_scroll_bar
            && self.ctrl.axis.scrolls_vertically()
        {
            let bar_h = self.ctrl.vertical_bar_length(viewport_h);
            let mut bar_ctx = ctx.clone();
            bar_ctx.box_constraint.max_width = self.vertical_bar_width;
            bar_ctx.box_constraint.max_height = bar_h;
            bar_ctx.parent_size = ResolvedSize {
                width: self.vertical_bar_width,
                height: bar_h,
            };
            ctx.canvas.save();
            ctx.canvas.translate(Vec2d {
                x: self
                    .ctrl
                    .scroll_bar_placement
                    .cross_offset(viewport_w, self.vertical_bar_width),
                y: 0.0,
            });
            vertical_bar.update(&bar_ctx);
            ctx.canvas.restore();
        }
        if let Some(horizontal_bar) = &self.horizontal_scroll_bar
            && self.ctrl.axis.scrolls_horizontally()
        {
            let bar_w = self.ctrl.horizontal_bar_length(viewport_w);
            let mut bar_ctx = ctx.clone();
            bar_ctx.box_constraint.max_width = bar_w;
            bar_ctx.box_constraint.max_height = self.horizontal_bar_height;
            bar_ctx.parent_size = ResolvedSize {
                width: bar_w,
                height: self.horizontal_bar_height,
            };
            ctx.canvas.save();
            ctx.canvas.translate(Vec2d {
                x: 0.0,
                y: self
                    .ctrl
                    .scroll_bar_placement
                    .cross_offset(viewport_h, self.horizontal_bar_height),
            });
            horizontal_bar.update(&bar_ctx);
            ctx.canvas.restore();
        }
    }
}

impl<E: Element> RawScrollableContainer<E> {
    /// Runs `layout` of the content with this viewport as its scroll anchor, and
    /// moves the offset by however far content above the viewport moved, so the
    /// content on screen stays where it is. Returns what `layout` returned and
    /// that distance.
    ///
    /// `visible` is where the viewport begins in the content and `window` the
    /// rectangle the content was handed, which begins at or before it. A reverse
    /// viewport keeps its distance from the end instead, so it anchors nothing
    /// and lets nothing inside it move a viewport around it.
    /// Names this scrollable to `caret_reveal`, stable for as long as its state is.
    #[inline]
    fn caret_scope(&self) -> usize {
        std::rc::Rc::as_ptr(&self.ctrl) as usize
    }

    /// Where the on-screen keyboard's top edge is, in logical window pixels, or `None` while
    /// there is no keyboard.
    #[inline]
    fn keyboard_top(&self, ctx: &BuildContext) -> Option<f32> {
        let keyboard = aimer_widget::keyboard_insets();
        if !keyboard.is_visible() {
            return None;
        }
        let window_height = aimer_widget::WindowMetrics::of(ctx.window()).logical_size().height;
        Some(window_height - keyboard.bottom)
    }

    /// How much of the viewport's bottom the keyboard covers, in logical pixels.
    ///
    /// `origin_y` is the viewport's top in the window. Zero for a viewport that ends
    /// above the keyboard (a `KeyboardAvoiding` around it already took the strip), for a reverse
    /// scrollable, whose range is anchored at the other end, and for a viewport that does not
    /// scroll vertically.
    #[inline]
    fn keyboard_cover(&self, ctx: &BuildContext, origin_y: f32, viewport_h: f32) -> f32 {
        if self.ctrl.reverse || !self.ctrl.axis.scrolls_vertically() {
            return 0.0;
        }
        let Some(keyboard_top) = self.keyboard_top(ctx) else {
            return 0.0;
        };
        (origin_y + viewport_h - keyboard_top).clamp(0.0, viewport_h.max(0.0))
    }

    /// Whether a field in here can be scrolled above the keyboard: this viewport scrolls that
    /// way and enough of it shows over the keyboard. Where it is without the lift of the
    /// page counts, which depends on the answer.
    #[inline]
    fn clears_keyboard(&self, ctx: &BuildContext, origin_y: f32, viewport_h: f32) -> bool {
        self.keyboard_top(ctx).is_none_or(|keyboard_top| {
            let shows = keyboard_top - origin_y - aimer_widget::caret_reveal::layer_lift();
            !self.ctrl.reverse && self.ctrl.axis.scrolls_vertically() && shows >= viewport_h.min(ROOM_TO_REVEAL)
        })
    }

    /// Scrolls to the focused field's caret when something asked for it and this is the
    /// innermost scrollable around it.
    ///
    /// The caret is in logical window pixels and the viewport, once the keyboard's share of
    /// the window is taken off, is compared against it in the same space. A user's drag
    /// ends the request: looking away from the caret on purpose is not undone.
    fn reveal_caret(&self, ctx: &BuildContext, origin: (f32, f32), viewport: (f32, f32)) {
        let Some(region) = aimer_widget::caret_reveal::pending_for(self.caret_scope()) else {
            return;
        };
        if self.ctrl.drag_mode.get() != DragMode::None {
            aimer_widget::caret_reveal::cancel_reveal();
            return;
        }
        let axis = self.ctrl.axis;
        // How far the content has to move toward its end, in logical pixels.
        let mut delta = Vec2d::ZERO;
        if axis.scrolls_vertically() {
            let (view_start, mut view_end) = (origin.1, (origin.1 + viewport.1));
            let mut target = region;
            // A scrollable that runs under the keyboard (nothing around it makes room)
            // still must not leave the caret behind it.
            if let Some(keyboard_top) = self.keyboard_top(ctx) {
                if keyboard_top > view_start {
                    view_end = view_end.min(keyboard_top);
                }
                // The keyboard came up for the whole field, so all of it shows if it can.
                let field = aimer_widget::caret_reveal::published_field();
                if field.bottom - field.top + 2.0 * CARET_MARGIN <= view_end - view_start {
                    target = field;
                }
            }
            delta.y =
                aimer_widget::caret_reveal::reveal_delta(view_start, view_end, target.top, target.bottom, CARET_MARGIN);
        }
        if axis.scrolls_horizontally() {
            let (view_start, view_end) = (origin.0, (origin.0 + viewport.0));
            delta.x =
                aimer_widget::caret_reveal::reveal_delta(view_start, view_end, region.left, region.right, CARET_MARGIN);
        }
        if delta == Vec2d::ZERO {
            aimer_widget::caret_reveal::settled();
            return;
        }
        let before = self.ctrl.scroll_offset.get();
        // The internal offset is negative toward the content end.
        let target = Vec2d {
            x: before.x - delta.x,
            y: before.y - delta.y,
        };
        let range_ready = !self.ctrl.awaiting_first_range();
        let target = if range_ready {
            self.ctrl.clamp_offset(target)
        } else {
            before
        };
        let moved = Vec2d {
            x: before.x - target.x,
            y: before.y - target.y,
        };
        if target != before {
            self.ctrl.cancel_fling();
            self.ctrl.set_scroll_offset(target);
        }
        aimer_widget::caret_reveal::consume_by(moved.x, moved.y);
        // The next update answers the rest: the keyboard may still be making room.
        self.ctrl.request_animation_frame();
    }

    /// Moves the content while a drag, such as a selection knob, is held at an edge
    /// of this viewport, by as far as `elapsed` seconds carry it.
    ///
    /// An axis that has nothing to move, because the finger is clear of its edges or
    /// the content is at its end, is left to the scrollable around this one.
    fn scroll_at_edge(
        &self,
        ctx: &BuildContext,
        origin: (f32, f32),
        viewport: (f32, f32),
        drag: aimer_widget::edge_scroll::EdgeDrag,
        elapsed: f32,
    ) {
        use aimer_widget::edge_scroll::{edge_velocity, hand_over, scrolled};

        let axis = self.ctrl.axis;
        let ready = !self.ctrl.awaiting_first_range();
        let mut view_end = origin.1 + viewport.1;
        // Behind the keyboard there is no edge to reach.
        if let Some(keyboard_top) = self.keyboard_top(ctx)
            && keyboard_top > origin.1
        {
            view_end = view_end.min(keyboard_top);
        }
        let view_y = axis.scrolls_vertically().then_some((origin.1, view_end));
        let view_x = axis.scrolls_horizontally().then_some((origin.0, origin.0 + viewport.0));
        let speed = |asked: bool, view: Option<(f32, f32)>, at: f32| match view {
            Some((start, end)) if ready && asked => edge_velocity(start, end, at),
            _ => 0.0,
        };
        let velocity = Vec2d {
            x: speed(drag.horizontal, view_x, drag.at.x),
            y: speed(drag.vertical, view_y, drag.at.y),
        };
        // The internal offset is negative toward the content end. Whether there is
        // room is asked with a whole pixel, not with this frame's step, which can be
        // too small to show in the offset of a long page.
        let before = self.ctrl.scroll_offset.get();
        let probe = self.ctrl.clamp_offset(Vec2d {
            x: before.x - axis_step(velocity.x),
            y: before.y - axis_step(velocity.y),
        });
        let (moves_x, moves_y) = (probe.x != before.x, probe.y != before.y);
        if drag.vertical && !moves_y {
            hand_over(true, view_y);
        }
        if drag.horizontal && !moves_x {
            hand_over(false, view_x);
        }
        if !moves_x && !moves_y {
            return;
        }
        let target = self.ctrl.clamp_offset(Vec2d {
            x: if moves_x { before.x - velocity.x * elapsed } else { before.x },
            y: if moves_y { before.y - velocity.y * elapsed } else { before.y },
        });
        self.ctrl.cancel_fling();
        self.ctrl.begin_scroll();
        self.ctrl.set_scroll_offset(target);
        scrolled();
        // Not a scroll frame: the selection has to be placed again as well.
        aimer_events::window::request_animation_frame();
    }

    fn anchored<R>(&self, visible: Vec2d, window: (f32, f32, f32, f32), layout: impl FnOnce() -> R) -> (R, f32) {
        // Anchoring follows one position, which is the vertical one when the
        // viewport scrolls both ways.
        let (axis, margin) = if self.ctrl.axis.scrolls_vertically() {
            (aimer_widget::AnchorAxis::Vertical, visible.y - window.1)
        } else {
            (aimer_widget::AnchorAxis::Horizontal, visible.x - window.0)
        };
        let axis = (!self.ctrl.reverse).then_some(axis);
        // A viewport built again at a remembered position asks the content to
        // bring back the item it began in, until a layout takes it.
        let restore = self.ctrl.restore_item.take();
        let (result, report) = aimer_widget::scroll_anchor_frame(axis, margin, restore, layout);
        if !report.restored {
            self.ctrl.restore_item.set(restore);
        }
        let shift = report.shift;
        let mut offset = self.ctrl.scroll_offset.get();
        if shift != 0.0 {
            if self.ctrl.axis.scrolls_vertically() {
                offset.y -= shift;
            } else {
                offset.x -= shift;
            }
            self.ctrl.set_scroll_offset(offset);
            offset = self.ctrl.scroll_offset.get();
        }
        if self.ctrl.remember_scroll_offset
            && let Some(item) = report.item
        {
            crate::scrollable::scroll_storage::save_item(
                &self.ctrl.storage_key,
                aimer_widget::AnchorItem {
                    index: item.index,
                    into: item.into,
                },
                self.ctrl.persisted_offset(offset),
            );
        }
        (result, shift)
    }

    /// Places the content's render node for the snapped scroll `offset`, clipped
    /// to the viewport.
    fn place_content(
        &self,
        child_ctx: &BuildContext,
        (offset_x, offset_y): (f32, f32),
        content_size: ResolvedSize,
        (viewport_w, viewport_h): (f32, f32),
    ) {
        let child_pos = self.child.pos().unwrap_or_default();
        let child_x = child_pos.x + offset_x;
        let child_y = child_pos.y + offset_y;
        let bounds = Rect::new(child_x, child_y, content_size.width, content_size.height);
        let viewport_clip = Rect::new(-child_x, -child_y, viewport_w, viewport_h);
        let clip = self
            .child
            .retained_clip(child_ctx)
            .map(|child_clip| intersect_rect(viewport_clip, child_clip))
            .or(Some(viewport_clip));
        let _ = aimer_widget::update_v2_render_node_geometry(self.child.id(), bounds, clip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_frame_has_no_direction_to_lead_toward() {
        let travel = visible_travel(None, Vec2d { x: 3.0, y: 40.0 });

        assert_eq!(travel, Vec2d::ZERO);
    }

    #[test]
    fn scrolling_toward_the_content_end_moves_the_visible_rect_forward() {
        // Scrolling down translates the content up, i.e. to a more negative
        // offset, while the visible rectangle moves down the content.
        let travel = visible_travel(Some(Vec2d { x: 0.0, y: -100.0 }), Vec2d { x: 0.0, y: -140.0 });

        assert_eq!(travel.y, 40.0);
    }

    #[test]
    fn scroll_translation_snaps_scaled_offsets_to_physical_pixels() {
        let offset = Vec2d { x: -10.49, y: -20.51 };

        let snapped = snap_scroll_offset(offset, 1.0);

        assert_eq!(snapped.x, -10.0);
        assert_eq!(snapped.y, -21.0);
        assert_eq!(snapped.x.fract(), 0.0);
        assert_eq!(snapped.y.fract(), 0.0);
    }
}
