//! What a debug build shows while a tool is on it: a badge saying the app is
//! being driven, another saying it is being inspected, and a marker where each
//! injected mouse or finger is.
//!
//! An injected event moves no real cursor and touches no real screen, so without
//! this a screenshot of a driven app shows nothing happening. The overlay is
//! two retained nodes painted above the application and its modals — the badges,
//! which change when someone attaches or leaves, and the pointers, which change
//! with every injected event and animate while a press ripples out. Like the
//! performance overlay it allocates nothing and draws nothing while nobody is
//! attached, and a debug build is the only one that has it.
//!
//! The mouse is drawn as the cursor the app asks for — see [`crate::attach_cursor`]:
//! the arrow from `curosrs/` until a widget asks for a hand, an I-beam or a resize
//! arrow. Its hotspot is on the position the driver gave. A finger is a circle, and a press sends a ripple out
//! from either. A mouse that has rested for a moment idles: it sways a few degrees
//! either side, pivoting on its tip, so a driven app that is waiting still looks
//! alive.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use aimer_attribute::position::Vec2d;
use aimer_cupid::draw_cmd::{Color, DrawCommand, Rect, RenderNodeId, RenderPaintSource, RenderTree, RenderTreeError};
use aimer_cupid::svg::SvgNodeStyleOverride;
use aimer_platform::attachment::{self, MarkerPhase, SyntheticPointer};
use aimer_utils::AnimInstant;
use aimer_utils::cursor::CursorIcon;
use aimer_widget::SafeAreaInsets;

use crate::attach_cursor::Look;

/// Gap between the badge and the window's (safe) edge.
const BADGE_MARGIN: f32 = 8.0;
/// Gap between two badges.
const BADGE_GAP: f32 = 6.0;
/// A badge is a pill: wider than tall, with fully rounded ends, and holds only
/// an icon.
const BADGE_WIDTH: f32 = 48.0;
const BADGE_HEIGHT: f32 = 24.0;
/// The icon's size in the pill, in logical pixels.
const BADGE_ICON: f32 = 16.0;
/// The pills' fills, solid so they read over a dark page and a light one: an
/// indigo for an agent, a dark pink for the inspector.
const AGENT_BADGE_COLOR: (u8, u8, u8) = (73, 75, 196);
const INSPECTOR_BADGE_COLOR: (u8, u8, u8) = (173, 20, 87);

/// How much bigger than the icon's own 24 units the pointer is drawn.
const ICON_SCALE: f32 = 0.95;
/// The icon's viewBox is 24 units square. Its arrow has a rounded tip: the path
/// itself reaches (3.75, 3.66), and the white outline around it adds about half
/// a unit more, so the visible tip — the cursor's hotspot — is at about (3.3, 3.3)
/// of that box. Retune it if the outline of the file changes.
pub(crate) const ICON_VIEWBOX: f32 = 24.0;
pub(crate) const ICON_TIP_UNITS: f32 = 3.3;
/// The pointer icon's size, and how far its tip is from the icon's top-left
/// corner, in logical pixels.
const ICON_SIZE: f32 = ICON_VIEWBOX * ICON_SCALE;
pub(crate) const ICON_TIP: f32 = ICON_TIP_UNITS * ICON_SCALE;
/// How opaque the pointer is.
pub(crate) const POINTER_OPACITY: f32 = 1.0;

/// How long a mouse rests before it idles, and how long one sway takes, to one
/// side and back to the other and home.
const IDLE_AFTER: Duration = Duration::from_millis(700);
const IDLE_PERIOD: Duration = Duration::from_millis(2800);
/// How often to repaint an idle pointer: enough for a slow sway, not a frame loop.
const IDLE_FRAME: Duration = Duration::from_millis(33);
/// How far the idle pointer leans to either side, in degrees: slight.
const SWAY_DEGREES: f32 = 4.0;
/// How far from a marker's position anything of it is drawn, which is the half
/// width of the node that holds it. Covers the icon at the far end of a sway and
/// the widest ripple.
const FOOTPRINT: f32 = 40.0;

