//! What the UI thread says about the app for an inspector to read.
//!
//! The process's own memory and CPU time are read by whoever answers the
//! inspector; this holds what only the UI thread knows. It is written while an
//! inspector is connected.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub use aimer_inspect::Vitals;

/// `u64::MAX` until it is known.
static HEAP: AtomicU64 = AtomicU64::new(u64::MAX);
static FACTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Says how much the widget tree has mapped.
#[inline]
pub fn set_heap(bytes: usize) {
    HEAP.store(bytes as u64, Ordering::Relaxed);
}

/// Replaces what the app says about itself, in the order to show it.
pub fn set_facts(facts: Vec<(String, String)>) {
    *FACTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = facts;
}

/// What was last said; the process's numbers are left out.
pub fn said() -> Vitals {
    Vitals {
        heap: Some(HEAP.load(Ordering::Relaxed)).filter(|&heap| heap != u64::MAX),
        facts: FACTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone(),
        ..Vitals::default()
    }
}
