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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mode {
    Day,
    Night,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Dot(u8),
    Line(u16, u16),
}
#[derive(Debug, Clone)]
pub enum Msg {
    Text(String),
    Quit,
}
pub enum Owner {
    Only(Noisy),
}
const DEFAULT: Mode = Mode::Night;
static TABLE: [(u8, Option<Mode>); 3] = [(1, Some(Mode::Night)), (2, None), (3, Some(Mode::Day))];
pub struct W {
    mode: Mode,
    was: Option<Mode>,
    shape: Shape,
    log: Vec<Msg>,
    owner: Rc<Owner>,
}
fn table() -> String {
    TABLE
        .iter()
        .map(|(n, m)| format!("{n}{m:?}"))
        .collect::<Vec<_>>()
        .join(" ")
}
fn owner(o: &Owner) -> &str {
    match o {
        Owner::Only(n) => n.0,
    }
}
impl Widget for W {
    fn build(&mut self, _: &Ctx<'_>) -> Node {
        let night = self.mode == Mode::Night;
        let same = self.mode == DEFAULT;
        let order = Mode::Day < self.mode;
        let borrowed: &'static Mode = &Mode::Night;
        self.log.push(Msg::Text(format!("n{}", self.log.len())));
        Node::Text(format!(
            "{:?}={} was {:?} night {night} default {same} after-day {order} {borrowed:?} | {:?} | {:?} | {} | {}",
            self.mode,
            self.mode as u8,
            self.was,
            self.shape,
            self.log,
            owner(&self.owner),
            table()
        ))
    }
}
pub fn start() -> App {
    App::new(W {
        mode: Mode::Night,
        was: Some(Mode::Day),
        shape: Shape::Line(3, 4),
        log: vec![Msg::Quit],
        owner: Rc::new(Owner::Only(Noisy("only"))),
    })
}
pub fn size() -> usize {
    std::mem::size_of::<Mode>()
}
