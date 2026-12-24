//! What the inspector is showing: a tree, and what the user did to it.
//!
//! No widgets here, so it can be tested without drawing anything.

use std::collections::HashSet;

use crate::{Node, Row, Tree};

/// The most names of a folded chain a line spells out.
const CHAIN_SHOWN: usize = 3;

/// The most ancestors the properties name, nearest last.
const PATH_SHOWN: usize = 8;

/// What one indent column of a line shows of the lines joining siblings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guide {
    /// Nothing.
    Blank,
    /// A line passing by, to siblings of an ancestor further down.
    Pass,
    /// A line passing by with an arm to this line, which has siblings below.
    Branch,
    /// A line ending in an arm to this line, the last sibling.
    End,
}

/// One step of the way from the root to the selected element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    /// The identity of the line's outermost element.
    pub id: Option<u64>,
    /// Its name.
    pub name: String,
}

/// One line of the tree pane.
#[derive(Clone, Debug, PartialEq)]
pub struct RowItem {
    /// The identity of the line's outermost element.
    pub id: Option<u64>,
    /// How far to indent.
    pub level: usize,
    /// The names on the line.
    pub title: String,
    /// The name of the line's innermost element, which says what it lays out.
    pub name: String,
    /// One for each level: `guides[k]` is what the column between level `k`
    /// and `k + 1` shows. Only the children of an element with several of them
    /// are joined.
    pub guides: Vec<Guide>,
    /// The text of the line's innermost element, if it has any.
    pub text: String,
    /// Whether there are lines below it to open or close.
    pub has_children: bool,
    /// Whether those lines are hidden.
    pub collapsed: bool,
    /// Whether this is the selected element.
    pub selected: bool,
}

/// The snapshot being browsed.
#[derive(Default)]
pub struct Browser {
    tree: Tree,
    /// `tree` after the filters, and its lines.
    view: Tree,
    rows: Vec<Row>,
    collapsed: HashSet<u64>,
    selected: Option<u64>,
    query: String,
    show_offscreen: bool,
    /// Whether every element has a line, instead of wrappers sharing one.
    unfolded: bool,
}

impl Browser {
    /// Replaces the snapshot, keeping what was collapsed and selected: element
    /// identities outlive a rebuild of the app's widgets.
    pub fn set_tree(&mut self, tree: Tree) {
        self.tree = tree;
        self.refilter();
    }

