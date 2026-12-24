//! Highlighting a text a line at a time, so an edit costs the lines it touched.
//!
//! A highlighter that is handed the whole text styles all of it again for every
//! change, and for a long note that is the cost of the edit. Most highlighting is
//! line by line with a little state carried from one line to the next (inside a
//! fenced code block or not, inside a block comment or not), and for that the work
//! can be remembered: each line keeps what it was given, the ranges it produced and
//! the state it ended in. After an edit, the lines before the first change and
//! after the last are the same lines, and the lines in between are run again until
//! the state they end in is the one the old text had there, past which everything
//! would come out as it did.

use std::cell::RefCell;
use std::rc::Rc;

use aimer_text::StyledRange;

/// One line of the text as last highlighted.
struct Line<S> {
    /// The bytes of the line, its line feed included.
    len: usize,
    /// The state the line was highlighted in and the one it left behind.
    start: S,
    end: S,
    /// What it produced, relative to the start of the line.
    ranges: Rc<[StyledRange]>,
}

/// The text last highlighted, and what each of its lines was given.
struct Previous<S> {
    text: String,
    lines: Vec<Line<S>>,
}

/// A highlighter of lines that remembers its last text.
pub(crate) struct LineHighlighter<S, F> {
    initial: S,
    line: F,
    previous: RefCell<Previous<S>>,
}

/// Blocks compared at once: a slice comparison is one `memcmp`, where a byte loop is slow in a
/// debug build.
const BLOCK: usize = 256;

/// How many bytes `a` and `b` start with in common.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let limit = a.len().min(b.len());
    let mut at = 0;
    while at + BLOCK <= limit && a[at..at + BLOCK] == b[at..at + BLOCK] {
        at += BLOCK;
    }
    while at < limit && a[at] == b[at] {
        at += 1;
    }
    at
}

/// How many bytes `a` and `b` end with in common.
fn common_suffix(a: &[u8], b: &[u8]) -> usize {
    let limit = a.len().min(b.len());
    let (a, b) = (&a[a.len() - limit..], &b[b.len() - limit..]);
    let mut end = limit;
    while end >= BLOCK && a[end - BLOCK..end] == b[end - BLOCK..end] {
        end -= BLOCK;
    }
    while end > 0 && a[end - 1] == b[end - 1] {
        end -= 1;
    }
    limit - end
}

