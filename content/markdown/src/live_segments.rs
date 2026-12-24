//! Reading a long note a piece at a time.
//!
//! The live preview reads the note with a parser that takes the whole of it, and so each
//! key typed costs the parse of every block of the note, nearly all of them as they were. A
//! note is blocks, and a block is read by what is in it; so where a block is known to end, the
//! text can be cut, the pieces read apart, and what was read of a piece kept for as long as the
//! piece is the same. Typing then re-reads the piece it was typed in.
//!
//! Cutting is only safe where nothing after the cut can change what is before it. These are the
//! places this module cuts, and the reasons it does not cut anywhere it is less than sure:
//!
//! * at a blank line, before a line that starts in the first column and does not begin a list
//!   item. A list goes on across blank lines (a loose list), and a line indented under an item,
//!   or an indented code block, belongs to what is above it; neither starts in the first column
//!   after a blank line without being the start of something new;
//! * never inside a fenced code block, whose blank lines are code, nor inside an HTML block that
//!   a closing tag ends and not a blank line;
//! * never in a note with a link reference definition or a footnote definition, which another
//!   block can use from anywhere. Such a note is read whole, as it always was.

use std::cell::RefCell;
use std::rc::Rc;

use aimer_alloc::HashMap;
use aimer_text::StyledRange;
use markdown::mdast::Node;

use crate::cache::MarkdownCache;

/// The least text, in bytes, worth reading in pieces: below this the whole parse is quick.
pub(crate) const MIN_TEXT_BYTES: usize = 4096;

/// The length, in bytes, from which a note is read a window at a time and not whole: see
/// [`crate::live_cuts`] for what that gives up.
pub(crate) const WINDOWED_BYTES: usize = 256 * 1024;

/// The least a piece holds, in bytes. Pieces of a few blocks keep the cache to a few hundred
/// entries for a long note, and a piece that small is a quick parse.
pub(crate) const MIN_SEGMENT_BYTES: usize = 1024;

/// Where `text` can be cut into pieces that read the same apart as together, as the byte
/// offsets at which each piece but the first starts; or `None` when it is to be read whole.
pub(crate) fn segment_cuts(text: &str) -> Option<Vec<usize>> {
    if text.len() < MIN_TEXT_BYTES {
        return None;
    }
    let mut cuts = Vec::new();
    let mut scan = Scan::START;
    for line in text.split_inclusive('\n') {
        let at = scan.at;
        match scan.step(line) {
            Step::Definition => return None,
            Step::Cut => cuts.push(at),
            Step::Line => {}
        }
    }
    (!cuts.is_empty()).then_some(cuts)
}

/// Where the reading of a note is, between two of its lines: what is carried from one line to the
/// next, which is all the next line needs to know of the ones before it. A scan can be taken up
/// again from any state it was in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Scan {
    /// The start of the next line.
    pub at: usize,
    /// Where the last cut was; a piece holds at least [`MIN_SEGMENT_BYTES`].
    pub last_cut: usize,
    fence: Option<(u8, usize)>,
    html: Option<&'static str>,
    previous_blank: bool,
}

/// What a line was found to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    Line,
    /// The line starts a piece.
    Cut,
    /// The line is a link reference or footnote definition, outside any code.
    Definition,
}

impl Scan {
    /// The state before the first line.
    pub(crate) const START: Self = Self {
        at: 0,
        last_cut: 0,
        fence: None,
        html: None,
        previous_blank: false,
    };

    /// Reads `line`, which starts at `self.at`, and moves to the start of the next.
    pub(crate) fn step(&mut self, line: &str) -> Step {
        let at = self.at;
        let body = line.trim_end_matches(['\n', '\r']);
        let blank = body.trim().is_empty();
        let inner = strip_containers(body);
        let mut found = Step::Line;
        if let Some((mark, length)) = self.fence {
            if closes_fence(inner, mark, length) {
                self.fence = None;
            }
        } else if let Some(terminator) = self.html {
            if body.to_ascii_lowercase().contains(terminator) {
                self.html = None;
            }
        } else {
            if is_definition(body) {
                found = Step::Definition;
            }
            if self.previous_blank && !blank && at - self.last_cut >= MIN_SEGMENT_BYTES && starts_new_block(body) {
                if found == Step::Line {
                    found = Step::Cut;
                }
                self.last_cut = at;
            }
            if let Some(opened) = opens_fence(inner) {
                self.fence = Some(opened);
            } else if let Some(terminator) = html_terminator(body)
                && !body.to_ascii_lowercase().contains(terminator)
            {
                self.html = Some(terminator);
            }
        }
        self.previous_blank = blank;
        self.at = at + line.len();
        found
    }
}

