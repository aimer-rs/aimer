mod cache;
pub mod copy_button;
mod custom;
mod document;
mod html;
mod html_blocks;
mod live;
mod live_cuts;
mod live_segments;
mod markdown_theme;
mod renderer;
mod syntax;
mod weight;

// Arborium's debug Tree-sitter runtime references C's `stderr`, which is not
// provided by the `wasm32-unknown-unknown` target. Its optional diagnostics
// accept a null stream, so provide the missing WASM-side storage here. The
// default `synoptic` highlighter is pure Rust and needs none of this.
#[cfg(all(target_arch = "wasm32", feature = "arborium"))]
#[unsafe(no_mangle)]
static mut stderr: usize = 0;

use std::rc::Rc;

use aimer_container::Container;
use aimer_rubick::{ShareRef, Shared};
use aimer_scroll::{ScrollAxis, Scrollable};
use aimer_style::LayoutSpacing;
use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, AnyWidget, Key, Widget};
use cache::{ParsedDocument, with_cache};
pub use cache::{set_cache_budget, trim_cache};
pub use custom::{
    BlockRule, BlockSyntax, CustomBlock, CustomBlockBuilder, CustomBlockData, CustomBlockInput,
    CustomInline, CustomInlineBuilder, CustomInlineData, InlineRule, InlineSyntax,
};
pub use document::{Alignment, Block, Document, Inline, ListItem, MarkdownError, TableRow};
pub use live::{LivePreview, live_preview};
pub use markdown_theme::MarkdownTheme;
pub use renderer::{ImageResolver, LinkHandler, MarkdownImage, default_image_resolver};
pub use syntax::{CaptureSpan, highlight};
#[cfg(feature = "syntect")]
pub use syntax::{add_syntax_from_dir, add_syntax_from_file, add_syntax_from_str};

fn parse_document(source: ShareRef<str>) -> ParsedDocument {
    with_cache(|cache| cache.document(source))
}

fn open_web_link_with<E>(
    target: &str,
    opener: impl FnOnce(&str) -> Result<(), E>,
) -> Option<Result<(), E>> {
    if !target.starts_with("https://") && !target.starts_with("http://") {
        return None;
    }
    Some(opener(target))
}

fn open_web_link(target: Rc<str>) {
    if let Some(Err(error)) = open_web_link_with(&target, webbrowser::open) {
        eprintln!("Failed to open Markdown link '{target}': {error}");
    }
}

/// A scrollable Markdown document rendered with native Aimer widgets.
///
/// Create an empty viewer with [`MarkdownViewer::new`], then provide source
/// with [`MarkdownViewer::markdown`]. Fenced code blocks display their language
/// in a header and provide a copy control that writes the complete code source
/// to the platform clipboard. Unlabelled fences keep the header without showing
/// a language name. The internal viewport follows normal [`Scrollable`]
/// reconciliation by default; use [`MarkdownViewer::key`] when it needs an
/// application-defined identity.
#[derive(Clone)]
pub struct MarkdownViewer {
    source: Option<Shared<str>>,
    theme: MarkdownTheme,
    link_handler: Option<LinkHandler>,
    image_resolver: ImageResolver,
    custom_blocks: Vec<(BlockRule, CustomBlockBuilder)>,
    custom_inlines: Vec<(InlineRule, CustomInlineBuilder)>,
    typed_custom_blocks: Vec<(BlockRule, custom::TypedCustomBlockBuilder)>,
    typed_custom_inlines: Vec<(InlineRule, custom::TypedCustomInlineBuilder)>,
    padding: LayoutSpacing,
    scrollable: bool,
    key: Option<Key>,
}

impl Default for MarkdownViewer {
    fn default() -> Self {
        Self::new()
    }
}

impl MarkdownViewer {
    /// Creates an empty viewer with the default theme and image resolver.
    ///
    /// Activated HTTP and HTTPS links open in the system web browser by
    /// default.
    pub fn new() -> Self {
        Self {
            source: None,
            theme: MarkdownTheme::default(),
            link_handler: Some(Rc::new(open_web_link)),
            image_resolver: Rc::new(default_image_resolver),
            custom_blocks: Vec::new(),
            custom_inlines: Vec::new(),
            typed_custom_blocks: Vec::new(),
            typed_custom_inlines: Vec::new(),
            padding: Default::default(),
            key: None,
            scrollable: true,
        }
    }

