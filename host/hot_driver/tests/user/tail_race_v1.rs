use std::sync::{Arc, Mutex, OnceLock};
pub struct Shared {
    n: Mutex<u64>,
}
static S: OnceLock<Mutex<Vec<Arc<Shared>>>> = OnceLock::new();
pub fn make() -> u32 {
    let v = (0..200)
        .map(|_| Arc::new(Shared { n: Mutex::new(0) }))
        .collect();
    let _ = S.set(Mutex::new(v));
    0
}
pub fn race() -> String {
    "not patched".into()
}
