use mini::{App, Ctx, Node as Node_, Widget};
use std::{cell::RefCell, fmt::Debug, rc::Rc};
thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });
pub struct Noisy(pub &'static str);
impl Drop for Noisy {
    fn drop(&mut self) {
        LOG.with(|l| l.borrow_mut().push(format!("drop {}", self.0)))
    }
}
impl Debug for Noisy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
pub fn logged() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()).join(", "))
}

pub struct Panel<T> {
    title: Noisy,
    child: T,
}
impl<T: Debug> Panel<T> {
    fn show(&mut self) -> String {
        format!("[{:?}: {:?}]", self.title, self.child)
    }
}
/// Holds a closure, whose type rustc names after its line.
pub struct Lazy<F> {
    make: F,
    n: u32,
}
impl<F: Fn(u32) -> String> Lazy<F> {
    fn show(&mut self) -> String {
        self.n += 1;
        (self.make)(self.n)
    }
}
/// One closure in the source, but a different type for each `T`.
fn lazy<T: Debug + 'static>(t: T) -> Lazy<impl Fn(u32) -> String> {
    Lazy {
        make: move |n| format!("{t:?}x{n}"),
        n: 0,
    }
}
pub enum Load<T, E> {
    Idle,
    Done(T),
    Failed(E),
}
impl<T: Debug, E: Debug> Load<T, E> {
    fn show(&self) -> String {
        match self {
            Load::Idle => "idle".into(),
            Load::Done(t) => format!("done {t:?}"),
            Load::Failed(e) => format!("failed {e:?}"),
        }
    }
}
/// A field whose type is found through a trait.
pub struct Cursor<I: Iterator> {
    it: I,
    last: Option<I::Item>,
}
impl<I: Iterator> Cursor<I>
where
    I::Item: Debug + Clone,
{
    fn show(&mut self) -> String {
        self.last = self.it.next();
        format!("{:?}", self.last)
    }
}
/// The same struct seen with and without its size.
pub struct Node<T: ?Sized> {
    id: u32,
    value: T,
}
trait Speak {
    fn speak(&self) -> String;
}
impl Speak for Noisy {
    fn speak(&self) -> String {
        format!("I am {}", self.0)
    }
}
struct Borrowed<'a, T> {
    it: &'a T,
    n: u8,
}

pub struct W<A, B> {
    a: Panel<Noisy>,
    b: Panel<Vec<u32>>,
    x: Lazy<A>,
    y: Lazy<B>,
    loads: Vec<Load<Rc<str>, Noisy>>,
    other: Load<u8, ()>,
    cursor: Cursor<std::ops::Range<i64>>,
    node: Rc<Node<dyn Speak>>,
}
impl<A: Fn(u32) -> String, B: Fn(u32) -> String> Widget for W<A, B> {
    fn build(&mut self, _: &Ctx<'_>) -> Node_ {
        let b = Borrowed { it: &self.b, n: 5 };
        let borrowed = format!("{}{}", b.it.child.len(), b.n);
        self.loads
            .push(Load::Done(format!("d{}", self.loads.len()).into()));
        let loads: Vec<String> = self.loads.iter().map(|l| l.show()).collect();
        Node_::Text(format!(
            "{} {} | {} {} | {loads:?} {} | {} | {}{} | {borrowed}",
            self.a.show(),
            self.b.show(),
            self.x.show(),
            self.y.show(),
            self.other.show(),
            self.cursor.show(),
            self.node.id,
            self.node.value.speak()
        ))
    }
}
pub fn start() -> App {
    App::new(W {
        a: Panel {
            title: Noisy("pa"),
            child: Noisy("ca"),
        },
        b: Panel {
            title: Noisy("pb"),
            child: vec![1, 2],
        },
        x: lazy(7u8),
        y: lazy(String::from("why")),
        loads: vec![Load::Idle, Load::Failed(Noisy("bad"))],
        other: Load::Done(9),
        cursor: Cursor {
            it: 0..9,
            last: None,
        },
        node: Rc::new(Node {
            id: 4,
            value: Noisy("node"),
        }),
    })
}
