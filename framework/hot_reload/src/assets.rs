//! Assets that are newer than the packaged ones.
use crate::source::{answer_asset, say};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// The keys of the assets that arrived and that no widget knows of yet.
static ARRIVED: Mutex<Vec<String>> = Mutex::new(vec![]);

/// Gives an asset new contents, from any thread. The widgets take it with the next [`tick`].
pub(crate) fn replace(key: &str, contents: &[u8]) {
    match aimer_live_assets::replace(directory(), key, contents) {
        Ok(()) => ARRIVED
            .lock()
            .expect("nothing panics while holding it")
            .push(key.to_owned()),
        Err(e) => {
            say(&format!("could not replace {key}: {e}"));
            // The other side waits for an answer, and there will be no other.
            answer_asset(key)
        }
    }
}
/// Lets every widget build again if assets arrived, so that it looks for them. Belongs to the UI thread.
pub(crate) fn tick() {
    let keys = std::mem::take(&mut *ARRIVED.lock().expect("nothing panics while holding it"));
    if keys.is_empty() {
        return;
    }
    aimer_quiver::rebuild_all_widgets();
    say(&format!("replaced {}", keys.join(", ")));
    keys.iter().for_each(|k| answer_asset(k))
}
/// Where this run of the app keeps them. What an earlier run left there is removed.
fn directory() -> &'static PathBuf {
    static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
    DIRECTORY.get_or_init(|| {
        let directory = place();
        // Usually there is nothing.
        let _ = std::fs::remove_dir_all(&directory);
        directory
    })
}
#[cfg(not(target_os = "android"))]
fn place() -> PathBuf {
    // Several copies of an app may run on a computer.
    std::env::temp_dir().join(format!("aimer-live-assets-{}", std::process::id()))
}
/// The temporary directory of Android belongs to the shell, and no app can write there.
#[cfg(target_os = "android")]
fn place() -> PathBuf {
    aimer_quiver::aimer_app::ANDROID_APP
        .get()
        .and_then(|app| app.internal_data_path())
        .unwrap_or_else(std::env::temp_dir)
        .join("aimer-live-assets")
}
