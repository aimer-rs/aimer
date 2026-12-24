//! Finds the words of a paragraph that a quote repeats, and marks them.
//!
//! A quote is usually a sentence or two of the post it points at, and it need
//! not match the post exactly: the post may have been edited after it was
//! quoted. So the match is the longest run of words the two share, compared
//! without case or punctuation, and it is only used when it is long enough to
//! be the quote and not a common word that happens to recur.

use std::ops::Range;

use aimer_color::prelude::Color;

use aimer_animation::AnimationController;
use aimer_text::Emphasis;
use aimer_widget::Key;

use crate::document::{Block, Document, Inline};

/// The shortest run of shared words that counts as the quote being repeated.
const MIN_SHARED_WORDS: usize = 3;

/// Whether `document` repeats `quote` in one of its paragraphs. Only paragraphs
/// are looked at, which is where [`highlight`] marks text.
pub(crate) fn repeats(document: &Document, quote: &str) -> bool {
    let mut found = false;
    for_each_paragraph(&document.blocks, &mut |inlines| {
        if !found {
            let mut plain = String::new();
            plain_text(inlines, &mut plain);
            found = best_run(&plain, quote).is_some();
        }
    });
    found
}

/// Marks, on `color`, the words of each paragraph that `quote` repeats. A
/// paragraph is marked only if it shares enough words with the quote. `tag`
/// goes on the first of them.
pub(crate) fn highlight(document: &mut Document, quote: &str, emphasis: &Emphasis, mut tag: Option<Key>) {
    for_each_paragraph_mut(&mut document.blocks, &mut |inlines| {
        let mut plain = String::new();
        plain_text(inlines, &mut plain);
        if let Some(run) = best_run(&plain, quote) {
            let mut offset = 0;
            let mark = Mark {
                run: &run,
                emphasis,
                tag: tag.take(),
            };
            *inlines = split(std::mem::take(inlines), &mark, &mut offset);
        }
    });
}

/// The byte range of the longest run of words that `paragraph` and `quote`
/// share, or `None` when that run is too short to be the quote.
fn best_run(paragraph: &str, quote: &str) -> Option<Range<usize>> {
    let quoted: Vec<String> = words(quote).map(|(_, word)| word).collect();
    let in_paragraph: Vec<(Range<usize>, String)> = words(paragraph).collect();
    if quoted.is_empty() || in_paragraph.is_empty() {
        return None;
    }

    // `best` is (length, index of the last shared word in the paragraph).
    let mut best = (0_usize, 0_usize);
    let mut previous = vec![0_usize; in_paragraph.len() + 1];
    for word in &quoted {
        let mut current = vec![0_usize; in_paragraph.len() + 1];
        for (index, (_, here)) in in_paragraph.iter().enumerate() {
            if here == word {
                current[index + 1] = previous[index] + 1;
                if current[index + 1] > best.0 {
                    best = (current[index + 1], index);
                }
            }
        }
        previous = current;
    }

    let (length, last) = best;
    if length < MIN_SHARED_WORDS || length * 2 < quoted.len() {
        return None;
    }
    let first = last + 1 - length;
    Some(in_paragraph[first].0.start..in_paragraph[last].0.end)
}

/// Each word of `text` with its byte range, lower-cased and without the
/// punctuation around it. Tokens with no letters or digits are skipped.
fn words(text: &str) -> impl Iterator<Item = (Range<usize>, String)> + '_ {
    let mut tokens = Vec::new();
    let mut start = None;
    for (index, character) in text.char_indices() {
        match (character.is_whitespace(), start) {
            (true, Some(from)) => {
                tokens.push(from..index);
                start = None;
            }
            (false, None) => start = Some(index),
            _ => {}
        }
    }
    if let Some(from) = start {
        tokens.push(from..text.len());
    }
    tokens.into_iter().filter_map(move |range| {
        let word: String = text[range.clone()]
            .chars()
            .filter(|character| character.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        (!word.is_empty()).then_some((range, word))
    })
}