/// `line` without the container marks a block can sit in: leading spaces, quote marks and one
/// list marker, so that a fence in a quote or in a list item is found.
fn strip_containers(line: &str) -> &str {
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if let Some(after) = trimmed.strip_prefix('>') {
            rest = after;
            continue;
        }
        rest = trimmed;
        break;
    }
    let bytes = rest.as_bytes();
    let marker = match bytes.first() {
        Some(b'-' | b'*' | b'+') if matches!(bytes.get(1), Some(b' ' | b'\t')) => 1,
        Some(b'0'..=b'9') => {
            let digits = bytes.iter().take_while(|byte| byte.is_ascii_digit()).count();
            match (bytes.get(digits), bytes.get(digits + 1)) {
                (Some(b'.' | b')'), Some(b' ' | b'\t')) => digits + 1,
                _ => 0,
            }
        }
        _ => 0,
    };
    rest[marker..].trim_start_matches([' ', '\t'])
}

/// The mark and length of the fence `inner` opens: three or more backticks or tildes. A backtick
/// fence's info string holds no backtick, or it is code in a line and not a fence.
fn opens_fence(inner: &str) -> Option<(u8, usize)> {
    let mark = *inner.as_bytes().first().filter(|byte| matches!(byte, b'`' | b'~'))?;
    let length = inner.bytes().take_while(|byte| *byte == mark).count();
    if length < 3 || (mark == b'`' && inner[length..].contains('`')) {
        return None;
    }
    Some((mark, length))
}

/// Whether `inner` closes a fence of `length` of `mark`: at least as many, and nothing after.
fn closes_fence(inner: &str, mark: u8, length: usize) -> bool {
    let run = inner.bytes().take_while(|byte| *byte == mark).count();
    run >= length && inner[run..].trim().is_empty()
}

/// Whether `line` is a link reference or a footnote definition, or something that looks like one:
/// a line that starts with a bracketed label and a colon. A false positive only reads the note
/// whole.
fn is_definition(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '\t']);
    line.starts_with('[') && line.contains("]:")
}

/// Whether `line`, after a blank line, starts something new: the first column, and not an item
/// of a list that could be going on.
fn starts_new_block(line: &str) -> bool {
    let bytes = line.as_bytes();
    match bytes.first() {
        None | Some(b' ' | b'\t') => false,
        Some(b'-' | b'*' | b'+') => !matches!(bytes.get(1), None | Some(b' ' | b'\t')),
        Some(b'0'..=b'9') => {
            let digits = bytes.iter().take_while(|byte| byte.is_ascii_digit()).count();
            !(matches!(bytes.get(digits), Some(b'.' | b')'))
                && matches!(bytes.get(digits + 1), None | Some(b' ' | b'\t')))
        }
        Some(_) => true,
    }
}

/// What ends the HTML block `line` opens, for the kinds of block that a blank line does not end.
fn html_terminator(line: &str) -> Option<&'static str> {
    let line = line.trim_start_matches(' ');
    if !line.starts_with('<') {
        return None;
    }
    let lower = line.to_ascii_lowercase();
    let starts = |prefix: &str| lower.starts_with(prefix);
    if starts("<!--") {
        Some("-->")
    } else if starts("<?") {
        Some("?>")
    } else if starts("<![cdata[") {
        Some("]]>")
    } else if starts("<!") && lower.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic) {
        Some(">")
    } else if starts("<script") {
        Some("</script>")
    } else if starts("<pre") {
        Some("</pre>")
    } else if starts("<style") {
        Some("</style>")
    } else if starts("<textarea") {
        Some("</textarea>")
    } else {
        None
    }
}

/// A painting of a piece: for which look, for which part under the cursor (`None` for none), and
/// what came of it.
type Painting = (u64, Option<(usize, usize)>, Rc<Vec<StyledRange>>);

/// How many paintings a piece keeps.
const PAINTINGS: usize = 4;

/// What was read of one piece of a note.
pub(crate) struct Piece {
    /// The text of the piece, which is also what it is found by.
    pub text: Rc<str>,
    /// The tree the parser made of the piece, in the piece's own offsets.
    pub root: Rc<Node>,
    /// The ranges painted from it. The same tree is painted again only when the cursor comes to it
    /// or leaves it, or for a preview that looks different.
    painted: RefCell<Vec<Painting>>,
}

