use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

#[cfg(not(target_arch = "wasm32"))]
use aimer_venus::Venus;

use crate::SvgDocument;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SvgSource {
    Memory(Arc<[u8]>),
    /// A bundled asset registered under `[assets]` in `aimer.toml`.
    Asset(Arc<str>),
    File(PathBuf),
    Network(Arc<str>),
}

fn load_failure_message(source: &SvgSource, error: &str) -> String {
    let source = match source {
        SvgSource::Memory(_) => "in-memory SVG",
        SvgSource::Asset(_) => "SVG asset",
        SvgSource::File(_) => "SVG file",
        SvgSource::Network(_) => "network SVG",
    };
    format!("SVG load failed for {source}: {error}")
}

pub(crate) fn report_load_result(source: &SvgSource, state: SvgLoadState) -> SvgLoadState {
    if let SvgLoadState::Error(error) = &state {
        aimer_utils::warn!("{}", load_failure_message(source, error));
    }
    state
}

/// The documents of the bundled assets that have loaded, by asset key.
///
/// A widget is made again whenever its parent places its content anew, which a
/// morph or a cross-fade does on every frame. Without this each of those would
/// start the asset's load over, find itself in [`SvgLoadState::Loading`] and paint
/// nothing, and the next frame would do the same, so an icon in such content never
/// showed. A document is immutable and shared, so keeping one costs the parsed
/// scene, once per asset.
///
/// Only [`SvgSource::Asset`] is kept: a bundled asset is fixed for the life of the
/// app, while a file or an address can change under the same name and in-memory
/// bytes have no name.
///
/// Only hot reload replaces an asset, which gives it another revision. A document
/// is good for the revision it was read at, which is kept with it.
fn remembered_assets() -> &'static Mutex<HashMap<Arc<str>, (u64, SvgDocument)>> {
    static ASSETS: OnceLock<Mutex<HashMap<Arc<str>, (u64, SvgDocument)>>> = OnceLock::new();
    ASSETS.get_or_init(Mutex::default)
}

/// The revision of what `source` names now: only a bundled asset has one.
pub(crate) fn revision(source: &SvgSource) -> u64 {
    match source {
        SvgSource::Asset(key) => aimer_live_assets::revision(key),
        _ => 0,
    }
}

/// The state a loader of `source` starts in: ready, for a bundled asset that has
/// loaded before at this `revision`, and loading for everything else.
fn initial_state(source: &SvgSource, revision: u64) -> SvgLoadState {
    let SvgSource::Asset(key) = source else {
        return SvgLoadState::Loading;
    };
    let assets = remembered_assets().lock().unwrap_or_else(PoisonError::into_inner);
    assets
        .get(key)
        .filter(|(remembered, _)| *remembered == revision)
        .map_or(SvgLoadState::Loading, |(_, document)| SvgLoadState::Ready(document.clone()))
}

/// Reports the outcome of loading `source`, whose [`revision`] was looked up
/// before it was read, and keeps the document of a bundled
/// asset that loaded; see [`remembered_assets`].
pub(crate) fn finish_load(source: &SvgSource, revision: u64, state: SvgLoadState) -> SvgLoadState {
    let state = report_load_result(source, state);
    if let (SvgSource::Asset(key), SvgLoadState::Ready(document)) = (source, &state) {
        remembered_assets()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone(), (revision, document.clone()));
    }
    state
}

#[derive(Clone)]
pub enum SvgLoadState {
    Loading,
    Ready(SvgDocument),
    Error(Arc<str>),
}

impl std::fmt::Debug for SvgLoadState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Loading => formatter.write_str("Loading"),
            Self::Ready(_) => formatter.write_str("Ready(SvgDocument)"),
            Self::Error(error) => formatter.debug_tuple("Error").field(error).finish(),
        }
    }
}

/// Where a load leaves its newest state until the loader is next queried.
#[derive(Clone, Default)]
pub(crate) struct StateMailbox(Arc<Mutex<Option<SvgLoadState>>>);

