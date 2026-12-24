//! A snapshot as the lines of a tree view.

use crate::Tree;

/// One line of a tree view: an element, or with folding a chain of them.
///
/// A chain is `nodes[first..=last]`, each the only child of the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The outermost element of the line.
    pub first: usize,
    /// The innermost element of the line; `first` when nothing is folded.
    pub last: usize,
    /// How many lines are above this one on the way to the root.
    pub level: usize,
    /// How many elements are below `last`.
    pub below: usize,
}

impl Tree {
    /// The tree as lines, parents first.
    ///
    /// With `fold`, a chain of wrappers shares a line: elements with one child,
    /// the same rectangle and no text of their own.
    pub fn rows(&self, fold: bool) -> Vec<Row> {
        let (children, ends) = self.shape();
        let mut rows = Vec::new();
        // The depth of the last element of each line that is still open above.
        let mut open: Vec<u32> = Vec::new();
        let mut first = 0;
        while let Some(head) = self.nodes.get(first) {
            while open.last().is_some_and(|&depth| depth >= head.depth) {
                open.pop();
            }
            let mut last = first;
            while fold && children[last] == 1 {
                let (parent, child) = (&self.nodes[last], &self.nodes[last + 1]);
                if parent.label.is_some() || parent.value.is_some() || parent.bounds != child.bounds {
                    break;
                }
                last += 1;
            }
            rows.push(Row {
                first,
                last,
                level: open.len(),
                below: ends[last] - last - 1,
            });
            open.push(self.nodes[last].depth);
            first = last + 1;
        }
        rows
    }

    /// For each element, how many children it has and where its subtree ends.
    fn shape(&self) -> (Vec<u32>, Vec<usize>) {
        let mut children = vec![0u32; self.nodes.len()];
        let mut ends = vec![self.nodes.len(); self.nodes.len()];
        let mut ancestors: Vec<usize> = Vec::new();
        for (index, node) in self.nodes.iter().enumerate() {
            while ancestors.len() > node.depth as usize {
                if let Some(closed) = ancestors.pop() {
                    ends[closed] = index;
                }
            }
            if let Some(&parent) = ancestors.last() {
                children[parent] += 1;
            }
            ancestors.push(index);
        }
        (children, ends)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, Node};

    fn tree(shape: &[(u32, f32)]) -> Tree {
        Tree {
            nodes: shape
                .iter()
                .map(|&(depth, width)| Node {
                    depth,
                    bounds: Some(Bounds {
                        x: 0.0,
                        y: 0.0,
                        width,
                        height: 1.0,
                    }),
                    ..Node::default()
                })
                .collect(),
        }
    }

    fn row(first: usize, last: usize, level: usize, below: usize) -> Row {
        Row {
            first,
            last,
            level,
            below,
        }
    }

    #[test]
    fn without_folding_every_element_is_a_line_at_its_depth() {
        let rows = tree(&[(0, 1.0), (1, 1.0), (2, 1.0), (1, 1.0)]).rows(false);
        assert_eq!(
            rows,
            [row(0, 0, 0, 3), row(1, 1, 1, 1), row(2, 2, 2, 0), row(3, 3, 1, 0)]
        );
    }

    #[test]
    fn folding_shares_a_line_and_the_levels_follow_the_lines() {
        // App -> wrapper -> wrapper -> two children, the second a wrapper itself.
        let rows = tree(&[(0, 9.0), (1, 9.0), (2, 9.0), (3, 2.0), (3, 3.0), (4, 3.0)]).rows(true);
        assert_eq!(rows, [row(0, 2, 0, 3), row(3, 3, 1, 0), row(4, 5, 1, 0)]);
    }

    #[test]
    fn an_empty_tree_has_no_lines() {
        assert!(Tree::default().rows(true).is_empty());
    }
}
