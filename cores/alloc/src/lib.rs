#![doc = include_str!("../README.md")]

mod arena;
pub mod collections;
mod tracked;

pub use crate::arena::Arena;
pub use crate::collections::{
    BitSet, CachePool, FastBuildHasher, HashMap, HashSet, LruVec, NodeId, RingBuffer, SentinelList, SlotKey,
    SlotMap, Vector,
};
pub use crate::tracked::{
    CollectTracked, Counters, MemoryTag, Tracked, TrackedBox, TrackedVec, Usage, release, track,
    usage,
};

memory_tag! {
    /// Laid out text: lines, clusters, fragments and grapheme boxes.
    pub TextLayoutMemory = "text layout";
}

memory_tag! {
    /// Shaped text: the clusters and glyphs of a run before it is laid out.
    pub ShapingMemory = "text shaping";
}

memory_tag! {
    /// The chunks that arenas take their blocks from.
    pub ArenaMemory = "arena";
}

/// The vector of a text layout, counted under [`TextLayoutMemory`]. Make one with [`track`] or
/// [`collect_tracked`](CollectTracked::collect_tracked).
pub type LayoutVec<T> = TrackedVec<T, TextLayoutMemory>;

/// The vector of a shaped text, counted under [`ShapingMemory`].
pub type ShapingVec<T> = TrackedVec<T, ShapingMemory>;

/// What each of the built-in tags holds now, with its name.
pub fn report() -> [(&'static str, Usage); 3] {
    [
        (TextLayoutMemory::NAME, usage::<TextLayoutMemory>()),
        (ShapingMemory::NAME, usage::<ShapingMemory>()),
        (ArenaMemory::NAME, usage::<ArenaMemory>()),
    ]
}
