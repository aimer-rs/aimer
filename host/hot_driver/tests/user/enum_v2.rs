use mini::*;
use std::{cell::RefCell, rc::Rc};
thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });
pub struct Noisy(pub &'static str);
impl std::fmt::Debug for Noisy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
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
    Dawn,
    Day,
    Dusk,
    Night,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Square(f32, f32),
    Dot(u8),
    Line(u16, u16),
}
#[derive(Debug, Clone)]
pub enum Msg {
    Big { at: [u64; 6], who: Rc<Noisy> },
    Text(String, u32),
    Image(String, u64),
    Quit,
}
pub enum Owner {
    Nobody,
    Only(Noisy),
    Two(Noisy, Noisy),
}
const DEFAULT: Mode = Mode::Night;
static TABLE2: [(u8, Option<Mode>); 4] = [
    (0, Some(Mode::Dusk)),
    (1, Some(Mode::Night)),
    (2, None),
    (3, Some(Mode::Day)),
];
pub struct W {
    mode: Mode,
    was: Option<Mode>,
    shape: Shape,
    log: Vec<Msg>,
    owner: Rc<Owner>,
}
fn table() -> String {
    TABLE2
        .iter()
        .map(|(n, m)| format!("{n}{m:?}"))
        .collect::<Vec<_>>()
        .join(" ")
}
fn owner(o: &Owner) -> &str {
    match o {
        Owner::Only(n) => n.0,
        Owner::Two(a, _) => a.0,
        Owner::Nobody => "nobody",
    }
}
impl Widget for W {
    fn build(&mut self, _: &Ctx<'_>) -> Node {
        if self.was == Some(Mode::Day) {
            self.was = Some(Mode::Dusk);
            self.shape = Shape::Square(1.5, 2.5)
        }
        let night = self.mode == Mode::Night;
        let same = self.mode == DEFAULT;
        let order = Mode::Day < self.mode;
        let borrowed: &'static Mode = &Mode::Night;
        self.log.push(if self.log.len() % 2 == 0 {
            Msg::Big {
                at: [self.log.len() as u64; 6],
                who: Rc::new(Noisy("big")),
            }
        } else {
            Msg::Text(format!("n{}", self.log.len()), 77)
        });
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
        owner: Rc::new(Owner::Two(Noisy("two"), Noisy("three"))),
    })
}
pub fn size() -> usize {
    std::mem::size_of::<Mode>()
}