const FINGER_RADIUS: f32 = 14.0;
const HALO_RADIUS: f32 = 10.0;
const RIPPLE_FROM: f32 = 10.0;
const RIPPLE_TO: f32 = 28.0;
/// How long a press ripples out.
const RIPPLE: Duration = Duration::from_millis(450);
/// How long a lifted finger takes to fade.
const FADE: Duration = Duration::from_millis(250);
/// How often to repaint while something animates.
const FRAME: Duration = Duration::from_millis(8);
/// How long the badge and the pointers take to fade in when a driver attaches
/// and to fade out when it leaves. A badge already there slides aside for a new
/// one over this long.
pub(crate) const PRESENCE_FADE: Duration = Duration::from_millis(300);

/// How opaque the inspector's badge is while the app's presses are its own.
const DIMMED: f32 = 0.45;

const ACCENT: (u8, u8, u8) = (59, 130, 246);

/// Where a badge goes: the top-right corner, inside the safe area, for `slot` 0,
/// and leftwards of it for each slot after.
fn badge_rect(width: f32, insets: SafeAreaInsets, slot: usize) -> Rect {
    // A window too narrow for it keeps the badge's left edge visible.
    let x = (width - insets.right - BADGE_MARGIN - BADGE_WIDTH - slot as f32 * (BADGE_WIDTH + BADGE_GAP)).max(0.0);
    Rect::new(x, insets.top + BADGE_MARGIN, BADGE_WIDTH, BADGE_HEIGHT)
}

/// Where a badge is while those nearer the corner take up `room` places, which
/// is between places while one of them fades in or out.
fn badge_rect_after(width: f32, insets: SafeAreaInsets, room: f32) -> Rect {
    let mut rect = badge_rect(width, insets, 0);
    rect.x = (rect.x - room * (BADGE_WIDTH + BADGE_GAP)).max(0.0);
    rect
}

/// One injected mouse or finger.
#[derive(Clone, Copy, Debug)]
struct Marker {
    touch: bool,
    id: u64,
    pos: Vec2d,
    down: bool,
    pressed_at: Option<AnimInstant>,
    released_at: Option<AnimInstant>,
    /// When it last moved, pressed or released: what it has been idle since.
    active_at: AnimInstant,
}

impl Marker {
    /// How far through its ripple a press is, or `None` when none is playing.
    fn ripple(&self, now: AnimInstant) -> Option<f32> {
        let elapsed = now.duration_since(self.pressed_at?);
        (elapsed < RIPPLE).then(|| elapsed.as_secs_f32() / RIPPLE.as_secs_f32())
    }

    /// How opaque a lifted finger still is, or `None` once it has faded.
    fn fade(&self, now: AnimInstant) -> Option<f32> {
        let elapsed = now.duration_since(self.released_at?);
        (elapsed < FADE).then(|| 1.0 - elapsed.as_secs_f32() / FADE.as_secs_f32())
    }

    fn animating(&self, now: AnimInstant) -> bool {
        self.ripple(now).is_some() || (self.touch && !self.down && self.fade(now).is_some())
    }

    /// How far through its sway an idle mouse is, from 0 to 1, or `None` when it
    /// is not idling: a finger on the glass and a held button are not at rest,
    /// and a mouse that has only just stopped has not yet begun.
    fn idle_phase(&self, now: AnimInstant) -> Option<f32> {
        if self.touch || self.down {
            return None;
        }
        let idle = now.duration_since(self.active_at).checked_sub(IDLE_AFTER)?;
        Some((idle.as_secs_f32() / IDLE_PERIOD.as_secs_f32()).fract())
    }

    /// When this marker next needs a frame, if ever.
    fn wake_in(&self, now: AnimInstant) -> Option<Duration> {
        if self.animating(now) {
            return Some(FRAME);
        }
        if self.touch || self.down {
            return None;
        }
        let rested = now.duration_since(self.active_at);
        // Once, for when idling is due to begin; then at the idle pace.
        Some(if rested >= IDLE_AFTER {
            IDLE_FRAME
        } else {
            IDLE_AFTER - rested
        })
    }
}

