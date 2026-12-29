//! A workspace crate that the app only reaches through another one.
use std::sync::atomic::{AtomicU32, Ordering};

static CALLS: AtomicU32 = AtomicU32::new(0);
fn step() -> u32 {
    1
}
pub fn count() -> u32 {
    CALLS.fetch_add(step(), Ordering::Relaxed) + step()
}