impl Piece {
    pub(crate) fn new(text: &str, root: Node) -> Rc<Self> {
        Rc::new(Self {
            text: text.into(),
            root: Rc::new(root),
            painted: RefCell::new(Vec::new()),
        })
    }

    /// The styled ranges of the piece in the look `look`, for the active part `active` of it (a pair
    /// of offsets in the piece), painted once for each.
    ///
    /// Of one look, the painting without the cursor and the last one with it are kept.
    pub(crate) fn ranges(
        &self,
        look: u64,
        active: Option<(usize, usize)>,
        paint: impl FnOnce(&Node) -> Vec<StyledRange>,
    ) -> Rc<Vec<StyledRange>> {
        let known = |painting: &&Painting| painting.0 == look && painting.1 == active;
        if let Some((_, _, ranges)) = self.painted.borrow().iter().find(known) {
            return Rc::clone(ranges);
        }
        let mut ranges = paint(&self.root);
        ranges.shrink_to_fit();
        let ranges = Rc::new(ranges);
        let mut painted = self.painted.borrow_mut();
        painted.retain(|painting| painting.0 != look || painting.1.is_some() != active.is_some());
        if painted.len() >= PAINTINGS {
            painted.remove(0);
        }
        painted.push((look, active, Rc::clone(&ranges)));
        ranges
    }
}