/// How visible a layer of the overlay is: it fades toward shown or hidden over
/// [`PRESENCE_FADE`], starting from however visible it was when the target
/// changed, so a driver that leaves and returns mid-fade does not make it jump.
#[derive(Clone, Copy, Debug, Default)]
struct Presence {
    shown: bool,
    /// How visible it was when `shown` last changed.
    from: f32,
    changed_at: Option<AnimInstant>,
}

impl Presence {
    /// Aims at shown or hidden. Aiming where it already aims changes nothing.
    fn set(&mut self, shown: bool, now: AnimInstant) {
        if shown != self.shown {
            self.from = self.alpha(now);
            self.shown = shown;
            self.changed_at = Some(now);
        }
    }

    /// How opaque it is, from 0 to 1, eased at both ends.
    fn alpha(&self, now: AnimInstant) -> f32 {
        let target = if self.shown { 1.0 } else { 0.0 };
        let Some(since) = self.changed_at else {
            return target;
        };
        let t = (now.duration_since(since).as_secs_f32() / PRESENCE_FADE.as_secs_f32()).min(1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        self.from + (target - self.from) * eased
    }

    /// Whether it is still on its way to where it aims.
    fn settling(&self, now: AnimInstant) -> bool {
        self.changed_at
            .is_some_and(|since| now.duration_since(since) < PRESENCE_FADE)
    }
}

/// A retained render node and whether it currently shows anything. The node is pinned in the tree, so
/// a synchronization of the application's nodes leaves it be.
#[derive(Default)]
pub(crate) struct Retained {
    node: Option<RenderNodeId>,
    pub(crate) painted: bool,
}

impl Retained {
    /// The node, created or recreated when a tree synchronization removed it.
    pub(crate) fn node(
        &mut self,
        tree: &RenderTree,
        bounds: Rect,
        window: Rect,
    ) -> Result<RenderNodeId, RenderTreeError> {
        let exists = self.node.is_some_and(|node| tree.element_bounds(node).is_ok());
        let node = match self.node.filter(|_| exists) {
            Some(node) => node,
            None => {
                let node = tree.add_root(bounds)?;
                tree.set_paint_source(node, RenderPaintSource::LocalV2)?;
                // The application's synchronizations do not list this node and would remove it,
                // for it to be made again by the next frame: the structure of the tree would change
                // on every one of them. Pinned, it stays above what they list.
                tree.pin_root(node)?;
                self.node = Some(node);
                node
            }
        };
        tree.set_bounds(node, bounds)?;
        tree.set_clip(node, Some(window))?;
        Ok(node)
    }

