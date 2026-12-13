//! The decoded-image cache.
//!
//! One [`Store`] per UI thread holds every image that is loading, shown, or
//! kept for later. Its layout keeps every operation in time proportional to
//! the work it does, never to the cache size:
//!
//! * entries live in a [`SlotMap`]; an image element holds the [`SlotKey`] of
//!   its entry, so a frame reaches its pixels without hashing anything;
//! * a map from the source key leads to the first of the source's variants,
//!   the images decoded at different sizes, chained through the entries;
//! * an entry is *pinned* while an element shows it or it is loading, and
//!   otherwise sits in the idle list, least recently released first. Only idle
//!   entries are evicted, from the front, so trimming pops exactly what it
//!   removes.
//!
//! Loads finish on other threads and post their result to a mailbox, bumping
//! [`EPOCH`]. Elements compare the epoch with the one they last saw: while
//! nothing finished, a frame costs them one atomic load.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Weak;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use aimer_alloc::{HashMap, NodeId, SentinelList, SlotKey, SlotMap};
use aimer_cupid::draw_cmd::ImageResource;
use aimer_widget::base::{BuildContext, WindowHandle};

use crate::decode::Decoded;
use crate::load;
use crate::source::{ImageSource, Target};

/// Bumped whenever an entry may have changed in a way an element must see: a
/// load finished, or entries were evicted on request.
static EPOCH: AtomicU64 = AtomicU64::new(1);

/// The current epoch. An element that saw this value has nothing to refresh
/// until it changes.
#[inline]
pub(crate) fn epoch() -> u64 {
    EPOCH.load(Ordering::Acquire)
}

#[inline]
fn bump_epoch() {
    EPOCH.fetch_add(1, Ordering::Release);
}

/// What a load produced, delivered to the thread that owns the entry.
pub(crate) type LoadResult = Result<Decoded, Arc<str>>;

/// Finished loads that no store has applied yet.
static MAILBOX: Mutex<VecDeque<(SlotKey, LoadResult)>> = Mutex::new(VecDeque::new());

fn mailbox() -> MutexGuard<'static, VecDeque<(SlotKey, LoadResult)>> {
    MAILBOX.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes the oldest posted load. The lock is released before the caller looks
/// at it.
fn take_posted() -> Option<(SlotKey, LoadResult)> {
    mailbox().pop_front()
}

/// Posts a finished load from any thread. The owning thread applies it the
/// next time it looks at the cache.
pub(crate) fn post(key: SlotKey, result: LoadResult) {
    mailbox().push_back((key, result));
    bump_epoch();
}

/// How much the cache keeps of images nothing shows.
///
/// Images on screen and images still loading are never evicted, whatever the
/// budget: the budget bounds what is kept *in addition*, so scrolling back to
/// an image does not decode it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageCacheBudget {
    /// Decoded bytes, shown images included, beyond which idle images are
    /// released, least recently shown first.
    pub bytes: usize,
    /// The most idle images kept, whatever their size. Failed loads count
    /// here, so a missing file is retried once it has been dropped.
    pub idle_entries: usize,
}

impl Default for ImageCacheBudget {
    fn default() -> Self {
        Self {
            bytes: 64 * 1024 * 1024,
            idle_entries: 512,
        }
    }
}

/// A snapshot of the cache, from [`ImageCache::stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageCacheStats {
    /// Every entry: loading, shown and idle.
    pub entries: usize,
    /// Entries whose load has not finished.
    pub loading: usize,
    /// Entries nothing shows, which the budget may release.
    pub idle: usize,
    /// Decoded pixel bytes held, shown images included.
    pub decoded_bytes: usize,
    /// Requests served by an entry that already existed.
    pub hits: u64,
    /// Requests that started a load.
    pub misses: u64,
    /// Idle entries released to stay within the budget.
    pub evictions: u64,
}

pub(crate) enum EntryState {
    Loading,
    Ready(Decoded),
    Failed(Arc<str>),
}

