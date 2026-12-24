//! Takes a snapshot of an element tree for an inspector.
//!
//! Every element is listed, wrappers included, so the snapshot shows the tree as
//! the framework holds it: the walks are over structural children, which takes in
//! those an element places or routes to itself. It walks the whole tree and allocates a node per
//! element, so it runs only when a tool asks; the frame loop never pays for it.

use std::fmt::Display;

use aimer_accessibility::NodeId;
use aimer_attribute::Dimension;
use aimer_color::prelude::Color;
use aimer_inspect::{Bounds, Node, Tree};

use crate::{Element, ElementId};

/// The most characters of an element's label or value a snapshot keeps.
const TEXT_LIMIT: usize = 200;

/// The most characters of an element's type a snapshot keeps.
const TYPE_LIMIT: usize = 80;

/// The most properties a snapshot keeps of one element.
const PROPERTY_LIMIT: usize = 32;

/// What an element tells an inspector it is set to: names and values, written as
/// a person reads them.
///
/// Filled in by [`Element::inspect`], and by the `inspect` method of a
/// stateless widget or a state, only while a tool reads the tree. A frame never
/// asks, so formatting a value here costs the application nothing.
///
/// Each method returns `self`, so calls can be chained. A long value is cut,
/// and only the first 32 entries are kept.
///
/// # Examples
///
/// ```
/// use aimer_element::inspect::InspectProperties;
///
/// let mut properties = InspectProperties::default();
/// properties.add("count", 3).add("title", "Inbox");
/// assert_eq!(properties.entries()[0], ("count".to_owned(), "3".to_owned()));
/// ```
#[derive(Clone, Debug, Default)]
pub struct InspectProperties {
    entries: Vec<(String, String)>,
}

impl InspectProperties {
    /// Adds `name` set to `value`, written as it displays itself.
    pub fn add(&mut self, name: &str, value: impl Display) -> &mut Self {
        if self.entries.len() < PROPERTY_LIMIT {
            self.entries
                .push((name.to_owned(), cut(&value.to_string(), TEXT_LIMIT)));
        }
        self
    }

    /// Adds a color, as `#RRGGBB`, or `#RRGGBBAA` if it lets anything through.
    pub fn color(&mut self, name: &str, color: Color) -> &mut Self {
        let (r, g, b, a) = color.to_rgba();
        if a == u8::MAX {
            self.add(name, format_args!("#{r:02X}{g:02X}{b:02X}"))
        } else {
            self.add(name, format_args!("#{r:02X}{g:02X}{b:02X}{a:02X}"))
        }
    }

    /// Adds a length: `16px`, `50%` or `auto`.
    pub fn length(&mut self, name: &str, length: Dimension) -> &mut Self {
        self.add(name, written(length))
    }

    /// Adds the lengths of four sides, given as top, right, bottom and left: one
    /// length when they are the same, all four in that order when not.
    pub fn sides(&mut self, name: &str, sides: [Dimension; 4]) -> &mut Self {
        let [top, right, bottom, left] = sides.map(written);
        if top == right && top == bottom && top == left {
            self.add(name, top)
        } else {
            self.add(name, format_args!("{top} {right} {bottom} {left}"))
        }
    }

    /// What was added, in the order it was added.
    pub fn entries(&self) -> &[(String, String)] {
        &self.entries
    }

    /// What was added, taken out.
    pub fn into_entries(self) -> Vec<(String, String)> {
        self.entries
    }
}

fn written(length: Dimension) -> String {
    match length {
        Dimension::Px(px) => format!("{px}px"),
        Dimension::Percent(percent) => format!("{percent}%"),
        Dimension::Auto => "auto".to_owned(),
    }
}

/// Collects the tree under `root`, `root` included.
///
/// `bounds_of` resolves an element's rectangle in window logical pixels, moved
/// by the offset given: how far from its layout rectangle it draws. An
/// element it answers `None` for spans its children, and has no rectangle if
/// none of them has one.
pub fn collect_inspect_tree(
    root: &dyn Element,
    bounds_of: &mut dyn FnMut(ElementId, (f32, f32)) -> Option<Bounds>,
) -> Tree {
    let mut nodes = Vec::new();
    collect(root, 0, bounds_of, &mut nodes);
    Tree { nodes }
}

/// What picking has to know about one element.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    /// What can be seen of its rectangle, in window logical pixels.
    pub bounds: Bounds,
    /// Whether it draws anything itself.
    pub paints: bool,
}

