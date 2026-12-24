//! What markdown works out from text and keeps: parsed documents, highlighted code and the pieces
//! the live preview reads a note in.
//!
//! All are kept in one [`CachePool`] with one budget of bytes, on the thread that builds widgets.
//! What shows an entry holds its own handle to it, so an entry can be evicted at any time.

use std::cell::RefCell;
use std::rc::Rc;

use aimer_alloc::CachePool;
use aimer_rubick::{ShareRef, Shared};

use markdown::mdast::Node;

use crate::document::{Document, MarkdownError};
use crate::live_segments::Piece;
use crate::syntax::CaptureSpan;
use crate::weight::{document_bytes, piece_bytes};

/// The bytes of parsed markdown and highlighted code that a thread keeps until it is told otherwise.
///
/// A parsed document takes far more than its source, up to some 45 times for text that is styled all
/// through. This holds several hundred replies of that kind and thousands of plain ones. It has to
/// hold all that one rebuild shows: a rebuild walks them in order, and a cache that is smaller evicts
/// each one before it is wanted again.
pub(crate) const CACHE_BUDGET: usize = 32 * 1024 * 1024;

pub(crate) type ParsedDocument = Shared<Result<Document, MarkdownError>>;

enum CacheKey {
    Document(ShareRef<str>),
    Highlight {
        code: Box<str>,
        language: Option<Box<str>>,
    },
    /// The text of a piece, which the piece shares.
    Piece(Rc<str>),
}

#[derive(Clone)]
enum CacheValue {
    Document(ParsedDocument),
    Highlight(Rc<[CaptureSpan]>),
    /// `None` for text the parser does not take.
    Piece(Option<Rc<Piece>>),
}

pub(crate) struct MarkdownCache {
    pool: CachePool<CacheKey, CacheValue>,
}

aimer_tls::thread_local! {
    static CACHE: RefCell<MarkdownCache> = RefCell::new(MarkdownCache::new(CACHE_BUDGET));
}

/// Sets how many bytes of parsed markdown and highlighted code are kept: for [`MarkdownViewer`],
/// [`highlight`] and [`LivePreview`] together. The budget is 32 MiB until it is set.
///
/// What no longer fits is evicted at once. The sizes are estimates of the memory taken. A budget
/// below what one rebuild shows makes every rebuild parse it again, so lower it with care; zero
/// keeps nothing. A [`LivePreview`] holds on to what it shows whatever the budget is, and so does
/// whatever else has a handle to a value.
///
/// The cache belongs to the thread that builds widgets, the UI thread: call this from there. A call
/// from another thread changes only that thread's own cache.
///
/// ```
/// // A phone can keep less.
/// aimer_markdown::set_cache_budget(8 * 1024 * 1024);
/// ```
///
/// [`MarkdownViewer`]: crate::MarkdownViewer
/// [`highlight`]: crate::highlight
/// [`LivePreview`]: crate::LivePreview
pub fn set_cache_budget(bytes: usize) {
    with_cache(|cache| cache.pool.set_budget(bytes));
}

/// Evicts until at most `bytes` of parsed markdown and highlighted code are kept, and leaves the
/// [budget](set_cache_budget) as it is: for when memory is short, such as on a memory warning.
/// `trim_cache(0)` empties the cache.
///
/// Like [`set_cache_budget`], this is for the cache of the thread it is called on.
///
/// ```
/// aimer_markdown::trim_cache(0);
/// ```
pub fn trim_cache(bytes: usize) {
    with_cache(|cache| cache.pool.trim(bytes));
}

/// Runs `work` on this thread's cache. `work` must not come back here.
pub(crate) fn with_cache<R>(work: impl FnOnce(&mut MarkdownCache) -> R) -> R {
    CACHE.with(|cache| work(&mut cache.borrow_mut()))
}

