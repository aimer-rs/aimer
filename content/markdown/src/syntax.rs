//! Syntax highlighting for fenced code blocks.
//!
//! Three backends produce the same [`CaptureSpan`]s:
//!
//! - `synoptic` (default) — a lightweight regex based highlighter.
//! - `arborium` (`arborium` feature) — a tree-sitter based highlighter with a
//!   deeper understanding of the code, at a much higher build cost.
//! - `syntect` (`syntect` feature) — runs Sublime Text `.sublime-syntax`
//!   definitions, so applications can add languages of their own.
//!
//! Enabling a feature swaps the backend out; nothing else in the crate changes.
//! When several are enabled `syntect` wins over `arborium`, which wins over
//! `synoptic`: `syntect` is the only one with a registration API, and a syntax
//! an application registered must never be silently ignored.

#[cfg(all(feature = "arborium", not(feature = "syntect")))]
mod arborium;
mod parser;
#[cfg(feature = "syntect")]
mod syntect;
// `syntect` falls back to `synoptic` for languages the Sublime set lacks.
#[cfg(any(feature = "syntect", not(feature = "arborium")))]
mod synoptic;

use std::cell::RefCell;
use std::rc::Rc;

pub use parser::CaptureSpan;

#[cfg(all(feature = "arborium", not(feature = "syntect")))]
use self::arborium::ArboriumBackend as Backend;
#[cfg(not(any(feature = "arborium", feature = "syntect")))]
use self::synoptic::SynopticBackend as Backend;
#[cfg(feature = "syntect")]
use self::syntect::{SyntectBackend as Backend, revision};
#[cfg(feature = "syntect")]
pub use self::syntect::{add_syntax_from_dir, add_syntax_from_file, add_syntax_from_str};
use crate::cache::{MarkdownCache, with_cache};

aimer_tls::thread_local! {
    static HIGHLIGHTER: RefCell<Highlighter> = RefCell::new(Highlighter::new());
}

/// The backend that finds captures. What it finds is kept in the [cache](crate::cache).
struct Highlighter {
    backend: Backend,
    /// The backend revision the kept captures were computed under.
    #[cfg(feature = "syntect")]
    revision: u64,
}

impl Highlighter {
    fn new() -> Self {
        Self {
            backend: Backend::new(),
            #[cfg(feature = "syntect")]
            revision: revision(),
        }
    }

    fn highlight(&mut self, cache: &mut MarkdownCache, code: &str, language: Option<&str>) -> Rc<[CaptureSpan]> {
        #[cfg(feature = "syntect")]
        {
            let current = revision();
            if current != self.revision {
                // A registered syntax can change the captures of code that is
                // already cached, so none of them can be trusted.
                cache.forget_highlights();
                self.revision = current;
            }
        }
        let backend = &mut self.backend;
        cache.highlight(code, language, || backend.highlight(code, language))
    }
}

pub fn highlight(code: &str, language: Option<&str>) -> Vec<CaptureSpan> {
    highlight_cached(code, language).to_vec()
}

pub(crate) fn highlight_cached(code: &str, language: Option<&str>) -> Rc<[CaptureSpan]> {
    HIGHLIGHTER.with(|highlighter| with_cache(|cache| highlighter.borrow_mut().highlight(cache, code, language)))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::cache::CACHE_BUDGET;

    /// A highlighter with a cache of its own.
    fn fresh() -> (Highlighter, MarkdownCache) {
        (Highlighter::new(), MarkdownCache::new(CACHE_BUDGET))
    }

    #[test]
    fn highlight_cache_reuses_unchanged_code() {
        let (mut highlighter, mut cache) = fresh();

        let first = highlighter.highlight(&mut cache, "fn main() {}", Some("rust"));
        let second = highlighter.highlight(&mut cache, "fn main() {}", Some("rust"));

        assert!(Rc::ptr_eq(&first, &second));
    }

    #[test]
    fn highlight_cache_holds_a_long_transcript() {
        let blocks: Vec<String> = (0..600).map(|n| format!("fn block_{n}() {{}}")).collect();
        let (mut highlighter, mut cache) = fresh();
        let first: Vec<_> = blocks
            .iter()
            .map(|code| highlighter.highlight(&mut cache, code, Some("rust")))
            .collect();

        for (code, spans) in blocks.iter().zip(&first) {
            assert!(Rc::ptr_eq(
                spans,
                &highlighter.highlight(&mut cache, code, Some("rust"))
            ));
        }
    }

    #[test]
    fn highlight_cache_reuses_the_backend_across_cache_misses() {
        let (mut highlighter, mut cache) = fresh();
        let backend = &highlighter.backend as *const Backend;

        highlighter.highlight(&mut cache, "fn first() {}", Some("rust"));
        highlighter.highlight(&mut cache, "fn second() {}", Some("rust"));

        assert_eq!(backend, &highlighter.backend as *const Backend);
    }

    #[test]
    fn highlight_cache_invalidates_changed_code_or_language() {
        let (mut highlighter, mut cache) = fresh();

        let original = highlighter.highlight(&mut cache, "fn main() {}", Some("rust"));
        let changed_code = highlighter.highlight(&mut cache, "fn other() {}", Some("rust"));
        let changed_language = highlighter.highlight(&mut cache, "fn main() {}", Some("python"));

        assert!(!Rc::ptr_eq(&original, &changed_code));
        assert!(!Rc::ptr_eq(&original, &changed_language));
    }

    #[test]
    fn highlights_rust_keywords_whichever_backend_is_active() {
        assert!(highlight("fn main(){}", Some("rust")).contains(&CaptureSpan::Keyword { start: 0, end: 2 }));
    }

    #[test]
    fn returns_no_captures_without_a_supported_language() {
        assert!(highlight("plain text", None).is_empty());
        assert!(highlight("plain text", Some("unknown")).is_empty());
    }
}