    /// Empties the node and damages its footprint once, restoring the
    /// application's pixels underneath.
    pub(crate) fn release(&mut self, tree: &RenderTree) -> Result<(), RenderTreeError> {
        if self.painted
            && let Some(node) = self.node
            && let Ok(context) = tree.context(node)
        {
            context.begin_recording()?.commit(Vec::new())?;
            tree.set_bounds(node, Rect::new(0.0, 0.0, 0.0, 0.0))?;
        }
        self.painted = false;
        Ok(())
    }
}

/// The attachment badges and the injected pointers, owned by the UI thread.
#[derive(Default)]
pub(crate) struct AttachOverlay {
    names: Vec<String>,
    /// The platform's generation when `names` was read.
    generation: Option<u64>,
    markers: Vec<Marker>,
    badge: Retained,
    pointers: Retained,
    badge_dirty: bool,
    pointers_dirty: bool,
    /// An inspector is connected.
    inspected: bool,
    /// The app's presses are its own, not the inspector's: its badge is dimmed.
    normal_mode: bool,
    /// Where the inspector's badge can be pressed, in window logical pixels.
    inspector_badge: Option<Rect>,
    /// How visible each badge is, in the order of [`Badge::ALL`].
    badge_presence: [Presence; 2],
    /// The inspector's badge arrived after the agent's, and has the corner.
    inspector_newer: bool,
    pointer_presence: Presence,
    /// How opaque each layer was when it was last recorded, as bits: a layer is
    /// repainted when this is no longer how opaque it should be.
    badge_alpha: Option<[u32; 2]>,
    pointers_alpha: Option<u32>,
    /// Nobody is attached any more, and the pointers they left are fading out.
    /// Events that arrive late are ignored, and the pointers are forgotten once
    /// they are gone.
    detaching: bool,
    /// How the mouse is drawn: the cursor icon the app last asked for.
    look: Look,
    /// Width, height, scale and safe area the recorded commands were laid out for.
    geometry: Option<(u32, u32, u32, [u32; 4])>,
}

impl AttachOverlay {
    /// Reads who is attached from the platform, and reports whether that changed
    /// anything shown.
    pub(crate) fn refresh_names(&mut self) -> bool {
        let generation = attachment::generation();
        if self.generation == Some(generation) {
            return false;
        }
        self.generation = Some(generation);
        let agents = attachment::agents();
        let inspected = !attachment::inspectors().is_empty();
        let changed = agents != self.names || inspected != self.inspected;
        self.set_names(agents);
        self.set_inspected(inspected);
        changed
    }

    fn set_inspected(&mut self, inspected: bool) {
        if inspected != self.inspected {
            self.inspected = inspected;
            self.badge_dirty = true;
        }
    }

    /// Follows whether the app's presses pick elements, which the inspector's
    /// badge shows.
    pub(crate) fn note_picking(&mut self, picking: bool) {
        if self.normal_mode == picking {
            self.normal_mode = !picking;
            self.badge_dirty = true;
        }
    }

    /// Whether the inspector's badge is under `at`: it is a button, which
    /// switches between inspecting and using the app.
    pub(crate) fn inspector_badge_at(&self, at: Vec2d) -> bool {
        self.inspector_badge.is_some_and(|badge| {
            at.x >= badge.x && at.y >= badge.y && at.x < badge.x + badge.width && at.y < badge.y + badge.height
        })
    }

    /// Whether someone is there for `badge` to announce.
    fn wants(&self, badge: Badge) -> bool {
        match badge {
            Badge::Agent => !self.names.is_empty(),
            Badge::Inspector => self.inspected,
        }
    }

    fn set_names(&mut self, names: Vec<String>) {
        if names.is_empty() {
            // Whoever drove the pointers is gone, and the pointers go with them: they
            // fade out, and are forgotten once they have.
            if !self.names.is_empty() || !self.markers.is_empty() {
                self.detaching = true;
            }
            self.pointers_dirty = true;
        } else {
            self.detaching = false;
        }
        if names != self.names {
            self.names = names;
            self.badge_dirty = true;
        }
    }

    /// Follows the cursor icon the app is asking its window for: the virtual mouse
    /// is drawn as that icon. Repaints the pointers when it changed.
    pub(crate) fn note_cursor(&mut self, icon: CursorIcon) {
        let look = Look::of(icon);
        if look != self.look {
            self.look = look;
            self.pointers_dirty = true;
        }
    }

    /// Records where an injected pointer is and what it just did.
    pub(crate) fn note_pointer(&mut self, pointer: SyntheticPointer, now: AnimInstant) {
        if self.detaching {
            return;
        }
        self.pointers_dirty = true;
        if pointer.phase == MarkerPhase::Left {
            // A mouse leaves on its own; a cancelled touch takes every finger.
            self.markers.retain(|m| m.touch != pointer.touch);
            self.pointer_presence.set(!self.markers.is_empty(), now);
            return;
        }
        let index = match self
            .markers
            .iter()
            .position(|m| m.touch == pointer.touch && m.id == pointer.id)
        {
            Some(index) => index,
            None => {
                self.markers.push(Marker {
                    touch: pointer.touch,
                    id: pointer.id,
                    pos: pointer.pos,
                    down: false,
                    pressed_at: None,
                    released_at: None,
                    active_at: now,
                });
                self.markers.len() - 1
            }
        };
        // The first pointer fades in; one that is already there is not disturbed.
        self.pointer_presence.set(true, now);
        let marker = &mut self.markers[index];
        marker.pos = pointer.pos;
        marker.active_at = now;
        match pointer.phase {
            MarkerPhase::Pressed => {
                marker.down = true;
                marker.pressed_at = Some(now);
                marker.released_at = None;
            }
            MarkerPhase::Released => {
                marker.down = false;
                marker.released_at = Some(now);
            }
            MarkerPhase::Moved | MarkerPhase::Left => {}
        }
    }

