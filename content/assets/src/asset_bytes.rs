//! Reading the bytes of files registered under `[assets]`.

/// Reads the raw bytes of a bundled asset from the platform's asset store.
///
/// `key` is the path declared under `[assets]` in `aimer.toml`. It is read
/// from the APK on Android, and on desktop, iOS and macOS from the project
/// directory (development runs) or the app bundle's resources (packaged apps).
/// This blocks the calling thread; call it off the frame.
///
/// # Errors
///
/// A message naming the asset when it cannot be found or read.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_asset_bytes(key: &str) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "android")]
    {
        use std::ffi::CString;
        use std::io::Read;

        let app = aimer_events::android_app::get_android_app()
            .ok_or("Android app handle not available")?;
        let manager = app.asset_manager();
        let cstr = CString::new(key).map_err(|e| format!("invalid asset key '{key}': {e}"))?;
        let mut asset = manager
            .open(&cstr)
            .ok_or_else(|| format!("asset '{key}' not found in APK"))?;
        let mut buffer = Vec::new();
        asset
            .read_to_end(&mut buffer)
            .map_err(|e| format!("failed to read asset '{key}': {e}"))?;
        Ok(buffer)
    }
    #[cfg(not(target_os = "android"))]
    {
        for path in asset_candidate_paths(key) {
            if let Ok(bytes) = std::fs::read(&path) {
                return Ok(bytes);
            }
        }
        Err(format!("asset '{key}' not found"))
    }
}

/// Candidate filesystem locations for a bundled asset on desktop and
/// iOS/macOS, tried in order: the project directory (dev runs), then the
/// app bundle's resource directory (packaged apps).
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn asset_candidate_paths(key: &str) -> Vec<std::path::PathBuf> {
    let mut paths = vec![std::path::PathBuf::from(key)];
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        // macOS: <App>.app/Contents/MacOS/<exe> -> <App>.app/Contents/Resources
        if let Some(contents) = exe_dir.parent() {
            paths.push(contents.join("Resources").join(key));
        }
        // iOS: <App>.app/<exe> -> <App>.app/<key>
        paths.push(exe_dir.join(key));
    }
    paths
}

/// Fetches `url` with the browser's `fetch` API.
///
/// # Errors
///
/// A message when the request fails or answers with an error status.
#[cfg(target_arch = "wasm32")]
pub async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast;

    let web_window = web_sys::window().ok_or("No window found")?;
    let resp_value = wasm_bindgen_futures::JsFuture::from(web_window.fetch_with_str(url))
        .await
        .map_err(|e| format!("{:?}", e))?;
    let resp: web_sys::Response = resp_value.dyn_into().map_err(|e| format!("{:?}", e))?;
    if !resp.ok() {
        return Err(format!("HTTP error: {}", resp.status()));
    }
    let buf = wasm_bindgen_futures::JsFuture::from(
        resp.array_buffer().map_err(|e| format!("{:?}", e))?,
    )
    .await
    .map_err(|e| format!("{:?}", e))?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}
