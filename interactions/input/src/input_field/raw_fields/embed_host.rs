use aimer_events::pointer::{PointerButton, PointerInfo};

use aimer_cupid::draw_cmd::Rect;

use super::*;

/// Where an embedded widget is drawn, in physical pixels relative to the field's
/// outer local origin, the same space the caret is placed in.
#[derive(Clone, Copy, Default, PartialEq)]
struct EmbedPlacement {
    offset: Vec2d,
    size: ResolvedSize,
    /// The part of the field the widget may draw in, as `(x, y, width, height)`: the box of the text,
    /// which is not the whole field (the margin of line numbers is beside it) and which a widget
    /// scrolled sideways or half out of the top would otherwise spill over.
    clip: (f32, f32, f32, f32),
}

impl EmbedPlacement {
    /// Where the render node of an embed placed here goes: its bounds, in logical pixels local to the
    /// field, and the clip to the box of the text, in logical pixels local to the embed. `scale` is
    /// finite and positive.
    fn node_place(&self, scale: f32) -> (Rect, Rect) {
        let (offset, size, clip) = (self.offset, self.size, self.clip);
        (
            Rect::new(offset.x / scale, offset.y / scale, size.width / scale, size.height / scale),
            Rect::new((clip.0 - offset.x) / scale, (clip.1 - offset.y) / scale, clip.2 / scale, clip.3 / scale),
        )
    }

    /// The part of the field the widget can be seen in, in the field's space: what is within both the box of the text,
    /// which is all the field draws the widget in, and `visible`, what is seen of the field itself.
    fn seen(&self, visible: Option<(f32, f32, f32, f32)>) -> Option<(f32, f32, f32, f32)> {
        let (clip_x, clip_y, clip_width, clip_height) = self.clip;
        if clip_width <= 0.0 || clip_height <= 0.0 {
            return visible;
        }
        let Some((x, y, width, height)) = visible else {
            return Some(self.clip);
        };
        let (left, top) = (x.max(clip_x), y.max(clip_y));
        let right = (x + width).min(clip_x + clip_width);
        let bottom = (y + height).min(clip_y + clip_height);
        Some((left, top, (right - left).max(0.0), (bottom - top).max(0.0)))
    }
}

/// A rectangle the field published for an embed, in logical pixels relative to
/// the field's outer local origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PublishedEmbed {
    pub key: u64,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// The box of the text, `(x, y, width, height)`, in the same space.
    pub clip: (f32, f32, f32, f32),
}

impl PublishedEmbed {
    /// Whether the point `(x, y)` is on the part of the embed that shows: inside its box and inside
    /// the clip, which a text scrolled sideways leaves the box overhanging, over the margin beside it.
    fn covers(&self, x: f32, y: f32) -> bool {
        let (clip_x, clip_y, clip_width, clip_height) = self.clip;
        x >= self.x
            && x <= self.x + self.width
            && y >= self.y
            && y <= self.y + self.height
            && (clip_width <= 0.0
                || (x >= clip_x && x <= clip_x + clip_width && y >= clip_y && y <= clip_y + clip_height))
    }
}

/// Places an embedded widget at the rectangle its box was laid out at.
///
/// Like the caret's placement it is out of flow: the field decides where it
/// goes, and nothing about it takes part in the field's own layout. Unlike the
/// caret it is a hit-test target, so a click on the embedded widget reaches the
/// widget and not the text under it.
struct RawEmbedPlacement {
    child: Rc<AnyElement>,
    placement: Rc<Cell<EmbedPlacement>>,
}

impl VisitorElement for RawEmbedPlacement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref().as_ref());
    }
}

impl Element for RawEmbedPlacement {
    fn name(&self) -> &'static str {
        "TextFieldEmbedPlacement"
    }
}

impl EventElement for RawEmbedPlacement {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}

impl Rebuildable for RawEmbedPlacement {
    /// Only hands a mark on to its child; see [`Rebuildable::forwards_marks_only`].
    #[inline]
    fn forwards_marks_only(&self) -> bool {
        true
    }

    fn is_carry_state(&self) -> bool {
        self.child.is_carry_state()
    }

    fn with_rebuild_context(&self, ctx: &BuildContext, callback: &mut dyn FnMut(&BuildContext)) {
        self.child.with_rebuild_context(ctx, callback);
    }
}

impl LayoutElement for RawEmbedPlacement {
    fn pos(&self) -> Option<Vec2d> {
        Some(self.placement.get().offset)
    }

