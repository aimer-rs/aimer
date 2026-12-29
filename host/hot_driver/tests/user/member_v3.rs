//! A workspace crate the app uses. Everything here has to be interpreted, private and not generic as most of it is.
use mini::*;
use std::cell::{Cell, RefCell};
use std::task::Poll;

pub struct Place {
    pub name: &'static str,
    pub at: (u32, u32),
    pub floor: u32,
}
pub static HOME: Place = Place { name: "home", at: (3, 4), floor: 7 };
const SCALE: u32 = 100;
thread_local!(static PRESSED: Cell<u32> = const { Cell::new(0) });

pub trait Label {
    fn text(&self, n: u32) -> String;
}
struct Plain;
impl Label for Plain {
    fn text(&self, n: u32) -> String {
        format!("{} {}", word(), n * SCALE)
    }
}
pub fn label() -> Box<dyn Label> {
    Box::new(Plain)
}
#[inline(always)]
fn word() -> &'static str {
    "two"
}
pub struct Counter {
    pub count: u32,
}
impl Widget for Counter {
    fn build(&mut self, _: &Ctx<'_>) -> Node {
        let (by, seen) = (self.count, RefCell::new(0));
        Node::Button {
            label: format!("{} pressed {} at {:?}", word(), PRESSED.get(), (HOME.at, HOME.floor)),
            on_press: Box::new(move || {
                *seen.borrow_mut() += by;
                PRESSED.set(PRESSED.get() + *seen.borrow())
            }),
        }
    }
}
pub async fn later(n: u32) -> u32 {
    let first = async { n + 2 }.await;
    std::future::ready(first).await * SCALE
}
pub fn twice<T: Clone>(x: &T) -> (T, T) {
    note();
    (x.clone(), x.clone())
}
fn note() {
    PRESSED.set(PRESSED.get() + 0)
}
pub fn fails() -> u32 {
    let none: Option<u32> = None;
    none.expect("no number")
}
pub fn count() -> u32 {
    member_deep::count()
}
async fn pause() {
    let mut first = true;
    std::future::poll_fn(move |_| if std::mem::take(&mut first) { Poll::Pending } else { Poll::Ready(()) }).await
}
async fn slower(n: u32) -> u32 {
    let (text, many) = (String::from("22"), vec![n; 9]);
    pause().await;
    text.len() as u32 * 1000 + many.len() as u32
}
pub async fn slow(n: u32) -> u32 {
    slower(n).await
}
