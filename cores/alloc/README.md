# aimer_alloc

Allocators for the framework, built on the standard library's `Allocator` trait.

- `Tracked<T, A>` counts the live bytes and blocks that go through it, under the tag `T`.
- `Arena<A>` hands out blocks from large chunks, which are freed together.

Only `Vec` and `Box` take an allocator on stable Rust: `String`, `HashMap` and `Rc` do not, and
GPU textures are not heap memory. What is counted is what was moved into these containers.

```rust
use aimer_alloc::{CollectTracked, TextLayoutMemory, TrackedVec, usage};

let widths: TrackedVec<f32, TextLayoutMemory> = (0..64).map(|n| n as f32).collect_tracked();
assert!(usage::<TextLayoutMemory>().bytes >= widths.capacity() * size_of::<f32>());
```