    /// When to wake an idle app to keep a ripple, a fading finger or an idling
    /// mouse moving, or `None` when nothing does. A mouse that has just stopped
    /// asks once, for when its idle animation is due to begin; one that is idling
    /// asks at a gentle 30 Hz; a held button or a finger on the glass asks for
    /// nothing.
    pub(crate) fn wake_in(&self, now: AnimInstant) -> Option<Duration> {
        let markers = self.markers.iter().filter_map(|m| m.wake_in(now)).min();
        if self.badge_presence.iter().any(|badge| badge.settling(now)) || self.pointer_presence.settling(now) {
            // Fading in or out: a frame at the animation's pace.
            return Some(markers.map_or(FRAME, |wake| wake.min(FRAME)));
        }
        markers
    }

    /// Records what is to be shown into `tree`, after the application and its
    /// modals have been synchronized into it.
    ///
    /// A surface with a zero size or a non-finite or non-positive `scale` is
    /// skipped without creating a node.
    ///
    /// # Errors
    ///
    /// Returns the render tree's error when a retained node cannot be updated.
    pub(crate) fn prepare(
        &mut self,
        tree: &RenderTree,
        width: u32,
        height: u32,
        scale: f32,
        insets: SafeAreaInsets,
        now: AnimInstant,
    ) -> Result<(), RenderTreeError> {
        if !scale.is_finite() || scale <= 0.0 || width == 0 || height == 0 {
            return Ok(());
        }
        let (logical_width, logical_height) = (width as f32 / scale, height as f32 / scale);
        if !logical_width.is_finite() || !logical_height.is_finite() {
            return Ok(());
        }
        // A finger that has lifted and faded is forgotten.
        self.markers
            .retain(|m| !(m.touch && !m.down && m.released_at.is_some() && m.fade(now).is_none()));

        let geometry = (
            width,
            height,
            scale.to_bits(),
            [
                insets.left.to_bits(),
                insets.top.to_bits(),
                insets.right.to_bits(),
                insets.bottom.to_bits(),
            ],
        );
        if self.geometry != Some(geometry) {
            self.geometry = Some(geometry);
            self.badge_dirty = true;
            self.pointers_dirty = true;
        }
        let window = Rect::new(0.0, 0.0, logical_width, logical_height);
        // The newest badge takes the corner and the other slides aside for it;
        // of two that arrive together, the agent's. One that returns before it
        // has faded out keeps its place.
        let arrives = |badge: Badge| {
            let presence = self.badge_presence[badge as usize];
            self.wants(badge) && !presence.shown && presence.alpha(now) <= 0.0
        };
        if arrives(Badge::Agent) {
            self.inspector_newer = false;
        } else if arrives(Badge::Inspector) {
            self.inspector_newer = true;
        }
        for badge in Badge::ALL {
            let wanted = self.wants(badge);
            self.badge_presence[badge as usize].set(wanted, now);
        }
        self.pointer_presence
            .set(!self.markers.is_empty() && !self.detaching, now);
        // Pointers whose driver has gone are forgotten once they have faded out.
        if self.detaching && !self.markers.is_empty() && self.pointer_presence.alpha(now) <= 0.0 {
            self.markers.clear();
        }
        self.prepare_badge(tree, window, insets, now)?;
        self.prepare_pointers(tree, window, now)
    }

