# aimer_simd

Vector kernels for Aimer's hot paths: scanning bytes, summing glyph advances, blending and downscaling pixels, and
finding which rectangle is under the pointer. NEON on `aarch64`, SSE2 on `x86_64`, and a scalar form elsewhere or with
the `force-scalar` feature.

## Build it optimized, in debug builds too

An application needs these lines in the `Cargo.toml` at its workspace root:

```toml
[profile.dev.package.aimer_simd]
opt-level = 3
```

Cargo reads profiles from the workspace root only, so a library cannot set this for the applications that use it. This
repository sets it for itself, and `aimer create` and `aimer init` write it for new applications.

Without it the program is still correct, but much slower. The kernels call a small function for every vector, and
unoptimized those calls are not inlined. Looking up the pointer among event targets, debug build on an Apple M4:

| Targets | Optimized | Unoptimized |
|--------:|----------:|------------:|
|      60 |   0.13 µs |      2.0 µs |
|     500 |   0.15 µs |      6.8 µs |
|   5,000 |   0.86 µs |       61 µs |

A kernel that applications should get optimized must not be generic or `#[inline]`: either one moves its code into the
calling crate, which is compiled with that crate's settings.
