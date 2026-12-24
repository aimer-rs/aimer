use mini::*;
use std::{cell::RefCell, rc::Rc};
thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });
pub struct Noisy(pub &'static str);
impl Drop for Noisy {
    fn drop(&mut self) {
        LOG.with(|l| l.borrow_mut().push(format!("drop {}", self.0)))
    }
}
pub fn logged() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()).join(", "))
}
pub enum Kind {
    A,
    C,
    B,
}
fn make(i: u32) -> Kind {
    if i == 0 { Kind::A } else { Kind::C }
}
pub fn work() -> String {
    let mut o = String::new();
    for i in 0..2 {
        if i == 1 {
            reload_point()
        }
        o.push_str(match make(i) {
            Kind::A => "a ",
            Kind::B => "b ",
            Kind::C => "c ",
        })
    }
    o
}