#[cfg(test)]
thread_local! {
    /// How many pieces were parsed, rather than found, for tests.
    static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn pieces_parsed() -> usize {
    PARSED.with(std::cell::Cell::get)
}

/// The pieces a preview is showing, found in the [cache](crate::cache).
///
/// A piece is found by its text, so the piece after an edit is the one before it wherever it moved
/// to: an edit above it, or a line inserted, does not make it new. The cache is shared and has a
/// budget, which a long note, or a small budget, can be more than; so a preview holds on to the
/// pieces of its last two calls, and what it shows is never parsed again for want of room.
#[derive(Default)]
pub(crate) struct ShownPieces {
    now: HashMap<u64, Rc<Piece>>,
    before: HashMap<u64, Rc<Piece>>,
}

impl ShownPieces {
    /// Begins a call: what the one before the last showed is let go.
    pub(crate) fn next_call(&mut self) {
        std::mem::swap(&mut self.now, &mut self.before);
        self.now.clear();
    }

    /// The piece for `text`, parsed with `parse` when neither this preview nor the cache has it.
    /// `round` names the version of the note it is read from.
    pub(crate) fn piece(
        &mut self,
        cache: &mut MarkdownCache,
        round: u64,
        text: &str,
        parse: impl FnOnce(&str) -> Option<Node>,
    ) -> Option<Rc<Piece>> {
        let hash = cache.text_hash(text);
        let held = self
            .now
            .get(&hash)
            .or_else(|| self.before.get(&hash))
            .filter(|piece| *piece.text == *text);
        let held = held.map(Rc::clone);
        let piece = cache.piece(round, hash, text, |text| {
            held.or_else(|| {
                #[cfg(test)]
                PARSED.with(|count| count.set(count.get() + 1));
                Some(Piece::new(text, parse(text)?))
            })
        })?;
        self.now.insert(hash, Rc::clone(&piece));
        Some(piece)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document of `blocks` paragraphs, each long enough to be a piece of its own.
    fn paragraphs(blocks: usize) -> String {
        (0..blocks)
            .map(|index| format!("{}\n\n", format!("paragraph {index} ").repeat(60)))
            .collect()
    }

    fn cut_lines(text: &str) -> Vec<usize> {
        segment_cuts(text)
            .unwrap_or_default()
            .iter()
            .map(|&cut| text[..cut].matches('\n').count())
            .collect()
    }

    #[test]
    fn a_note_is_cut_at_the_start_of_a_block_after_a_blank_line() {
        let text = paragraphs(10);
        let cuts = segment_cuts(&text).expect("a long note of paragraphs is cut");
        // Paragraphs of about 800 bytes: a piece takes two to reach its least size.
        assert!(cuts.len() >= 3, "{} cuts", cuts.len());
        for cut in cuts {
            assert!(text[..cut].ends_with("\n\n"), "a cut follows a blank line");
            assert!(text[cut..].starts_with("paragraph"), "and starts a block");
        }
    }

    #[test]
    fn short_notes_and_notes_without_a_place_to_cut_are_read_whole() {
        assert_eq!(
            segment_cuts("# title\n\nbody\n\nmore"),
            None,
            "too short to be worth it"
        );
        assert_eq!(segment_cuts(&"one long line without a break ".repeat(300)), None);
    }

    #[test]
    fn a_definition_anywhere_makes_the_note_read_whole() {
        let mut text = paragraphs(10);
        assert!(segment_cuts(&text).is_some());
        text.push_str("[label]: https://example.com\n");
        assert_eq!(segment_cuts(&text), None);
        let mut text = paragraphs(10);
        text.push_str("[^1]: a footnote\n");
        assert_eq!(segment_cuts(&text), None);
        // Inside a fence it is code, not a definition.
        let mut text = paragraphs(10);
        text.push_str("```\n[label]: not a definition\n```\n");
        assert!(segment_cuts(&text).is_some());
    }

    #[test]
    fn a_fenced_block_is_never_cut() {
        let code = format!(
            "```rust\n{}\n\n{}\n```\n\n",
            "let a = 1;".repeat(120),
            "let b = 2;".repeat(120)
        );
        let text = format!("{}{code}{}", paragraphs(4), paragraphs(4));
        let start = text.find("```rust").unwrap();
        let end = start + code.len();
        for cut in segment_cuts(&text).unwrap() {
            assert!(
                !(start < cut && cut < end),
                "a cut at {cut} is inside the fence {start}..{end}"
            );
        }
        // Also a fence in a list item and in a quote, which a blank line inside does not end.
        for lead in ["- ", "> ", "1. "] {
            let code = format!("{lead}```\n{}\n\n{}\n{lead}```\n\n", "x".repeat(600), "y".repeat(600));
            let text = format!("{}{code}{}", paragraphs(3), paragraphs(3));
            let start = text.find("```").unwrap();
            let end = text.rfind("```").unwrap();
            for cut in segment_cuts(&text).unwrap() {
                assert!(
                    !(start < cut && cut < end),
                    "lead {lead:?}: a cut at {cut} is inside the fence"
                );
            }
        }
    }

    #[test]
    fn an_html_block_that_a_closing_tag_ends_is_never_cut() {
        for (open, close) in [
            ("<!--", "-->"),
            ("<script>", "</script>"),
            ("<pre>", "</pre>"),
            ("<style>", "</style>"),
        ] {
            let block = format!("{open}\n{}\n\n{}\n{close}\n\n", "a".repeat(600), "b".repeat(600));
            let text = format!("{}{block}{}", paragraphs(3), paragraphs(3));
            let start = text.find(open).unwrap();
            let end = text.find(close).unwrap();
            for cut in segment_cuts(&text).unwrap() {
                assert!(
                    !(start < cut && cut < end),
                    "{open}: a cut at {cut} is inside the block"
                );
            }
        }
    }

    #[test]
    fn a_list_that_goes_on_across_blank_lines_is_one_piece() {
        // A loose list: its items are apart by blank lines, and its item is indented text.
        let item = |index: usize| {
            format!(
                "- item {index} {}\n\n  continued {}\n\n",
                "word ".repeat(120),
                "more ".repeat(60)
            )
        };
        let numbered = |index: usize| format!("{index}. item {}\n\n", "word ".repeat(200));
        for (what, make) in [("bullets", &item as &dyn Fn(usize) -> String), ("numbers", &numbered)] {
            let list: String = (1..=8).map(make).collect();
            let text = format!("{}{list}{}", paragraphs(2), paragraphs(3));
            let start = text
                .find(if what == "bullets" { "- item 1" } else { "1. item" })
                .unwrap();
            let end = start + list.len();
            for cut in segment_cuts(&text).unwrap() {
                assert!(
                    !(start < cut && cut < end),
                    "{what}: a cut at {cut} is inside the list {start}..{end}"
                );
            }
        }
    }

    #[test]
    fn an_indented_line_after_a_blank_line_stays_with_what_it_follows() {
        let text = format!(
            "{}    indented code {}\n\n{}",
            paragraphs(3),
            "x".repeat(900),
            paragraphs(3)
        );
        let at = text.find("    indented").unwrap();
        assert!(!segment_cuts(&text).unwrap().contains(&at));
        let _ = cut_lines(&text);
    }
}
