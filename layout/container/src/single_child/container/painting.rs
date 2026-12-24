use super::*;

impl<T: Element, D: Decoration> RawContainer<T, D> {
    pub(super) fn render(&self, ctx: &BuildContext) {
        ctx.canvas.save();

        let constraint = ctx.box_constraint;

        let parent_width = constraint.max_width;
        let parent_height = constraint.max_height;

        let (m_left, m_top, m_right, m_bottom) = self.margin(ctx);

        let box_width = match self.width {
            Dimension::Px(w) => w,
            Dimension::Percent(p) => parent_width * (p / 100.0) - (m_left + m_right),
            Dimension::Auto => parent_width - m_left - m_right,
        };

        let box_height = match self.height {
            Dimension::Px(h) => h,
            Dimension::Percent(p) => parent_height * (p / 100.0) - (m_top + m_bottom),
            Dimension::Auto => parent_height - m_top - m_bottom,
        };

        let (box_width, box_height) = self.fit_paint_box(
            ctx,
            (m_left, m_top, m_right, m_bottom),
            box_width.max(0.0),
            box_height.max(0.0),
        );

        // Use computed_size to get correct dimensions (handles unbounded/scrollable
        // case)
        let computed = self.computed_size(ctx);
        let (m_left_v, m_top_v, m_right_v, m_bottom_v) = self.margin(ctx);
        let draw_width = (computed.width - m_left_v - m_right_v).max(0.0);
        let draw_height = (computed.height - m_top_v - m_bottom_v).max(0.0);

        // Record the on-screen (logical) bounds every frame. `dispatch_event`
        // uses `pos_start_end` to decide whether an event lands on this element;
        // without live bounds an opaque container could never occlude an event
        // at a specific position (see `on_event`). Bounds start after the margin
        // translate and span the actually-drawn size (`draw_width`/`draw_height`).
        self.bounds
            .measure_offset(&ctx.canvas, (m_left, m_top), draw_width, draw_height);

        // Translate to the decorated box before painting. Margin is layout
        // space outside the complete decoration; it must not be filled by the
        // background, border, or outline.
        ctx.canvas.translate(Vec2d { x: m_left, y: m_top });

        let p_left = self.padding.left.resolve_inset(box_width);
        let p_top = self.padding.top.resolve_inset(box_height);
        let _p_right = self.padding.right.resolve_inset(box_width);
        let _p_bottom = self.padding.bottom.resolve_inset(box_height);

        let [b_left, b_top, b_right, b_bottom] = self.decoration_insets(box_width, box_height, ctx.device_scale);
        let clips_child = self
            .decoration()
            .child_clip_radius(
                ResolvedSize {
                    width: box_width,
                    height: box_height,
                },
                ctx.device_scale,
            )
            .is_some();

        // Draw decoration (background, border, outline)

        // Clip to inset rect (inside borders)
        let clip_x = b_left;
        let clip_y = b_top;
        let clip_w = (box_width - b_right - clip_x).max(0.0);
        let clip_h = (box_height - b_bottom - clip_y).max(0.0);

        ctx.canvas.translate(Vec2d {
            x: p_left + b_left,
            y: p_top + b_top,
        });

        let mut child_ctx = ctx.clone();
        child_ctx.set_paint_background(self.child_paint_background(ctx));
        let content_w = (box_width - p_left - b_left - _p_right - b_right).max(0.0);
        let content_h = (box_height - p_top - b_top - _p_bottom - b_bottom).max(0.0);
        constrain_child(
            &mut child_ctx,
            (
                m_left + m_right + p_left + _p_right + b_left + b_right,
                m_top + m_bottom + p_top + _p_bottom + b_top + b_bottom,
            ),
            (content_w, content_h),
        );
        child_ctx.parent_size = ResolvedSize {
            width: content_w,
            height: content_h,
        };

        // The child is drawn after translating the canvas by the margin and the
        // padding + border inset, so the visibility rect (used for scroll
        // culling) must be shifted by the same offset. Otherwise children of a
        // padded/margined container are culled too early and disappear before
        // they actually leave the viewport.
        let inset_x = m_left + p_left + b_left;
        let inset_y = m_top + p_top + b_top;
        child_ctx.set_visible_rect(
            ctx.visible_rect()
                .map(|(vx, vy, vw, vh)| (vx - inset_x, vy - inset_y, vw, vh)),
        );

        // The child may intentionally paint outside its measured content into
        // the padding area, so use the complete clipping region rather than
        // the child's nominal content bounds. That keeps unknown child bounds
        // conservative while still skipping the whole subtree when the clip
        // itself is outside the ancestor viewport.
        if !clips_child
            || ctx.is_rect_visible(m_left + clip_x, m_top + clip_y, clip_w, clip_h)
            || aimer_widget::may_escape_ancestor_clips()
        {
            self.child.update(&child_ctx);
        }
        ctx.canvas.restore();
    }
}
