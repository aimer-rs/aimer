//! Downloaded network images kept on disk between runs.
//!
//! Each response is one file named by a stable 128-bit hash of its URL and
//! request headers. The file starts with a small header holding the URL, so a
//! hash collision reads as a miss instead of the wrong picture; header values,
//! which may be credentials, are never written. Reading a file marks it used
//! (its modification time), and the least recently used files are deleted
//! once the directory grows past its byte budget.
//!
//! Everything here runs on decoding threads. The lock only guards the
//! configuration and the running size; file work is done outside it.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::source::NetworkRequest;

const MAGIC: &[u8; 8] = b"AIMGDC1\0";
/// Magic, write time, URL length.
const FIXED_HEADER: usize = 8 + 8 + 4;
const DEFAULT_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Trimming goes this far below the budget, so that the next few writes do
/// not each trim again.
const TRIM_TO_PERCENT: u64 = 90;

/// Where and how much the disk cache keeps, for
/// [`ImageCache::set_disk_cache`](crate::ImageCache::set_disk_cache).
///
/// # Examples
///
/// ```no_run
/// use std::time::Duration;
///
/// use aimer_image::{DiskCacheConfig, ImageCache};
///
/// let config = DiskCacheConfig::for_app("com.example.gallery")
///     .expect("the platform has a cache directory")
///     .max_bytes(512 * 1024 * 1024)
///     .max_age(Duration::from_secs(7 * 24 * 60 * 60));
/// ImageCache::set_disk_cache(Some(config));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskCacheConfig {
    dir: PathBuf,
    max_bytes: u64,
    max_age: Option<Duration>,
}

impl DiskCacheConfig {
    /// Keeps images in `dir`, created on the first write, within 256 MiB and
    /// for as long as the budget allows.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            max_bytes: DEFAULT_MAX_BYTES,
            max_age: None,
        }
    }

    /// Keeps images in the `images` folder of the platform cache directory of
    /// the app `app_id`, such as `com.example.notes`.
    ///
    /// Returns `None` when `app_id` is not a valid storage key or the platform
    /// has no cache directory.
    pub fn for_app(app_id: &str) -> Option<Self> {
        aimer_storage::app_dir(app_id, aimer_storage::StorageLocation::Cache)
            .ok()
            .map(|dir| Self::new(dir.join("images")))
    }

    /// Sets the most bytes kept, beyond which the least recently used images
    /// are deleted.
    pub fn max_bytes(mut self, bytes: u64) -> Self {
        self.max_bytes = bytes;
        self
    }

    /// Sets how long a downloaded image is used before it is downloaded
    /// again. By default it is used until the byte budget deletes it.
    pub fn max_age(mut self, age: Duration) -> Self {
        self.max_age = Some(age);
        self
    }

    /// The directory the images are kept in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

struct State {
    /// `None` until first used: then the default is resolved.
    config: Option<Option<DiskCacheConfig>>,
    /// Bytes in the directory, once counted.
    size: Option<u64>,
}

static STATE: Mutex<State> = Mutex::new(State {
    config: None,
    size: None,
});

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The default configuration: the cache directory of an app named after the
/// executable. Tests never touch the user's real cache.
fn default_config() -> Option<DiskCacheConfig> {
    if cfg!(test) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let name = exe.file_stem()?.to_str()?;
    DiskCacheConfig::for_app(name)
}

fn config() -> Option<DiskCacheConfig> {
    let mut state = STATE.lock().ok()?;
    state.config.get_or_insert_with(default_config).clone()
}

pub(crate) fn configure(config: Option<DiskCacheConfig>) {
    if let Ok(mut state) = STATE.lock() {
        state.config = Some(config);
        state.size = None;
    }
}

