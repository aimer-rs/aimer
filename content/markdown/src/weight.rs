//! How much memory what was parsed takes, for the budget of the [cache](crate::cache).
//!
//! An estimate: it counts the vectors of the tree, and the text that is not part of the source with
//! what holds it.

use aimer_rubick::ShareRef;

use aimer_text::StyledRange;
use markdown::mdast::Node;

use crate::document::{Block, Document, Inline, ListItem, MarkdownError, TableRow};

/// What a [`ShareRef`] made from a `String` allocates besides the text, as measured on a 64-bit
/// target. A slice of a [`ShareRef`] allocates nothing.
const OWNED_BYTES: usize = 128;

/// The bytes of `source` and of what was parsed from it, besides the `Result` itself.
pub(crate) fn document_bytes(parsed: &Result<Document, MarkdownError>, source: &str) -> usize {
    let tree = match parsed {
        Ok(document) => Weigher { source }.blocks(&document.blocks),
        Err(error) => error.message().len(),
    };
    source.len() + tree
}

/// The bytes of the parse tree of a piece of a note, and of what is painted from it, besides the
/// piece itself and its text.
///
/// The painting is counted before it is made, as two ranges for every node of the tree: that is
/// the larger part of a styled piece, and of the order of what was measured.
pub(crate) fn piece_bytes(root: &Node, text: &str) -> usize {
    // The strings of the tree are copies of parts of the text.
    text.len() + size_of::<Node>() + below(root)
}

/// What is below `node`.
fn below(node: &Node) -> usize {
    node.children().map_or(0, |children| {
        let nested: usize = children.iter().map(below).sum();
        children.capacity() * size_of::<Node>() + children.len() * 2 * size_of::<StyledRange>() + nested
    })
}

/// Gives back the room the vectors of a parsed tree do not use.
///
/// A parsed document is kept and not changed, and a vector built by pushing has room for four at
/// the least: for a span of one word, three more nodes than it holds. Custom blocks are left, as
/// what is in them was parsed, and trimmed, on its own.
pub(crate) fn give_back_spare_room(blocks: &mut Vec<Block>) {
    blocks.shrink_to_fit();
    for block in blocks {
        match block {
            Block::Heading { content, .. } | Block::Paragraph(content) => trim_inlines(content),
            Block::Blockquote(blocks) | Block::Aligned { blocks, .. } | Block::FootnoteDefinition { blocks, .. } => {
                give_back_spare_room(blocks)
            }
            Block::List { items, .. } => {
                items.shrink_to_fit();
                items.iter_mut().for_each(|item| give_back_spare_room(&mut item.blocks));
            }
            Block::Table { alignments, rows } => {
                alignments.shrink_to_fit();
                rows.shrink_to_fit();
                for row in rows {
                    row.cells.shrink_to_fit();
                    row.cells.iter_mut().for_each(trim_inlines);
                }
            }
            Block::Details { summary, blocks, .. } => {
                trim_inlines(summary);
                give_back_spare_room(blocks);
            }
            Block::Code { .. } | Block::ThematicBreak | Block::Custom(_) => {}
        }
    }
}

fn trim_inlines(inlines: &mut Vec<Inline>) {
    inlines.shrink_to_fit();
    for inline in inlines {
        if let Inline::Emphasis(content)
        | Inline::Strong(content)
        | Inline::Delete(content)
        | Inline::Link { content, .. } = inline
        {
            trim_inlines(content);
        }
    }
}

struct Weigher<'a> {
    source: &'a str,
}