    /// Shows only what matches `query`, or everything when it is empty.
    pub fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
        self.refilter();
    }

    /// What is being searched for; [`Browser::reveal`] may have dropped it.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether elements that cannot be seen are listed too.
    pub fn show_offscreen(&self) -> bool {
        self.show_offscreen
    }

    /// Lists elements that cannot be seen too, or only those that can.
    pub fn set_show_offscreen(&mut self, show: bool) {
        self.show_offscreen = show;
        self.refilter();
    }

    /// Opens a closed line, or closes an open one.
    pub fn toggle(&mut self, id: u64) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
    }

    /// Whether a chain of wrappers shares a line; it does at first.
    pub fn folded(&self) -> bool {
        !self.unfolded
    }

    /// Lets a chain of wrappers share a line, or gives every element its own.
    pub fn set_folded(&mut self, folded: bool) {
        self.unfolded = !folded;
        self.rows = self.view.rows(folded);
    }

    /// Whether any line that is listed hides what is below it.
    pub fn any_collapsed(&self) -> bool {
        self.query.is_empty()
            && !self.collapsed.is_empty()
            && self.rows.iter().any(|row| row.below > 0 && self.closed(row))
    }

    /// Closes every line but the topmost, so what the top holds is left.
    pub fn collapse_all(&mut self) {
        let below_top = self.rows.iter().filter(|row| row.level > 0 && row.below > 0);
        self.collapsed = below_top.filter_map(|row| self.view.nodes[row.first].id).collect();
    }

    /// Opens every closed line.
    pub fn expand_all(&mut self) {
        self.collapsed.clear();
    }

    fn closed(&self, row: &Row) -> bool {
        self.view.nodes[row.first]
            .id
            .is_some_and(|id| self.collapsed.contains(&id))
    }

    /// Selects the element `id`, for [`Browser::properties`] to describe.
    pub fn select(&mut self, id: u64) {
        self.selected = Some(id);
    }

    /// Selects `id` and makes sure a line shows it, opening what is closed
    /// above it and dropping the filters that hide it.
    ///
    /// Returns the index of that line in [`Browser::items`], or `None` if the
    /// tree has no such element.
    pub fn reveal(&mut self, id: u64) -> Option<usize> {
        let index = self.tree.nodes.iter().position(|node| node.id == Some(id))?;
        let mut depth = self.tree.nodes[index].depth;
        for node in self.tree.nodes[..index].iter().rev() {
            if node.depth < depth {
                depth = node.depth;
                if let Some(above) = node.id {
                    self.collapsed.remove(&above);
                }
            }
        }
        let listed = |view: &Tree| view.nodes.iter().any(|node| node.id == Some(id));
        if !listed(&self.view) && !self.query.is_empty() {
            self.query.clear();
            self.refilter();
        }
        if !listed(&self.view) && !self.show_offscreen {
            self.set_show_offscreen(true);
        }
        let node = self.view.nodes.iter().position(|node| node.id == Some(id))?;
        // A chain's line is known by its outermost element.
        let row = self.rows.iter().find(|row| row.first <= node && node <= row.last)?;
        self.selected = self.view.nodes[row.first].id.or(Some(id));
        self.items().iter().position(|item| item.selected)
    }

    /// The lines to draw. A search opens every line that leads to a match.
    pub fn items(&self) -> Vec<RowItem> {
        let mut items = Vec::new();
        // The level of the closed line whose descendants are being skipped.
        let mut closed: Option<usize> = None;
        let (more_below, alone) = siblings(&self.rows);
        // What the columns of the lines above show on their way down.
        let mut passing: Vec<Guide> = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            if closed.is_some_and(|level| row.level > level) {
                continue;
            }
            let (head, tail) = (&self.view.nodes[row.first], &self.view.nodes[row.last]);
            let collapsed = self.query.is_empty() && self.closed(row);
            closed = collapsed.then_some(row.level);
            let mut guides = Vec::new();
            if row.level > 0 {
                passing.truncate(row.level - 1);
                guides.extend_from_slice(&passing);
                guides.push(match (alone[index], more_below[index]) {
                    (true, _) => Guide::Blank,
                    (false, true) => Guide::Branch,
                    (false, false) => Guide::End,
                });
                passing.push(if more_below[index] { Guide::Pass } else { Guide::Blank });
            }
            items.push(RowItem {
                name: tail.name.clone(),
                guides,
                id: head.id,
                level: row.level,
                title: title(&self.view.nodes[row.first..=row.last]),
                text: tail.value.clone().or_else(|| tail.label.clone()).unwrap_or_default(),
                has_children: row.below > 0,
                collapsed,
                selected: self.selected.is_some()
                    && self.view.nodes[row.first..=row.last]
                        .iter()
                        .any(|node| node.id == self.selected),
            });
        }
        items
    }

    /// The selected element, then the elements it wraps on its line.
    ///
    /// Empty when nothing is selected or the element is gone from the app.
    pub fn selection(&self) -> &[Node] {
        let nodes = &self.tree.nodes;
        let Some(index) = self
            .selected
            .and_then(|id| nodes.iter().position(|node| node.id == Some(id)))
        else {
            return &[];
        };
        let line = self
            .tree
            .rows(self.folded())
            .into_iter()
            .find(|row| row.first <= index && index <= row.last);
        &nodes[index..=line.map_or(index, |row| row.last)]
    }

    /// The lines from the root down to the one holding the selected element.
    pub fn breadcrumb(&self) -> Vec<Crumb> {
        let nodes = &self.tree.nodes;
        let Some(index) = self
            .selected
            .and_then(|id| nodes.iter().position(|node| node.id == Some(id)))
        else {
            return Vec::new();
        };
        let mut way = Vec::new();
        for row in self.tree.rows(self.folded()) {
            way.truncate(row.level);
            way.push(row.first);
            if row.first <= index && index <= row.last {
                break;
            }
        }
        way.into_iter()
            .map(|head| Crumb {
                id: nodes[head].id,
                name: nodes[head].name.clone(),
            })
            .collect()
    }

    /// What there is to say about the selected element, as name and value.
    ///
    /// Empty when nothing is selected or the element is gone from the app.
    pub fn properties(&self) -> Vec<(&'static str, String)> {
        let chain = self.selection();
        let (Some(head), Some(tail)) = (chain.first(), chain.last()) else {
            return Vec::new();
        };
        let nodes = &self.tree.nodes;
        let index = nodes.iter().position(|node| node.id == head.id).unwrap_or_default();

        let mut properties = vec![("Name", head.name.clone()), ("Type", head.type_name.clone())];
        if let Some(id) = head.id {
            properties.push(("Id", id.to_string()));
        }
        if let Some(bounds) = head.bounds {
            properties.push(("Position", format!("{:.0}, {:.0}", bounds.x, bounds.y)));
            properties.push(("Size", format!("{:.0} × {:.0}", bounds.width, bounds.height)));
        }
        if let Some(label) = &tail.label {
            properties.push(("Text", label.clone()));
        }
        if let Some(value) = &tail.value {
            properties.push(("Value", value.clone()));
        }
        if chain.len() > 1 {
            let wraps: Vec<String> = chain[1..].iter().map(named).collect();
            properties.push(("Wraps", wraps.join(" › ")));
        }
        let mut path = Vec::new();
        let mut depth = head.depth;
        for node in nodes[..index].iter().rev() {
            if node.depth < depth {
                depth = node.depth;
                if path.len() == PATH_SHOWN {
                    path.push("…");
                    break;
                }
                path.push(node.name.as_str());
            }
        }
        if !path.is_empty() {
            path.reverse();
            properties.push(("Path", path.join(" › ")));
        }
        properties
    }

    /// How many elements the filters leave, and how many there are.
    pub fn counts(&self) -> (usize, usize) {
        (self.view.nodes.len(), self.tree.nodes.len())
    }

    fn refilter(&mut self) {
        let mut view = if self.show_offscreen {
            self.tree.clone()
        } else {
            self.tree.on_screen()
        };
        if !self.query.is_empty() {
            view = view.matching(&self.query);
        }
        self.rows = view.rows(self.folded());
        self.view = view;
    }
}