/// The name of the element `id` under `root`, and the rectangle to draw a box
/// around it: its own, or what its descendants cover.
pub fn inspect_box(
    root: &dyn Element,
    id: u64,
    bounds_of: &mut dyn FnMut(ElementId, (f32, f32)) -> Option<Bounds>,
) -> Option<(String, Bounds)> {
    if root.element_id().is_some_and(|own| own.get() == id) {
        return Some((short_type_name(root.name()), covered(root, bounds_of)?));
    }
    let mut found = None;
    root.structural_children(&mut |child| {
        if found.is_none() {
            found = inspect_box(child, id, bounds_of);
        }
    });
    found
}

/// The rectangle of `element`, or else what its descendants cover.
fn covered(
    element: &dyn Element,
    bounds_of: &mut dyn FnMut(ElementId, (f32, f32)) -> Option<Bounds>,
) -> Option<Bounds> {
    if let Some(own) = drawn_bounds(element, bounds_of) {
        return Some(own);
    }
    let mut spanned = None;
    element.structural_children(&mut |child| spanned = union(spanned, covered(child, bounds_of)));
    spanned
}

/// Where `element` itself draws, if it has a rectangle of its own.
fn drawn_bounds(
    element: &dyn Element,
    bounds_of: &mut dyn FnMut(ElementId, (f32, f32)) -> Option<Bounds>,
) -> Option<Bounds> {
    bounds_of(element.element_id()?, element.painted_offset())
}

/// The element a person pointing at `(x, y)` means: the topmost one that draws
/// something there, so a transparent layer above it is looked through.
///
/// Where nothing draws, it is the deepest, topmost element the point is in.
pub fn pick_element(
    root: &dyn Element,
    point: (f32, f32),
    hit: &mut dyn FnMut(ElementId, (f32, f32)) -> Option<Hit>,
) -> Option<u64> {
    let found = pick(root, point, hit);
    found.painted.or(found.bare)
}

/// The best element of a subtree at a point: one that draws there, and one that
/// is only there.
#[derive(Default)]
struct Picked {
    painted: Option<u64>,
    bare: Option<u64>,
}

fn pick(element: &dyn Element, point: (f32, f32), hit: &mut dyn FnMut(ElementId, (f32, f32)) -> Option<Hit>) -> Picked {
    let mut found = Picked::default();
    // In paint order, so a later child covers an earlier one.
    element.structural_children(&mut |child| {
        let below = pick(child, point, hit);
        found.painted = below.painted.or(found.painted);
        found.bare = below.bare.or(found.bare);
    });
    let Some(id) = element.element_id() else {
        return found;
    };
    // What a descendant drew there is what is meant, so this is asked only when
    // none did.
    if found.painted.is_none()
        && let Some(own) = hit(id, element.painted_offset())
        && contains(own.bounds, point)
    {
        if own.paints {
            found.painted = Some(id.get());
        } else if found.bare.is_none() {
            found.bare = Some(id.get());
        }
    }
    found
}

fn contains(bounds: Bounds, (x, y): (f32, f32)) -> bool {
    x >= bounds.x && y >= bounds.y && x < bounds.x + bounds.width && y < bounds.y + bounds.height
}

/// Appends `element` and its descendants, and returns the rectangle it covers.
fn collect(
    element: &dyn Element,
    depth: u32,
    bounds_of: &mut dyn FnMut(ElementId, (f32, f32)) -> Option<Bounds>,
    nodes: &mut Vec<Node>,
) -> Option<Bounds> {
    let id = element.element_id();
    let semantic = id.and_then(|id| element.semantics(NodeId::new(id.get())));
    let index = nodes.len();
    // A release build keeps no properties to ask for.
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut properties = InspectProperties::default();
    #[cfg(debug_assertions)]
    element.inspect(&mut properties);
    nodes.push(Node {
        depth,
        id: id.map(ElementId::get),
        // Some widgets name themselves with their full type path.
        name: short_type_name(element.name()),
        type_name: short_type_name(element.type_name()),
        label: semantic
            .as_ref()
            .and_then(|node| node.name())
            .map(|text| cut(text, TEXT_LIMIT)),
        value: semantic
            .as_ref()
            .and_then(|node| node.value())
            .map(|text| cut(text, TEXT_LIMIT)),
        bounds: None,
        properties: properties.into_entries(),
    });
    let mut spanned = None;
    element.structural_children(&mut |child| {
        let below = collect(child, depth + 1, bounds_of, nodes);
        spanned = union(spanned, below);
    });
    let bounds = drawn_bounds(element, bounds_of).or(spanned);
    nodes[index].bounds = bounds;
    bounds
}

