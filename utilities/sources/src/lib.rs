//! The source text of the framework, for the snippets of panic reports.
//!
//! A phone or a browser can't read the sources from the machine that built the
//! app, so a debug build for one carries them. That makes this crate depend on
//! every source file of the framework, and any edit rebuilds it. Keep it out of
//! the crates others build on: only the one that starts the app uses it, and
//! hands the text to `aimer_utils` at run time.

/// The path of each source file in the workspace, with `/` separators, and its
/// text.
///
/// Empty in release builds, and on desktops and in the iOS simulator, where the
/// files themselves can be read.
pub static SOURCES: &[(&str, &str)] = embedded::SOURCES;

#[cfg(all(debug_assertions, embedded_sources))]
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_sources.rs"));
}

#[cfg(not(all(debug_assertions, embedded_sources)))]
mod embedded {
    pub(super) static SOURCES: &[(&str, &str)] = &[];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    #[test]
    fn nothing_is_embedded_where_the_files_can_be_read() {
        assert!(SOURCES.is_empty());
    }

    #[cfg(all(debug_assertions, embedded_sources))]
    #[test]
    fn this_file_is_embedded() {
        let (_, text) = SOURCES
            .iter()
            .find(|(path, _)| *path == "utilities/sources/src/lib.rs")
            .expect("this source file should be embedded");

        assert!(text.contains("fn this_file_is_embedded()"));
    }
}
