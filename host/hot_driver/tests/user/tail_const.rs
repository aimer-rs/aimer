use mini::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });
fn log(s: String) {
    LOG.with(|l| l.borrow_mut().push(s))
}
/// Says when it is dropped, so a test can see each value go exactly once.
pub struct Noisy(pub &'static str);
impl Drop for Noisy {
    fn drop(&mut self) {
        log(format!("drop {}", self.0))
    }
}
pub struct Session {
    extra: u32,
    id: u32,
    lines: Vec<String>,
}
pub struct Shell {
    session: Rc<RefCell<Session>>,
    old: Noisy,
    presses: Rc<Cell<i32>>,
}
impl Shell {
    fn new() -> Shell {
        Shell {
            session: Rc::new(RefCell::new(Session {
                extra: 1,
                id: 7,
                lines: vec!["hello".into()],
            })),
            old: Noisy("old field"),
            presses: Rc::default(),
        }
    }
}
impl Widget for Shell {
    fn build(&mut self, _: &Ctx<'_>) -> Node {
        let (session, presses) = (self.session.clone(), self.presses.clone());
        let s = self.session.borrow();
        Node::Column(vec![
            Node::Text(format!("session {} has {:?}", s.id, s.lines)),
            Node::Button {
                label: "+".into(),
                on_press: Box::new(move || {
                    presses.set(presses.get() + 1);
                    session
                        .borrow_mut()
                        .lines
                        .push(format!("press {}", presses.get()))
                }),
            },
        ])
    }
    fn name(&self) -> String {
        "Shell".into()
    }
}
pub fn start() -> App {
    App::new(Shell::new())
}
/// Shells made now, moved around, and dropped.
pub fn fresh() -> String {
    let mut v: Vec<Option<Shell>> = vec![None, Some(Shell::new())];
    v.swap(0, 1);
    let s = v.remove(0).unwrap();
    let n = s.session.borrow().lines.len();
    drop(s);
    format!("fresh {n}")
}
pub fn logged() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()).join(", "))
}
pub const EMPTY: Session = Session {
    extra: 41,
    id: 1,
    lines: Vec::new(),
};
pub fn constant() -> u32 {
    let s = EMPTY;
    s.extra + s.id
}
