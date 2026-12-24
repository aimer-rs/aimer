use mini::*;
use std::{cell::RefCell, rc::Rc};
pub struct Item<T> {
    id: T,
}
thread_local!(static ITEMS: RefCell<Vec<Rc<Item<u32>>>> = const { RefCell::new(Vec::new()) });
fn newest() -> Option<Rc<Item<u32>>> {
    ITEMS.with(|v| v.borrow().last().cloned())
}
pub fn add() -> u32 {
    let id = ITEMS.with(|v| v.borrow().len() as u32);
    ITEMS.with(|v| v.borrow_mut().push(Rc::new(Item { id })));
    id
}
thread_local!(static SEEN: RefCell<String> = const { RefCell::new(String::new()) });
pub fn seen() -> String {
    SEEN.with(|s| s.borrow().clone())
}
struct W {
    extra: Rc<u32>,
}
impl Widget for W {
    fn build(&mut self, _: &Ctx<'_>) -> Node {
        let extra = self.extra.clone();
        let more = 5u64;
        Node::Button {
            label: "show".into(),
            on_press: Box::new(move || {
                let _ = (&extra, more);
                let t = match newest() {
                    Some(i) => format!("only {}", i.id),
                    None => String::new(),
                };
                SEEN.with(|s| *s.borrow_mut() = t)
            }),
        }
    }
}
pub fn start() -> App {
    App::new(W { extra: Rc::new(1) })
}
