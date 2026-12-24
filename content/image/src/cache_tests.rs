use std::sync::Arc;

use super::*;
use crate::decode::resource_from_rgba;

fn source(name: &str) -> ImageSource {
    ImageSource::network(format!("https://example.invalid/{name}.png"))
}

/// A finished decode of `width` x `height` pixels, `intrinsic` on its own.
fn decoded(width: u32, height: u32, intrinsic: (u32, u32)) -> Decoded {
    let rgba = vec![7_u8; (width * height * 4) as usize];
    Decoded {
        resource: resource_from_rgba(rgba, width, height, intrinsic.0, intrinsic.1).expect("sizes match"),
        animation: None,
    }
}

fn full(side: u32) -> LoadResult {
    Ok(decoded(side, side, (side, side)))
}

/// Pins a new or cached entry without starting any work.
fn acquire(store: &mut Store, source: &ImageSource, target: Target) -> SlotKey {
    store.acquire_with(source, target, |_| None)
}

fn small() -> Target {
    Target { width: 32, height: 32 }
}

fn large() -> Target {
    Target {
        width: 512,
        height: 512,
    }
}

fn is_loading(store: &mut Store, key: SlotKey) -> bool {
    matches!(store.view(key), View::Loading)
}

#[test]
fn a_second_request_joins_the_first_load() {
    let mut store = Store::new();
    let mut starts = 0;
    let first = store.acquire_with(&source("a"), small(), |_| {
        starts += 1;
        None
    });
    let second = store.acquire_with(&source("a"), small(), |_| {
        starts += 1;
        None
    });
    assert_eq!(first, second);
    assert_eq!(starts, 1);
    assert_eq!(store.stats().hits, 1);
    assert_eq!(store.stats().misses, 1);
}

#[test]
fn a_finished_load_is_seen_by_its_element() {
    let mut store = Store::new();
    let key = acquire(&mut store, &source("a"), small());
    assert!(is_loading(&mut store, key));
    store.complete(key, full(4));
    assert!(matches!(store.view(key), View::Ready(_)));
    assert_eq!(store.stats().decoded_bytes, 4 * 4 * 4);
}

#[test]
fn a_load_that_finishes_at_once_is_ready_on_return() {
    let mut store = Store::new();
    let key = store.acquire_with(&source("a"), small(), |_| Some(full(2)));
    assert!(matches!(store.view(key), View::Ready(_)));
}

#[test]
fn results_posted_from_another_thread_arrive_through_the_mailbox() {
    let mut store = Store::new();
    let key = acquire(&mut store, &source("mailbox"), small());
    let before = epoch();
    std::thread::spawn(move || post(key, full(1)))
        .join()
        .expect("the posting thread ends");
    assert!(epoch() > before, "posting tells elements to look again");
    assert!(matches!(store.view(key), View::Ready(_)));
}

/// Regression: many images finishing in one frame must each reach their
/// element. The old cache evicted finished loads that other lookups had made
/// look idle before their element claimed them, and the images loaded again
/// forever.
#[test]
fn finished_loads_survive_until_their_elements_claim_them() {
    let mut store = Store::new();
    store.set_budget(ImageCacheBudget {
        bytes: 0,
        idle_entries: 0,
    });
    let sources: Vec<ImageSource> = (0..512).map(|index| source(&format!("burst-{index}"))).collect();
    let keys: Vec<SlotKey> = sources
        .iter()
        .map(|source| acquire(&mut store, source, small()))
        .collect();
    for key in &keys {
        store.complete(*key, full(2));
    }
    for key in &keys {
        assert!(matches!(store.view(*key), View::Ready(_)));
    }
    assert_eq!(store.stats().misses, 512);
}

#[test]
fn shown_images_are_never_evicted_by_the_budget() {
    let mut store = Store::new();
    store.set_budget(ImageCacheBudget {
        bytes: 1,
        idle_entries: 0,
    });
    let key = acquire(&mut store, &source("shown"), small());
    store.complete(key, full(64));
    for index in 0..100 {
        let other = acquire(&mut store, &source(&format!("other-{index}")), small());
        store.complete(other, full(64));
        store.release(other);
    }
    assert!(matches!(store.view(key), View::Ready(_)));
    assert_eq!(store.stats().entries, 1);
}