impl StateMailbox {
    /// Replaces any state not yet taken: only the newest one matters.
    pub(crate) fn send(&self, state: SvgLoadState) {
        let replaced = self.slot().replace(state);
        // Dropped here, after the lock is released.
        drop(replaced);
    }

    fn take(&self) -> Option<SvgLoadState> {
        self.slot().take()
    }

    fn slot(&self) -> MutexGuard<'_, Option<SvgLoadState>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct SvgLoader {
    source: SvgSource,
    revision: u64,
    state: RefCell<SvgLoadState>,
    updates: StateMailbox,
}

impl Clone for SvgLoader {
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            revision: self.revision,
            state: RefCell::new(self.state()),
            updates: StateMailbox::default(),
        }
    }
}

impl SvgLoader {
    pub fn new(source: SvgSource) -> Self {
        let revision = revision(&source);
        Self {
            state: RefCell::new(initial_state(&source, revision)),
            source,
            revision,
            updates: StateMailbox::default(),
        }
    }

    pub fn state(&self) -> SvgLoadState {
        if let Some(state) = self.updates.take() {
            *self.state.borrow_mut() = state;
        }
        self.state.borrow().clone()
    }

    /// Whether `other` loads the same contents, rather than those the asset had
    /// before hot reload replaced it.
    pub(crate) fn is_as_new_as(&self, other: &Self) -> bool {
        self.revision == other.revision
    }

    /// Loads and parses the source, publishing the resulting state.
    ///
    /// Native file, asset, network, and parsing work is dispatched through the
    /// Venus runtime. If no Venus runtime is installed on the calling thread,
    /// the load returns an error instead of blocking that thread.
    pub async fn load(&self) -> SvgLoadState {
        self.updates.send(SvgLoadState::Loading);
        let state = load_source(&self.source).await;
        self.updates.send(state.clone());
        let _ = self.state();
        state
    }