/// The words of `inlines` as they are drawn: the text of each piece, with a
/// soft break as a space and an image or footnote as its bracketed label. The
/// byte offsets of [`split`] are offsets into this text.
fn plain_text(inlines: &[Inline], output: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => output.push_str(text),
            Inline::SoftBreak => output.push(' '),
            Inline::HardBreak => output.push('\n'),
            Inline::Emphasis(children) | Inline::Strong(children) | Inline::Delete(children) => {
                plain_text(children, output)
            }
            Inline::Highlight { content, .. } => plain_text(content, output),
            Inline::Link { content, .. } => plain_text(content, output),
            Inline::Image { alt, .. } => {
                output.push('[');
                output.push_str(alt);
                output.push(']');
            }
            Inline::FootnoteReference { identifier, .. } => {
                output.push('[');
                output.push_str(identifier);
                output.push(']');
            }
            Inline::Custom(data) => output.push_str(&data.text),
        }
    }
}

/// What is marked: the byte range of the plain text, and how it is drawn.
struct Mark<'a> {
    run: &'a Range<usize>,
    emphasis: &'a Emphasis,
    tag: Option<Key>,
}

/// Rebuilds `inlines` with the part of them inside the mark wrapped in a
/// highlight. `offset` is where `inlines` starts in the plain text. A formatted
/// piece wholly inside the mark is wrapped whole, so its emphasis is kept.
fn split(inlines: Vec<Inline>, mark: &Mark, offset: &mut usize) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.extend(split_leaf(&text, mark, offset, Inline::Text)),
            Inline::Code(code) => out.extend(split_leaf(&code, mark, offset, Inline::Code)),
            Inline::Emphasis(_) | Inline::Strong(_) | Inline::Delete(_) | Inline::Link { .. }
                if whole_inside(&inline, mark, *offset) =>
            {
                let width = width_of(&inline);
                *offset += width;
                out.push(wrap(vec![inline], mark));
            }
            Inline::Emphasis(children) => out.push(Inline::Emphasis(split(children, mark, offset))),
            Inline::Strong(children) => out.push(Inline::Strong(split(children, mark, offset))),
            Inline::Delete(children) => out.push(Inline::Delete(split(children, mark, offset))),
            Inline::Link { url, title, content } => out.push(Inline::Link {
                url,
                title,
                content: split(content, mark, offset),
            }),
            Inline::SoftBreak => {
                *offset += 1;
                out.push(Inline::SoftBreak);
            }
            Inline::HardBreak => {
                *offset += 1;
                out.push(Inline::HardBreak);
            }
            other => {
                *offset += width_of(&other);
                out.push(other);
            }
        }
    }
    out
}

fn width_of(inline: &Inline) -> usize {
    let mut text = String::new();
    plain_text(std::slice::from_ref(inline), &mut text);
    text.len()
}

fn whole_inside(inline: &Inline, mark: &Mark, offset: usize) -> bool {
    let width = width_of(inline);
    width > 0 && mark.run.start <= offset && offset + width <= mark.run.end
}

fn wrap(content: Vec<Inline>, mark: &Mark) -> Inline {
    Inline::Highlight {
        emphasis: mark.emphasis.clone(),
        tag: mark.tag.clone(),
        content,
    }
}

/// A text or code piece, split into what is before the mark, what is in it,
/// and what is after it. The part in the mark becomes a highlight.
fn split_leaf(
    text: &crate::ShareRef<str>,
    mark: &Mark,
    offset: &mut usize,
    wrap_leaf: fn(crate::ShareRef<str>) -> Inline,
) -> Vec<Inline> {
    let start = *offset;
    let end = start + text.len();
    *offset = end;

    let from = mark.run.start.max(start);
    let to = mark.run.end.min(end);
    if from >= to {
        return vec![wrap_leaf(text.clone())];
    }
    let (inside_from, inside_to) = (from - start, to - start);
    let mut parts = Vec::with_capacity(3);
    if inside_from > 0 {
        parts.push(wrap_leaf(text[..inside_from].to_owned().into()));
    }
    parts.push(wrap(
        vec![wrap_leaf(text[inside_from..inside_to].to_owned().into())],
        mark,
    ));
    if inside_to < text.len() {
        parts.push(wrap_leaf(text[inside_to..].to_owned().into()));
    }
    parts
}

