# aimer_image

The `Image` widget and the image cache.

```rust
use aimer_image::Image;
use aimer_style::BoxFit;

let photo = Image::file("photos/beach.jpg").width(320.0).height(180.0).fit(BoxFit::Cover);
let avatar = Image::network("https://example.com/avatar.png").width(48.0).height(48.0);
let logo = Image::asset("assets/logo.png");
# let _ = (photo, avatar, logo);
```

## Sources

An [`ImageSource`] names a file, a bundled asset (`aimer.toml` `[assets]`), a
URL with optional request headers, encoded bytes in memory, or decoded RGBA
pixels. Sources are cheap to clone and carry a precomputed cache key.

## The cache

Every image on a UI thread goes through one [`ImageCache`]:

- one load per source, however many widgets show it;
- an image stays while any widget shows it, and is then kept within an
  [`ImageCacheBudget`], least recently shown released first;
- images are decoded no larger than their box needs ([`DecodeSize`]), and a
  more detailed decode serves every smaller box;
- a frame costs a settled image one atomic load: elements look at the cache
  only when a load finished or something was evicted;
- on native targets, downloaded network images are kept on disk between runs
  ([`DiskCacheConfig`]).

Reading, downloading and decoding run off the frame: on Venus worker threads
natively, and through the browser's fetch and decoder on the web.
