//! Footnotes: how a page finds the words that refer to a note and the note that the words refer to.
//!
//! The parser makes `text[^1]` an [`Inline::FootnoteReference`] and `[^1]: note` a [`Block::FootnoteDefinition`], and the
//! viewer draws the first as a link to `#footnote-1`. A document cannot scroll to them by itself when a page holds it, as
//! the viewer is one of many things on a page that scrolls, so the viewer names them instead: each note, and the first
//! reference to it, is a [`SharedElement`](aimer_animation::SharedElement) with a tag that [`footnote_tag`] gives, and a
//! tap on either is passed to the page by [`MarkdownViewer::on_footnote`](crate::MarkdownViewer::on_footnote), with the
//! tag of the place to go to.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use aimer_rubick::ShareRef;
use aimer_text::Emphasis;
use aimer_widget::Key;

use crate::document::{Block, Document, Inline};

/// Which of the two places of a footnote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FootnoteSide {
    /// The words that refer to the note: the first of them, when there are more.
    Reference,
    /// The note, at the end of the document.
    Note,
}

/// Where a tap on a footnote takes the reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footnote {
    /// What the note is called in the document, as in `[^name]`.
    pub identifier: Rc<str>,
    /// The place to go to: the note for a tap on a reference, and the reference for a tap on the way back from the note.
    pub side: FootnoteSide,
    /// The tag of the place, which [`footnote_tag`] gives for the same scope.
    pub tag: Key,
}

/// The tag of the reference to, or the note of, footnote `identifier` in the viewer of `scope`.
///
/// A page that holds many documents gives each its own scope, so that notes with the same name in two of them are not the
/// same place.
pub fn footnote_tag(scope: u64, identifier: &str, side: FootnoteSide) -> Key {
    let mut hasher = DefaultHasher::new();
    scope.hash(&mut hasher);
    identifier.hash(&mut hasher);
    let name = match side {
        FootnoteSide::Reference => "footnote-reference",
        FootnoteSide::Note => "footnote",
    };
    (name, hasher.finish()).into()
}

const TO_NOTE: &str = "#footnote-";
const TO_REFERENCE: &str = "#footnote-ref-";

/// The link of the words that refer to a note.
pub(crate) fn way_to(identifier: &str) -> String {
    format!("{TO_NOTE}{identifier}")
}

/// The link from a note back to the words that refer to it.
pub(crate) fn way_back(identifier: &str) -> String {
    format!("{TO_REFERENCE}{identifier}")
}

/// Where the link `target` goes to, when it is a footnote's. A note that is called `ref-1` cannot be linked to: its
/// link is the way back from the note `1`.
pub(crate) fn destination(target: &str, scope: u64) -> Option<Footnote> {
    let (identifier, side) = match target.strip_prefix(TO_REFERENCE) {
        Some(identifier) => (identifier, FootnoteSide::Reference),
        None => (target.strip_prefix(TO_NOTE)?, FootnoteSide::Note),
    };
    Some(Footnote {
        identifier: Rc::from(identifier),
        side,
        tag: footnote_tag(scope, identifier, side),
    })
}

/// Gives the notes of `document`, and the first reference to each of them, the tags of `scope`, and lets the notes that
/// are referred to take the reader back.
pub(crate) fn tag(document: &mut Document, scope: u64) {
    let mut seen = HashSet::new();
    for_each_run(&mut document.blocks, &mut |run| {
        for inline in run.iter_mut() {
            tag_references(inline, scope, &mut seen);
        }
    });
    tag_notes(&mut document.blocks, scope, &seen);
}

/// Marks with `emphasis` the place `side` of the footnote `identifier`: the words of the note, or the first reference to it.
/// Does nothing when the document has no such footnote.
pub(crate) fn mark(document: &mut Document, identifier: &str, side: FootnoteSide, emphasis: &Emphasis) {
    match side {
        FootnoteSide::Note => mark_note(&mut document.blocks, identifier, emphasis),
        FootnoteSide::Reference => {
            let mut done = false;
            for_each_run(&mut document.blocks, &mut |run| {
                done = done || mark_first_reference(run, identifier, emphasis);
            });
        }
    }
}