fn for_each_paragraph(blocks: &[Block], visit: &mut dyn FnMut(&[Inline])) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) => visit(inlines),
            Block::Blockquote(children)
            | Block::FootnoteDefinition { blocks: children, .. }
            | Block::Aligned { blocks: children, .. }
            | Block::Details { blocks: children, .. } => for_each_paragraph(children, visit),
            Block::List { items, .. } => {
                for item in items {
                    for_each_paragraph(&item.blocks, visit);
                }
            }
            _ => {}
        }
    }
}

fn for_each_paragraph_mut(blocks: &mut [Block], visit: &mut dyn FnMut(&mut Vec<Inline>)) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) => visit(inlines),
            Block::Blockquote(children)
            | Block::FootnoteDefinition { blocks: children, .. }
            | Block::Aligned { blocks: children, .. }
            | Block::Details { blocks: children, .. } => for_each_paragraph_mut(children, visit),
            Block::List { items, .. } => {
                for item in items {
                    for_each_paragraph_mut(&mut item.blocks, visit);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph_text(document: &Document) -> String {
        let mut text = String::new();
        for_each_paragraph(&document.blocks, &mut |inlines| plain_text(inlines, &mut text));
        text
    }

    #[test]
    fn a_quote_that_was_edited_after_it_was_written_still_finds_its_sentence() {
        let post = "are you saying using the ref name as its value only works when being displayed? i.e. it's some magic that happens when displaying it only (like it were due to `__str__`)?";
        let quote = "are you saying using the ref name as its value only works when being displayed? i.e. it's some magic that happens when displaying it only?";
        let run = best_run(post, quote).expect("the sentence is shared");
        assert!(post[run.clone()].starts_with("are you saying"));
        assert!(post[run].ends_with("only"));
    }

    #[test]
    fn a_short_common_phrase_is_not_the_quote() {
        assert!(best_run("Yes. It is the case that it works.", "Yes.").is_none());
        assert!(best_run("the cat sat on the mat", "the dog").is_none());
    }

    #[test]
    fn a_quote_that_shares_only_a_small_part_of_the_paragraph_is_not_marked() {
        let paragraph = "one two three four five six seven eight nine ten eleven twelve thirteen";
        assert!(
            best_run(
                paragraph,
                "one two three and many other words that are not there at all"
            )
            .is_none()
        );
    }

    #[test]
    fn marking_keeps_every_word_of_the_paragraph() {
        let markdown = "Well, that depends on `usize` and *more* words. Then a second line.";
        let mut document = Document::parse(markdown).unwrap();
        let before = paragraph_text(&document);
        let pulse = AnimationController::new(Emphasis::DURATION, aimer_animation::curves::LINEAR);
        highlight(
            &mut document,
            "that depends on usize and more words",
            &Emphasis::new(Color::Hex(0xFF0000), pulse),
            None,
        );
        assert_eq!(paragraph_text(&document), before);
        let mut marked = false;
        for_each_paragraph(&document.blocks, &mut |inlines| {
            marked |= inlines.iter().any(|inline| matches!(inline, Inline::Highlight { .. }));
        });
        assert!(marked);
    }

    #[test]
    fn only_the_first_marked_paragraph_is_tagged() {
        let text = "one two three four\n\nfive\n\none two three four";
        let mut document = Document::parse(text).unwrap();
        let pulse = AnimationController::new(Emphasis::DURATION, aimer_animation::curves::LINEAR);
        let emphasis = Emphasis::new(Color::Hex(0xFF0000), pulse);
        highlight(&mut document, "one two three four", &emphasis, Some("words".into()));

        let mut tags = Vec::new();
        for_each_paragraph(&document.blocks, &mut |inlines| {
            for inline in inlines {
                if let Inline::Highlight { tag, .. } = inline {
                    tags.push(tag.is_some());
                }
            }
        });
        assert_eq!(tags, [true, false]);
    }

    #[test]
    fn repeats_finds_the_quote_in_a_paragraph_and_not_in_other_text() {
        let document =
            Document::parse("Nothing like it here.\n\nIn fact, I'd rather have a native-word crate.").unwrap();
        assert!(repeats(&document, "In fact, I'd rather have a native-word crate"));
        assert!(!repeats(&document, "Something entirely unrelated to this post"));
    }
}