#[test]
fn idle_images_are_released_least_recently_shown_first() {
    let mut store = Store::new();
    // Room for two 8x8 images.
    store.set_budget(ImageCacheBudget {
        bytes: 2 * 8 * 8 * 4,
        idle_entries: 100,
    });
    for name in ["a", "b", "c"] {
        let key = acquire(&mut store, &source(name), small());
        store.complete(key, full(8));
        store.release(key);
    }
    let starts = std::cell::Cell::new(0);
    let probe = |store: &mut Store, name: &str| {
        let key = store.acquire_with(&source(name), small(), |_| {
            starts.set(starts.get() + 1);
            None
        });
        store.release(key);
    };
    probe(&mut store, "b");
    probe(&mut store, "c");
    assert_eq!(starts.get(), 0, "the two newest stayed");
    probe(&mut store, "a");
    assert_eq!(starts.get(), 1, "the oldest was released");
    assert_eq!(store.stats().evictions, 1);
}

#[test]
fn the_idle_entry_limit_bounds_failures_too() {
    let mut store = Store::new();
    store.set_budget(ImageCacheBudget {
        bytes: usize::MAX,
        idle_entries: 3,
    });
    for index in 0..10 {
        let key = store.acquire_with(&source(&format!("missing-{index}")), small(), |_| {
            Some(Err(Arc::from("not found")))
        });
        store.release(key);
    }
    assert_eq!(store.stats().entries, 3);
    assert_eq!(store.stats().idle, 3);
}

#[test]
fn a_failure_serves_every_size_so_a_missing_file_is_not_retried_per_size() {
    let mut store = Store::new();
    let key = store.acquire_with(&source("missing"), small(), |_| Some(Err(Arc::from("gone"))));
    let mut starts = 0;
    let other = store.acquire_with(&source("missing"), large(), |_| {
        starts += 1;
        None
    });
    assert_eq!(key, other);
    assert_eq!(starts, 0);
    assert!(matches!(store.view(other), View::Failed(reason) if &*reason == "gone"));
}

#[test]
fn a_larger_box_loads_a_larger_variant_and_a_smaller_box_reuses_it() {
    let mut store = Store::new();
    let small_key = acquire(&mut store, &source("photo"), small());
    store.complete(small_key, Ok(decoded(32, 24, (400, 300))));
    let large_key = acquire(&mut store, &source("photo"), large());
    assert_ne!(small_key, large_key, "a 32 px decode cannot serve 512 px");
    store.complete(large_key, Ok(decoded(400, 300, (400, 300))));

    // Both are cached; a small request may use either.
    let again = acquire(&mut store, &source("photo"), small());
    assert!(again == small_key || again == large_key);
    // A full-detail decode serves any size, however large.
    let huge = acquire(
        &mut store,
        &source("photo"),
        Target {
            width: 4096,
            height: 4096,
        },
    );
    assert_eq!(huge, large_key);
}

#[test]
fn a_settled_lookup_pins_the_most_detailed_decode_and_never_loads() {
    let mut store = Store::new();
    assert_eq!(store.acquire_settled(&source("photo")), None, "nothing cached");
    let loading = acquire(&mut store, &source("photo"), small());
    assert_eq!(
        store.acquire_settled(&source("photo")),
        None,
        "a load still running is not settled"
    );
    store.complete(loading, Ok(decoded(32, 24, (400, 300))));
    let large_key = acquire(&mut store, &source("photo"), large());
    store.complete(large_key, Ok(decoded(400, 300, (400, 300))));
    store.release(loading);
    store.release(large_key);

    let pinned = store.acquire_settled(&source("photo")).expect("two decodes are cached");
    assert_eq!(pinned, large_key, "the most detailed decode is preferred");
    assert_eq!(store.stats().idle, 1, "the pinned decode is no longer idle");
    assert_eq!(store.stats().loading, 0, "the lookup started nothing");
}

#[test]
fn a_settled_lookup_finds_a_failure() {
    let mut store = Store::new();
    let failed = store.acquire_with(&source("missing"), small(), |_| Some(Err(Arc::from("gone"))));
    store.release(failed);
    assert_eq!(store.acquire_settled(&source("missing")), Some(failed));
}

