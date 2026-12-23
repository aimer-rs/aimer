use std::borrow::Cow;
use std::iter;
use std::panic::Location;
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
use std::path::Path;
use std::sync::OnceLock;
#[cfg(not(target_arch = "wasm32"))]
use std::{env, fs};

mod capture;

/// The path of each source file in its workspace, and its text.
type Sources = &'static [(&'static str, &'static str)];

static PROVIDED: OnceLock<Sources> = OnceLock::new();

pub use capture::{PanicSite, PanicWatch};

/// Formats concise diagnostics for tracked panic call sites.
pub struct PanicHelper;

impl PanicHelper {
    /// Formats source coordinates and highlights the source expression when it
    /// was [provided](Self::provide_sources) or remains available on the native
    /// filesystem.
    pub fn location(location: &Location<'_>) -> String {
        format_location(location.file(), location.line(), location.column())
    }

    /// Gives panic reports the text of source files they can't read at run
    /// time, as pairs of a path and its text. The first call wins.
    ///
    /// `AimerApp` does this for the framework's own files.
    pub fn provide_sources(sources: &'static [(&'static str, &'static str)]) {
        let _ = PROVIDED.set(sources);
    }
}

fn format_location(file: &str, line: u32, column: u32) -> String {
    let coordinates = format!("{file}:{line}:{column}");
    let Some(snippet) = source_snippet(file, line, column) else {
        return coordinates;
    };

    format!("{coordinates}\n{snippet}")
}

/// The source line `line` of `file` followed by a caret run underlining the
/// expression that starts at `column`.
///
/// [`None`] when the source is neither embedded nor readable, or when nothing
/// remains to underline past `column`.
pub(crate) fn source_snippet(file: &str, line: u32, column: u32) -> Option<String> {
    let source_line = read_source(file).and_then(|source| {
        source
            .lines()
            .nth(line.saturating_sub(1) as usize)
            .map(str::to_owned)
    })?;
    let (source_line, column) = dedent_source_line(&source_line, column);
    let highlight = highlight_source_line(&source_line, column)?;

    Some(format!("{source_line}\n{highlight}"))
}

/// The widest indentation a reported source line keeps, in spaces.
///
/// Deeply nested widget trees push their expressions far to the right, and a
/// line that carries that indentation into a narrow console pane is wrapped by
/// the renderer — which breaks the caret run away from the expression it points
/// at. Clamping the indentation keeps the two on one line without losing the
/// hint that the expression is nested.
const MAX_INDENT: usize = 10;

/// Columns a leading tab is counted as while measuring indentation.
const TAB_WIDTH: usize = 4;

/// Reduces the indentation of `source_line` to at most [`MAX_INDENT`] spaces,
/// returning the line and the column `column` moved to.
///
/// Leading tabs are measured as [`TAB_WIDTH`] columns and rewritten as spaces,
/// so the caret run computed from the returned column lands under the same
/// characters no matter how the source was indented.
fn dedent_source_line(source_line: &str, column: u32) -> (String, u32) {
    let indent = source_line
        .chars()
        .take_while(char::is_ascii_whitespace)
        .count();
    let width: usize = source_line
        .chars()
        .take(indent)
        .map(|character| if character == '\t' { TAB_WIDTH } else { 1 })
        .sum();
    if width <= MAX_INDENT && width == indent {
        return (source_line.to_owned(), column);
    }

    let kept = width.min(MAX_INDENT);
    let start = (column.saturating_sub(1) as usize).max(indent);
    let dedented: String = " ".repeat(kept) + &source_line.chars().skip(indent).collect::<String>();

    (dedented, (start - indent + kept + 1) as u32)
}

fn read_source(file: &str) -> Option<Cow<'static, str>> {
    if let Some(source) = PROVIDED.get().and_then(|sources| find_source(sources, file)) {
        return Some(Cow::Borrowed(source));
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Ok(source) = fs::read_to_string(file) {
            return Some(Cow::Owned(source));
        }

        let mut base = env::current_dir().ok()?;
        while base.pop() {
            if let Ok(source) = fs::read_to_string(base.join(file)) {
                return Some(Cow::Owned(source));
            }
        }
    }

    #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
    return read_framework_source(file).map(Cow::Owned);
    #[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
    None
}

/// Reads `file` relative to the workspace this crate was built from, which is
/// how the compiler names the framework's files in a build of that workspace.
/// Unlike the working directory it is known however the app was launched.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
fn read_framework_source(file: &str) -> Option<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|directory| {
            fs::read_to_string(directory.join("Cargo.toml"))
                .is_ok_and(|manifest| manifest.contains("[workspace]"))
        })?;
    fs::read_to_string(root.join(file)).ok()
}

/// The text of `file` in `sources`. The compiler names a file relative to the
/// workspace, or absolutely when an app outside of it depends on it by path.
///
/// Anything less than the whole path in the workspace could be a file of the
/// app, and a snippet of the wrong file is worse than none. For the same reason
/// a file at the workspace root, such as `lib.rs`, only goes by its exact name.
fn find_source(sources: Sources, file: &str) -> Option<&'static str> {
    let file = file.replace('\\', "/");
    let is_file = |path: &str| {
        file == path
            || path.contains('/')
                && file
                    .strip_suffix(path)
                    .is_some_and(|prefix| prefix.ends_with('/'))
    };
    sources
        .iter()
        .find(|(path, _)| is_file(path))
        .map(|(_, source)| *source)
}

