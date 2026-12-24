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
// These lines move every closure below.
//
//
pub fn logged() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()).join(", "))
}

pub struct Panel<T> {
    hits: u32,
    cache: Option<T>,
    title: Noisy,
    child: T,
}
impl<T: Debug> Panel<T> {
    fn show(&mut self) -> String {
        self.hits += 1;
        format!(
            "[{:?}: {:?} hits {} cache {:?}]",
            self.title, self.child, self.hits, self.cache
        )
    }
}
/// Holds a closure, whose type rustc names after its line.
pub struct Lazy<F> {
    make: F,
    tag: String,
    n: u32,
}
impl<F: Fn(u32) -> String> Lazy<F> {
    fn show(&mut self) -> String {
        self.n += 1;
        self.tag.push('~');
        (self.make)(self.n) + &self.tag
    }
}
/// One closure in the source, but a different type for each `T`.
fn lazy<T: Debug + 'static>(t: T) -> Lazy<impl Fn(u32) -> String> {
    Lazy {
        make: move |n| format!("{t:?}x{n}"),
        tag: "new".into(),
        n: 0,
    }
}
pub enum Load<T, E> {
    Busy(T, u64),
    Idle,
    Done(T, Option<E>),
    Failed(E),
}
impl<T: Debug, E: Debug> Load<T, E> {
    fn show(&self) -> String {
        match self {
            Load::Idle => "idle".into(),
            Load::Busy(t, n) => format!("busy {t:?} {n}"),
            Load::Done(t, e) => format!("done {t:?} {e:?}"),
            Load::Failed(e) => format!("failed {e:?}"),
        }
    }
}
/// A field whose type is found through a trait.
pub struct Cursor<I: Iterator> {
    seen: Vec<I::Item>,
    it: I,
    last: Option<I::Item>,
}
impl<I: Iterator> Cursor<I>
where
    I::Item: Debug + Clone,
{
    fn show(&mut self) -> String {
        self.last = self.it.next();
        self.seen.extend(self.last.clone());
        format!("{:?} seen {:?}", self.last, self.seen)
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
    more: Vec<&'a T>,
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
        let b = Borrowed {
            it: &self.b,
            n: 5,
            more: vec![&self.b],
        };
        let borrowed = format!("{}{}", b.it.child.len() + b.more.len(), b.n);
        self.loads
            .push(Load::Busy(format!("b{}", self.loads.len()).into(), 8));
        self.loads
            .push(Load::Done("two".into(), Some(Noisy("extra"))));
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
            hits: 50,
            cache: Some(Noisy("cached")),
            title: Noisy("pa"),
            child: Noisy("ca"),
        },
        b: Panel {
            hits: 60,
            cache: None,
            title: Noisy("pb"),
            child: vec![1, 2],
        },
        x: lazy(7u8),
        y: lazy(String::from("why")),
        loads: vec![Load::Idle, Load::Failed(Noisy("bad"))],
        other: Load::Done(9, None),
        cursor: Cursor {
            seen: vec![],
            it: 0..9,
            last: None,
        },
        node: Rc::new(Node {
            id: 4,
            value: Noisy("node"),
        }),
    })
}