    pub fn padding(mut self, padding: LayoutSpacing) -> Self {
        self.padding = padding;
        self
    }

    /// Sets the Markdown source rendered by this viewer.
    pub fn markdown(mut self, source: impl Into<Shared<str>>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// Sets whether the viewer should be scrollable.
    pub fn scrollable(mut self, scrollable: bool) -> Self {
        self.scrollable = scrollable;
        self
    }

    /// Replaces the complete visual theme.
    pub fn theme(mut self, theme: MarkdownTheme) -> Self {
        self.theme = theme;
        self
    }

    /// Replaces the default browser opener with a custom link handler.
    ///
    /// The handler receives every activated target, including `#footnote-*`
    /// references.
    pub fn on_link(mut self, handler: impl Fn(Rc<str>) + 'static) -> Self {
        self.link_handler = Some(Rc::new(handler));
        self
    }

    /// Sends the links whose target starts with `prefix` to `handler`, which gets what follows the prefix. Every other link
    /// stays with the handler the viewer had: the browser opener unless [`on_link`](Self::on_link) replaced it. For an
    /// application that gives a link of its own a target such as `app:7` without taking over the web links.
    pub fn on_link_with_prefix(
        mut self,
        prefix: &'static str,
        handler: impl Fn(&str) + 'static,
    ) -> Self {
        let others = self.link_handler.take();
        self.link_handler = Some(Rc::new(move |target: Rc<str>| {
            match target.strip_prefix(prefix) {
                Some(rest) => handler(rest),
                None => {
                    if let Some(others) = &others {
                        others(target);
                    }
                }
            }
        }));
        self
    }

    /// Resolves each Markdown image into an arbitrary Aimer widget.
    pub fn image_resolver(
        mut self,
        resolver: impl Fn(&MarkdownImage) -> AnyWidget + 'static,
    ) -> Self {
        self.image_resolver = Rc::new(resolver);
        self
    }

    /// Registers a paired custom block and its widget builder.
    #[inline]
    pub fn custom_block(
        mut self,
        rule: impl Into<BlockRule>,
        builder: impl Fn(&CustomBlockData) -> AnyWidget + 'static,
    ) -> Self {
        self.custom_blocks.push((rule.into(), Rc::new(builder)));
        self
    }

    /// Registers a paired custom inline value and its widget builder.
    #[inline]
    pub fn custom_inline(
        mut self,
        rule: impl Into<InlineRule>,
        builder: impl Fn(&CustomInlineData) -> AnyWidget + 'static,
    ) -> Self {
        self.custom_inlines.push((rule.into(), Rc::new(builder)));
        self
    }

    /// Registers a strongly typed custom block.
    #[inline]
    pub fn typed_block<T: CustomBlock>(mut self) -> Self {
        let rule = BlockRule::new(
            T::NAME,
            BlockSyntax::Paired {
                opening: T::OPENING,
                closing: T::CLOSING,
            },
        );
        let builder = Rc::new(|data: &CustomBlockData, ctx: &BuildContext| {
            match T::parse(CustomBlockInput {
                raw: &data.text,
                content: &data.content,
            }) {
                Ok(props) => T::build(&props, ctx),
                Err(error) => {
                    aimer_text::Text::new(format!("custom block '{}': {error}", T::NAME)).boxed()
                }
            }
        });
        self.typed_custom_blocks.push((rule, builder));
        self
    }

    /// Registers a strongly typed custom inline element.
    #[inline]
    pub fn typed_inline<T: CustomInline>(mut self) -> Self {
        let rule = InlineRule::new(
            T::NAME,
            InlineSyntax::Paired {
                opening: T::OPENING,
                closing: T::CLOSING,
            },
        );
        let builder =
            Rc::new(
                |data: &CustomInlineData, ctx: &BuildContext| match T::parse(&data.text) {
                    Ok(props) => T::build(&props, ctx),
                    Err(error) => {
                        aimer_text::Text::new(format!("custom inline '{}': {error}", T::NAME))
                            .boxed()
                    }
                },
            );
        self.typed_custom_inlines.push((rule, builder));
        self
    }

    /// Adds an explicit identity for the internal scrollable viewport.
    ///
    /// Without an explicit key, the viewer uses the scrollable's normal
    /// call-site identity and preserves its live position across rebuilds.
    /// An explicit key additionally opts into scroll-offset persistence across
    /// a full teardown.
    pub fn key(mut self, key: Key) -> Self {
        self.key = Some(key);
        self
    }
}

impl Widget for MarkdownViewer {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let block_rules = self
            .custom_blocks
            .iter()
            .map(|(rule, _)| rule.clone())
            .collect::<Vec<BlockRule>>();
        let inline_rules = self
            .custom_inlines
            .iter()
            .map(|(rule, _)| rule.clone())
            .collect::<Vec<_>>();
        let typed_block_rules = self
            .typed_custom_blocks
            .iter()
            .map(|(rule, _)| rule.clone())
            .collect::<Vec<_>>();
        let typed_inline_rules = self
            .typed_custom_inlines
            .iter()
            .map(|(rule, _)| rule.clone())
            .collect::<Vec<_>>();
        let block_rules = block_rules
            .into_iter()
            .chain(typed_block_rules)
            .collect::<Vec<_>>();
        let inline_rules = inline_rules
            .into_iter()
            .chain(typed_inline_rules)
            .collect::<Vec<_>>();
        let source = self.source.unwrap_or_default().as_share_ref();
        let document = if block_rules.is_empty() && inline_rules.is_empty() {
            parse_document(source)
        } else {
            Shared::new(Document::parse_shared_with_rules(
                source.clone(),
                &block_rules,
                &inline_rules,
            ))
        };
        let content = match document.as_ref() {
            Ok(document) => renderer::render_document_with_context(
                document,
                &self.theme,
                self.link_handler.as_ref(),
                &self.image_resolver,
                &self.custom_blocks,
                &self.custom_inlines,
                &self.typed_custom_blocks,
                &self.typed_custom_inlines,
                Some(ctx),
            ),
            Err(error) => aimer_text::Text::new(error.to_string())
                .text_style(self.theme.body)
                .boxed(),
        };

