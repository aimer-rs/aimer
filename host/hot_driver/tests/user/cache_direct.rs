//! Calls library functions directly, so they are cached without an entry point. See `shared_cache` in xtask.
pub fn run() -> u32 {
    let mut i = std::iter::repeat(1u32).take(3);
    i.next().unwrap() + i.size_hint().0 as u32
}
