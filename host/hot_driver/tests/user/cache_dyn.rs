//! Reaches the same functions through a trait object, which needs their entry points. See `shared_cache` in xtask.
pub fn run() -> u32 {
    let mut i: Box<dyn Iterator<Item = u32>> = Box::new(std::iter::repeat(1u32).take(3));
    i.next().unwrap() + i.size_hint().0 as u32
}
