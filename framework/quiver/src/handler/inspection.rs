//! What a connected inspector does inside the app: a box around the element it
//! names, taking the pointer to pick one, and noticing that the widgets changed.
//!
//! Debug builds only, and an app nobody is inspecting pays one atomic load per
//! frame and per pointer event.

use aimer_attribute::position::Vec2d;
use aimer_cupid::draw_cmd::Rect;
use aimer_platform::inspect;
use aimer_widget::inspect::{Hit, inspect_box, pick_element};
use aimer_widget::{AnyElement, Widget};

use crate::handler::{AimerApplicationHandler, WindowRenderTree};
use crate::inspect_overlay::{InspectOverlay, Target};

/// One window's share of an inspection.
#[derive(Default)]
pub(crate) struct Inspection {
    pub(crate) overlay: InspectOverlay,
    /// The press that picked was taken, so its release is too.
    swallows_release: bool,
    /// What the widgets were last built and laid out for.
    stamp: Option<(u64, u32, u32, u32)>,
}

/// Where the highlighted element is, if this window holds it.
pub(crate) fn highlighted(root: Option<&AnyElement>, render_tree: &WindowRenderTree) -> Option<Target> {
    let element = inspect::hover().or_else(inspect::highlight)?;
    let (name, bounds) = inspect_box(&**root?, element, &mut |id, drawn_at| {
        let node = render_tree.node_for_element(id)?;
        let rect = render_tree.tree().moved_bounds(node, drawn_at, true)?;
        Some(inspect::Bounds {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        })
    })?;
    Some(Target {
        name,
        bounds: Rect::new(bounds.x, bounds.y, bounds.width, bounds.height),
    })
}

impl<W: Widget + 'static> AimerApplicationHandler<W> {
    /// Moves the revision an inspector polls when the widgets were built or laid
    /// out again since the last frame.
    pub(crate) fn note_inspect_changes(&mut self) {
        if !inspect::is_watched() {
            return;
        }
        aimer_platform::vitals::set_heap(self.ui_memory.committed_bytes());
        // An animating element advances the generation every frame only to stay
        // reachable, which is not a change.
        let built =
            aimer_widget::rebuild_invalidation_generation().wrapping_sub(aimer_widget::rebuild_keepalive_count());
        let (width, height) = self
            .native_window_size
            .map_or((0.0, 0.0), |size| (size.width, size.height));
        let stamp = (
            built,
            width.to_bits(),
            height.to_bits(),
            (self.window_scale as f32).to_bits(),
        );
        if self.inspection.stamp.replace(stamp) != Some(stamp) {
            inspect::note_change();
            aimer_platform::vitals::set_facts(vec![
                ("Renderer".to_owned(), crate::handler::renderer_name().to_owned()),
                ("Window".to_owned(), format!("{width:.0} × {height:.0} px")),
                ("Scale".to_owned(), self.window_scale.to_string()),
            ]);
        }
    }

    /// The element under `at`, in this window.
    fn element_at(&self, at: Vec2d) -> Option<u64> {
        let render_tree = &self.render_tree;
        pick_element(&**self.widget_root.as_ref()?, (at.x, at.y), &mut |id, drawn_at| {
            let node = render_tree.node_for_element(id)?;
            let rect = render_tree.tree().moved_bounds(node, drawn_at, true)?;
            let paints = render_tree
                .tree()
                .draw_list_snapshot(node)
                .is_ok_and(|list| !list.commands.is_empty());
            Some(Hit {
                bounds: inspect::Bounds {
                    x: rect.x,
                    y: rect.y,
                    width: rect.width,
                    height: rect.height,
                },
                paints,
            })
        })
    }

    /// Takes a pointer at `at` for the inspector while it is picking, or for its
    /// badge at any time: `press` is `None` for a move. Says whether the app
    /// must not see the event.
    pub(crate) fn inspect_pointer(&mut self, at: Vec2d, press: Option<bool>) -> bool {
        if press == Some(false) && std::mem::take(&mut self.inspection.swallows_release) {
            return true;
        }
        let on_badge = inspect::is_watched() && self.attach_overlay.inspector_badge_at(at);
        if on_badge && press == Some(true) {
            self.inspection.swallows_release = true;
            self.set_inspecting(!inspect::is_picking());
            return true;
        }
        if !inspect::is_picking() {
            return false;
        }
        match press {
            None => {
                // The badge is on top, so nothing under it is meant.
                let element = if on_badge { None } else { self.element_at(at) };
                if inspect::hover() != element {
                    inspect::set_hover(element);
                    self.request_full_redraw();
                }
            }
            Some(true) => {
                self.inspection.swallows_release = true;
                if let Some(element) = self.element_at(at) {
                    inspect::record_pick(element);
                    self.request_full_redraw();
                }
            }
            // A release of something pressed before picking began.
            Some(false) => return false,
        }
        true
    }

    /// Takes the box back to the highlighted element: the pointer is over
    /// nothing in this window any more.
    pub(crate) fn inspect_leave(&mut self) {
        if inspect::hover().is_some() {
            inspect::set_hover(None);
            self.request_full_redraw();
        }
    }

    /// Gives picking up if `escape` was pressed during it. Says whether it did.
    pub(crate) fn inspect_escape(&mut self, escape: bool) -> bool {
        if !escape || !inspect::is_picking() {
            return false;
        }
        self.set_inspecting(false);
        true
    }

    /// Gives the app's presses to the inspector, or back to the app, which also
    /// takes the box away.
    fn set_inspecting(&mut self, inspecting: bool) {
        inspect::set_picking(inspecting);
        if !inspecting {
            inspect::set_highlight(None);
        }
        self.request_full_redraw();
    }
}