pub(crate) struct Entry {
    source: ImageSource,
    /// What the image was asked to cover when its load started.
    target: Target,
    state: EntryState,
    /// Elements showing it, plus one while it loads for nobody.
    pins: u32,
    /// Its node in the idle list, when nothing pins it.
    idle: Option<NodeId>,
    next_variant: Option<SlotKey>,
    /// Whether lookups can still find it. Evicting a shown image unlinks it,
    /// and its elements load it again.
    linked: bool,
}

impl Entry {
    /// Whether this entry is detailed enough to show for `target`. A failure
    /// stands for every size: the bytes did not load or decode at all.
    #[inline]
    fn serves(&self, target: Target) -> bool {
        match &self.state {
            EntryState::Failed(_) => true,
            EntryState::Ready(decoded) => {
                self.target.covers(target)
                    || (decoded.resource.width() == decoded.resource.intrinsic_width()
                        && decoded.resource.height() == decoded.resource.intrinsic_height())
            }
            EntryState::Loading => self.target.covers(target),
        }
    }

    #[inline]
    fn decoded_bytes(&self) -> usize {
        match &self.state {
            EntryState::Ready(decoded) => decoded.resource.rgba().len(),
            EntryState::Loading | EntryState::Failed(_) => 0,
        }
    }
}

/// What an element sees of its entry.
pub(crate) enum View {
    Loading,
    Ready(Decoded),
    /// The load failed, for this reason.
    Failed(Arc<str>),
    /// Evicted on request: load the source again.
    Unlinked,
}

pub(crate) struct Store {
    entries: SlotMap<Entry>,
    heads: HashMap<u64, SlotKey>,
    idle: SentinelList<SlotKey>,
    decoded_bytes: usize,
    budget: ImageCacheBudget,
    hits: u64,
    misses: u64,
    evictions: u64,
    /// Whoever waits for an entry's load other than through [`wake_key`]: an
    /// image with a builder, which rebuilds rather than repaints.
    listeners: HashMap<SlotKey, Vec<Weak<dyn Listener>>>,
}

/// Told on the owning thread when the load of an entry it waits on settles.
pub(crate) trait Listener {
    fn settled(&self);
}

/// The key an element waiting on `key` is woken with (see
/// [`aimer_widget::await_wake`]). Tagged so it rarely meets another crate's
/// keys; a collision costs a revisit, never a missed one.
#[inline]
pub(crate) fn wake_key(key: SlotKey) -> u64 {
    0x494D_4147_0000_0000 | u64::from(key.index())
}

/// Tells everything waiting on `key` that its load has settled, after
/// [`post`]: waiting elements are revisited alone and listeners are told. When
/// nobody waits, the window gets an ordinary frame, which finds whoever shows
/// the entry by walking the tree.
pub(crate) fn announce(key: SlotKey, window: &WindowHandle) {
    let listeners = Store::with(|store| store.listeners.remove(&key)).unwrap_or_default();
    let mut heard = false;
    for listener in listeners {
        if let Some(listener) = listener.upgrade() {
            listener.settled();
            heard = true;
        }
    }
    if !aimer_widget::wake(wake_key(key)) && !heard {
        window.request_animation_frame();
    }
}

aimer_tls::thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store::new());
}

impl Store {
    pub(crate) fn new() -> Self {
        Self {
            entries: SlotMap::new(),
            heads: HashMap::new(),
            idle: SentinelList::new(),
            decoded_bytes: 0,
            budget: ImageCacheBudget::default(),
            hits: 0,
            misses: 0,
            evictions: 0,
            listeners: HashMap::new(),
        }
    }

    /// Runs `f` on this thread's store.
    #[inline]
    /// Has `listener` told when the load of `key` settles. Told once; a listener
    /// still waiting afterwards listens again.
    pub(crate) fn listen(&mut self, key: SlotKey, listener: Weak<dyn Listener>) {
        self.listeners.entry(key).or_default().push(listener);
    }