impl Weigher<'_> {
    fn text(&self, text: &ShareRef<str>) -> usize {
        let part = text.as_ref().as_bytes().as_ptr_range();
        let whole = self.source.as_bytes().as_ptr_range();
        if whole.start <= part.start && part.end <= whole.end {
            0
        } else {
            OWNED_BYTES + text.len()
        }
    }

    fn optional_text(&self, text: &Option<ShareRef<str>>) -> usize {
        text.as_ref().map_or(0, |text| self.text(text))
    }

    fn blocks(&self, blocks: &Vec<Block>) -> usize {
        let nested: usize = blocks.iter().map(|block| self.block(block)).sum();
        blocks.capacity() * size_of::<Block>() + nested
    }

    fn inlines(&self, inlines: &Vec<Inline>) -> usize {
        let nested: usize = inlines.iter().map(|inline| self.inline(inline)).sum();
        inlines.capacity() * size_of::<Inline>() + nested
    }

    fn block(&self, block: &Block) -> usize {
        match block {
            Block::Heading { content, .. } | Block::Paragraph(content) => self.inlines(content),
            Block::Blockquote(blocks) | Block::Aligned { blocks, .. } => self.blocks(blocks),
            Block::List { items, .. } => {
                let nested: usize = items.iter().map(|item| self.blocks(&item.blocks)).sum();
                items.capacity() * size_of::<ListItem>() + nested
            }
            Block::Code { value, language, meta } => {
                self.text(value) + self.optional_text(language) + self.optional_text(meta)
            }
            Block::ThematicBreak => 0,
            Block::Table { alignments, rows } => {
                let nested: usize = rows
                    .iter()
                    .map(|row| {
                        let cells: usize = row.cells.iter().map(|cell| self.inlines(cell)).sum();
                        row.cells.capacity() * size_of::<Vec<Inline>>() + cells
                    })
                    .sum();
                alignments.capacity() + rows.capacity() * size_of::<TableRow>() + nested
            }
            Block::FootnoteDefinition { identifier, blocks, .. } => self.text(identifier) + self.blocks(blocks),
            Block::Details { summary, blocks, .. } => self.inlines(summary) + self.blocks(blocks),
            Block::Custom(data) => self.text(&data.name) + self.text(&data.text) + self.blocks(&data.content.blocks),
        }
    }

    fn inline(&self, inline: &Inline) -> usize {
        match inline {
            Inline::Text(text) | Inline::Code(text) => self.text(text),
            Inline::SoftBreak | Inline::HardBreak => 0,
            Inline::Emphasis(content) | Inline::Strong(content) | Inline::Delete(content) => self.inlines(content),
            Inline::Link { url, title, content } => self.text(url) + self.optional_text(title) + self.inlines(content),
            Inline::Image { url, title, alt } => self.text(url) + self.optional_text(title) + self.text(alt),
            Inline::FootnoteReference { identifier, .. } => self.text(identifier),
            Inline::Custom(data) => self.text(&data.name) + self.text(&data.text) + self.text(&data.label),
            Inline::Highlight { content, .. } => self.inlines(content),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(source: &str) -> usize {
        document_bytes(&Document::parse(source), source)
    }

    #[test]
    fn a_document_takes_at_least_its_source_and_its_blocks() {
        let source = "# Title\n\nbody";
        assert!(bytes_of(source) >= source.len() + 2 * size_of::<crate::document::Block>());
    }

    #[test]
    fn every_further_block_adds_to_the_size() {
        let one = "- **bold** [link](https://example.com)\n";
        let ten = one.repeat(10);
        assert!(
            bytes_of(&ten) > 8 * bytes_of(one) / 2,
            "{} against {}",
            bytes_of(&ten),
            bytes_of(one)
        );
    }

    #[test]
    fn what_is_nested_is_counted() {
        let plain = "> text\n";
        let nested = "> | a | b |\n> |---|---|\n> | `c` | *d* |\n>\n> - item\n>   - inner **item**\n";
        assert!(
            bytes_of(nested) > 4 * bytes_of(plain),
            "{} against {}",
            bytes_of(nested),
            bytes_of(plain)
        );
    }

    fn piece_of(source: &str) -> usize {
        piece_bytes(
            &markdown::to_mdast(source, &markdown::ParseOptions::gfm()).expect("markdown parses"),
            source,
        )
    }

    #[test]
    fn a_piece_takes_its_text_its_tree_and_its_painting() {
        let plain = "a paragraph of words";
        assert!(
            piece_of(plain) >= plain.len() + 3 * size_of::<Node>(),
            "a root, a paragraph and its text"
        );
        let styled = "*a* **b** `c` ".repeat(20);
        assert!(piece_of(&styled) > 100 * (size_of::<Node>() + size_of::<aimer_text::StyledRange>()));
    }

    /// Asserts that no vector of `blocks`, at any depth, has room it does not use.
    fn assert_blocks_are_tight(blocks: &Vec<Block>) {
        assert_eq!(blocks.capacity(), blocks.len(), "blocks {blocks:?}");
        for block in blocks {
            match block {
                Block::Heading { content, .. } | Block::Paragraph(content) => assert_inlines_are_tight(content),
                Block::Blockquote(blocks)
                | Block::Aligned { blocks, .. }
                | Block::FootnoteDefinition { blocks, .. } => assert_blocks_are_tight(blocks),
                Block::List { items, .. } => {
                    assert_eq!(items.capacity(), items.len(), "items {items:?}");
                    items.iter().for_each(|item| assert_blocks_are_tight(&item.blocks));
                }
                Block::Table { alignments, rows } => {
                    assert_eq!(alignments.capacity(), alignments.len(), "alignments");
                    assert_eq!(rows.capacity(), rows.len(), "rows {rows:?}");
                    for row in rows {
                        assert_eq!(row.cells.capacity(), row.cells.len(), "cells {row:?}");
                        row.cells.iter().for_each(assert_inlines_are_tight);
                    }
                }
                Block::Details { summary, blocks, .. } => {
                    assert_inlines_are_tight(summary);
                    assert_blocks_are_tight(blocks);
                }
                Block::Code { .. } | Block::ThematicBreak | Block::Custom(_) => {}
            }
        }
    }

    fn assert_inlines_are_tight(inlines: &Vec<Inline>) {
        assert_eq!(inlines.capacity(), inlines.len(), "inlines {inlines:?}");
        for inline in inlines {
            if let Inline::Emphasis(content)
            | Inline::Strong(content)
            | Inline::Delete(content)
            | Inline::Link { content, .. } = inline
            {
                assert_inlines_are_tight(content);
            }
        }
    }

    #[test]
    fn a_parsed_document_has_no_room_to_spare() {
        let source = "# A *title*\n\nOne **two** ~~three~~ [four](https://example.com) five\nsix\n\n> quote\n\n1. one\n2. two\n   - inner\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nnote[^1]\n\n[^1]: the note\n\n<div align=\"center\">\n\nmiddle <b>bold <i>both</i></b>\n\n</div>\n\n<details><summary>more</summary>\n\nhidden\n\n</details>\n";
        let document = Document::parse(source).expect("the fixture parses");
        assert!(document.blocks.len() > 6, "{document:?}");

        assert_blocks_are_tight(&document.blocks);
    }

    #[test]
    fn a_part_of_the_source_costs_nothing_and_text_of_its_own_costs_itself_and_its_holder() {
        let source = ShareRef::<str>::from("a title and more".to_owned());
        let weigher = Weigher { source: &source };

        assert_eq!(weigher.text(&source.clone().slice(2..7)), 0);
        let own = weigher.text(&ShareRef::from("title".to_owned()));
        assert!(own > "title".len() && own <= "title".len() + 128, "{own}");
    }

    #[test]
    fn a_document_that_cannot_be_shown_still_takes_its_source() {
        let source = "<script>unsupported</script>";
        assert!(Document::parse(source).is_err());
        assert!(bytes_of(source) >= source.len());
    }
}