/// For each line, whether a sibling comes after it, and whether it has none.
fn siblings(rows: &[Row]) -> (Vec<bool>, Vec<bool>) {
    // By level: whether the walk has passed a sibling at that level.
    let mut seen: Vec<bool> = Vec::new();
    let mut walk = |level: usize| {
        // Deeper lines belonged to another parent.
        seen.resize(level + 1, false);
        std::mem::replace(&mut seen[level], true)
    };
    let mut after: Vec<bool> = rows.iter().rev().map(|row| walk(row.level)).collect();
    after.reverse();
    seen.clear();
    let mut walk = |level: usize| {
        seen.resize(level + 1, false);
        std::mem::replace(&mut seen[level], true)
    };
    let alone = rows
        .iter()
        .zip(&after)
        .map(|(row, &after)| !walk(row.level) && !after)
        .collect();
    (after, alone)
}

/// The names of a folded chain, said once where neighbours share one, and only
/// its ends when it is long.
fn title(chain: &[Node]) -> String {
    let mut names: Vec<&str> = chain.iter().map(|node| node.name.as_str()).collect();
    names.dedup();
    match names[..] {
        [first, .., last] if names.len() > CHAIN_SHOWN => format!("{first} › … › {last}"),
        _ => names.join(" › "),
    }
}