    fn layout(&self, _ctx: &BuildContext) -> ResolvedSize {
        self.placement.get().size
    }

    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        self.placement.get().size
    }

    fn content_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        self.placement.get().size
    }
}

impl RawEmbedPlacement {
    /// What the widget is given to build and draw with: the size of its box, and the part of it that is seen. A widget
    /// that draws only what is seen, such as a long text, is told nothing of that by what is above the field where the
    /// field scrolls itself, and would draw its first screens and no more.
    fn context_of_child<'a>(&self, ctx: &BuildContext<'a>) -> BuildContext<'a> {
        let placement = self.placement.get();
        let mut child_ctx = ctx.clone();
        child_ctx.parent_size = placement.size;
        child_ctx.box_constraint = aimer_attribute::BoxConstraint {
            min_width: 0.0,
            min_height: 0.0,
            max_width: placement.size.width,
            max_height: placement.size.height,
        };
        child_ctx.set_visible_rect(placement.seen(ctx.visible_rect()).map(|(x, y, width, height)| {
            (x - placement.offset.x, y - placement.offset.y, width, height)
        }));
        child_ctx
    }
}

impl Drawable for RawEmbedPlacement {
    fn update(&self, ctx: &BuildContext) {
        let child_ctx = self.context_of_child(ctx);
        ctx.canvas.save();
        ctx.canvas.translate(self.placement.get().offset);
        self.child.update(&child_ctx);
        ctx.canvas.restore();
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, _ctx: &BuildContext) {}

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        // The same context as it is drawn with: a widget that lays out what is seen would else lay out two things in
        // a frame.
        self.child.sync_paint_geometry(&self.context_of_child(ctx));
    }
}

struct EmbedChild {
    key: u64,
    /// The embedded widget's element, measured before it is placed.
    child: Rc<AnyElement>,
    wrapper: Box<AnyElement>,
    placement: Rc<Cell<EmbedPlacement>>,
}

impl EmbedChild {
    /// Moves the render node of the widget from where it was placed to where it is now, if it is the
    /// size it was. Returns whether it did.
    fn move_node(&self, from: EmbedPlacement, to: EmbedPlacement, scale: f32) -> bool {
        if from.size != to.size || !scale.is_finite() {
            return false;
        }
        let place = |placement: EmbedPlacement| {
            let (bounds, clip) = placement.node_place(scale);
            (bounds, Some(clip))
        };
        aimer_widget::move_v2_render_node(self.wrapper.id(), place(from), place(to))
    }
}

/// A press on an embedded widget. The release that comes next need not be its own: a menu that the press opens takes
/// the release of it, and the press of the click that closes the menu, so the field sees one half of each.
#[derive(Clone, Copy)]
pub(crate) struct EmbedPress {
    button: PointerButton,
    at: Vec2d,
}

impl EmbedPress {
    #[inline]
    pub(crate) fn of(press: &PointerInfo) -> Self {
        Self { button: press.button, at: press.pos }
    }

    /// Whether `release` ends this press as a click that asks to edit what the widget shows: both of the primary
    /// button, in the same place. A secondary click is for a menu, and moving the cursor for it would scroll the text
    /// to the start of the block.
    pub(crate) fn is_edit_click(self, release: &PointerInfo) -> bool {
        let tolerance = aimer_gesture::tap_tolerance(release.source);
        self.button == PointerButton::Primary
            && release.button == PointerButton::Primary
            && (release.pos.x - self.at.x).abs() <= tolerance
            && (release.pos.y - self.at.y).abs() <= tolerance
    }
}

/// The embedded widgets of one text field, kept for as long as the field's state
/// lives.
///
/// The field element is rebuilt with its widget, which would throw away every
/// embedded widget and the state in it, so the state owns this store and each
/// rebuilt element finds the same children in it. The children it holds change
/// while it stays in the tree, which is what
/// [`aimer_widget::notify_live_children_changed`] is for.
pub(crate) struct EmbedStore {
    /// Only ever borrowed from the single render thread, and never across a call
    /// that can resize the list: [`EmbedStore::ensure`] pushes and
    /// [`EmbedStore::sync`] retains, and the visitors only read.
    children: std::cell::UnsafeCell<Vec<EmbedChild>>,
    /// What the field last said about where its embeds are.
    published: RefCell<Vec<PublishedEmbed>>,
    /// Heights found by measuring, by embed key and measured width (see [`Self::measured_key`]). Asked
    /// many times a frame, so its hasher is the one for keys that are digests, not the general one.
    measured: RefCell<std::collections::HashMap<u128, f32, aimer_cupid::utilities::IdBuildHasher>>,
    /// How many times widgets were let go of. One that is built again under the key of one that was let
    /// go of can be another height, and a height does not change otherwise.
    drops: Cell<u64>,
    /// The press that landed on an embedded widget and whose release the field has not seen.
    pressed: Cell<Option<EmbedPress>>,
}

