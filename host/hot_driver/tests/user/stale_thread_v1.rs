use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};
pub struct Item {
    id: u32,
    label: String,
}
static STOP: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static ROUNDS: AtomicUsize = AtomicUsize::new(0);
static LAST: Mutex<String> = Mutex::new(String::new());
fn make(id: u32) -> Item {
    Item {
        id,
        label: format!("label {id}"),
    }
}
fn busy() {
    while !STOP.load(SeqCst) {
        let s = make(3);
        *LAST.lock().unwrap() = format!("{} {}", s.id, s.label);
        ROUNDS.fetch_add(1, SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(1))
    }
    DONE.store(true, SeqCst)
}
pub fn begin() -> u32 {
    std::thread::spawn(busy);
    while ROUNDS.load(SeqCst) == 0 {
        std::thread::yield_now()
    }
    0
}
pub fn end() -> String {
    STOP.store(true, SeqCst);
    while !DONE.load(SeqCst) {
        std::thread::yield_now()
    }
    LAST.lock().unwrap().clone()
}
pub fn now() -> String {
    let s = make(4);
    format!("{} {}", s.id, s.label)
}
