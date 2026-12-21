//! Keyboard scrolling: arrows and pages glide, Home and End ease to an end.

use aimer_animation::curves;
use aimer_attribute::position::Vec2d;
use aimer_events::element::{ElementEvent, KeyAction, NamedKey};
use aimer_widget::{Element, EventResult};

use super::handle_scroll::Flow;
use crate::raw_scroll::RawScrollableContainer;
use crate::scrollable::constants::*;
use crate::scrollable::overscroll_source::OverscrollSource;

impl<E: Element> RawScrollableContainer<E> {
    /// Handles a key press or platform repeat.
    ///
    /// A held key arrives as a press followed by repeats, and each one is
    /// another step: the glide builds on itself, so holding scrolls
    /// continuously. A key the content already consumed is left alone.
    pub(super) fn on_key_press(&self, event: &ElementEvent, child_result: EventResult) -> Flow {
        let ElementEvent::KeyInput {
            key,
            action: KeyAction::Pressed | KeyAction::Repeat,
            ..
        } = event
        else {
            return Flow::Continue(false);
        };
        if child_result.is_consumed() {
            return Flow::Return(child_result);
        }
        let scale = self.ctrl.last_scale.get();
        let (vp_w, vp_h) = self.ctrl.cached_viewport.get();
        let line = self.ctrl.key_scroll_strength * scale;
        let page_v = vp_h * KEYBOARD_PAGE_FRACTION;
        let page_h = vp_w * KEYBOARD_PAGE_FRACTION;

        // Steps glide: a push that carries the content on and settles.
        // Home and End name a destination, so they ease to it.
        let max = self.ctrl.cached_max_scroll.get();
        let axis = self.ctrl.axis;
        let (vertical, horizontal) = (axis.scrolls_vertically(), axis.scrolls_horizontally());
        // The page keys, Home and End follow the vertical axis when there is
        // one, as they do in a browser, and the horizontal axis otherwise.
        let (step, destination) = match key {
            NamedKey::ArrowUp if vertical => (Some(Vec2d { x: 0.0, y: line }), None),
            NamedKey::ArrowDown if vertical => (Some(Vec2d { x: 0.0, y: -line }), None),
            NamedKey::ArrowLeft if horizontal => (Some(Vec2d { x: line, y: 0.0 }), None),
            NamedKey::ArrowRight if horizontal => (Some(Vec2d { x: -line, y: 0.0 }), None),
            NamedKey::PageUp if vertical => (Some(Vec2d { x: 0.0, y: page_v }), None),
            NamedKey::PageDown if vertical => (Some(Vec2d { x: 0.0, y: -page_v }), None),
            NamedKey::PageUp if horizontal => (Some(Vec2d { x: page_h, y: 0.0 }), None),
            NamedKey::PageDown if horizontal => (Some(Vec2d { x: -page_h, y: 0.0 }), None),
            // Top: offset 0. Bottom: -max_scroll. The position across the
            // axis a viewport scrolling both ways does not move along stays.
            NamedKey::Home => {
                let here = self.ctrl.scroll_offset.get();
                (
                    None,
                    Some(if vertical {
                        Vec2d {
                            x: if horizontal { here.x } else { 0.0 },
                            y: 0.0,
                        }
                    } else {
                        Vec2d::ZERO
                    }),
                )
            }
            NamedKey::End => {
                let here = self.ctrl.scroll_offset.get();
                (
                    None,
                    Some(if vertical {
                        Vec2d {
                            x: if horizontal { here.x } else { 0.0 },
                            y: -max.y,
                        }
                    } else {
                        Vec2d { x: -max.x, y: 0.0 }
                    }),
                )
            }
            _ => (None, None),
        };

        let handled = if let Some(step) = step {
            self.ctrl.set_overscroll_source(OverscrollSource::Keyboard);
            self.ctrl.glide_by(step, true);
            true
        } else if let Some(destination) = destination {
            self.ctrl.set_overscroll_source(OverscrollSource::Keyboard);
            self.ctrl.clear_velocity_history();
            self.ctrl.animate_scroll_to(
                destination,
                KEYBOARD_SCROLL_DURATION_S,
                curves::EASE_OUT,
            );
            true
        } else {
            false
        };
        Flow::Continue(handled)
    }
}