fn mark_note(blocks: &mut [Block], identifier: &str, emphasis: &Emphasis) {
    for block in blocks {
        match block {
            Block::FootnoteDefinition {
                identifier: name,
                blocks,
                ..
            } if name.as_ref() == identifier => {
                for_each_run(blocks, &mut |run| {
                    let words = std::mem::take(run);
                    run.push(Inline::Highlight {
                        emphasis: emphasis.clone(),
                        tag: None,
                        content: words,
                    });
                });
            }
            Block::Blockquote(blocks) | Block::Aligned { blocks, .. } | Block::Details { blocks, .. } => {
                mark_note(blocks, identifier, emphasis);
            }
            Block::List { items, .. } => items
                .iter_mut()
                .for_each(|item| mark_note(&mut item.blocks, identifier, emphasis)),
            _ => {}
        }
    }
}

/// Wraps the first reference to `identifier` in `run`, however deep in it, in a mark. Whether there was one.
fn mark_first_reference(run: &mut [Inline], identifier: &str, emphasis: &Emphasis) -> bool {
    for inline in run.iter_mut() {
        match inline {
            Inline::FootnoteReference { identifier: name, .. } if name.as_ref() == identifier => {
                let reference = std::mem::replace(inline, Inline::SoftBreak);
                *inline = Inline::Highlight {
                    emphasis: emphasis.clone(),
                    tag: None,
                    content: vec![reference],
                };
                return true;
            }
            Inline::Emphasis(content)
            | Inline::Strong(content)
            | Inline::Delete(content)
            | Inline::Link { content, .. }
            | Inline::Highlight { content, .. } => {
                if mark_first_reference(content, identifier, emphasis) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn tag_references(inline: &mut Inline, scope: u64, seen: &mut HashSet<ShareRef<str>>) {
    match inline {
        Inline::FootnoteReference { identifier, tag } => {
            if seen.insert(identifier.clone()) {
                *tag = Some(footnote_tag(scope, identifier, FootnoteSide::Reference));
            }
        }
        Inline::Emphasis(content)
        | Inline::Strong(content)
        | Inline::Delete(content)
        | Inline::Link { content, .. }
        | Inline::Highlight { content, .. } => {
            content
                .iter_mut()
                .for_each(|inline| tag_references(inline, scope, seen));
        }
        _ => {}
    }
}

fn tag_notes(blocks: &mut [Block], scope: u64, referred_to: &HashSet<ShareRef<str>>) {
    for block in blocks {
        match block {
            Block::FootnoteDefinition {
                identifier,
                blocks,
                tag,
                returns,
            } => {
                *tag = Some(footnote_tag(scope, identifier, FootnoteSide::Note));
                *returns = referred_to.contains(identifier);
                tag_notes(blocks, scope, referred_to);
            }
            Block::Blockquote(blocks) | Block::Aligned { blocks, .. } | Block::Details { blocks, .. } => {
                tag_notes(blocks, scope, referred_to);
            }
            Block::List { items, .. } => {
                items
                    .iter_mut()
                    .for_each(|item| tag_notes(&mut item.blocks, scope, referred_to));
            }
            _ => {}
        }
    }
}

/// Calls `visit` with each run of words in `blocks`, in the order they are read: a paragraph, a heading, a cell of a table,
/// and what a `<details>` shows of itself.
fn for_each_run(blocks: &mut [Block], visit: &mut dyn FnMut(&mut Vec<Inline>)) {
    for block in blocks {
        match block {
            Block::Heading { content, .. } | Block::Paragraph(content) => visit(content),
            Block::Blockquote(blocks) | Block::FootnoteDefinition { blocks, .. } | Block::Aligned { blocks, .. } => {
                for_each_run(blocks, visit)
            }
            Block::Details { summary, blocks, .. } => {
                visit(summary);
                for_each_run(blocks, visit);
            }
            Block::List { items, .. } => items.iter_mut().for_each(|item| for_each_run(&mut item.blocks, visit)),
            Block::Table { rows, .. } => {
                for row in rows {
                    row.cells.iter_mut().for_each(|cell| visit(cell));
                }
            }
            Block::Code { .. } | Block::ThematicBreak | Block::Custom(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> Document {
        Document::parse(source).expect("a document")
    }

    fn reference_tags(document: &mut Document) -> Vec<(String, bool)> {
        let mut found = Vec::new();
        for_each_run(&mut document.blocks, &mut |run| {
            for inline in run.iter() {
                if let Inline::FootnoteReference { identifier, tag } = inline {
                    found.push((identifier.to_string(), tag.is_some()));
                }
            }
        });
        found
    }

    #[test]
    fn the_first_reference_to_a_note_is_tagged_and_the_ones_after_it_are_not() {
        let mut document = parse("One[^a] and two[^b] and again[^a].\n\nLater[^a].\n\n[^a]: First.\n\n[^b]: Second.");
        tag(&mut document, 7);

        assert_eq!(
            reference_tags(&mut document),
            [
                ("a".to_owned(), true),
                ("b".to_owned(), true),
                ("a".to_owned(), false),
                ("a".to_owned(), false)
            ]
        );
    }

    #[test]
    fn a_note_is_tagged_and_returns_only_when_words_refer_to_it() {
        let mut document = parse("One[^a].\n\n[^a]: First.\n\n[^b]: Nobody refers here.");
        tag(&mut document, 7);

        let notes: Vec<_> = document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::FootnoteDefinition {
                    identifier,
                    tag,
                    returns,
                    ..
                } => Some((identifier.to_string(), tag.clone(), *returns)),
                _ => None,
            })
            .collect();
        assert_eq!(
            notes,
            [
                ("a".to_owned(), Some(footnote_tag(7, "a", FootnoteSide::Note)), true),
                ("b".to_owned(), Some(footnote_tag(7, "b", FootnoteSide::Note)), false),
            ]
        );
    }

    #[test]
    fn a_reference_in_a_list_a_quote_or_a_table_is_found() {
        let mut document =
            parse("- item[^a]\n\n> quoted[^b]\n\n| h |\n|---|\n| cell[^c] |\n\n[^a]: A\n\n[^b]: B\n\n[^c]: C");
        tag(&mut document, 1);

        let tagged = reference_tags(&mut document);
        assert_eq!(tagged.len(), 3);
        assert!(tagged.iter().all(|(_, tagged)| *tagged), "{tagged:?}");
    }

    fn marks(inlines: &[Inline]) -> usize {
        inlines
            .iter()
            .map(|inline| match inline {
                Inline::Highlight { content, .. } => 1 + marks(content),
                Inline::Emphasis(content)
                | Inline::Strong(content)
                | Inline::Delete(content)
                | Inline::Link { content, .. } => marks(content),
                _ => 0,
            })
            .sum()
    }

    fn all_marks(document: &mut Document) -> usize {
        let mut count = 0;
        for_each_run(&mut document.blocks, &mut |run| count += marks(run));
        count
    }

    #[test]
    fn the_note_or_the_first_reference_to_it_is_marked_and_nothing_else() {
        let emphasis = Emphasis::new(
            aimer_color::prelude::Color::Rgb(1, 2, 3),
            aimer_animation::AnimationController::new(
                std::time::Duration::from_millis(10),
                aimer_animation::curves::LINEAR,
            ),
        );
        let source = "One[^a] and[^b] again[^a].\n\n[^a]: First note.\n\n[^b]: Second.";

        let mut note = parse(source);
        mark(&mut note, "a", FootnoteSide::Note, &emphasis);
        assert_eq!(all_marks(&mut note), 1, "the one paragraph of the note");

        let mut reference = parse(source);
        mark(&mut reference, "a", FootnoteSide::Reference, &emphasis);
        assert_eq!(all_marks(&mut reference), 1, "only the first of the references");

        let mut none = parse(source);
        mark(&mut none, "zzz", FootnoteSide::Note, &emphasis);
        mark(&mut none, "zzz", FootnoteSide::Reference, &emphasis);
        assert_eq!(all_marks(&mut none), 0);
    }

    #[test]
    fn scopes_and_sides_name_different_places() {
        let note = footnote_tag(1, "a", FootnoteSide::Note);
        assert_eq!(note, footnote_tag(1, "a", FootnoteSide::Note));
        assert_ne!(note, footnote_tag(2, "a", FootnoteSide::Note));
        assert_ne!(note, footnote_tag(1, "b", FootnoteSide::Note));
        assert_ne!(note, footnote_tag(1, "a", FootnoteSide::Reference));
    }

    #[test]
    fn a_link_to_a_note_and_a_link_back_from_it_go_to_the_two_places() {
        let to_note = destination(&way_to("one"), 3).expect("a footnote");
        assert_eq!(to_note.side, FootnoteSide::Note);
        assert_eq!(to_note.tag, footnote_tag(3, "one", FootnoteSide::Note));

        let back = destination(&way_back("one"), 3).expect("a footnote");
        assert_eq!(back.side, FootnoteSide::Reference);
        assert_eq!(&*back.identifier, "one");
        assert_eq!(back.tag, footnote_tag(3, "one", FootnoteSide::Reference));

        assert_eq!(destination("https://example.com", 3), None);
        assert_eq!(destination("#other", 3), None);
    }
}