        if self.scrollable {
            // The viewer is rebuilt when an inherited theme changes. Let the
            // scrollable keep its call-site identity so those rebuilds retain
            // the live offset; a unique key would reset it on every theme tick.
            let mut scrollable = Scrollable::new().axis(ScrollAxis::Vertical);
            if let Some(key) = self.key {
                scrollable = scrollable.key(key);
            }
            scrollable
                .child(Container::new().padding(self.padding).child(content))
                .to_element(ctx)
        } else {
            Container::new()
                .padding(self.padding)
                .child(content)
                .to_element(ctx)
        }
    }

    fn name(&self) -> &'static str {
        "MarkdownViewer"
    }

    fn text_content(&self) -> Option<&str> {
        Some(self.source.as_deref().unwrap_or(""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// `cargo nextest run -p aimer_markdown --lib --run-ignored only --no-capture cache_timing`
    #[test]
    #[ignore = "timing harness"]
    fn cache_timing() {
        use std::time::Instant;

        fn reply(index: usize) -> String {
            format!("## Reply {index}\n\n{}\n\n- one\n- two\n", "Some *styled* text with a `code` span. ".repeat(40))
        }
        fn block(index: usize) -> String {
            format!("fn block_{index}() {{}}\n{}", "let value = compute(input, 42); // note\n".repeat(15))
        }
        /// Nanoseconds for each lookup of a rebuild that walks every key in order.
        fn walk<T>(keys: &[T], mut look_up: impl FnMut(&T)) -> f64 {
            keys.iter().for_each(&mut look_up);
            let mut best = f64::MAX;
            for _ in 0..5 {
                let start = Instant::now();
                for _ in 0..4 {
                    keys.iter().for_each(&mut look_up);
                }
                best = best.min(start.elapsed().as_nanos() as f64 / (4 * keys.len()) as f64);
            }
            best
        }

        for count in [16, 64, 200, 256, 300, 600] {
            let sources: Vec<Shared<str>> = (0..count).map(|index| Shared::from(reply(count * 1000 + index))).collect();
            let ns = walk(&sources, |source| {
                std::hint::black_box(super::parse_document(source.as_share_ref()));
            });
            println!("document  x{count:<4} {ns:>10.0} ns/lookup");
        }
        for count in [16, 64, 200, 512, 600] {
            let blocks: Vec<String> = (0..count).map(|index| block(count * 1000 + index)).collect();
            let ns = walk(&blocks, |code| {
                std::hint::black_box(crate::syntax::highlight_cached(code, Some("rust")));
            });
            println!("highlight x{count:<4} {ns:>10.0} ns/lookup");
        }

        // A reply that grows by one line per update: how many earlier versions stay alive.
        let mut text = String::new();
        let mut versions = Vec::new();
        for line in 0..400 {
            text.push_str(&format!("Line {line} of a streamed reply, long enough to matter.\n\n"));
            let source: Shared<str> = Shared::from(text.as_str());
            let parsed = super::parse_document(source.as_share_ref());
            versions.push((Shared::downgrade(&parsed), source.len()));
        }
        let alive: Vec<usize> = versions.iter().filter(|(parsed, _)| parsed.upgrade().is_some()).map(|(_, len)| *len).collect();
        println!("stream x400: {} versions alive, {} KiB of source", alive.len(), alive.iter().sum::<usize>() / 1024);
    }

    #[test]
    fn viewer_does_not_force_a_new_scroll_identity_by_default() {
        assert!(MarkdownViewer::new().key.is_none());
    }

    #[test]
    fn viewer_keeps_an_explicit_scroll_identity() {
        let key = Key::from("markdown-viewer");
        assert_eq!(MarkdownViewer::new().key(key.clone()).key, Some(key));
    }

    #[test]
    fn web_links_are_forwarded_to_the_browser() {
        let opened = RefCell::new(Vec::new());

        let handled = open_web_link_with("https://aimer.dev/docs", |url| {
            opened.borrow_mut().push(url.to_owned());
            Ok::<(), ()>(())
        });

        assert!(matches!(handled, Some(Ok(()))));
        assert_eq!(opened.into_inner(), ["https://aimer.dev/docs"]);
    }

    #[test]
    fn document_anchors_are_not_forwarded_to_the_browser() {
        let opened = RefCell::new(Vec::new());

        let handled = open_web_link_with("#footnote-guide", |url| {
            opened.borrow_mut().push(url.to_owned());
            Ok::<(), ()>(())
        });

        assert!(handled.is_none());
        assert!(opened.into_inner().is_empty());
    }

    #[test]
    fn links_with_a_prefix_go_to_their_handler_and_the_others_stay_with_the_one_before() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (first, second) = (Rc::clone(&seen), Rc::clone(&seen));
        let viewer = MarkdownViewer::new()
            .on_link(move |target| first.borrow_mut().push(format!("before {target}")))
            .on_link_with_prefix("app:", move |rest| second.borrow_mut().push(format!("app {rest}")));
        let handler = viewer.link_handler.clone().expect("a handler");

        handler(Rc::from("app:7"));
        handler(Rc::from("https://aimer.dev"));
        handler(Rc::from("app:"));

        assert_eq!(*seen.borrow(), ["app 7", "before https://aimer.dev", "app "]);
    }

    #[test]
    fn a_link_that_is_not_the_prefix_does_not_reach_the_handler_of_it() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let inner = Rc::clone(&seen);
        let viewer = MarkdownViewer::new().on_link_with_prefix("app:", move |rest| inner.borrow_mut().push(rest.to_owned()));
        let handler = viewer.link_handler.clone().expect("a handler");

        handler(Rc::from("#footnote-1"));
        handler(Rc::from("app:x"));

        assert_eq!(*seen.borrow(), ["x"], "a footnote is not the prefix, and the default opens only web links");
    }

    #[test]
    fn viewer_registers_typed_custom_rules() {
        struct Alert;

        impl CustomBlock for Alert {
            const NAME: &'static str = "alert";
            const OPENING: &'static str = ":::alert";

            type Props = String;

            fn parse(input: CustomBlockInput<'_>) -> Result<Self::Props, MarkdownError> {
                Ok(input.raw.to_owned())
            }

            fn build(_props: &Self::Props, _ctx: &BuildContext) -> AnyWidget {
                aimer_text::Text::new("alert").boxed()
            }
        }

        struct Mention;

        impl CustomInline for Mention {
            const NAME: &'static str = "mention";
            const OPENING: &'static str = "@{";
            const CLOSING: &'static str = "}";

            type Props = String;

            fn parse(raw: &str) -> Result<Self::Props, MarkdownError> {
                Ok(raw.to_owned())
            }

            fn build(_props: &Self::Props, _ctx: &BuildContext) -> AnyWidget {
                aimer_text::Text::new("mention").boxed()
            }
        }

        let _viewer = MarkdownViewer::new()
            .typed_block::<Alert>()
            .typed_inline::<Mention>();
    }

}
