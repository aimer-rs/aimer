# aimer_alloc

Allocators and collections for the framework, built on the standard library's `Allocator` trait.

## Allocators

- `Tracked<T, A>` counts the live bytes and blocks that go through it, under the tag `T`.
- `Arena<A>` hands out blocks from large chunks, which are freed together.

Of `std`'s types, `Vec` and `Box` take an allocator on stable Rust: `String`, its `HashMap` and `Rc`
do not, and GPU textures are not heap memory. What is counted is what was moved into containers that
take one, which the collections below all do.

```rust
use aimer_alloc::{CollectTracked, TextLayoutMemory, TrackedVec, usage};

let widths: TrackedVec<f32, TextLayoutMemory> = (0..64).map(|n| n as f32).collect_tracked();
assert!(usage::<TextLayoutMemory>().bytes >= widths.capacity() * size_of::<f32>());
```

## Collections

All of them take an allocator, so they can be counted with `Tracked` or placed in an `Arena`.

| Type                          | What it is                                                                                                    |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------- |
| `Vector<T>`                   | A growable array that reads as a slice.                                                                       |
| `HashMap<K, V>`, `HashSet<T>` | A table that probes linearly. Removal leaves no tombstones. Each table keeps its keys in an order of its own. |
| `SlotMap<T>`                  | Values found by a `SlotKey` that goes stale on removal.                                                       |
| `SentinelList<T>`             | A linked list in one buffer, linked by number through a sentinel node.                                        |
| `LruVec<T>`                   | At most N values, evicting the least recently used.                                                           |
| `CachePool<K, V>`             | A cache bounded by a budget of bytes, which entries used once cannot flush.                                   |
| `RingBuffer<T>`               | A fixed size queue that lets the oldest value go.                                                             |
| `BitSet`                      | Small numbers kept as bits.                                                                                   |

The hashed ones use `FastBuildHasher` unless given another. It does **not** resist keys chosen to
collide: for input a stranger controls, give `std`'s `RandomState`.

```rust
use aimer_alloc::{HashMap, LruVec};

let mut recent = LruVec::new(128);
let mut ids = HashMap::new();
let (id, evicted) = recent.push(("glyph", 12));
ids.insert("glyph", id);
if let Some((name, _)) = evicted {
    ids.remove(name);
}
assert_eq!(recent.get(ids["glyph"]), Some(&("glyph", 12)));
```

### Speed

The collections are meant for unoptimized builds, and are not faster than `std`'s everywhere.
`Vector::extend_from_slice` clones one value at a time; for `Copy` values call
`extend_from_copy_slice`. The timing harnesses are ignored tests:

```text
cargo test -p aimer_alloc --lib timing -- --ignored --nocapture --test-threads=1
```
