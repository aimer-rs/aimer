//! A snapshot printed for reading.

use std::fmt::Write as _;

use crate::wire::escape;
use crate::{Node, Tree};

/// What [`Tree::outline`] prints.
///
/// # Examples
///
/// ```
/// use aimer_inspect::{Node, Outline, Tree};
///
/// let tree = Tree { nodes: vec![Node { id: Some(1), name: "App".into(), ..Node::default() }] };
/// assert_eq!(tree.outline(Outline::default()), "App #1\n");
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    /// The deepest level to print. What is left out is counted on its parent.
    pub max_depth: Option<u32>,
    /// Print every element's Rust type, not only those of unnamed widgets.
    pub types: bool,
    /// Put a chain of wrappers on one line, `Outer › Inner`: elements with one
    /// child, the same rectangle and no text of their own.
    pub compact: bool,
}

impl Tree {
    /// One line per element, indented by depth:
    /// `name <type> #id [x,y widthxheight] "label" = "value"`.
    ///
    /// Positions are rounded to whole pixels, and a long label or value is cut.
    /// With [`Outline::compact`], a chain shares a line, which carries the
    /// identity of its outermost element.
    pub fn outline(&self, options: Outline) -> String {
        let limit = options.max_depth.map_or(usize::MAX, |depth| depth as usize);
        let mut out = String::new();
        let mut rows = self.rows(options.compact).into_iter().peekable();
        while let Some(row) = rows.next() {
            let (head, tail) = (&self.nodes[row.first], &self.nodes[row.last]);
            for _ in 0..row.level {
                out.push_str("  ");
            }
            name_of(head, options, &mut out);
            for pair in self.nodes[row.first..=row.last].windows(2) {
                let (above, node) = (&pair[0], &pair[1]);
                // A widget and the element it builds often share a name: say it once.
                if options.types || node.name != above.name || node.name == UNNAMED {
                    out.push_str(" › ");
                    name_of(node, options, &mut out);
                }
            }
            // Writing to a `String` cannot fail.
            if let Some(id) = head.id {
                let _ = write!(out, " #{id}");
            }
            if let Some(b) = tail.bounds {
                let _ = write!(out, " [{:.0},{:.0} {:.0}x{:.0}]", b.x, b.y, b.width, b.height);
            }
            if let Some(label) = &tail.label {
                quoted(label, &mut out);
            }
            if let Some(value) = &tail.value {
                out.push_str(" =");
                quoted(value, &mut out);
            }
            if row.level >= limit && row.below > 0 {
                let _ = write!(out, " (+{})", row.below);
                while rows.next_if(|below| below.level > row.level).is_some() {}
            }
            out.push('\n');
        }
        out
    }
}

/// An element's name, and its type where the name alone does not say what it is.
fn name_of(node: &Node, options: Outline, out: &mut String) {
    escape(&node.name, out);
    if (options.types || node.name == UNNAMED) && !node.type_name.is_empty() {
        let _ = write!(out, " <{}>", node.type_name);
    }
}

/// The name of a widget that never gave one.
const UNNAMED: &str = "Unknown";

/// The most characters of a label or value one line carries.
const TEXT_LIMIT: usize = 60;

fn quoted(text: &str, out: &mut String) {
    let (shown, cut) = match text.char_indices().nth(TEXT_LIMIT) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    };
    out.push_str(" \"");
    let mut escaped = String::new();
    escape(shown, &mut escaped);
    out.push_str(&escaped.replace('"', "\\\""));
    if cut {
        out.push('…');
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bounds;

    fn tree() -> Tree {
        Tree {
            nodes: vec![
                Node {
                    depth: 0,
                    id: Some(1),
                    name: "App".into(),
                    type_name: "StatelessElement".into(),
                    ..Node::default()
                },
                Node {
                    depth: 1,
                    id: Some(2),
                    name: "Unknown".into(),
                    type_name: "RawFlex".into(),
                    bounds: Some(Bounds {
                        x: 0.4,
                        y: 10.6,
                        width: 300.0,
                        height: 40.0,
                    }),
                    ..Node::default()
                },
                Node {
                    depth: 2,
                    id: None,
                    name: "TextField".into(),
                    label: Some("Name".into()),
                    value: Some("Ada \"L\"\n".into()),
                    ..Node::default()
                },
            ],
        }
    }

    #[test]
    fn each_element_is_a_line_and_only_unnamed_ones_show_their_type() {
        assert_eq!(
            tree().outline(Outline::default()),
            "App #1\n  Unknown <RawFlex> #2 [0,11 300x40]\n    TextField \"Name\" = \"Ada \\\"L\\\"\\n\"\n"
        );
    }

    #[test]
    fn types_can_be_shown_for_every_element() {
        let text = tree().outline(Outline {
            types: true,
            ..Outline::default()
        });
        assert!(text.starts_with("App <StatelessElement> #1\n"), "{text}");
    }

    #[test]
    fn what_a_depth_limit_hides_is_counted_on_its_parent() {
        assert_eq!(
            tree().outline(Outline {
                max_depth: Some(0),
                ..Outline::default()
            }),
            "App #1 (+2)\n"
        );
    }

    #[test]
    fn compact_puts_a_chain_of_wrappers_on_one_line() {
        let at = Some(Bounds {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 20.0,
        });
        let node = |depth, id, name: &str| Node {
            depth,
            id: Some(id),
            name: name.into(),
            bounds: at,
            ..Node::default()
        };
        let tree = Tree {
            nodes: vec![
                node(0, 1, "App"),
                node(1, 2, "Button"),
                node(2, 3, "Button"),
                node(3, 4, "GestureDetector"),
                Node {
                    label: Some("Save".into()),
                    ..node(4, 5, "Text")
                },
            ],
        };
        assert_eq!(
            tree.outline(Outline {
                compact: true,
                ..Outline::default()
            }),
            "App › Button › GestureDetector › Text #1 [0,0 80x20] \"Save\"\n"
        );
    }

    #[test]
    fn compact_breaks_a_chain_where_the_tree_branches_or_the_rectangle_changes() {
        let rect = |width| {
            Some(Bounds {
                x: 0.0,
                y: 0.0,
                width,
                height: 1.0,
            })
        };
        let node = |depth, name: &str, width| Node {
            depth,
            name: name.into(),
            bounds: rect(width),
            ..Node::default()
        };
        let tree = Tree {
            nodes: vec![
                node(0, "App", 9.0),
                node(1, "Row", 5.0),
                node(2, "A", 2.0),
                node(2, "Pad", 3.0),
                node(3, "B", 3.0),
            ],
        };
        assert_eq!(
            tree.outline(Outline {
                compact: true,
                ..Outline::default()
            }),
            "App [0,0 9x1]\n  Row [0,0 5x1]\n    A [0,0 2x1]\n    Pad › B [0,0 3x1]\n"
        );
    }

    #[test]
    fn a_very_long_label_is_cut() {
        let long = Tree {
            nodes: vec![Node {
                name: "Text".into(),
                label: Some("é".repeat(500)),
                ..Node::default()
            }],
        };
        let text = long.outline(Outline::default());
        assert!(text.chars().count() < 120, "{text}");
        assert!(text.contains('…'), "{text}");
    }
}
