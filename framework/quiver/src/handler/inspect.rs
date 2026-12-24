//! Answers a request for the widget tree (see [`aimer_platform::inspect`]).
//!
//! An app nobody is inspecting pays one atomic load per frame for this.

use aimer_platform::inspect;
use aimer_widget::Widget;
use aimer_widget::inspect::collect_inspect_tree;

use crate::handler::AimerApplicationHandler;

impl<W: Widget + 'static> AimerApplicationHandler<W> {
    /// Sends the tree as this frame left it to whoever is waiting for it.
    ///
    /// Called as a frame ends, so rectangles match what was just drawn. With
    /// several windows, the first to end a frame answers.
    pub(crate) fn answer_inspect(&mut self) {
        if !inspect::is_pending() {
            return;
        }
        let Some(root) = &self.widget_root else {
            return;
        };
        let Some(pending) = inspect::take_pending() else {
            return;
        };
        let render_tree = &self.render_tree;
        let tree = collect_inspect_tree(&**root, &mut |id, drawn_at| {
            let node = render_tree.node_for_element(id)?;
            let rect = render_tree.tree().moved_bounds(node, drawn_at, false)?;
            Some(inspect::Bounds {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            })
        });
        pending.complete(tree);
    }
}