fn union(first: Option<Bounds>, second: Option<Bounds>) -> Option<Bounds> {
    let (Some(a), Some(b)) = (first, second) else {
        return first.or(second);
    };
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Some(Bounds {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    })
}

/// `text`, or its first `limit` characters and an ellipsis.
fn cut(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// A type name without its module paths, generic arguments included.
fn short_type_name(full: &str) -> String {
    let mut short = String::new();
    // Where the path segment being read starts in `short`: a `::` drops it.
    let mut segment = 0;
    let mut characters = full.chars().peekable();
    while let Some(character) = characters.next() {
        if character == ':' && characters.peek() == Some(&':') {
            characters.next();
            short.truncate(segment);
            continue;
        }
        short.push(character);
        if !(character.is_alphanumeric() || character == '_') {
            segment = short.len();
        }
    }
    cut(&short, TYPE_LIMIT)
}

#[cfg(test)]
mod tests {
    use aimer_accessibility::{Role, SemanticNode};

    use super::*;
    use crate::base::BuildContext;
    use crate::{AnyElement, Drawable, EventElement, LayoutElement, Rebuildable, VisitorElement};

    struct Probe {
        name: &'static str,
        text: Option<String>,
        children: Vec<AnyElement>,
    }

    impl Probe {
        fn new(name: &'static str, children: Vec<AnyElement>) -> AnyElement {
            Self {
                name,
                text: None,
                children,
            }
            .boxed()
        }

        fn text(text: impl Into<String>) -> AnyElement {
            Self {
                name: "Text",
                text: Some(text.into()),
                children: vec![],
            }
            .boxed()
        }
    }

    impl VisitorElement for Probe {
        fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
            for child in &self.children {
                visitor(&**child);
            }
        }
    }

    impl Element for Probe {
        fn name(&self) -> &'static str {
            self.name
        }
    }

    impl EventElement for Probe {
        fn semantics(&self, id: NodeId) -> Option<SemanticNode> {
            Some(SemanticNode::new(id, Role::Text).with_name(self.text.clone()?))
        }
    }

    impl LayoutElement for Probe {}
    impl Rebuildable for Probe {}

    impl Drawable for Probe {
        fn update(&self, _ctx: &BuildContext) {}
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds {
        Bounds { x, y, width, height }
    }

    #[test]
    fn every_element_is_listed_parents_first_with_its_identity() {
        let text = Probe::text("Hello");
        let text_id = text.id();
        let root = Probe::new(
            "Column",
            vec![Probe::new("Padding", vec![text]), Probe::new("Footer", vec![])],
        );

        let tree = collect_inspect_tree(&*root, &mut |_, _| None);

        let shape: Vec<(u32, &str)> = tree.nodes.iter().map(|node| (node.depth, node.name.as_str())).collect();
        assert_eq!(shape, [(0, "Column"), (1, "Padding"), (2, "Text"), (1, "Footer")]);
        assert_eq!(tree.nodes[0].id, Some(root.id().get()));
        assert_eq!(tree.nodes[2].id, Some(text_id.get()));
        assert_eq!(tree.nodes[2].label.as_deref(), Some("Hello"));
        assert_eq!(tree.nodes[0].label, None);
    }

    /// Places its child itself, as `Positioned` does: the child is reached by
    /// events, and hidden from the walk that lays out and paints.
    struct Placed(AnyElement);

    impl VisitorElement for Placed {
        fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
            visitor(&*self.0);
        }
    }

    impl Element for Placed {
        fn name(&self) -> &'static str {
            "Placed"
        }
    }

    impl EventElement for Placed {}
    impl LayoutElement for Placed {}
    impl Rebuildable for Placed {}

    impl Drawable for Placed {
        fn update(&self, _ctx: &BuildContext) {}
    }

    #[test]
    fn a_child_an_element_places_itself_is_listed_boxed_and_picked() {
        let text = Probe::text("Here");
        let text_id = text.id();
        let placed = Placed(text).boxed();
        let placed_id = placed.id();
        let root = Probe::new("App", vec![placed]);
        let mut bounds_of = |id, _| (id == text_id).then(|| rect(5.0, 6.0, 7.0, 8.0));

        let tree = collect_inspect_tree(&*root, &mut bounds_of);
        let labels: Vec<Option<&str>> = tree.nodes.iter().map(|node| node.label.as_deref()).collect();
        assert_eq!(labels, [None, None, Some("Here")]);
        assert_eq!(tree.nodes[1].bounds, Some(rect(5.0, 6.0, 7.0, 8.0)));
        assert_eq!(
            inspect_box(&*root, placed_id.get(), &mut bounds_of),
            Some(("Placed".to_owned(), rect(5.0, 6.0, 7.0, 8.0))),
        );
        let hit = |id, _| {
            (id == text_id).then(|| Hit {
                bounds: rect(5.0, 6.0, 7.0, 8.0),
                paints: true,
            })
        };
        assert_eq!(pick_element(&*root, (6.0, 7.0), &mut { hit }), Some(text_id.get()));
    }

    #[test]
    fn a_type_is_named_through_the_erased_wrapper_without_its_module_path() {
        let root = Probe::new("Column", vec![]);
        let tree = collect_inspect_tree(&*root, &mut |_, _| None);
        assert_eq!(tree.nodes[0].type_name, "Probe");
    }

    #[test]
    fn an_element_with_no_rectangle_spans_its_children() {
        let left = Probe::new("Left", vec![]);
        let left_id = left.id();
        let right = Probe::new("Right", vec![]);
        let right_id = right.id();
        let root = Probe::new("Row", vec![left, right, Probe::new("Hidden", vec![])]);

        let tree = collect_inspect_tree(&*root, &mut |id, _| {
            if id == left_id {
                Some(rect(10.0, 20.0, 30.0, 40.0))
            } else {
                (id == right_id).then(|| rect(50.0, 25.0, 30.0, 50.0))
            }
        });

        assert_eq!(tree.nodes[0].bounds, Some(rect(10.0, 20.0, 70.0, 55.0)));
        assert_eq!(tree.nodes[3].bounds, None);
    }

    #[test]
    fn a_box_is_the_elements_own_or_what_its_children_cover() {
        let text = Probe::text("Hi");
        let text_id = text.id();
        let row = Probe::new("Row", vec![text]);
        let row_id = row.id();
        let root = Probe::new("App", vec![row]);
        let mut bounds_of = |id, _| (id == text_id).then(|| rect(5.0, 6.0, 7.0, 8.0));

        let row_box = inspect_box(&*root, row_id.get(), &mut bounds_of);
        assert_eq!(row_box, Some(("Row".to_owned(), rect(5.0, 6.0, 7.0, 8.0))));
        assert_eq!(inspect_box(&*root, u64::MAX, &mut bounds_of), None);
        assert_eq!(
            inspect_box(&*root, root.id().get(), &mut |_, _| None),
            None,
            "nothing is drawn"
        );
    }

    /// The names of what is picked at each point of a screen with a card holding
    /// a text, and whatever `above` puts over them.
    fn picked(above: Option<bool>, point: (f32, f32)) -> Option<&'static str> {
        let text = Probe::new("Text", vec![]);
        let text_id = text.id();
        let card = Probe::new("Card", vec![text]);
        let card_id = card.id();
        let mut children = vec![card];
        let mut layer_id = None;
        if above.is_some() {
            let layer = Probe::new("Layer", vec![]);
            layer_id = Some(layer.id());
            children.push(layer);
        }
        let root = Probe::new("App", children);
        let root_id = root.id();
        let id = pick_element(&*root, point, &mut |id, _| {
            let hit = |bounds, paints| Some(Hit { bounds, paints });
            if id == text_id {
                hit(rect(10.0, 10.0, 20.0, 10.0), true)
            } else if id == card_id {
                hit(rect(0.0, 0.0, 100.0, 100.0), true)
            } else if Some(id) == layer_id {
                hit(rect(0.0, 0.0, 100.0, 100.0), above == Some(true))
            } else {
                (id == root_id).then(|| Hit {
                    bounds: rect(0.0, 0.0, 200.0, 200.0),
                    paints: false,
                })
            }
        })?;
        [(text_id, "Text"), (card_id, "Card"), (root_id, "App")]
            .into_iter()
            .chain(layer_id.map(|id| (id, "Layer")))
            .find(|(candidate, _)| candidate.get() == id)
            .map(|(_, name)| name)
    }

    #[test]
    fn the_topmost_thing_drawn_under_a_point_is_picked() {
        assert_eq!(picked(None, (15.0, 15.0)), Some("Text"));
        assert_eq!(picked(None, (50.0, 50.0)), Some("Card"));
        assert_eq!(
            picked(Some(true), (15.0, 15.0)),
            Some("Layer"),
            "a painted layer covers"
        );
        assert_eq!(
            picked(Some(false), (15.0, 15.0)),
            Some("Text"),
            "a clear one is looked through"
        );
    }

    #[test]
    fn where_nothing_is_drawn_the_deepest_element_there_is_picked() {
        assert_eq!(picked(None, (150.0, 150.0)), Some("App"));
        assert_eq!(picked(None, (500.0, 500.0)), None);
    }

    #[test]
    fn a_huge_text_is_cut_on_a_character_boundary() {
        let root = Probe::text("é".repeat(10_000));
        let tree = collect_inspect_tree(&*root, &mut |_, _| None);
        let label = tree.nodes[0].label.as_deref().expect("a label");
        assert_eq!(label.chars().count(), TEXT_LIMIT + 1);
        assert!(label.ends_with('…'));
    }

    struct Told(usize);

    impl VisitorElement for Told {}
    impl EventElement for Told {}
    impl LayoutElement for Told {}
    impl Rebuildable for Told {}

    impl Drawable for Told {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl Element for Told {
        fn name(&self) -> &'static str {
            "Told"
        }

        #[cfg(debug_assertions)]
        fn inspect(&self, properties: &mut InspectProperties) {
            for at in 0..self.0 {
                properties.add(&format!("p{at}"), at);
            }
        }
    }

    fn pairs(properties: &[(String, String)]) -> Vec<(&str, &str)> {
        properties
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    #[cfg(debug_assertions)]
    #[test]
    fn what_an_element_says_of_itself_is_listed_through_its_wrappers() {
        let root = Probe::new("App", vec![Told(2).boxed()]);
        let tree = collect_inspect_tree(&*root, &mut |_, _| None);
        assert!(tree.nodes[0].properties.is_empty());
        assert_eq!(pairs(&tree.nodes[1].properties), [("p0", "0"), ("p1", "1")]);

        let boxed: Box<dyn Element> = Box::new(Told(1));
        let tree = collect_inspect_tree(&boxed, &mut |_, _| None);
        assert_eq!(pairs(&tree.nodes[0].properties), [("p0", "0")]);
    }

    #[test]
    fn values_are_written_as_a_person_reads_them() {
        let mut properties = InspectProperties::default();
        properties
            .color("solid", Color::Rgb(0x12, 0xAB, 0x00))
            .color("clear", Color::Rgba(0, 0, 0, 0x80))
            .length("wide", Dimension::Percent(100.0))
            .length("tall", Dimension::Px(16.5))
            .length("free", Dimension::Auto)
            .sides("even", [Dimension::Px(4.0); 4])
            .sides(
                "odd",
                [
                    Dimension::Px(1.0),
                    Dimension::Px(2.0),
                    Dimension::Px(3.0),
                    Dimension::Percent(4.0),
                ],
            );
        assert_eq!(
            pairs(properties.entries()),
            [
                ("solid", "#12AB00"),
                ("clear", "#00000080"),
                ("wide", "100%"),
                ("tall", "16.5px"),
                ("free", "auto"),
                ("even", "4px"),
                ("odd", "1px 2px 3px 4%"),
            ]
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn one_element_cannot_flood_the_snapshot() {
        let mut properties = InspectProperties::default();
        Told(1000).inspect(&mut properties);
        properties.add("long", "é".repeat(10_000));
        assert_eq!(properties.entries().len(), PROPERTY_LIMIT);

        let mut properties = InspectProperties::default();
        properties.add("long", "é".repeat(10_000));
        assert_eq!(properties.entries()[0].1.chars().count(), TEXT_LIMIT + 1);
    }

    #[test]
    fn module_paths_are_dropped_inside_generics_too() {
        assert_eq!(
            short_type_name("a::b::Outer<c::Inner<'_>, (d::E, u8)>"),
            "Outer<Inner<'_>, (E, u8)>"
        );
        assert_eq!(short_type_name("Plain"), "Plain");
        assert!(short_type_name(&"x".repeat(1000)).chars().count() <= TYPE_LIMIT + 1);
    }
}