#[test]
fn a_loading_variant_that_will_serve_is_joined() {
    let mut store = Store::new();
    let large_key = acquire(&mut store, &source("photo"), large());
    let small_key = acquire(&mut store, &source("photo"), small());
    assert_eq!(large_key, small_key);
}

#[test]
fn evicting_a_source_releases_idle_copies_and_unlinks_shown_ones() {
    let mut store = Store::new();
    let shown = acquire(&mut store, &source("a"), small());
    // Reduced, so it cannot serve the large request below.
    store.complete(shown, Ok(decoded(4, 4, (64, 64))));
    let idle = acquire(&mut store, &source("a"), large());
    assert_ne!(shown, idle);
    store.complete(idle, Ok(decoded(8, 8, (16, 16))));
    store.release(idle);

    store.evict(&source("a"));
    assert!(matches!(store.view(shown), View::Unlinked));
    assert!(store.entries.get(idle).is_none());

    // A new request loads again instead of finding the evicted copy.
    let mut starts = 0;
    let fresh = store.acquire_with(&source("a"), small(), |_| {
        starts += 1;
        None
    });
    assert_eq!(starts, 1);
    assert_ne!(fresh, shown);

    // The old copy goes once its element lets go.
    store.release(shown);
    assert!(store.entries.get(shown).is_none());
    assert_eq!(store.stats().decoded_bytes, 0);
}

#[test]
fn evicting_one_variant_keeps_the_chain_of_the_others() {
    let mut store = Store::new();
    let first = acquire(&mut store, &source("a"), small());
    let second = acquire(&mut store, &source("a"), large());
    let third = acquire(
        &mut store,
        &source("a"),
        Target {
            width: 2048,
            height: 2048,
        },
    );
    // `second` sits in the middle of the chain.
    store.complete(second, Ok(decoded(8, 8, (999, 999))));
    store.release(second);
    store.set_budget(ImageCacheBudget {
        bytes: usize::MAX,
        idle_entries: 0,
    });
    assert!(store.entries.get(second).is_none());
    let mut chain = Vec::new();
    let mut cursor = store.heads.get(&source("a").key()).copied();
    while let Some(key) = cursor {
        chain.push(key);
        cursor = store.entries.get(key).expect("live").next_variant;
    }
    assert_eq!(chain, vec![third, first]);
}

#[test]
fn clearing_releases_everything_idle_and_frees_shown_images_later() {
    let mut store = Store::new();
    let shown = acquire(&mut store, &source("a"), small());
    store.complete(shown, full(4));
    for name in ["b", "c"] {
        let key = acquire(&mut store, &source(name), small());
        store.complete(key, full(4));
        store.release(key);
    }
    store.clear();
    assert_eq!(store.stats().entries, 1);
    assert!(matches!(store.view(shown), View::Unlinked));
    store.release(shown);
    assert_eq!(
        store.stats(),
        ImageCacheStats {
            hits: 0,
            misses: 3,
            evictions: 0,
            ..ImageCacheStats::default()
        }
    );
}

#[test]
fn a_load_evicted_before_it_finishes_drops_its_result() {
    let mut store = Store::new();
    let key = acquire(&mut store, &source("a"), small());
    store.release(key);
    store.evict(&source("a"));
    store.complete(key, full(4));
    assert_eq!(store.stats().entries, 0);
    assert_eq!(store.stats().decoded_bytes, 0);
}

#[test]
fn a_precached_load_becomes_idle_when_it_finishes() {
    let mut store = Store::new();
    let key = acquire(&mut store, &source("a"), Target::UNBOUNDED);
    store.release(key);
    assert_eq!(store.stats().idle, 0, "a load in flight is not idle");
    store.complete(key, full(4));
    assert_eq!(store.stats().idle, 1);
}

#[test]
fn equal_keys_of_different_sources_never_share_an_entry() {
    // Two sources cannot be forced onto one hash, but the chain walk compares
    // sources: different sources at the same key would each get their own.
    let mut store = Store::new();
    let a = acquire(&mut store, &source("a"), small());
    let b = acquire(&mut store, &source("b"), small());
    assert_ne!(a, b);
}
