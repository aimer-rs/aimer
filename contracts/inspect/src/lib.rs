#![doc = include_str!("../README.md")]

mod browser;
mod filter;
mod frames;
mod outline;
mod rows;
mod status;
mod vitals;
mod wire;

pub use browser::{Browser, Crumb, Guide, RowItem};
pub use frames::{Frame, Frames, FramesError};
pub use outline::Outline;
pub use rows::Row;
pub use status::{Status, StatusError};
pub use vitals::{Vitals, VitalsError};
pub use wire::ParseError;

/// A rectangle in window logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// One element of the tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    /// How far below the root this element is; the root is `0`.
    pub depth: u32,
    /// The element's identity, stable while the element lives. `None` for an
    /// element held directly by its parent, which has none of its own.
    pub id: Option<u64>,
    /// The widget's name, `"Unknown"` for one that never named itself.
    pub name: String,
    /// The element's Rust type, without module paths.
    pub type_name: String,
    /// The accessible name: the text of a `Text`, the hint of a text field.
    pub label: Option<String>,
    /// The accessible value: what is typed in a text field, for one.
    pub value: Option<String>,
    /// Where it is on screen. `None` when neither it nor anything below it is
    /// drawn.
    pub bounds: Option<Bounds>,
    /// What the element says it is set to, as names and values, in the order it
    /// said them. A name holds no `=`.
    pub properties: Vec<(String, String)>,
}

/// A widget tree, its elements listed parents first (preorder).
///
/// A node's children are the nodes that follow it with a `depth` one greater,
/// up to the next node that is not deeper than it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    /// Every element, in preorder.
    pub nodes: Vec<Node>,
}

impl Tree {
    /// The element `id` and everything below it, its depths starting at `0`.
    ///
    /// Returns `None` if no element has that identity.
    pub fn subtree(&self, id: u64) -> Option<Tree> {
        let start = self.nodes.iter().position(|node| node.id == Some(id))?;
        let base = self.nodes[start].depth;
        let below = self.nodes[start + 1..]
            .iter()
            .take_while(|node| node.depth > base)
            .count();
        let nodes = self.nodes[start..=start + below]
            .iter()
            .map(|node| Node {
                depth: node.depth - base,
                ..node.clone()
            })
            .collect();
        Some(Tree { nodes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(depth: u32, id: u64, name: &str) -> Node {
        Node {
            depth,
            id: Some(id),
            name: name.into(),
            ..Node::default()
        }
    }

    fn sample() -> Tree {
        Tree {
            nodes: vec![
                node(0, 1, "App"),
                node(1, 2, "Column"),
                node(2, 3, "Text"),
                node(1, 4, "Footer"),
            ],
        }
    }

    #[test]
    fn a_subtree_is_the_element_and_its_descendants_rebased_to_zero() {
        let subtree = sample().subtree(2).expect("the column");
        assert_eq!(subtree.nodes, vec![node(0, 2, "Column"), node(1, 3, "Text")]);
    }

    #[test]
    fn an_unknown_identity_has_no_subtree() {
        assert_eq!(sample().subtree(99), None);
    }
}