    fn prepare_badge(
        &mut self,
        tree: &RenderTree,
        window: Rect,
        insets: SafeAreaInsets,
        now: AnimInstant,
    ) -> Result<(), RenderTreeError> {
        let alphas = Badge::ALL.map(|badge| self.badge_presence[badge as usize].alpha(now));
        let wanted = Badge::ALL.map(|badge| self.wants(badge));
        let shown = |badge: Badge| wanted[badge as usize] || alphas[badge as usize] > 0.0;
        // Those on show close up toward the corner, the newest first, sliding
        // over as far as each one nearer the corner has come or gone.
        let order = if self.inspector_newer {
            [Badge::Inspector, Badge::Agent]
        } else {
            Badge::ALL
        };
        let mut places = [badge_rect(window.width, insets, 0); 2];
        let mut room = 0.0;
        for badge in order {
            places[badge as usize] = badge_rect_after(window.width, insets, room);
            let arrived = alphas[badge as usize];
            // Ahead of the fade, so the newcomer is not covered while it shows.
            room += arrived * (2.0 - arrived);
        }
        self.inspector_badge = self.inspected.then_some(places[Badge::Inspector as usize]);
        // Nobody attached and nothing left of the fades: take the badges away.
        if !Badge::ALL.into_iter().any(shown) {
            self.badge_alpha = None;
            return self.badge.release(tree);
        }
        let bits = alphas.map(f32::to_bits);
        let missing = !self.badge.node.is_some_and(|node| tree.element_bounds(node).is_ok());
        if !self.badge_dirty && !missing && self.badge_alpha == Some(bits) {
            return Ok(());
        }
        let mut commands = Vec::with_capacity(Badge::ALL.len() * 2);
        // The older badge is painted last: it passes over one still faint.
        for badge in order.into_iter().filter(|&badge| shown(badge)) {
            let dim = if badge == Badge::Inspector && self.normal_mode {
                DIMMED
            } else {
                1.0
            };
            badge.record(&mut commands, places[badge as usize], alphas[badge as usize] * dim);
        }
        // Commands are local to their node's origin, and these are in window
        // coordinates, so the node starts at the window's origin like the
        // performance overlay's. A node hugging the badges would draw them offset
        // by its own position, off the window.
        let node = self.badge.node(tree, window, window)?;
        tree.context(node)?.begin_recording()?.commit(commands)?;
        self.badge.painted = true;
        self.badge_dirty = false;
        self.badge_alpha = Some(bits);
        Ok(())
    }

    fn prepare_pointers(&mut self, tree: &RenderTree, window: Rect, now: AnimInstant) -> Result<(), RenderTreeError> {
        // Every marker's footprint, kept inside the window: the node holds just
        // them, so what repaints when a pointer moves or breathes is a small
        // square and not the window.
        let bounds = self
            .markers
            .iter()
            .filter_map(|m| footprint(m.pos, window))
            .reduce(Rect::union);
        let Some(bounds) = bounds else {
            self.pointers_dirty = false;
            self.pointers_alpha = None;
            return self.pointers.release(tree);
        };
        let alpha = self.pointer_presence.alpha(now);
        let animating = self
            .markers
            .iter()
            .any(|m| m.animating(now) || m.idle_phase(now).is_some())
            || self.pointers_alpha != Some(alpha.to_bits());
        let missing = !self.pointers.node.is_some_and(|node| tree.element_bounds(node).is_ok());
        if !self.pointers_dirty && !animating && !missing {
            return Ok(());
        }
        let node = self.pointers.node(tree, bounds, window)?;
        // Commands are local to the node, so everything is drawn relative to its
        // top-left corner; a marker that moves with the node records the same
        // commands, and only the node's bounds say it moved.
        let origin = Vec2d {
            x: bounds.x,
            y: bounds.y,
        };
        let mut commands = Vec::with_capacity(self.markers.len() * 4);
        for marker in &self.markers {
            marker.record(&mut commands, now, origin, alpha, self.look);
        }
        tree.context(node)?.begin_recording()?.commit(commands)?;
        self.pointers.painted = true;
        self.pointers_dirty = false;
        self.pointers_alpha = Some(alpha.to_bits());
        Ok(())
    }

