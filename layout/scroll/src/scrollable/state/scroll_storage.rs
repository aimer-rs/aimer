//! Keyed scroll-offset store — the Flutter `PageStorage` equivalent.
//!
//! Reconciliation (`adopt_scroll_state`) only carries a scroll position when
//! the old element still exists to copy from. A *full teardown* — a swapped
//! tab, an `if/else` branch, a list item that unmounts — has no old element, so
//! on the next build the `Scrollable` would re-seed from
//! `ScrollBehavior::scroll_offset` (usually the top). Flutter solves this by
//! writing the offset into a `PageStorageBucket` that lives outside the widget
//! subtree; this store plays the same role, keyed by a `Scrollable`'s explicit
//! `storage_key`.
//!
//! Offsets are kept in *logical* (unscaled) pixels, mirroring
//! `ScrollBehavior::scroll_offset`, so the saved value survives a DPI/scale
//! change between teardown and re-creation.
//!
//! Alongside the offset the store keeps the item of the content the viewport
//! began in, and the offset it was seen at. A list built again predicts the
//! extent of the rows it has not painted, so the same offset can fall in another
//! row; the item cannot. It is only used while the offset it was seen at is
//! still the one stored.
//!
//! ponytail: the render pipeline is single-threaded, so this is a
//! `thread_local` map with no lock. Entries are never evicted, so an app that
//! churns through unbounded unique `storage_key`s grows this map without limit.
//! Upgrade path: evict on an explicit dispose hook, or cap it with an LRU.

use aimer_attribute::position::Vec2d;
use aimer_widget::{AnchorItem, Key};
use hashbrown::HashMap;
use std::cell::RefCell;

#[derive(Clone, Copy)]
struct Stored {
    offset: Vec2d,
    /// The item the viewport began in, in logical pixels, and the logical offset
    /// it was seen at.
    item: Option<(AnchorItem, Vec2d)>,
}

aimer_tls::thread_local! {
    static SCROLL_OFFSETS: RefCell<HashMap<Key, Stored>> = RefCell::new(HashMap::new());
}

/// Save a scrollable's live *logical* (unscaled) offset under its storage key.
pub(crate) fn save_offset(key: &Key, logical_offset: Vec2d) {
    SCROLL_OFFSETS.with(|m| {
        let mut m = m.borrow_mut();
        match m.get_mut(key) {
            Some(stored) => stored.offset = logical_offset,
            None => {
                m.insert(
                    key.clone(),
                    Stored {
                        offset: logical_offset,
                        item: None,
                    },
                );
            }
        }
    });
}

/// Save the item a scrollable began in, `into` in logical pixels, seen at the
/// logical offset `at`.
pub(crate) fn save_item(key: &Key, item: AnchorItem, at: Vec2d) {
    SCROLL_OFFSETS.with(|m| {
        let mut m = m.borrow_mut();
        match m.get_mut(key) {
            Some(stored) => stored.item = Some((item, at)),
            None => {
                m.insert(
                    key.clone(),
                    Stored {
                        offset: at,
                        item: Some((item, at)),
                    },
                );
            }
        }
    });
}

/// Read the last saved logical offset for a storage key, if one was stored.
pub(crate) fn read_offset(key: &Key) -> Option<Vec2d> {
    SCROLL_OFFSETS.with(|m| m.borrow().get(key).map(|stored| stored.offset))
}

/// Read the item a scrollable began in, `into` in logical pixels, if it was
/// seen at the offset stored now.
pub(crate) fn read_item(key: &Key) -> Option<AnchorItem> {
    SCROLL_OFFSETS.with(|m| {
        let stored = *m.borrow().get(key)?;
        let (item, at) = stored.item?;
        let same = (at.x - stored.offset.x).abs() < 0.5 && (at.y - stored.offset.y).abs() < 0.5;
        same.then_some(item)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Teardown-survival contract: an offset saved under a key is read back for a
    // fresh Scrollable with the same key, while an unknown key restores nothing
    // (so it falls back to the declared scroll_behavior offset).
    #[test]
    fn save_then_read_round_trips() {
        let key = Key::Value("list-a".into());
        assert!(read_offset(&key).is_none(), "unknown key restores nothing");

        save_offset(&key, Vec2d { x: 0.0, y: 240.0 });
        let restored = read_offset(&key).expect("saved offset restores");
        assert_eq!(restored.y, 240.0);

        // A later save overwrites (the store always holds the latest position).
        save_offset(&key, Vec2d { x: 0.0, y: 55.0 });
        assert_eq!(read_offset(&key).expect("latest offset restores").y, 55.0);

        // A different key is independent.
        assert!(read_offset(&Key::Value("list-b".into())).is_none());
    }

    // The item is only good for the offset it was seen at: once the offset is
    // saved somewhere else without a new item, restoring falls back to pixels.
    #[test]
    fn an_item_restores_only_with_the_offset_it_was_seen_at() {
        let key = Key::Value("list-items".into());
        let item = AnchorItem { index: 12, into: 30.0 };
        save_offset(&key, Vec2d { x: 0.0, y: -900.0 });
        save_item(&key, item, Vec2d { x: 0.0, y: -900.0 });
        assert_eq!(read_item(&key), Some(item));

        save_offset(&key, Vec2d { x: 0.0, y: -950.0 });
        assert_eq!(read_item(&key), None, "seen at another offset");
        assert_eq!(read_offset(&key).expect("offset kept").y, -950.0);

        save_item(&key, item, Vec2d { x: 0.0, y: -950.0 });
        assert_eq!(read_item(&key), Some(item));
    }
}