/// FNV-1a over `bytes`, from `basis`. Stable across runs and platforms, which
/// file names must be; `std`'s hashers are not.
fn fnv1a(basis: u64, bytes: &[u8]) -> u64 {
    let mut hash = basis;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The file name of `request`: 128 bits over its URL and headers.
fn file_name(request: &NetworkRequest) -> String {
    let mut identity = Vec::with_capacity(request.url.len() + 64);
    identity.extend_from_slice(request.url.as_bytes());
    for (name, value) in request.headers.iter() {
        identity.push(0);
        identity.extend_from_slice(name.to_ascii_lowercase().as_bytes());
        identity.push(0);
        identity.extend_from_slice(value.as_bytes());
    }
    let low = fnv1a(0xcbf2_9ce4_8422_2325, &identity);
    let high = fnv1a(0x6c62_272e_07bb_0142, &identity);
    format!("{high:016x}{low:016x}")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The cached bytes of `request`, if they are there and fresh.
pub(crate) fn read(request: &NetworkRequest) -> Option<Vec<u8>> {
    let config = config()?;
    read_in(&config, request)
}

fn read_in(config: &DiskCacheConfig, request: &NetworkRequest) -> Option<Vec<u8>> {
    let path = config.dir.join(file_name(request));
    let mut bytes = fs::read(&path).ok()?;
    let url = request.url.as_bytes();
    let header = FIXED_HEADER + url.len();
    let valid = bytes.len() >= header
        && &bytes[..8] == MAGIC
        && u32::from_le_bytes(bytes[16..20].try_into().ok()?) as usize == url.len()
        && &bytes[FIXED_HEADER..header] == url;
    if !valid {
        return None;
    }
    let written = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    if let Some(max_age) = config.max_age
        && now_secs().saturating_sub(written) > max_age.as_secs()
    {
        let _ = fs::remove_file(&path);
        return None;
    }
    // Marks it used, for least-recently-used trimming.
    if let Ok(file) = File::options().write(true).open(&path) {
        let _ = file.set_modified(SystemTime::now());
    }
    bytes.drain(..header);
    Some(bytes)
}

/// Keeps `bytes` as the response to `request`.
pub(crate) fn write(request: &NetworkRequest, bytes: &[u8]) {
    if let Some(config) = config() {
        write_in(&config, request, bytes);
    }
}

fn write_in(config: &DiskCacheConfig, request: &NetworkRequest, bytes: &[u8]) {
    let url = request.url.as_bytes();
    let total = (FIXED_HEADER + url.len() + bytes.len()) as u64;
    // One image may not take most of the cache.
    if total > config.max_bytes / 2 {
        return;
    }
    if fs::create_dir_all(&config.dir).is_err() {
        return;
    }
    let path = config.dir.join(file_name(request));
    let temp = config.dir.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| -> std::io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(MAGIC)?;
        file.write_all(&now_secs().to_le_bytes())?;
        file.write_all(&(url.len() as u32).to_le_bytes())?;
        file.write_all(url)?;
        file.write_all(bytes)?;
        // Renaming is atomic: a reader sees the old file or the whole new one.
        fs::rename(&temp, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
        return;
    }

    let over_budget = match STATE.lock() {
        Ok(mut state) => match &mut state.size {
            Some(size) => {
                *size += total;
                *size > config.max_bytes
            }
            None => true,
        },
        Err(_) => false,
    };
    if over_budget {
        let size = trim(&config.dir, config.max_bytes);
        if let Ok(mut state) = STATE.lock() {
            state.size = Some(size);
        }
    }
}

/// Deletes the least recently used files until the directory is within
/// `max_bytes`, and returns its size.
fn trim(dir: &Path, max_bytes: u64) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata
                .is_file()
                .then(|| (metadata.modified().unwrap_or(UNIX_EPOCH), metadata.len(), entry.path()))
        })
        .collect();
    let mut size: u64 = files.iter().map(|(_, len, _)| len).sum();
    if size <= max_bytes {
        return size;
    }
    let goal = (u128::from(max_bytes) * u128::from(TRIM_TO_PERCENT) / 100) as u64;
    files.sort_unstable_by_key(|(modified, _, _)| *modified);
    for (_, len, path) in files {
        if size <= goal {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            size -= len;
        }
    }
    size
}

/// Deletes the cached response to `request`.
pub(crate) fn remove(request: &NetworkRequest) {
    if let Some(config) = config() {
        let _ = fs::remove_file(config.dir.join(file_name(request)));
        if let Ok(mut state) = STATE.lock() {
            state.size = None;
        }
    }
}

