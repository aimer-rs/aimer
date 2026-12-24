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
    scroll: u64,
    id: u32,
    lines: Vec<String>,
}
#[derive(Default)]
pub struct Zoom {
    level: Option<Box<i32>>,
    note: Option<Noisy>,
}
impl Zoom {
    fn up(&mut self) -> i32 {
        let n = self.level.as_deref().copied().unwrap_or(100) + 10;
        self.level = Some(Box::new(n));
        if self.note.is_none() {
            self.note = Some(Noisy("zoom"))
        }
        n
    }
}
pub struct Shell {
    zoom: Zoom,
    title: Vec<u8>,
    theme: String,
    session: Rc<RefCell<Session>>,
    presses: Rc<Cell<i32>>,
}
impl Shell {
    fn new() -> Shell {
        Shell {
            zoom: Zoom {
                level: Some(Box::new(500)),
                note: Some(Noisy("fresh zoom")),
            },
            title: vec![3],
            theme: "dark".into(),
            session: Rc::new(RefCell::new(Session {
                scroll: 9,
                id: 7,
                lines: vec!["hello".into()],
            })),
            presses: Rc::default(),
        }
    }
}
impl Widget for Shell {
    fn build(&mut self, _: &Ctx<'_>) -> Node {
        let (session, presses) = (self.session.clone(), self.presses.clone());
        let zoom = self.zoom.up();
        self.title.push(1);
        self.theme.push('~');
        let s = self.session.borrow();
        Node::Column(vec![
            Node::Text(format!(
                "session {} has {:?} zoom {zoom} title {:?} theme {:?} scroll {}",
                s.id, s.lines, self.title, self.theme, s.scroll
            )),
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