impl MarkdownCache {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            pool: CachePool::new(budget),
        }
    }

    /// The bytes the kept entries are charged.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.pool.bytes()
    }

    /// The document of `source`, parsed if it is not kept.
    pub(crate) fn document(&mut self, source: ShareRef<str>) -> ParsedDocument {
        let hash = self.pool.hash_texts(&[&source]);
        let value = self.pool.get_or_insert_with(
            hash,
            |key| matches!(key, CacheKey::Document(kept) if kept.as_ref() == source.as_ref()),
            || {
                let parsed = Shared::new(Document::parse_shared(source.clone()));
                let bytes = size_of::<Result<Document, MarkdownError>>() + document_bytes(&parsed, &source);
                (CacheKey::Document(source.clone()), CacheValue::Document(parsed), bytes)
            },
        );
        match value {
            CacheValue::Document(parsed) => parsed,
            _ => unreachable!("a document key is only kept with a document"),
        }
    }

    /// The captures of `code`, made with `highlight` if they are not kept.
    pub(crate) fn highlight(
        &mut self,
        code: &str,
        language: Option<&str>,
        highlight: impl FnOnce() -> Vec<CaptureSpan>,
    ) -> Rc<[CaptureSpan]> {
        // A document of this text can have the same hash, and the test of the key tells them apart.
        let hash = match language {
            Some(language) => self.pool.hash_texts(&[code, language]),
            None => self.pool.hash_texts(&[code]),
        };
        let value = self.pool.get_or_insert_with(
            hash,
            |key| {
                matches!(key, CacheKey::Highlight { code: kept, language: of }
                    if **kept == *code && of.as_deref() == language)
            },
            || {
                let spans: Rc<[CaptureSpan]> = Rc::from(highlight());
                let names: usize = spans
                    .iter()
                    .map(|span| match span {
                        CaptureSpan::Other { capture, .. } => capture.len(),
                        _ => 0,
                    })
                    .sum();
                let bytes = code.len() + language.map_or(0, str::len) + size_of_val(&*spans) + names;
                let key = CacheKey::Highlight {
                    code: code.into(),
                    language: language.map(Into::into),
                };
                (key, CacheValue::Highlight(spans), bytes)
            },
        );
        match value {
            CacheValue::Highlight(spans) => spans,
            _ => unreachable!("a highlight key is only kept with captures"),
        }
    }

    /// The hash of `text`, which [`piece`](Self::piece) is asked with.
    #[inline]
    pub(crate) fn text_hash(&self, text: &str) -> u64 {
        self.pool.hash_texts(&[text])
    }

    /// The piece of a note whose text is `text`, made with `make` if it is not kept. `round` names
    /// the version of the note it is read from; see [`CachePool::get_or_insert_in_round`].
    pub(crate) fn piece(
        &mut self,
        round: u64,
        hash: u64,
        text: &str,
        make: impl FnOnce(&str) -> Option<Rc<Piece>>,
    ) -> Option<Rc<Piece>> {
        let value = self.pool.get_or_insert_in_round(
            round,
            hash,
            |key| matches!(key, CacheKey::Piece(kept) if **kept == *text),
            || {
                let piece = make(text);
                let (key, bytes) = match &piece {
                    Some(piece) => (
                        Rc::clone(&piece.text),
                        size_of::<Piece>() + piece_bytes(&piece.root, text),
                    ),
                    None => (Rc::from(text), 0),
                };
                (CacheKey::Piece(key), CacheValue::Piece(piece), text.len() + bytes)
            },
        );
        match value {
            CacheValue::Piece(piece) => piece,
            _ => unreachable!("a piece key is only kept with a piece"),
        }
    }

    /// Drops all captures, and keeps the rest.
    #[cfg(any(feature = "syntect", test))]
    pub(crate) fn forget_highlights(&mut self) {
        self.pool.retain(|key, _| !matches!(key, CacheKey::Highlight { .. }));
    }
}

#[cfg(test)]
mod tests {
    use aimer_rubick::RcProjectExt;