/// Deletes every cached response.
pub(crate) fn clear() {
    let Some(config) = config() else {
        return;
    };
    if let Ok(entries) = fs::read_dir(&config.dir) {
        for entry in entries.filter_map(Result::ok) {
            if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    if let Ok(mut state) = STATE.lock() {
        state.size = Some(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(url: &str, headers: &[(&str, &str)]) -> NetworkRequest {
        NetworkRequest {
            url: url.into(),
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).into(), (*value).into()))
                .collect(),
        }
    }

    fn temp_config(name: &str) -> DiskCacheConfig {
        let dir = std::env::temp_dir().join(format!(
            "aimer-image-disk-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        DiskCacheConfig::new(dir)
    }

    #[test]
    fn a_written_response_reads_back() {
        let config = temp_config("round-trip");
        let request = request("https://example.invalid/a.png", &[]);
        assert_eq!(read_in(&config, &request), None);
        write_in(&config, &request, b"pixels");
        assert_eq!(read_in(&config, &request).as_deref(), Some(&b"pixels"[..]));
        let _ = fs::remove_dir_all(config.dir());
    }

    #[test]
    fn headers_are_part_of_the_identity_but_never_written() {
        let config = temp_config("headers");
        let secret = request("https://example.invalid/a.png", &[("Authorization", "secret-token")]);
        write_in(&config, &secret, b"private");
        assert_eq!(
            read_in(&config, &request("https://example.invalid/a.png", &[])),
            None
        );
        assert_eq!(read_in(&config, &secret).as_deref(), Some(&b"private"[..]));
        for entry in fs::read_dir(config.dir()).expect("the dir exists") {
            let contents = fs::read(entry.expect("an entry").path()).expect("readable");
            assert!(
                !contents.windows(12).any(|window| window == b"secret-token"),
                "a header value reached the disk"
            );
        }
        let _ = fs::remove_dir_all(config.dir());
    }

    #[test]
    fn a_file_for_another_url_reads_as_a_miss() {
        let config = temp_config("collision");
        let a = request("https://example.invalid/a.png", &[]);
        let b = request("https://example.invalid/b.png", &[]);
        write_in(&config, &a, b"a");
        // Simulate a hash collision: b's file holds a's response.
        fs::rename(
            config.dir().join(file_name(&a)),
            config.dir().join(file_name(&b)),
        )
        .expect("renamed");
        assert_eq!(read_in(&config, &b), None);
        let _ = fs::remove_dir_all(config.dir());
    }

    #[test]
    fn a_response_older_than_the_max_age_is_dropped() {
        let config = temp_config("age").max_age(Duration::from_secs(60));
        let request = request("https://example.invalid/a.png", &[]);
        write_in(&config, &request, b"old");
        let path = config.dir().join(file_name(&request));
        let mut contents = fs::read(&path).expect("written");
        contents[8..16].copy_from_slice(&(now_secs() - 3600).to_le_bytes());
        fs::write(&path, contents).expect("rewritten");
        assert_eq!(read_in(&config, &request), None);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(config.dir());
    }

    #[test]
    fn trimming_deletes_the_least_recently_used_files_first() {
        let config = temp_config("trim");
        fs::create_dir_all(config.dir()).expect("created");
        let now = SystemTime::now();
        for (index, age) in [(0, 30), (1, 20), (2, 10)] {
            let path = config.dir().join(format!("file-{index}"));
            fs::write(&path, vec![0_u8; 100]).expect("written");
            File::options()
                .write(true)
                .open(&path)
                .expect("opened")
                .set_modified(now - Duration::from_secs(age))
                .expect("dated");
        }
        let size = trim(config.dir(), 250);
        assert_eq!(size, 200);
        assert!(!config.dir().join("file-0").exists(), "the oldest is deleted");
        assert!(config.dir().join("file-2").exists());
        let _ = fs::remove_dir_all(config.dir());
    }

    #[test]
    fn an_image_larger_than_half_the_budget_is_not_kept() {
        let config = temp_config("large").max_bytes(100);
        let request = request("https://example.invalid/a.png", &[]);
        write_in(&config, &request, &[0_u8; 200]);
        assert_eq!(read_in(&config, &request), None);
        let _ = fs::remove_dir_all(config.dir());
    }

    #[test]
    fn file_names_are_stable_across_runs() {
        assert_eq!(
            file_name(&request("https://example.invalid/a.png", &[])),
            "d37d24f7f46f5795552b1c50d4e20864"
        );
    }
}