    pub(crate) fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
        STORE.with(|store| f(&mut store.borrow_mut()))
    }

    /// As [`Store::with`], doing nothing once the thread is shutting down.
    #[inline]
    pub(crate) fn try_with(f: impl FnOnce(&mut Store)) {
        let _ = STORE.try_with(|store| {
            if let Ok(mut store) = store.try_borrow_mut() {
                f(&mut store);
            }
        });
    }

    /// Applies every finished load.
    pub(crate) fn drain(&mut self) {
        while let Some((key, result)) = take_posted() {
            self.complete(key, result);
        }
    }

    /// Pins an entry for `source` detailed enough for `target`, starting a
    /// load when there is none. The caller owns one pin on the returned key
    /// and gives it back with [`Store::release`].
    pub(crate) fn acquire(
        &mut self,
        source: &ImageSource,
        target: Target,
        ctx: &BuildContext,
    ) -> SlotKey {
        self.acquire_with(source, target, |key| load::start(key, source, target, ctx))
    }

    /// As [`Store::acquire`], with `start` beginning the load of a new entry.
    /// `start` returns the result at once when there is nothing to wait for.
    pub(crate) fn acquire_with(
        &mut self,
        source: &ImageSource,
        target: Target,
        start: impl FnOnce(SlotKey) -> Option<LoadResult>,
    ) -> SlotKey {
        self.drain();
        if let Some(key) = self.find(source, target) {
            self.hits += 1;
            self.pin(key);
            return key;
        }
        self.misses += 1;
        let next_variant = self.heads.get(&source.key()).copied();
        let key = self.entries.insert(Entry {
            source: source.clone(),
            target,
            state: EntryState::Loading,
            pins: 1,
            idle: None,
            next_variant,
            linked: true,
        });
        self.heads.insert(source.key(), key);
        if let Some(result) = start(key) {
            self.complete(key, result);
        }
        key
    }

    /// The best entry for `source` at `target`: a finished one if any serves,
    /// else one still loading that will.
    fn find(&self, source: &ImageSource, target: Target) -> Option<SlotKey> {
        let mut cursor = self.heads.get(&source.key()).copied();
        let mut loading = None;
        while let Some(key) = cursor {
            let entry = self
                .entries
                .get(key)
                .expect("a variant chain only links live entries");
            if entry.source == *source && entry.serves(target) {
                match entry.state {
                    EntryState::Loading => loading = loading.or(Some(key)),
                    EntryState::Ready(_) | EntryState::Failed(_) => return Some(key),
                }
            }
            cursor = entry.next_variant;
        }
        loading
    }

    /// Pins the most detailed settled entry of `source`, if there is one,
    /// without starting a load.
    ///
    /// A widget that must decide what to show before it is laid out asks
    /// this: a decode of any size can be shown at once and upgraded later.
    /// A decode is preferred to a failure.
    pub(crate) fn acquire_settled(&mut self, source: &ImageSource) -> Option<SlotKey> {
        self.drain();
        let mut best: Option<(SlotKey, u64)> = None;
        let mut cursor = self.heads.get(&source.key()).copied();
        while let Some(key) = cursor {
            let entry = self
                .entries
                .get(key)
                .expect("a variant chain only links live entries");
            if entry.source == *source {
                // A failure ranks below every decode.
                let detail = match &entry.state {
                    EntryState::Ready(decoded) => {
                        1 + u64::from(decoded.resource.width()) * u64::from(decoded.resource.height())
                    }
                    EntryState::Failed(_) => 0,
                    EntryState::Loading => {
                        cursor = entry.next_variant;
                        continue;
                    }
                };
                if best.is_none_or(|(_, best)| detail > best) {
                    best = Some((key, detail));
                }
            }
            cursor = entry.next_variant;
        }
        let (key, _) = best?;
        self.hits += 1;
        self.pin(key);
        Some(key)
    }

    fn pin(&mut self, key: SlotKey) {
        let entry = self.entries.get_mut(key).expect("a pinned key is live");
        entry.pins += 1;
        if let Some(node) = entry.idle.take() {
            self.idle.remove(node);
        }
    }

    /// Gives back one pin. An entry nothing pins becomes idle, and may be
    /// released to stay within the budget.
    pub(crate) fn release(&mut self, key: SlotKey) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        debug_assert!(entry.pins > 0, "released an entry that was not pinned");
        entry.pins = entry.pins.saturating_sub(1);
        if entry.pins > 0 {
            return;
        }
        if !entry.linked {
            self.remove(key);
            return;
        }
        if !matches!(entry.state, EntryState::Loading) {
            entry.idle = Some(self.idle.push_back(key));
            self.trim();
        }
    }

    fn complete(&mut self, key: SlotKey, result: LoadResult) {
        let Some(entry) = self.entries.get_mut(key) else {
            // Evicted while loading; nothing wants the result.
            return;
        };
        if !matches!(entry.state, EntryState::Loading) {
            return;
        }
        entry.state = match result {
            Ok(decoded) => EntryState::Ready(decoded),
            Err(error) => {
                aimer_utils::error!("Failed to load image {:?}: {}", entry.source, error);
                EntryState::Failed(error)
            }
        };
        self.decoded_bytes += entry.decoded_bytes();
        if entry.pins == 0 {
            if entry.linked {
                entry.idle = Some(self.idle.push_back(key));
            } else {
                self.remove(key);
            }
        }
        self.trim();
    }

    /// Releases idle entries, least recently shown first, until the budget
    /// holds or nothing idle is left.
    fn trim(&mut self) {
        while self.decoded_bytes > self.budget.bytes || self.idle.len() > self.budget.idle_entries {
            let Some(key) = self.idle.pop_front() else {
                break;
            };
            if let Some(entry) = self.entries.get_mut(key) {
                entry.idle = None;
            }
            self.remove(key);
            self.evictions += 1;
        }
    }

    /// Takes an entry out of the variant chain, so lookups no longer find it.
    fn unlink(&mut self, key: SlotKey) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        if !entry.linked {
            return;
        }
        entry.linked = false;
        let source_key = entry.source.key();
        let next = entry.next_variant.take();
        match self.heads.get(&source_key).copied() {
            Some(head) if head == key => match next {
                Some(next) => {
                    self.heads.insert(source_key, next);
                }
                None => {
                    self.heads.remove(&source_key);
                }
            },
            Some(head) => {
                let mut cursor = head;
                loop {
                    let entry = self
                        .entries
                        .get_mut(cursor)
                        .expect("a variant chain only links live entries");
                    match entry.next_variant {
                        Some(following) if following == key => {
                            entry.next_variant = next;
                            break;
                        }
                        Some(following) => cursor = following,
                        None => break,
                    }
                }
            }
            None => {}
        }
    }

    fn remove(&mut self, key: SlotKey) {
        self.unlink(key);
        if let Some(entry) = self.entries.remove(key) {
            self.decoded_bytes -= entry.decoded_bytes();
            if let Some(node) = entry.idle {
                self.idle.remove(node);
            }
        }
    }

    /// What an element pinning `key` should show.
    pub(crate) fn view(&mut self, key: SlotKey) -> View {
        self.drain();
        let Some(entry) = self.entries.get(key) else {
            return View::Unlinked;
        };
        if !entry.linked {
            return View::Unlinked;
        }
        match &entry.state {
            EntryState::Loading => View::Loading,
            EntryState::Ready(decoded) => View::Ready(decoded.clone()),
            EntryState::Failed(reason) => View::Failed(reason.clone()),
        }
    }

    /// The target the entry was loaded for, and whether it holds the image at
    /// full detail, so a larger box needs no new load.
    pub(crate) fn detail(&self, key: SlotKey) -> Option<(Target, bool)> {
        let entry = self.entries.get(key)?;
        let full = match &entry.state {
            EntryState::Ready(decoded) => {
                decoded.resource.width() == decoded.resource.intrinsic_width()
                    && decoded.resource.height() == decoded.resource.intrinsic_height()
            }
            EntryState::Failed(_) => true,
            EntryState::Loading => false,
        };
        Some((entry.target, full))
    }

    /// Unlinks every variant of `source`; idle ones are released at once,
    /// shown ones when their elements move to the new load.
    pub(crate) fn evict(&mut self, source: &ImageSource) {
        let mut cursor = self.heads.get(&source.key()).copied();
        let mut matching = Vec::new();
        while let Some(key) = cursor {
            let entry = self
                .entries
                .get(key)
                .expect("a variant chain only links live entries");
            if entry.source == *source {
                matching.push(key);
            }
            cursor = entry.next_variant;
        }
        for key in matching {
            self.drop_or_unlink(key);
        }
        bump_epoch();
    }

    /// Evicts every entry.
    pub(crate) fn clear(&mut self) {
        let keys: Vec<SlotKey> = self.entries.iter().map(|(key, _)| key).collect();
        for key in keys {
            self.drop_or_unlink(key);
        }
        bump_epoch();
    }

    fn drop_or_unlink(&mut self, key: SlotKey) {
        let pinned = self.entries.get(key).is_some_and(|entry| entry.pins > 0);
        if pinned {
            self.unlink(key);
        } else {
            self.remove(key);
        }
    }

    pub(crate) fn set_budget(&mut self, budget: ImageCacheBudget) {
        self.budget = budget;
        self.trim();
    }

    pub(crate) fn budget(&self) -> ImageCacheBudget {
        self.budget
    }

    pub(crate) fn stats(&self) -> ImageCacheStats {
        ImageCacheStats {
            entries: self.entries.len(),
            loading: self
                .entries
                .values()
                .filter(|entry| matches!(entry.state, EntryState::Loading))
                .count(),
            idle: self.idle.len(),
            decoded_bytes: self.decoded_bytes,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

/// The image cache of the current UI thread.
///
/// Every [`Image`](crate::Image) on a thread shares one cache. An image is
/// loaded once however many widgets show it, stays while any of them is on
/// screen, and is then kept within an [`ImageCacheBudget`] so that showing it
/// again is instant. This type only names the operations on that cache; it
/// holds nothing itself.
///
/// # Examples
///
/// ```
/// use aimer_image::{ImageCache, ImageCacheBudget};
///
/// // Keep at most 32 MiB of decoded pixels.
/// ImageCache::set_budget(ImageCacheBudget {
///     bytes: 32 * 1024 * 1024,
///     ..ImageCacheBudget::default()
/// });
/// assert_eq!(ImageCache::budget().bytes, 32 * 1024 * 1024);
/// ```
pub struct ImageCache {
    _private: (),
}

impl ImageCache {
    /// Replaces the budget for images nothing shows, releasing idle images at
    /// once if the new one is smaller.
    pub fn set_budget(budget: ImageCacheBudget) {
        Store::with(|store| store.set_budget(budget));
    }

    /// The current budget.
    pub fn budget() -> ImageCacheBudget {
        Store::with(|store| store.budget())
    }

    /// A snapshot of the cache's contents and counters.
    pub fn stats() -> ImageCacheStats {
        Store::with(|store| {
            store.drain();
            store.stats()
        })
    }

    /// Starts loading `source` at its own size, so that an image shown later
    /// appears without waiting. Does nothing when it is already cached.
    pub fn precache(ctx: &BuildContext, source: impl Into<ImageSource>) {
        let source = source.into();
        Store::with(|store| {
            let key = store.acquire(&source, Target::UNBOUNDED, ctx);
            store.release(key);
        });
    }

    /// Drops every cached decode of `source`, and for a network image its
    /// disk copy. Images showing it load it again.
    pub fn evict(source: &ImageSource) {
        Store::with(|store| store.evict(source));
        #[cfg(not(target_arch = "wasm32"))]
        if let crate::source::SourceKind::Network(request) = source.kind() {
            crate::disk::remove(request);
        }
    }

    /// Drops every cached decode. Images on screen load theirs again. The
    /// disk cache is kept; see [`ImageCache::clear_disk_cache`].
    pub fn clear() {
        Store::with(Store::clear);
    }

    /// Sets where downloaded network images are kept between runs, or turns
    /// the disk cache off with `None`.
    ///
    /// By default they are kept in the platform's cache directory for an app
    /// named after the executable, under `images`, within 256 MiB.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_disk_cache(config: Option<crate::DiskCacheConfig>) {
        crate::disk::configure(config);
    }

    /// Deletes every image in the disk cache.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn clear_disk_cache() {
        crate::disk::clear();
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
