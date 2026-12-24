//! A snapshot as text: one line per element, fields separated by tabs.
//!
//! ```text
//! depth  id|-  x,y,width,height|-  name  type  -|=label  -|=value  (property=value)*
//! ```
//!
//! Backslashes, tabs and line breaks inside a string are escaped, so a field is
//! never split by what it holds.

use std::fmt::{self, Write as _};
use std::str::FromStr;

use crate::{Bounds, Node, Tree};

/// Why a text is not a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// The line at fault, counted from `1`.
    pub line: usize,
    /// What was wrong with it.
    pub reason: &'static str,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {} of the tree: {}", self.line, self.reason)
    }
}

impl std::error::Error for ParseError {}

impl Tree {
    /// The snapshot as text, which `str::parse` reads back.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        for node in &self.nodes {
            // Writing to a `String` cannot fail.
            let _ = write!(out, "{}\t", node.depth);
            match node.id {
                Some(id) => {
                    let _ = write!(out, "{id}");
                }
                None => out.push('-'),
            }
            out.push('\t');
            match node.bounds.filter(is_finite) {
                Some(Bounds { x, y, width, height }) => {
                    let _ = write!(out, "{x},{y},{width},{height}");
                }
                None => out.push('-'),
            }
            out.push('\t');
            escape(&node.name, &mut out);
            out.push('\t');
            escape(&node.type_name, &mut out);
            for optional in [&node.label, &node.value] {
                out.push('\t');
                match optional {
                    Some(text) => {
                        out.push('=');
                        escape(text, &mut out);
                    }
                    None => out.push('-'),
                }
            }
            for (name, value) in &node.properties {
                out.push('\t');
                // The first `=` ends the name, so it cannot hold one.
                if name.contains('=') {
                    escape(&name.replace('=', ":"), &mut out);
                } else {
                    escape(name, &mut out);
                }
                out.push('=');
                escape(value, &mut out);
            }
            out.push('\n');
        }
        out
    }
}

impl FromStr for Tree {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut nodes: Vec<Node> = Vec::new();
        for (index, line) in text.split_terminator('\n').enumerate() {
            let node = parse_node(line).map_err(|reason| ParseError {
                line: index + 1,
                reason,
            })?;
            let deepest = nodes.last().map_or(0, |last| last.depth.saturating_add(1));
            if node.depth > deepest {
                return Err(ParseError {
                    line: index + 1,
                    reason: "an element with no parent",
                });
            }
            nodes.push(node);
        }
        Ok(Tree { nodes })
    }
}

fn parse_node(line: &str) -> Result<Node, &'static str> {
    let mut fields = line.split('\t');
    let mut next = || fields.next().ok_or("too few fields");
    let depth = next()?.parse().map_err(|_| "a bad depth")?;
    let id = match next()? {
        "-" => None,
        id => Some(id.parse().map_err(|_| "a bad id")?),
    };
    let bounds = match next()? {
        "-" => None,
        rectangle => Some(parse_bounds(rectangle)?),
    };
    let name = unescape(next()?)?;
    let type_name = unescape(next()?)?;
    let label = parse_optional(next()?)?;
    let value = parse_optional(next()?)?;
    // A field with no `=` is something a newer app says that this reader does not.
    let properties = fields
        .filter_map(|field| field.split_once('='))
        .map(|(name, value)| Ok((unescape(name)?, unescape(value)?)))
        .collect::<Result<_, &'static str>>()?;
    Ok(Node {
        depth,
        id,
        name,
        type_name,
        label,
        value,
        bounds,
        properties,
    })
}

fn parse_bounds(text: &str) -> Result<Bounds, &'static str> {
    let bad = "a bad rectangle";
    let mut numbers = text.split(',').map(|number| number.parse::<f32>().map_err(|_| bad));
    let mut next = || numbers.next().unwrap_or(Err(bad));
    let bounds = Bounds {
        x: next()?,
        y: next()?,
        width: next()?,
        height: next()?,
    };
    if numbers.next().is_some() || !is_finite(&bounds) {
        return Err(bad);
    }
    Ok(bounds)
}

fn is_finite(bounds: &Bounds) -> bool {
    [bounds.x, bounds.y, bounds.width, bounds.height]
        .iter()
        .all(|number| number.is_finite())
}

fn parse_optional(field: &str) -> Result<Option<String>, &'static str> {
    match field.strip_prefix('=') {
        Some(text) => unescape(text).map(Some),
        None if field == "-" => Ok(None),
        None => Err("a bad optional field"),
    }
}

