//! Bundled assets that were replaced while the app runs.
//!
//! An app reads its assets from where they were packaged, which on most platforms cannot be written to. Hot reload
//! puts the newer file somewhere else and tells it here with [`replace`]. Everything that reads an asset by its key asks
//! [`path`] first, and everything that keeps what it made of one compares its [`revision`].
//!
//! In an app that is not hot reloaded nothing is ever replaced, and both cost one atomic load.
//!
//! # Examples
//!
//! ```
//! let directory = std::env::temp_dir().join(format!("live-assets-doc-{}", std::process::id()));
//! assert_eq!(aimer_live_assets::revision("assets/logo.svg"), 0);
//!
//! aimer_live_assets::replace(&directory, "assets/logo.svg", b"<svg/>")?;
//!
//! let file = aimer_live_assets::path("assets/logo.svg").expect("it was just replaced");
//! assert_eq!(std::fs::read(file)?, b"<svg/>");
//! assert_ne!(aimer_live_assets::revision("assets/logo.svg"), 0);
//! # std::fs::remove_dir_all(directory)?;
//! # Ok::<(), std::io::Error>(())
//! ```
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// The revision of the asset that was replaced last. 0 as long as none was.
static LAST: AtomicU64 = AtomicU64::new(0);

struct Replaced {
    file: PathBuf,
    revision: u64,
}

fn replaced() -> MutexGuard<'static, HashMap<String, Replaced>> {
    static ALL: OnceLock<Mutex<HashMap<String, Replaced>>> = OnceLock::new();
    // Every change is a single insertion, so a panic leaves nothing half done.
    ALL.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Lets the asset `key` have these contents from now on. They are written below `directory`, which is made if needed.
///
/// Every call writes a new file with the name of the asset, so whoever still plays or reads the last one can finish.
///
/// # Errors
///
/// When the file cannot be written. The asset stays as it was.
pub fn replace(directory: &Path, key: &str, contents: &[u8]) -> io::Result<()> {
    // Held while writing, so that two calls for one key end with the later contents.
    let mut all = replaced();
    let revision = LAST.load(Ordering::Relaxed) + 1;
    let name = Path::new(key)
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("`{key}` names no file")))?;
    let folder = directory.join(revision.to_string());
    std::fs::create_dir_all(&folder)?;
    let file = folder.join(name);
    std::fs::write(&file, contents)?;
    let old = all.insert(key.to_owned(), Replaced { file, revision });
    LAST.store(revision, Ordering::Release);
    if let Some(folder) = old.as_ref().and_then(|o| o.file.parent()) {
        // Where a file in use cannot be removed, it stays until the directory is.
        let _ = std::fs::remove_dir_all(folder);
    }
    Ok(())
}

/// The file with the newest contents of the asset `key`, if it was replaced.
pub fn path(key: &str) -> Option<PathBuf> {
    if LAST.load(Ordering::Acquire) == 0 {
        return None;
    }
    replaced().get(key).map(|r| r.file.clone())
}

/// A number that is another one whenever the asset `key` was replaced: 0 for one that never was.
pub fn revision(key: &str) -> u64 {
    if LAST.load(Ordering::Acquire) == 0 {
        return 0;
    }
    replaced().get(key).map_or(0, |r| r.revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_asset_that_was_not_replaced_is_the_packaged_one() {
        assert_eq!((path("assets/never.png"), revision("assets/never.png")), (None, 0));
    }

    #[test]
    fn the_newest_contents_win_and_every_change_is_another_revision() {
        let dir = tempfile::tempdir().expect("a directory");
        let read = || std::fs::read(path("assets/twice.png").expect("replaced")).expect("readable");
        replace(dir.path(), "assets/twice.png", b"1").expect("writable");
        let first = (path("assets/twice.png"), revision("assets/twice.png"));
        assert_eq!(read(), b"1");
        replace(dir.path(), "assets/twice.png", b"2").expect("writable");
        assert_eq!(read(), b"2");
        assert_ne!((path("assets/twice.png"), revision("assets/twice.png")), first);
        assert!(!first.0.expect("replaced").exists(), "the old file is of no use");
    }

    #[test]
    fn keys_with_the_same_file_name_do_not_mix_and_nothing_is_written_elsewhere() {
        let dir = tempfile::tempdir().expect("a directory");
        for key in ["a/icon.svg", "b/icon.svg", "../../c/icon.svg"] {
            replace(dir.path(), key, key.as_bytes()).expect("writable");
        }
        for key in ["a/icon.svg", "b/icon.svg", "../../c/icon.svg"] {
            let file = path(key).expect("replaced");
            assert!(file.starts_with(dir.path()) && file.ends_with("icon.svg"));
            assert_eq!(std::fs::read(file).expect("readable"), key.as_bytes());
        }
        assert!(replace(dir.path(), "..", b"").is_err());
    }
}