    #[cfg(test)]
    fn markers(&self) -> &[Marker] {
        &self.markers
    }

    #[cfg(test)]
    fn badge_node(&self) -> Option<RenderNodeId> {
        self.badge.node
    }

    #[cfg(test)]
    fn pointer_node(&self) -> Option<RenderNodeId> {
        self.pointers.node
    }
}

impl Marker {
    /// Appends what draws this marker, relative to `origin` (the corner of the
    /// node that holds it): its halo or body, any ripple, and for the mouse the
    /// cursor icon on top.
    ///
    /// `fade` is how visible the whole layer is, from 0 to 1, as a driver attaches
    /// or leaves: everything drawn is that much more transparent. `look` is how the
    /// mouse is drawn, which is what the real cursor would be.
    fn record(&self, commands: &mut Vec<DrawCommand>, now: AnimInstant, origin: Vec2d, fade: f32, look: Look) {
        let (r, g, b) = ACCENT;
        let accent = |alpha: f32| Color::rgba8(r, g, b, (alpha.clamp(0.0, 1.0) * fade.clamp(0.0, 1.0) * 255.0) as u8);
        let at = Vec2d {
            x: self.pos.x - origin.x,
            y: self.pos.y - origin.y,
        };
        if let Some(t) = self.ripple(now) {
            let radius = RIPPLE_FROM + (RIPPLE_TO - RIPPLE_FROM) * t;
            commands.push(disc(
                at,
                radius,
                Color::transparent(),
                Some((2.0, accent(0.7 * (1.0 - t)))),
            ));
        }
        if self.touch {
            let alpha = if self.down { 1.0 } else { self.fade(now).unwrap_or(0.0) };
            commands.push(disc(
                at,
                FINGER_RADIUS,
                accent(0.3 * alpha),
                Some((2.0, accent(0.9 * alpha))),
            ));
            return;
        }
        if self.down {
            commands.push(disc(at, HALO_RADIUS, accent(0.35), None));
        }
        // Idling: the cursor leans to one side and then the other, pivoting on its
        // hotspot so that stays on the position. It starts and ends upright, so the
        // loop has no seam.
        let glyph = look.glyph();
        let sway = self
            .idle_phase(now)
            .map(|phase| SWAY_DEGREES.to_radians() * (2.0 * std::f32::consts::PI * phase).sin());
        let (hot_x, hot_y) = glyph.hotspot;
        commands.push(DrawCommand::Svg {
            scene: glyph.scene.clone(),
            destination: Rect::new(
                at.x - hot_x * ICON_SCALE,
                at.y - hot_y * ICON_SCALE,
                ICON_SIZE,
                ICON_SIZE,
            ),
            // Fully visible and upright, the common case, shares one list.
            overrides: glyph.overrides(sway, fade),
        });
    }
}

/// Where a marker at `pos` is drawn, kept inside `window`, or `None` when none of
/// it is in the window.
fn footprint(pos: Vec2d, window: Rect) -> Option<Rect> {
    let (left, top) = ((pos.x - FOOTPRINT).max(0.0), (pos.y - FOOTPRINT).max(0.0));
    let (right, bottom) = (
        (pos.x + FOOTPRINT).min(window.width),
        (pos.y + FOOTPRINT).min(window.height),
    );
    (right > left && bottom > top).then(|| Rect::new(left, top, right - left, bottom - top))
}

/// A circle of `radius` around `center`, optionally with a ring of `(width, color)`.
fn disc(center: Vec2d, radius: f32, fill: Color, ring: Option<(f32, Color)>) -> DrawCommand {
    let rect = Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0);
    circle_or_pill(rect, radius, fill, ring)
}