fn highlight_source_line(source_line: &str, column: u32) -> Option<String> {
    let start = column.saturating_sub(1) as usize;
    let prefix: String = source_line
        .chars()
        .take(start)
        .map(|character| if character == '\t' { '\t' } else { ' ' })
        .collect();
    let expression = source_line.chars().skip(start).collect::<String>();
    let expression = expression.trim_end().trim_end_matches(';').trim_end();
    if expression.is_empty() {
        return None;
    }

    Some(prefix + &iter::repeat_n('^', expression.chars().count()).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn caller_location() -> String {
        PanicHelper::location(Location::caller())
    }

    #[test]
    fn location_highlights_the_tracked_source_expression() {
        let location = caller_location();

        assert!(location.contains(file!()), "{location}");
        assert!(
            location.contains("let location = caller_location();"),
            "{location}"
        );
        assert!(location.contains("^^^^^^^^^^^^^^^^^"), "{location}");
    }

    #[test]
    fn a_provided_source_is_found_by_the_names_the_compiler_gives_it() {
        let sources: Sources = &[
            ("framework/a/src/lib.rs", "a"),
            ("framework/b/src/lib.rs", "b"),
            ("framework/b/src/tree.rs", "tree"),
        ];

        assert_eq!(find_source(sources, "framework/a/src/lib.rs"), Some("a"));
        assert_eq!(find_source(sources, "/home/me/aimer/framework/b/src/lib.rs"), Some("b"));
        assert_eq!(find_source(sources, "C:\\aimer\\framework\\b\\src\\lib.rs"), Some("b"));
        assert_eq!(find_source(sources, "my_framework/a/src/lib.rs"), None);
        assert_eq!(find_source(&[], "src/tree.rs"), None);
    }

    #[test]
    fn a_file_at_the_workspace_root_does_not_stand_in_for_others_of_its_name() {
        let sources: Sources = &[("lib.rs", "root"), ("utilities/time/src/lib.rs", "time")];

        assert_eq!(find_source(sources, "/aimer/utilities/time/src/lib.rs"), Some("time"));
        assert_eq!(find_source(sources, "/my_app/src/lib.rs"), None);
        assert_eq!(find_source(sources, "src/lib.rs"), None);
        assert_eq!(find_source(sources, "lib.rs"), Some("root"));
    }

    #[test]
    fn an_apps_own_file_is_not_taken_for_a_framework_file() {
        let sources: Sources = &[("framework/style/src/theme.rs", "framework")];

        assert_eq!(find_source(sources, "src/theme.rs"), None);
        assert_eq!(find_source(sources, "/my_app/src/theme.rs"), None);
    }

    #[test]
    fn provided_sources_are_used_for_the_snippet() {
        PanicHelper::provide_sources(&[("no/such/file.rs", "first\n    second();\n")]);

        assert_eq!(
            format_location("no/such/file.rs", 2, 5),
            "no/such/file.rs:2:5\n    second();\n    ^^^^^^^^"
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn framework_source_is_found_from_any_working_directory() {
        let source = read_framework_source(file!()).expect("this source file should be readable");

        assert!(source.contains("fn framework_source_is_found_from_any_working_directory()"));
        assert!(read_framework_source("missing/aimer/source.rs").is_none());
    }

    #[test]
    fn location_falls_back_to_coordinates_when_source_is_unavailable() {
        let location = format_location("missing/aimer/source.rs", 17, 9);

        assert_eq!(location, "missing/aimer/source.rs:17:9");
    }

    #[test]
    fn source_highlight_uses_character_columns_for_unicode_prefixes() {
        let highlight = highlight_source_line("let π = PanicPosition::of(ctx);", 9).unwrap();

        assert_eq!(highlight, "        ^^^^^^^^^^^^^^^^^^^^^^");
    }

    #[test]
    fn deeply_indented_source_line_keeps_at_most_ten_leading_spaces() {
        let source_line = format!("{}Option::<i32>::None.unwrap()", " ".repeat(24));
        let (dedented, column) = dedent_source_line(&source_line, 25);

        assert_eq!(dedented, "          Option::<i32>::None.unwrap()");
        assert_eq!(column, 11);
    }

    #[test]
    fn shallow_indentation_is_left_untouched() {
        let source_line = "    let value = None.unwrap();";
        let (dedented, column) = dedent_source_line(source_line, 17);

        assert_eq!(dedented, source_line);
        assert_eq!(column, 17);
    }

    #[test]
    fn dedented_line_and_carets_stay_aligned() {
        let source_line = format!("{}let value = None.unwrap();", "\t".repeat(6));
        let (dedented, column) = dedent_source_line(&source_line, 19);
        let highlight = highlight_source_line(&dedented, column).unwrap();

        assert_eq!(dedented, "          let value = None.unwrap();");
        assert_eq!(
            highlight,
            format!("{}{}", " ".repeat(22), "^".repeat("None.unwrap()".len()))
        );
    }
}
