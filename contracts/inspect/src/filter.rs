//! Narrowing a snapshot to the part someone is looking for.

use crate::{Node, Tree};

impl Tree {
    /// The elements that can be seen: those whose rectangle overlaps the root's,
    /// and their ancestors.
    ///
    /// Scrolled-away rows and the like are dropped. A tree whose root has no
    /// rectangle is returned whole.
    pub fn on_screen(&self) -> Tree {
        let Some(window) = self.nodes.first().and_then(|root| root.bounds) else {
            return self.clone();
        };
        self.keeping(|node| {
            node.bounds.is_some_and(|b| {
                b.width > 0.0
                    && b.height > 0.0
                    && b.x < window.x + window.width
                    && b.x + b.width > window.x
                    && b.y < window.y + window.height
                    && b.y + b.height > window.y
            })
        })
    }

    /// The elements whose name, label or value holds `query`, ignoring case, with
    /// their ancestors.
    pub fn matching(&self, query: &str) -> Tree {
        let query = query.to_lowercase();
        let holds = |text: &str| text.to_lowercase().contains(&query);
        self.keeping(|node| {
            holds(&node.name) || node.label.as_deref().is_some_and(holds) || node.value.as_deref().is_some_and(holds)
        })
    }

    /// The elements `wanted` picks and their ancestors.
    fn keeping(&self, wanted: impl Fn(&Node) -> bool) -> Tree {
        let mut nodes = Vec::new();
        // Read backwards, the next node shallower than the last one kept is its
        // parent, so one pass finds every ancestor.
        let mut below = 0;
        for node in self.nodes.iter().rev() {
            if node.depth < below || wanted(node) {
                below = node.depth;
                nodes.push(node.clone());
            }
        }
        nodes.reverse();
        Tree { nodes }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bounds;

    fn node(depth: u32, name: &str, y: f32, height: f32) -> Node {
        Node {
            depth,
            name: name.into(),
            bounds: Some(Bounds {
                x: 0.0,
                y,
                width: 10.0,
                height,
            }),
            ..Node::default()
        }
    }

    fn names(tree: &Tree) -> Vec<&str> {
        tree.nodes.iter().map(|node| node.name.as_str()).collect()
    }

    fn list() -> Tree {
        Tree {
            nodes: vec![
                node(0, "App", 0.0, 100.0),
                node(1, "List", 0.0, 900.0),
                node(2, "Above", -50.0, 50.0),
                node(2, "Seen", 0.0, 50.0),
                node(3, "Label", 10.0, 10.0),
                node(2, "Below", 100.0, 50.0),
                node(1, "Empty", 5.0, 0.0),
            ],
        }
    }

    #[test]
    fn what_is_scrolled_away_or_has_no_area_is_left_out() {
        assert_eq!(names(&list().on_screen()), ["App", "List", "Seen", "Label"]);
    }

    #[test]
    fn an_ancestor_of_a_seen_element_stays_even_if_it_is_not_seen_itself() {
        let tree = Tree {
            nodes: vec![
                node(0, "App", 0.0, 100.0),
                node(1, "Off", 500.0, 10.0),
                node(2, "Popup", 20.0, 10.0),
            ],
        };
        assert_eq!(names(&tree.on_screen()), ["App", "Off", "Popup"]);
    }

    #[test]
    fn a_tree_without_a_root_rectangle_is_kept_whole() {
        let tree = Tree {
            nodes: vec![
                Node {
                    name: "App".into(),
                    ..Node::default()
                },
                node(1, "A", 500.0, 1.0),
            ],
        };
        assert_eq!(tree.on_screen(), tree);
    }

    #[test]
    fn a_match_keeps_the_way_to_it_and_nothing_else() {
        let mut tree = list();
        tree.nodes[4].label = Some("Submit order".into());
        assert_eq!(names(&tree.matching("SUBMIT")), ["App", "List", "Seen", "Label"]);
        assert_eq!(names(&tree.matching("empty")), ["App", "Empty"]);
        assert!(tree.matching("nowhere").nodes.is_empty());
    }
}