pub(crate) fn escape(text: &str, out: &mut String) {
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
}

fn unescape(text: &str) -> Result<String, &'static str> {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        out.push(match characters.next() {
            Some('\\') => '\\',
            Some('t') => '\t',
            Some('n') => '\n',
            Some('r') => '\r',
            _ => return Err("a bad escape"),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Node {
        Node {
            depth: 0,
            id: Some(7),
            name: "Text".into(),
            type_name: "StatelessElement".into(),
            label: Some("a\tb\nc\\d\r".into()),
            value: Some(String::new()),
            bounds: Some(Bounds {
                x: -4.5,
                y: 0.0,
                width: 100.25,
                height: 20.0,
            }),
            properties: vec![("gap".into(), "4px".into())],
        }
    }

    #[test]
    fn a_tree_survives_the_round_trip_with_every_field() {
        let tree = Tree {
            nodes: vec![
                full(),
                Node {
                    depth: 1,
                    name: "Leaf".into(),
                    ..Node::default()
                },
            ],
        };
        let text = tree.encode();
        assert_eq!(text.lines().count(), 2, "one line per node, whatever a label holds");
        assert_eq!(text.parse::<Tree>(), Ok(tree));
    }

    #[test]
    fn an_empty_tree_is_an_empty_text() {
        assert_eq!(Tree::default().encode(), "");
        assert_eq!("".parse::<Tree>(), Ok(Tree::default()));
    }

    #[test]
    fn a_bound_that_is_not_a_number_is_left_out() {
        let mut node = full();
        node.bounds = Some(Bounds {
            x: f32::NAN,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        });
        let back: Tree = Tree { nodes: vec![node] }.encode().parse().expect("still a tree");
        assert_eq!(back.nodes[0].bounds, None);
    }

    #[test]
    fn a_broken_line_is_refused_with_its_number() {
        let good = "0\t1\t-\tApp\tApp\t-\t-\n";
        for (bad, why) in [
            ("1\t2\t-\tA\tA\t-\n", "a missing field"),
            ("x\t2\t-\tA\tA\t-\t-\n", "a depth"),
            ("2\t2\t-\tA\tA\t-\t-\n", "a skipped level"),
            ("1\tq\t-\tA\tA\t-\t-\n", "an id"),
            ("1\t2\t1,2,3\tA\tA\t-\t-\n", "three numbers for a rectangle"),
            ("1\t2\t1,2,3,inf\tA\tA\t-\t-\n", "an infinite size"),
            ("1\t2\t-\tA\tA\tlabel\t-\n", "a label with no marker"),
            ("1\t2\t-\tA\\q\tA\t-\t-\n", "an unknown escape"),
        ] {
            let error = format!("{good}{bad}").parse::<Tree>().expect_err(why);
            assert_eq!(error.line, 2, "{why}");
        }
    }

    #[test]
    fn the_first_line_must_be_the_root() {
        assert!("1\t1\t-\tA\tA\t-\t-\n".parse::<Tree>().is_err());
    }

    #[test]
    fn what_an_element_says_of_itself_survives_the_round_trip() {
        let properties = vec![
            ("font_size".to_owned(), "13".to_owned()),
            ("odd = name".to_owned(), "a\tb\nc = d".to_owned()),
            ("empty".to_owned(), String::new()),
        ];
        let tree = Tree {
            nodes: vec![Node {
                name: "Text".into(),
                properties,
                ..Node::default()
            }],
        };
        let text = tree.encode();
        assert_eq!(text.lines().count(), 1);
        let read: Tree = text.parse().expect("read");
        // The first `=` of a field ends the name, so a name cannot hold one.
        let expected = [("font_size", "13"), ("odd : name", "a\tb\nc = d"), ("empty", "")];
        let read: Vec<(&str, &str)> = read.nodes[0]
            .properties
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        assert_eq!(read, expected);
    }

    #[test]
    fn a_field_that_names_no_property_is_ignored() {
        let tree: Tree = "0\t1\t-\tApp\tRawApp\t-\t-\tnewer\tpadding=4\n".parse().expect("read");
        assert_eq!(tree.nodes[0].properties, [("padding".to_owned(), "4".to_owned())]);
    }

    #[test]
    fn a_field_this_reader_does_not_know_is_ignored() {
        // A newer app may say more about an element than an older inspector reads.
        let tree: Tree = "0\t1\t-\tApp\tRawApp\t-\t-\tpadding=4\n".parse().expect("read");
        assert_eq!((tree.nodes[0].id, tree.nodes[0].name.as_str()), (Some(1), "App"));
    }
}