impl<S, F> LineHighlighter<S, F>
where
    S: Clone + PartialEq,
    F: Fn(&str, &S) -> (Vec<StyledRange>, S),
{
    pub(crate) fn new(initial: S, line: F) -> Self {
        let previous = Previous {
            text: String::new(),
            lines: Vec::new(),
        };
        Self {
            initial,
            line,
            previous: RefCell::new(previous),
        }
    }

    /// The ranges of `text`, taken from the last text's lines where they are the
    /// same lines in the same state.
    pub(crate) fn highlight(&self, text: &str) -> Vec<StyledRange> {
        let mut previous = self.previous.borrow_mut();
        let Previous { text: old_text, lines } = &mut *previous;
        // Taken out, so that a highlighter that panics leaves nothing behind to be trusted.
        let mut old_text = std::mem::take(old_text);
        let mut now = std::mem::take(lines);
        let (old, new) = (old_text.as_bytes(), text.as_bytes());

        // The lines the two texts start with: those that end inside what is common, on a line
        // feed, so that they end at the same place in both.
        let same_start = common_prefix(old, new);
        let identical = same_start == old.len() && same_start == new.len();
        let (mut prefix, mut prefix_bytes) = (0, 0);
        if identical {
            (prefix, prefix_bytes) = (now.len(), new.len());
        } else {
            while let Some(line) = now.get(prefix) {
                let end = prefix_bytes + line.len;
                if end > same_start || old[end - 1] != b'\n' {
                    break;
                }
                (prefix, prefix_bytes) = (prefix + 1, end);
            }
        }
        // The lines they end with: whole lines of what is common that also start a line in the
        // new text, and that the start has not taken already.
        let same_end = common_suffix(&old[prefix_bytes..], &new[prefix_bytes..]);
        let (mut suffix, mut suffix_bytes) = (0, 0);
        while prefix + suffix < now.len() {
            let bytes = suffix_bytes + now[now.len() - 1 - suffix].len;
            if bytes > same_end {
                break;
            }
            let start = new.len() - bytes;
            if start > 0 && new[start - 1] != b'\n' {
                break;
            }
            (suffix, suffix_bytes) = (suffix + 1, bytes);
        }

        let mut state = match prefix.checked_sub(1) {
            Some(last) => now[last].end.clone(),
            None => self.initial.clone(),
        };
        let run = |line: &str, state: &mut S| {
            let (ranges, end) = (self.line)(line, state);
            let start = std::mem::replace(state, end.clone());
            Line {
                len: line.len(),
                start,
                end,
                ranges: ranges.into(),
            }
        };

        let changed = text[prefix_bytes..new.len() - suffix_bytes]
            .split_inclusive('\n')
            .map(|line| run(line, &mut state))
            .collect::<Vec<_>>();
        let changed_end = prefix + changed.len();
        now.splice(prefix..now.len() - suffix, changed);

        // The lines that were the same: they come out as they did unless the state
        // reaching them is not the one they had.
        let mut offset = new.len() - suffix_bytes;
        for entry in &mut now[changed_end..] {
            if entry.start == state {
                break;
            }
            let line = &text[offset..offset + entry.len];
            offset += entry.len;
            *entry = run(line, &mut state);
        }

        let mut ranges = Vec::new();
        let mut offset = 0;
        for entry in &now {
            ranges.extend(entry.ranges.iter().map(|range| {
                StyledRange::new(
                    range.range.start + offset..range.range.end + offset,
                    range.style.clone(),
                )
            }));
            offset += entry.len;
        }
        debug_assert_eq!(offset, text.len());
        old_text.clear();
        old_text.push_str(text);
        *previous = Previous {
            text: old_text,
            lines: now,
        };
        ranges
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use aimer_text::{SpanStyle, StyledRange};
    use aimer_widget::base::Color;

    use super::LineHighlighter;

    const RED: Color = Color::Rgba(200, 30, 30, 255);
    const BLUE: Color = Color::Rgba(30, 30, 200, 255);

    /// Fences toggle a block: every line inside one, and the fences, is red; a
    /// heading outside is blue. The state is whether a block is open.
    fn line(line: &str, in_block: &bool) -> (Vec<StyledRange>, bool) {
        let body = line.trim_end_matches('\n').len();
        let fence = line.starts_with("```");
        let open = *in_block != fence;
        let color = if *in_block || fence {
            Some(RED)
        } else if line.starts_with("# ") {
            Some(BLUE)
        } else {
            None
        };
        let ranges = color
            .filter(|_| body > 0)
            .map(|color| StyledRange::new(0..body, SpanStyle::new().color(color)))
            .into_iter()
            .collect();
        (ranges, open)
    }

    fn counting() -> (
        LineHighlighter<bool, impl Fn(&str, &bool) -> (Vec<StyledRange>, bool)>,
        Rc<Cell<usize>>,
    ) {
        let calls = Rc::new(Cell::new(0));
        let counted = Rc::clone(&calls);
        let highlighter = LineHighlighter::new(false, move |text: &str, state: &bool| {
            counted.set(counted.get() + 1);
            line(text, state)
        });
        (highlighter, calls)
    }

    fn fresh(text: &str) -> Vec<StyledRange> {
        LineHighlighter::new(false, line).highlight(text)
    }

    fn note() -> String {
        let mut text = String::new();
        for index in 0..60 {
            match index % 10 {
                0 => text.push_str(&format!("# Heading {index}\n")),
                3 => text.push_str("```\n"),
                6 => text.push_str("```\n"),
                _ => text.push_str(&format!("line {index} of the note\n")),
            }
        }
        text.push_str("no newline at the end");
        text
    }

    fn assert_same(got: &[StyledRange], want: &[StyledRange], what: &str) {
        assert_eq!(format!("{got:?}"), format!("{want:?}"), "{what}");
    }

    fn insert_at_line(text: &str, line: usize, with: &str) -> String {
        let at: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        format!("{}{with}{}", &text[..at], &text[at..])
    }

    #[test]
    fn the_first_highlight_is_the_one_a_fresh_highlighter_gives() {
        let text = note();
        let (highlighter, calls) = counting();
        assert_same(&highlighter.highlight(&text), &fresh(&text), "first");
        assert_eq!(calls.get(), text.split_inclusive('\n').count(), "every line once");
    }

    #[test]
    fn an_edit_gives_what_highlighting_all_of_the_text_gives() {
        let text = note();
        let edits: Vec<(&str, String)> = vec![
            ("typed in a plain line", insert_at_line(&text, 20, "typed ")),
            ("typed in a heading", text.replacen("Heading 10", "Heading X10", 1)),
            ("a fence opened", insert_at_line(&text, 12, "```\n")),
            ("a fence closed", insert_at_line(&text, 4, "```\n")),
            ("a fence removed", text.replacen("```\n", "", 1)),
            ("a line inserted", insert_at_line(&text, 30, "a new line\n")),
            ("a line deleted", text.replacen("line 21 of the note\n", "", 1)),
            (
                "lines joined",
                text.replacen("line 21 of the note\nline 22", "line 21 of the noteline 22", 1),
            ),
            (
                "a line split",
                text.replacen("line 21 of the note", "line 21 of\n the note", 1),
            ),
            ("the last line edited", format!("{text}!")),
            ("a trailing newline", format!("{text}\n")),
            ("the first line edited", format!("x{text}")),
            ("everything replaced", "# one\nthe end\n".to_owned()),
            ("emptied", String::new()),
        ];
        for (what, edited) in edits {
            let (highlighter, _) = counting();
            let _ = highlighter.highlight(&text);
            assert_same(&highlighter.highlight(&edited), &fresh(&edited), what);
            // And back again, so the second edit starts from an edited cache.
            assert_same(&highlighter.highlight(&text), &fresh(&text), &format!("{what}, undone"));
        }
    }

    #[test]
    fn typing_in_a_line_highlights_that_line_alone() {
        let text = note();
        let (highlighter, calls) = counting();
        let _ = highlighter.highlight(&text);
        let before = calls.get();

        let _ = highlighter.highlight(&insert_at_line(&text, 20, "typed "));
        assert_eq!(calls.get() - before, 1);

        // Asked again with nothing changed, no line is highlighted.
        let before = calls.get();
        let _ = highlighter.highlight(&insert_at_line(&text, 20, "typed "));
        assert_eq!(calls.get(), before);
    }

    #[test]
    fn a_changed_state_runs_on_only_until_it_is_the_old_state_again() {
        let text = note();
        let (highlighter, calls) = counting();
        let _ = highlighter.highlight(&text);
        let before = calls.get();

        // A pair of fences is two toggles: the lines between them change and the state
        // after them is the one the old text had, so the lines after are not run.
        let edited = insert_at_line(
            &text,
            8,
            "```
in the block
```
",
        );
        assert_same(&highlighter.highlight(&edited), &fresh(&edited), "a block inserted");
        assert_eq!(calls.get() - before, 3, "the three lines that were inserted");
    }

    #[test]
    fn one_fence_changes_every_line_after_it_and_they_are_all_run() {
        let text = note();
        let (highlighter, calls) = counting();
        let _ = highlighter.highlight(&text);
        let before = calls.get();

        // One fence flips whether every later line is in a block, for good, so no
        // line after it can be taken from the old text.
        let edited = insert_at_line(
            &text, 12, "```
",
        );
        assert_same(&highlighter.highlight(&edited), &fresh(&edited), "a fence inserted");
        let total = edited.split_inclusive('\n').count();
        assert_eq!(calls.get() - before, total - 12, "the new line and every line after it");
    }

    /// Edits that leave the bytes of a line alone and still change what line it is:
    /// the text around it decides where it starts and ends.
    #[test]
    fn an_edit_at_the_edge_of_a_line_gives_what_a_fresh_highlighter_gives() {
        let cases = [
            ("# a\n# b", "# a\n# bc"),
            ("# a\n# bc", "# a\n# b"),
            ("# a", "# a\n"),
            ("# a\n", "# a"),
            ("x\n# b\n", "x# b\n"),
            ("x# b\n", "x\n# b\n"),
            ("\n\n\n", "\n\n"),
            ("# a\n# a\n# a\n", "# a\n# a\n# a\n# a\n"),
            ("ab\nab\n", "ab\n"),
            ("", "# a\n"),
        ];
        for (before, after) in cases {
            let (highlighter, _) = counting();
            let _ = highlighter.highlight(before);
            assert_same(
                &highlighter.highlight(after),
                &fresh(after),
                &format!("{before:?} -> {after:?}"),
            );
        }
    }

    #[test]
    fn a_long_run_of_random_edits_stays_what_a_fresh_highlighter_gives() {
        let pieces = ["a", "\n", "# ", "```", "```\n", "é", "line of text\n"];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |limit: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % limit as u64) as usize
        };
        let (highlighter, _) = counting();
        let mut text = note();
        for step in 0..600 {
            let boundaries = text
                .char_indices()
                .map(|(at, _)| at)
                .chain([text.len()])
                .collect::<Vec<_>>();
            let from = next(boundaries.len());
            let to = (from + next(4) * next(8)).min(boundaries.len() - 1);
            let with = if next(3) == 0 { "" } else { pieces[next(pieces.len())] };
            text.replace_range(boundaries[from]..boundaries[to], with);
            assert_same(
                &highlighter.highlight(&text),
                &fresh(&text),
                &format!("step {step}: {text:?}"),
            );
        }
    }
}