impl Default for EmbedStore {
    fn default() -> Self {
        Self {
            children: std::cell::UnsafeCell::new(Vec::new()),
            published: RefCell::new(Vec::new()),
            measured: RefCell::new(std::collections::HashMap::default()),
            drops: Cell::new(0),
            pressed: Cell::new(None),
        }
    }
}

impl EmbedStore {
    #[inline]
    fn children(&self) -> &Vec<EmbedChild> {
        // A shared read of a list only `ensure` and `sync` mutate.
        unsafe { &*self.children.get() }
    }

    /// The number of embedded widgets alive.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.children().len()
    }

    /// The key a measured height is kept under: the embed's, and the width it was measured at.
    #[inline]
    fn measured_key(embed_key: u64, width: f32) -> u128 {
        (u128::from(embed_key) << 32) | u128::from(width.to_bits())
    }

    /// Whether the embed `key` has its element already.
    #[inline]
    fn has(&self, key: u64) -> bool {
        self.children().iter().any(|child| child.key == key)
    }

    /// The element of the embed `key`, built from `embed` if there is none yet.
    fn ensure(&self, embed: &TextEmbed, ctx: &BuildContext) -> Rc<AnyElement> {
        if let Some(child) = self.children().iter().find(|child| child.key == embed.key()) {
            return Rc::clone(&child.child);
        }
        let element = Rc::new(embed.build().to_element(ctx));
        let placement = Rc::new(Cell::new(EmbedPlacement::default()));
        let wrapper = Box::new(
            RawEmbedPlacement {
                child: Rc::clone(&element),
                placement: Rc::clone(&placement),
            }
            .boxed(),
        );
        // Not held across anything that can resize the list.
        unsafe { &mut *self.children.get() }.push(EmbedChild {
            key: embed.key(),
            child: Rc::clone(&element),
            wrapper,
            placement,
        });
        aimer_widget::notify_live_children_changed();
        element
    }

    /// The height, in physical pixels, the embed takes in a field `width` wide.
    ///
    /// A fixed height is its logical value at `ctx`'s scale. Otherwise the widget
    /// is measured the way a flex pass measures a child, with the main axis
    /// unbounded, and the answer is remembered for that width.
    pub(crate) fn height(&self, embed: &TextEmbed, width: f32, ctx: &BuildContext) -> f32 {
        let scale = if ctx.scale > 0.0 { ctx.scale } else { 1.0 };
        // Whatever decides the height, the widget has to exist to be placed. It is looked for without
        // taking a hold of it: this is asked for every embed several times a frame, and the element is
        // only wanted by the one ask that measures.
        let key = embed.key();
        if !self.has(key) {
            drop(self.ensure(embed, ctx));
        }
        if let EmbedHeight::Fixed(height) = embed.height() {
            return if height.is_finite() { height.max(0.0) * scale } else { 0.0 };
        }
        let cache_key = Self::measured_key(key, width);
        if let Some(height) = self.measured.borrow().get(&cache_key) {
            return *height;
        }
        let child = self.ensure(embed, ctx);
        let mut measuring = ctx.clone();
        measuring.parent_size = ResolvedSize { width, height: f32::INFINITY };
        measuring.box_constraint = aimer_attribute::BoxConstraint {
            min_width: 0.0,
            min_height: 0.0,
            max_width: width,
            max_height: f32::INFINITY,
        };
        let height = child.computed_size(&measuring).height;
        let height = if height.is_finite() { height.max(0.0) } else { 0.0 };
        self.measured.borrow_mut().insert(cache_key, height);
        height
    }

    /// What the heights of the embeds are known by: another once one of them can be another height.
    #[inline]
    pub(crate) fn heights_version(&self) -> u64 {
        self.drops.get()
    }

    /// Records where the field laid its embeds out this frame.
    pub(crate) fn publish(&self, embeds: Vec<PublishedEmbed>) {
        *self.published.borrow_mut() = embeds;
    }

    /// Whether the field has published any embed, which is the only time the
    /// host has anything to place.
    #[inline]
    pub(crate) fn has_published(&self) -> bool {
        !self.published.borrow().is_empty()
    }

    /// Moves every embedded widget to its published rectangle and drops the ones
    /// the field no longer shows. Returns whether the render tree has to place them again: it does
    /// not for those that only moved, as they do in a field that scrolls, since their nodes are moved
    /// here.
    pub(crate) fn sync(&self, scale: f32) -> bool {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let published = self.published.borrow();
        let mut changed = false;
        for child in self.children() {
            let placement = published
                .iter()
                .find(|embed| embed.key == child.key)
                .map(|embed| EmbedPlacement {
                    offset: Vec2d { x: embed.x * scale, y: embed.y * scale },
                    size: ResolvedSize { width: embed.width * scale, height: embed.height * scale },
                    clip: (embed.clip.0 * scale, embed.clip.1 * scale, embed.clip.2 * scale, embed.clip.3 * scale),
                })
                .unwrap_or_default();
            let previous = child.placement.replace(placement);
            if previous != placement && !child.move_node(previous, placement, scale) {
                changed = true;
            }
        }
        let alive = self
            .children()
            .iter()
            .filter(|child| published.iter().any(|embed| embed.key == child.key))
            .count();
        if alive != self.children().len() {
            // No visitor is running: this is the update pass, which nothing
            // else's visit is part of.
            unsafe { &mut *self.children.get() }
                .retain(|child| published.iter().any(|embed| embed.key == child.key));
            self.measured
                .borrow_mut()
                .retain(|measured, _| published.iter().any(|embed| u128::from(embed.key) == measured >> 32));
            self.drops.set(self.drops.get() + 1);
            aimer_widget::notify_live_children_changed();
            changed = true;
        }
        changed
    }

    /// The embed under the point `(x, y)`, in logical pixels from the field's outer
    /// origin, by the rectangles the field published.
    pub(crate) fn published_at(&self, x: f32, y: f32) -> Option<PublishedEmbed> {
        self.published.borrow().iter().find(|embed| embed.covers(x, y)).copied()
    }

    /// Where the embed whose element is `child` is, for the render tree: its bounds, in logical
    /// pixels local to the field, and the clip to the box of the text, in logical pixels local to the
    /// embed. `None` for any other child.
    pub(crate) fn geometry_of(
        &self,
        child: &dyn Element,
        scale: f32,
    ) -> Option<(Rect, Rect)> {
        let placement = self.children().iter().find(|embed| embed.wrapper.id() == child.id())?.placement.get();
        if !(scale.is_finite() && scale > 0.0) {
            return None;
        }
        Some(placement.node_place(scale))
    }

    /// Notes the press that landed on an embedded widget, or that there is none to wait for.
    #[inline]
    pub(crate) fn set_pressed(&self, pressed: Option<EmbedPress>) {
        self.pressed.set(pressed);
    }

    /// Takes the note of a press on an embedded widget, if there is one.
    #[inline]
    pub(crate) fn take_pressed(&self) -> Option<EmbedPress> {
        self.pressed.take()
    }

    /// Whether the point `(x, y)`, in logical pixels from the field's outer
    /// origin, is over an embedded widget, by the rectangles the field published.
    pub(crate) fn published_contains(&self, x: f32, y: f32) -> bool {
        self.published.borrow().iter().any(|embed| embed.covers(x, y))
    }

    /// Updates every embedded widget, translated to its place.
    pub(crate) fn update(&self, ctx: &BuildContext) {
        for child in self.children() {
            child.wrapper.update(ctx);
        }
    }

    pub(crate) fn visit<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        for child in self.children() {
            visitor(child.wrapper.as_ref().as_ref());
        }
    }

    /// The clip of the embed `key`, for tests.
    #[cfg(test)]
    pub(crate) fn clip_of(&self, key: u64) -> Option<(f32, f32, f32, f32)> {
        self.children().iter().find(|child| child.key == key).map(|child| child.placement.get().clip)
    }

    /// The placement of the embed `key`, for tests.
    #[cfg(test)]
    pub(crate) fn placement_of(&self, key: u64) -> Option<(Vec2d, ResolvedSize)> {
        self.children()
            .iter()
            .find(|child| child.key == key)
            .map(|child| (child.placement.get().offset, child.placement.get().size))
    }
}