    use super::*;

    fn document(cache: &mut MarkdownCache, source: &str) -> ParsedDocument {
        cache.document(Shared::<str>::from(source).as_share_ref())
    }

    fn captures(cache: &mut MarkdownCache, code: &str, language: Option<&str>) -> Rc<[CaptureSpan]> {
        cache.highlight(code, language, || vec![CaptureSpan::Keyword { start: 0, end: 2 }])
    }

    #[test]
    fn document_cache_reuses_unchanged_markdown() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);

        let first = document(&mut cache, "# Cached");
        let second = document(&mut cache, "# Cached");

        assert!(Shared::ptr_eq(&first, &second));
    }

    #[test]
    fn document_cache_parses_updated_markdown() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);

        let first = document(&mut cache, "# Before");
        let second = document(&mut cache, "# After");

        assert!(!Shared::ptr_eq(&first, &second));
        assert_ne!(first.as_ref(), second.as_ref());
    }

    #[test]
    fn document_cache_reuses_parse_errors() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);

        // A document that still cannot be shown: `<div>` can be, now that raw HTML is converted.
        let first = document(&mut cache, "<script>unsupported</script>");
        let second = document(&mut cache, "<script>unsupported</script>");

        assert!(first.is_err());
        assert!(Shared::ptr_eq(&first, &second));
    }

    #[test]
    fn document_cache_holds_a_long_transcript() {
        // A chat transcript is walked in the same order on every rebuild, which
        // evicts every entry before it is reused once it outgrows the cache.
        let sources: Vec<String> = (0..600).map(|index| format!("# Reply {index}")).collect();
        let mut cache = MarkdownCache::new(CACHE_BUDGET);
        let first: Vec<_> = sources.iter().map(|source| document(&mut cache, source)).collect();

        for (source, parsed) in sources.iter().zip(&first) {
            assert!(Shared::ptr_eq(parsed, &document(&mut cache, source)));
        }
    }

    #[test]
    fn the_budget_holds_a_long_transcript_of_heavily_styled_replies() {
        // A parsed document is many times its source: such a reply of 1.6 KB takes some 70 KB.
        let body = "Some *styled* text with a `code` span. ".repeat(40);
        let sources: Vec<String> = (0..256).map(|index| format!("## Reply {index}\n\n{body}")).collect();
        let mut cache = MarkdownCache::new(CACHE_BUDGET);
        let first: Vec<_> = sources.iter().map(|source| document(&mut cache, source)).collect();

        for (source, parsed) in sources.iter().zip(&first) {
            assert!(Shared::ptr_eq(parsed, &document(&mut cache, source)));
        }
    }

    #[test]
    fn document_cache_evicts_the_least_recently_used_source() {
        let mut one = MarkdownCache::new(CACHE_BUDGET);
        document(&mut one, "Third");
        // Room for two documents of this size and not for three.
        let mut cache = MarkdownCache::new(one.bytes() * 5 / 2);

        let first = document(&mut cache, "First");
        document(&mut cache, "Other");
        let third = document(&mut cache, "Third");

        assert!(Shared::ptr_eq(&third, &document(&mut cache, "Third")));
        assert!(!Shared::ptr_eq(&first, &document(&mut cache, "First")));
    }

    #[test]
    fn the_versions_of_a_streaming_reply_do_not_grow_past_the_budget_or_evict_what_is_in_use() {
        let budget = 256 * 1024;
        let mut cache = MarkdownCache::new(budget);
        let earlier = document(&mut cache, "An earlier reply");
        document(&mut cache, "An earlier reply");

        let mut text = String::new();
        for line in 0..300 {
            text.push_str(&format!("Line {line} of a streamed reply.\n\n"));
            document(&mut cache, &text);
            assert!(cache.bytes() <= budget);
        }

        assert!(Shared::ptr_eq(&earlier, &document(&mut cache, "An earlier reply")));
    }

    #[test]
    fn highlights_are_told_apart_by_code_and_language() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);

        let original = captures(&mut cache, "fn main() {}", Some("rust"));
        assert!(Rc::ptr_eq(
            &original,
            &captures(&mut cache, "fn main() {}", Some("rust"))
        ));
        assert!(!Rc::ptr_eq(
            &original,
            &captures(&mut cache, "fn other() {}", Some("rust"))
        ));
        assert!(!Rc::ptr_eq(
            &original,
            &captures(&mut cache, "fn main() {}", Some("python"))
        ));
        assert!(!Rc::ptr_eq(&original, &captures(&mut cache, "fn main() {}", None)));
    }

    #[test]
    fn a_document_and_code_of_the_same_text_are_two_entries() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);

        let parsed = document(&mut cache, "fn main() {}");
        captures(&mut cache, "fn main() {}", None);

        assert!(Shared::ptr_eq(&parsed, &document(&mut cache, "fn main() {}")));
    }

    #[test]
    fn documents_and_highlights_share_the_budget() {
        let mut one = MarkdownCache::new(CACHE_BUDGET);
        document(&mut one, "First");
        let mut cache = MarkdownCache::new(one.bytes() + 1);
        let first = document(&mut cache, "First");
        assert!(Shared::ptr_eq(&first, &document(&mut cache, "First")), "it fits alone");

        captures(&mut cache, "x", None);

        assert!(
            !Shared::ptr_eq(&first, &document(&mut cache, "First")),
            "the captures took the room"
        );
    }

    fn piece(cache: &mut MarkdownCache, round: u64, text: &str) -> Rc<Piece> {
        let hash = cache.text_hash(text);
        cache
            .piece(round, hash, text, |text| {
                let root = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).ok()?;
                Some(Piece::new(text, root))
            })
            .expect("markdown parses")
    }

    #[test]
    fn a_piece_is_found_again_by_its_text() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);

        let first = piece(&mut cache, 1, "# A piece");

        assert!(Rc::ptr_eq(&first, &piece(&mut cache, 2, "# A piece")));
        assert!(!Rc::ptr_eq(&first, &piece(&mut cache, 3, "# Another")));
        assert!(cache.bytes() > 0);
    }

    #[test]
    fn forgetting_highlights_keeps_the_pieces() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);
        let kept = piece(&mut cache, 1, "# A piece");

        cache.forget_highlights();

        assert!(Rc::ptr_eq(&kept, &piece(&mut cache, 2, "# A piece")));
    }

    #[test]
    fn trimming_the_thread_cache_drops_what_is_kept() {
        let parse = || with_cache(|cache| document(cache, "# Trimmed"));
        let first = parse();

        trim_cache(0);
        let second = parse();

        assert!(!Shared::ptr_eq(&first, &second));
        assert!(Shared::ptr_eq(&second, &parse()), "what comes after is kept");
    }

    #[test]
    fn the_budget_of_the_thread_cache_can_be_changed() {
        let parse = || with_cache(|cache| document(cache, "# Budgeted"));
        parse();

        set_cache_budget(0);
        assert_eq!(with_cache(|cache| cache.bytes()), 0, "what was kept goes");
        assert!(!Shared::ptr_eq(&parse(), &parse()), "and nothing more is kept");

        set_cache_budget(CACHE_BUDGET);
        assert!(Shared::ptr_eq(&parse(), &parse()));
    }

    #[test]
    fn forgetting_highlights_keeps_the_documents() {
        let mut cache = MarkdownCache::new(CACHE_BUDGET);
        let parsed = document(&mut cache, "# Kept");
        let spans = captures(&mut cache, "fn main() {}", Some("rust"));

        cache.forget_highlights();

        assert!(Shared::ptr_eq(&parsed, &document(&mut cache, "# Kept")));
        assert!(!Rc::ptr_eq(&spans, &captures(&mut cache, "fn main() {}", Some("rust"))));
    }
}