    /// Returns the source and a one-way state mailbox for a background loader.
    ///
    /// The returned mailbox is intended to be moved into the loading task. The
    /// loader itself stays on the render thread and applies what was left there
    /// when [`Self::state`] is queried.
    pub(crate) fn background_parts(&self) -> (SvgSource, StateMailbox) {
        (self.source.clone(), self.updates.clone())
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) async fn load_source(source: &SvgSource) -> SvgLoadState {
    let Some(venus) = Venus::current() else {
        return report_load_result(source, venus_unavailable());
    };
    let revision = revision(source);
    let source_to_load = source.clone();
    let state = venus
        .spawn_blocking(move || load_source_blocking(&source_to_load))
        .await;
    finish_load(source, revision, state)
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn load_source(source: &SvgSource) -> SvgLoadState {
    let revision = revision(source);
    finish_load(source, revision, load_document(load_bytes(source).await))
}

fn load_document(bytes: Result<Vec<u8>, String>) -> SvgLoadState {
    match bytes {
        Ok(bytes) => match SvgDocument::from_svg_for_loader(bytes) {
            Ok(document) => SvgLoadState::Ready(document),
            Err(error) => SvgLoadState::Error(Arc::from(error.to_string())),
        },
        Err(error) => SvgLoadState::Error(Arc::from(error)),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn venus_unavailable() -> SvgLoadState {
    SvgLoadState::Error(Arc::from("Venus runtime is unavailable"))
}

#[cfg(not(target_arch = "wasm32"))]
fn load_source_blocking(source: &SvgSource) -> SvgLoadState {
    load_document(load_bytes(source))
}

#[cfg(not(target_arch = "wasm32"))]
fn load_bytes(source: &SvgSource) -> Result<Vec<u8>, String> {
    match source {
        SvgSource::Memory(bytes) => Ok(bytes.to_vec()),
        SvgSource::Asset(key) => load_asset_bytes(key),
        SvgSource::File(path) => std::fs::read(path).map_err(|error| error.to_string()),
        SvgSource::Network(url) => {
            let mut response = match ureq::get(url.as_ref()).call() {
                Ok(response) => response,
                Err(ureq::Error::StatusCode(status)) => {
                    return Err(format!("SVG request failed with status {status}"));
                }
                Err(error) => return Err(error.to_string()),
            };
            if !response.status().is_success() {
                return Err(format!("SVG request failed with status {}", response.status()));
            }
            let mut bytes = Vec::new();
            response
                .body_mut()
                .as_reader()
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
            Ok(bytes)
        }
    }
}

#[cfg(target_arch = "wasm32")]
async fn load_bytes(source: &SvgSource) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    if let SvgSource::Memory(bytes) = source {
        return Ok(bytes.to_vec());
    }
    let url = match source {
        SvgSource::Asset(key) => asset_url(key),
        SvgSource::File(path) => path.to_string_lossy().into_owned(),
        SvgSource::Network(url) => url.to_string(),
        SvgSource::Memory(_) => unreachable!(),
    };
    let window = web_sys::window().ok_or_else(|| "browser window is unavailable".to_owned())?;
    let response = JsFuture::from(window.fetch_with_str(&url))
        .await
        .map_err(js_error)?
        .dyn_into::<web_sys::Response>()
        .map_err(js_error)?;
    if !response.ok() {
        return Err(format!("SVG request failed with status {}", response.status()));
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(js_error)?)
        .await
        .map_err(js_error)?;
    let bytes = js_sys::Uint8Array::new(&buffer);
    let mut output = vec![0; bytes.length() as usize];
    bytes.copy_to(&mut output);
    Ok(output)
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn asset_url(key: &str) -> String {
    if key.starts_with('/') {
        key.to_owned()
    } else {
        format!("/{key}")
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_asset_bytes(key: &str) -> Result<Vec<u8>, String> {
    if let Some(file) = aimer_live_assets::path(key) {
        return std::fs::read(file).map_err(|error| format!("failed to read asset '{key}': {error}"));
    }
    #[cfg(target_os = "android")]
    {
        use std::ffi::CString;
        use std::io::Read;

        let app = aimer_events::android_app::get_android_app().ok_or("Android app handle not available")?;
        let manager = app.asset_manager();
        let key_cstr = CString::new(key).map_err(|error| format!("invalid asset key '{key}': {error}"))?;
        let mut asset = manager
            .open(&key_cstr)
            .ok_or_else(|| format!("asset '{key}' not found in APK"))?;
        let mut bytes = Vec::new();
        asset
            .read_to_end(&mut bytes)
            .map_err(|error| format!("failed to read asset '{key}': {error}"))?;
        Ok(bytes)
    }

    #[cfg(not(target_os = "android"))]
    {
        for path in asset_candidate_paths(key) {
            if let Ok(bytes) = std::fs::read(path) {
                return Ok(bytes);
            }
        }
        Err(format!("asset '{key}' not found"))
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn asset_candidate_paths(key: &str) -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from(key)];
    if let Ok(executable) = std::env::current_exe()
        && let Some(executable_directory) = executable.parent()
    {
        if let Some(contents_directory) = executable_directory.parent() {
            paths.push(contents_directory.join("Resources").join(key));
        }
        paths.push(executable_directory.join(key));
    }
    paths
}

#[cfg(target_arch = "wasm32")]
fn js_error(error: wasm_bindgen::JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn load_failure_message_includes_error_without_dumping_memory_source() {
        use super::{SvgSource, load_failure_message};
        use std::sync::Arc;

        let source = SvgSource::Memory(Arc::from(b"<svg>secret bytes</svg>".as_slice()));

        assert_eq!(
            load_failure_message(&source, "invalid SVG"),
            "SVG load failed for in-memory SVG: invalid SVG"
        );
    }

    #[test]
    fn a_loader_for_an_asset_loaded_before_starts_ready() {
        use super::*;

        let source = SvgSource::Asset(Arc::from("assets/tests/remembered.svg"));
        assert!(matches!(SvgLoader::new(source.clone()).state(), SvgLoadState::Loading));
        let document = SvgDocument::from_svg(
            br#"<svg width="9" height="4" xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#,
        )
        .unwrap();

        finish_load(&source, 0, SvgLoadState::Ready(document));

        // A widget made again for the same asset (a morph places its content anew
        // on every frame) is ready at once and has nothing to load.
        let SvgLoadState::Ready(remembered) = SvgLoader::new(source).state() else {
            panic!("a remembered asset should start ready")
        };
        assert_eq!(remembered.scene().viewport.width, 9.0);
    }

    #[test]
    fn a_replaced_asset_is_not_the_remembered_one() {
        use super::*;

        let svg = |width: u32| {
            format!(
                r#"<svg width="{width}" height="4" xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#
            )
            .into_bytes()
        };
        let source = SvgSource::Asset(Arc::from("assets/tests/live.svg"));
        let ready = |width| SvgLoadState::Ready(SvgDocument::from_svg(svg(width)).unwrap());
        finish_load(&source, revision(&source), ready(1));
        let old = SvgLoader::new(source.clone());
        assert!(matches!(old.state(), SvgLoadState::Ready(_)));

        let dir = std::env::temp_dir().join(format!("aimer-svg-test-{}", std::process::id()));
        aimer_live_assets::replace(&dir, "assets/tests/live.svg", &svg(2)).unwrap();
        // Reading the old file ended only now.
        finish_load(&source, 0, ready(1));

        let new = SvgLoader::new(source.clone());
        assert!(matches!(new.state(), SvgLoadState::Loading));
        assert!(!old.is_as_new_as(&new));
        let SvgLoadState::Ready(document) = load_source_blocking(&source) else {
            panic!("the replaced asset is there")
        };
        assert_eq!(document.scene().viewport.width, 2.0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_bundled_asset_that_loaded_is_remembered() {
        use super::*;

        let svg = br#"<svg width="3" height="3" xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#;
        let ready = || SvgLoadState::Ready(SvgDocument::from_svg(svg).unwrap());

        let failed = SvgSource::Asset(Arc::from("assets/tests/failed.svg"));
        finish_load(&failed, 0, SvgLoadState::Error(Arc::from("not found")));
        assert!(matches!(SvgLoader::new(failed).state(), SvgLoadState::Loading));

        // Nothing but the registered assets is kept: a file or an address can
        // change under the same name, and in-memory bytes are not named at all.
        let memory = SvgSource::Memory(Arc::from(svg.as_slice()));
        finish_load(&memory, 0, ready());
        assert!(matches!(SvgLoader::new(memory).state(), SvgLoadState::Loading));
        let file = SvgSource::File(PathBuf::from("assets/tests/file.svg"));
        finish_load(&file, 0, ready());
        assert!(matches!(SvgLoader::new(file).state(), SvgLoadState::Loading));
        let network = SvgSource::Network(Arc::from("https://example.test/icon.svg"));
        finish_load(&network, 0, ready());
        assert!(matches!(SvgLoader::new(network).state(), SvgLoadState::Loading));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn memory_source_transitions_from_loading_to_ready() {
        let venus = aimer_venus::Venus::new();
        venus.install();
        use super::*;
        let loader = SvgLoader::new(SvgSource::Memory(Arc::from(
            br#"<svg width="2" height="3" xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#.as_slice(),
        )));
        assert!(matches!(loader.state(), SvgLoadState::Loading));

        let state = loader.load().await;

        let SvgLoadState::Ready(document) = state else {
            panic!("memory SVG should load")
        };
        assert_eq!(document.scene().viewport.width, 2.0);
        assert!(matches!(loader.state(), SvgLoadState::Ready(_)));
        aimer_venus::Venus::uninstall();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn asset_source_loads_valid_svg_and_reports_missing_or_malformed_assets() {
        use std::sync::Arc;

        let venus = aimer_venus::Venus::new();
        venus.install();
        use super::*;

        let directory = tempfile::tempdir().unwrap();
        let valid_path = directory.path().join("valid.svg");
        std::fs::write(
            &valid_path,
            br#"<svg width="7" height="5" xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#,
        )
        .unwrap();
        let valid = SvgLoader::new(SvgSource::Asset(Arc::from(valid_path.to_string_lossy().as_ref())));
        let SvgLoadState::Ready(document) = valid.load().await else {
            panic!("valid SVG asset should load");
        };
        assert_eq!(document.scene().viewport.width, 7.0);

        let missing = SvgLoader::new(SvgSource::Asset(Arc::from(
            directory.path().join("missing.svg").to_string_lossy().as_ref(),
        )));
        assert!(matches!(missing.load().await, SvgLoadState::Error(_)));

        let malformed_path = directory.path().join("malformed.svg");
        std::fs::write(&malformed_path, b"<svg>").unwrap();
        let malformed = SvgLoader::new(SvgSource::Asset(Arc::from(malformed_path.to_string_lossy().as_ref())));
        assert!(matches!(malformed.load().await, SvgLoadState::Error(_)));
        aimer_venus::Venus::uninstall();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn native_file_load_reports_missing_venus_instead_of_blocking() {
        use super::*;
        use aimer_venus::Venus;

        Venus::uninstall();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("native.svg");
        std::fs::write(
            &path,
            br#"<svg width="2" height="2" xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#,
        )
        .unwrap();

        let state = SvgLoader::new(SvgSource::File(path)).load().await;

        assert!(matches!(
            state,
            SvgLoadState::Error(error) if error.contains("Venus runtime is unavailable")
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn native_network_source_loads_through_ureq() {
        use super::*;
        use std::io::Write;
        use std::net::TcpListener;

        let body = br#"<svg width="11" height="13" xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                std::str::from_utf8(body).unwrap()
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let venus = aimer_venus::Venus::new();
        venus.install();
        let state = SvgLoader::new(SvgSource::Network(Arc::from(format!("http://{address}/icon.svg"))))
            .load()
            .await;
        aimer_venus::Venus::uninstall();
        server.join().unwrap();

        let SvgLoadState::Ready(document) = state else {
            panic!("network SVG should load");
        };
        assert_eq!(document.scene().viewport.width, 11.0);
        assert_eq!(document.scene().viewport.height, 13.0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn native_network_source_reports_http_status_errors() {
        use super::*;
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // Closing a socket that still holds unread data resets the
            // connection on Windows, and the client then never sees the status.
            let mut request = [0_u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all(response.as_bytes()).unwrap();
        });

        let venus = aimer_venus::Venus::new();
        venus.install();
        let state = SvgLoader::new(SvgSource::Network(Arc::from(format!("http://{address}/missing.svg"))))
            .load()
            .await;
        aimer_venus::Venus::uninstall();
        server.join().unwrap();

        assert!(matches!(
            state,
            SvgLoadState::Error(error) if error.contains("SVG request failed with status 404")
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn native_network_source_reads_bodies_larger_than_ureq_convenience_limit() {
        use super::*;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let body = vec![b' '; 10 * 1024 * 1024 + 1];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body_length = body.len();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {body_length}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        });

        let venus = aimer_venus::Venus::new();
        venus.install();
        let state = SvgLoader::new(SvgSource::Network(Arc::from(format!("http://{address}/large.svg"))))
            .load()
            .await;
        aimer_venus::Venus::uninstall();
        server.join().unwrap();

        assert!(matches!(
            state,
            SvgLoadState::Error(error) if error.contains("SVG resource limit exceeded")
        ));
    }

    #[test]
    fn asset_url_is_root_relative_on_web() {
        use super::asset_url;

        assert_eq!(asset_url("assets/icon.svg"), "/assets/icon.svg");
        assert_eq!(asset_url("/assets/icon.svg"), "/assets/icon.svg");
    }
}