fn named(node: &Node) -> String {
    match node.id {
        Some(id) => format!("{} #{id}", node.name),
        None => node.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bounds;

    fn node(depth: u32, id: u64, name: &str, width: f32, y: f32) -> Node {
        Node {
            depth,
            id: Some(id),
            name: name.into(),
            type_name: format!("Raw{name}"),
            bounds: Some(Bounds {
                x: 0.0,
                y,
                width,
                height: 10.0,
            }),
            ..Node::default()
        }
    }

    /// App(1) > [ Column(2) > [ Button(3) > Box(4) > Text(5), Row(6) ], Away(7) ]
    fn sample() -> Tree {
        let mut text = node(4, 5, "Text", 20.0, 0.0);
        text.label = Some("Save".into());
        Tree {
            nodes: vec![
                node(0, 1, "App", 100.0, 0.0),
                node(1, 2, "Column", 90.0, 0.0),
                node(2, 3, "Button", 20.0, 0.0),
                node(3, 4, "Box", 20.0, 0.0),
                text,
                node(2, 6, "Row", 50.0, 0.0),
                node(1, 7, "Away", 90.0, 500.0),
            ],
        }
    }

    fn browser() -> Browser {
        let mut browser = Browser::default();
        browser.set_tree(sample());
        browser
    }

    fn titles(browser: &Browser) -> Vec<String> {
        browser
            .items()
            .into_iter()
            .map(|item| format!("{}{}", "  ".repeat(item.level), item.title))
            .collect()
    }

    #[test]
    fn what_is_on_screen_is_listed_with_chains_folded() {
        assert_eq!(
            titles(&browser()),
            ["App", "  Column", "    Button › Box › Text", "    Row"]
        );
        assert_eq!(browser().counts(), (6, 7));
        let text = &browser().items()[2];
        assert_eq!(
            (text.text.as_str(), text.id, text.has_children),
            ("Save", Some(3), false)
        );
    }

    #[test]
    fn every_element_can_have_a_line_of_its_own() {
        let mut browser = browser();
        browser.set_folded(false);
        assert!(!browser.folded());
        assert_eq!(
            titles(&browser),
            ["App", "  Column", "    Button", "      Box", "        Text", "    Row"]
        );
        browser.set_folded(true);
        assert_eq!(
            titles(&browser),
            ["App", "  Column", "    Button › Box › Text", "    Row"]
        );
    }

    #[test]
    fn the_whole_tree_closes_to_below_the_top_and_opens_again() {
        let mut browser = browser();
        assert!(!browser.any_collapsed());
        browser.set_folded(false);
        browser.collapse_all();
        assert!(browser.any_collapsed());
        assert_eq!(titles(&browser), ["App", "  Column"]);
        // What is under an opened line is still closed.
        browser.toggle(2);
        assert_eq!(titles(&browser), ["App", "  Column", "    Button", "    Row"]);
        browser.expand_all();
        assert!(!browser.any_collapsed());
        assert_eq!(titles(&browser).len(), 6);
    }

    #[test]
    fn the_selection_stays_on_its_line_when_lines_are_joined_again() {
        let mut browser = browser();
        browser.set_folded(false);
        browser.select(4);
        assert_eq!(browser.selection().len(), 1);
        browser.set_folded(true);
        let lit: Vec<String> = browser
            .items()
            .into_iter()
            .filter(|item| item.selected)
            .map(|item| item.title)
            .collect();
        assert_eq!(lit, ["Button › Box › Text"]);
        assert_eq!(browser.selection().first().and_then(|node| node.id), Some(4));
    }

    #[test]
    fn off_screen_elements_are_listed_when_asked_for() {
        let mut browser = browser();
        browser.set_show_offscreen(true);
        assert_eq!(titles(&browser).last().map(String::as_str), Some("  Away"));
    }

    #[test]
    fn a_closed_line_hides_what_is_below_it_until_opened() {
        let mut browser = browser();
        browser.toggle(2);
        assert_eq!(titles(&browser), ["App", "  Column"]);
        assert!(browser.items()[1].collapsed && browser.items()[1].has_children);
        browser.toggle(2);
        assert_eq!(titles(&browser).len(), 4);
    }

    #[test]
    fn a_search_shows_the_way_to_each_match_even_through_closed_lines() {
        let mut browser = browser();
        browser.toggle(2);
        browser.set_query("save");
        // Without the Row the Column has one child, but their rectangles differ.
        assert_eq!(titles(&browser), ["App", "  Column", "    Button › Box › Text"]);
        browser.set_query("");
        assert_eq!(titles(&browser), ["App", "  Column"]);
    }

    #[test]
    fn a_long_chain_is_named_by_its_ends() {
        let mut browser = Browser::default();
        browser.set_tree(Tree {
            nodes: ["A", "B", "C", "D", "E"]
                .iter()
                .enumerate()
                .map(|(i, name)| node(i as u32, i as u64 + 1, name, 5.0, 0.0))
                .collect(),
        });
        assert_eq!(titles(&browser), ["A › … › E"]);
    }

    #[test]
    fn a_path_that_is_too_long_says_it_was_cut() {
        let names = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K"];
        let mut browser = Browser::default();
        browser.set_tree(Tree {
            nodes: names
                .iter()
                .enumerate()
                .map(|(i, name)| node(i as u32, i as u64 + 1, name, 5.0, 0.0))
                .collect(),
        });
        let path = |browser: &Browser| {
            browser
                .properties()
                .into_iter()
                .find(|(name, _)| *name == "Path")
                .map(|(_, value)| value)
        };
        browser.select(9);
        assert_eq!(path(&browser).as_deref(), Some("A › B › C › D › E › F › G › H"));
        browser.select(11);
        assert_eq!(path(&browser).as_deref(), Some("… › C › D › E › F › G › H › I › J"));
    }

    #[test]
    fn revealing_an_element_opens_the_way_to_it_and_selects_its_line() {
        let mut browser = browser();
        browser.toggle(2);
        // Text(5) is folded into the Button's line, the third one.
        assert_eq!(browser.reveal(5), Some(2));
        assert!(browser.items()[2].selected);
        assert_eq!(titles(&browser).len(), 4, "nothing above it stays closed");
    }

    #[test]
    fn revealing_drops_only_the_filters_that_hide_the_element() {
        let mut browser = browser();
        browser.set_query("save");
        assert_eq!(browser.reveal(3), Some(2));
        assert_eq!(browser.counts().0, 5, "the search still shows it, so it stays");

        assert_eq!(browser.reveal(6), Some(3), "the Row is not a match");
        assert_eq!(browser.counts().0, 6);
        assert!(!browser.show_offscreen());

        assert_eq!(browser.query(), "", "the search that hid the Row is gone");

        let away = browser.reveal(7).expect("off screen");
        assert!(browser.show_offscreen() && browser.items()[away].selected);
        assert_eq!(browser.reveal(99), None);
    }

    #[test]
    fn the_selection_is_described_and_survives_a_refresh() {
        let mut browser = browser();
        assert!(browser.properties().is_empty());
        browser.select(3);
        browser.set_tree(sample());
        assert!(browser.items()[2].selected);
        let properties = browser.properties();
        let get = |key| {
            properties
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(get("Name"), Some("Button"));
        assert_eq!(get("Type"), Some("RawButton"));
        assert_eq!(get("Id"), Some("3"));
        assert_eq!(get("Position"), Some("0, 0"));
        assert_eq!(get("Size"), Some("20 × 10"));
        assert_eq!(get("Text"), Some("Save"));
        assert_eq!(get("Wraps"), Some("Box #4 › Text #5"));
        assert_eq!(get("Path"), Some("App › Column"));
        browser.set_tree(Tree::default());
        assert!(browser.properties().is_empty());
    }

    /// Root(1) > [ A(2) > [ A1(3), A2(4) > [ Only(5) > [ Deep(6) ] ] ], B(7), C(8) > [ C1(9) ] ]
    fn forest() -> Browser {
        let shape = [
            (0, 1, "Root"),
            (1, 2, "A"),
            (2, 3, "A1"),
            (2, 4, "A2"),
            (3, 5, "Only"),
            (4, 6, "Deep"),
            (1, 7, "B"),
            (1, 8, "C"),
            (2, 9, "C1"),
        ];
        let mut browser = Browser::default();
        browser.set_tree(Tree {
            // A width apart each, so that no two share a line.
            nodes: shape
                .iter()
                .map(|&(depth, id, name)| node(depth, id, name, 100.0 - id as f32, 0.0))
                .collect(),
        });
        browser
    }

    #[test]
    fn lines_join_the_children_of_an_element_that_has_several() {
        use Guide::{Blank, Branch, End, Pass};
        let drawn: Vec<(String, Vec<Guide>)> = forest()
            .items()
            .into_iter()
            .map(|item| (item.title, item.guides))
            .collect();
        let expected: [(&str, &[Guide]); 9] = [
            ("Root", &[]),
            ("A", &[Branch]),
            ("A1", &[Pass, Branch]),
            ("A2", &[Pass, End]),
            // An only child is joined to nothing, and A2 was the last of its own.
            ("Only", &[Pass, Blank, Blank]),
            ("Deep", &[Pass, Blank, Blank, Blank]),
            ("B", &[Branch]),
            ("C", &[End]),
            ("C1", &[Blank, Blank]),
        ];
        assert_eq!(drawn.len(), expected.len());
        for ((title, guides), (name, wanted)) in drawn.iter().zip(expected) {
            assert_eq!((title.as_str(), guides.as_slice()), (name, wanted));
        }
    }

    #[test]
    fn closing_a_line_leaves_the_lines_around_it_as_they_were() {
        let mut browser = forest();
        browser.toggle(2);
        let guides: Vec<Vec<Guide>> = browser.items().into_iter().map(|item| item.guides).collect();
        assert_eq!(guides[..3], [vec![], vec![Guide::Branch], vec![Guide::Branch]]);
    }

    #[test]
    fn a_line_says_what_its_innermost_element_is() {
        assert_eq!(browser().items()[2].name, "Text");
    }

    #[test]
    fn the_selection_is_the_element_and_what_it_wraps() {
        let mut browser = browser();
        assert!(browser.selection().is_empty());
        browser.select(3);
        let names: Vec<&str> = browser.selection().iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, ["Button", "Box", "Text"]);
    }

    #[test]
    fn the_breadcrumb_goes_from_the_root_to_the_selected_line() {
        let mut browser = browser();
        assert!(browser.breadcrumb().is_empty());
        // Box(4) is folded into the Button's line.
        browser.select(4);
        let crumbs: Vec<(Option<u64>, String)> = browser
            .breadcrumb()
            .into_iter()
            .map(|crumb| (crumb.id, crumb.name))
            .collect();
        assert_eq!(
            crumbs,
            [
                (Some(1), "App".into()),
                (Some(2), "Column".into()),
                (Some(3), "Button".into())
            ]
        );
    }
}
