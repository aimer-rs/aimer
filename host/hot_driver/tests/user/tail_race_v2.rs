use std::sync::{Arc, Mutex, OnceLock};
pub struct Shared {
    n: Mutex<u64>,
    extra: Mutex<Vec<u64>>,
}
static S: OnceLock<Mutex<Vec<Arc<Shared>>>> = OnceLock::new();
pub fn make() -> u32 {
    let v = (0..200)
        .map(|_| {
            Arc::new(Shared {
                n: Mutex::new(0),
                extra: Mutex::default(),
            })
        })
        .collect();
    let _ = S.set(Mutex::new(v));
    0
}
pub fn race() -> String {
    let v = S.get().unwrap().lock().unwrap().clone();
    let t: Vec<_> = (0..8u64)
        .map(|i| {
            let v = v.clone();
            std::thread::spawn(move || {
                for s in &v {
                    s.extra.lock().unwrap().push(i);
                    *s.n.lock().unwrap() += 1
                }
            })
        })
        .collect();
    for t in t {
        t.join().unwrap()
    }
    let bad = v
        .iter()
        .filter(|s| s.extra.lock().unwrap().len() != 8 || *s.n.lock().unwrap() != 8)
        .count();
    format!("{} values, {bad} lost an update", v.len())
}