/// A rounded rectangle with one radius on every corner.
fn circle_or_pill(rect: Rect, radius: f32, fill: Color, ring: Option<(f32, Color)>) -> DrawCommand {
    let (width, color) = ring.unwrap_or((0.0, Color::transparent()));
    DrawCommand::FillRect {
        rect,
        color: fill,
        border_radius: [radius; 4],
        border_width: [width; 4],
        border_color: color,
        outline_width: [0.0; 4],
        outline_color: Color::transparent(),
    }
}

/// Who a badge announces.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Badge {
    /// An agent is controlling the app.
    Agent,
    /// An inspector is reading its widget tree.
    Inspector,
}

impl Badge {
    /// Every badge, in the order two that arrive together are placed from the corner.
    const ALL: [Badge; 2] = [Badge::Agent, Badge::Inspector];

    fn color(self) -> (u8, u8, u8) {
        match self {
            Badge::Agent => AGENT_BADGE_COLOR,
            Badge::Inspector => INSPECTOR_BADGE_COLOR,
        }
    }

    /// The icon's file: Lucide's `mouse-pointer-click` for the agent and
    /// `square-mouse-pointer` for the inspector.
    ///
    /// Read from the files and not through `aimer_lucide`, which would pull an
    /// HTTP client into every build of this crate.
    fn svg(self) -> &'static str {
        match self {
            Badge::Agent => include_str!("../curosrs/mouse-pointer-click.svg"),
            Badge::Inspector => include_str!("../curosrs/square-mouse-pointer.svg"),
        }
    }

    /// The icon's markup with its strokes in white: Lucide draws in
    /// `currentColor`, which a retained scene has no text colour to take.
    fn markup(self) -> String {
        self.svg().replace("currentColor", "#ffffff")
    }

    /// The retained scene of the badge's icon, parsed on first use.
    pub(crate) fn scene(self) -> &'static Arc<aimer_cupid::svg::SvgScene> {
        static SCENES: [OnceLock<Arc<aimer_cupid::svg::SvgScene>>; 2] = [OnceLock::new(), OnceLock::new()];
        SCENES[self as usize].get_or_init(|| {
            Arc::new(aimer_cupid::svg::parse_svg(&self.markup()).expect("the bundled badge icon parses"))
        })
    }

    /// The icon's overrides at `alpha`: none at all when it is fully visible, so
    /// a settled badge costs nothing extra.
    fn overrides(self, alpha: f32) -> Arc<[SvgNodeStyleOverride]> {
        if alpha >= 1.0 {
            return Arc::from(Vec::new());
        }
        self.scene()
            .nodes
            .iter()
            .filter(|node| node.geometry.is_some() && !node.is_definition)
            .map(|node| SvgNodeStyleOverride {
                node_id: node.node_id,
                fill: None,
                stroke: None,
                stroke_width: None,
                stroke_dash_offset: None,
                stroke_dash_offset_percent: None,
                opacity: Some(alpha.clamp(0.0, 1.0)),
                transform: None,
            })
            .collect()
    }

    /// Appends the pill in `rect` and the icon centred in it, `alpha` visible.
    fn record(self, commands: &mut Vec<DrawCommand>, rect: Rect, alpha: f32) {
        let (r, g, b) = self.color();
        let fill = Color::rgba8(r, g, b, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        commands.push(circle_or_pill(rect, rect.height / 2.0, fill, None));
        commands.push(DrawCommand::Svg {
            scene: self.scene().clone(),
            destination: Rect::new(
                rect.x + (rect.width - BADGE_ICON) / 2.0,
                rect.y + (rect.height - BADGE_ICON) / 2.0,
                BADGE_ICON,
                BADGE_ICON,
            ),
            overrides: self.overrides(alpha),
        });
    }
}

/// The retained scene of the arrow, parsed on first use.
#[cfg(test)]
fn pointer_scene() -> &'static Arc<aimer_cupid::svg::SvgScene> {
    &Look::Arrow.glyph().scene
}

#[cfg(test)]
#[path = "attach_overlay_tests.rs"]
mod tests;
