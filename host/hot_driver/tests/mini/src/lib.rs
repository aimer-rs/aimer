//! A miniature UI framework standing in for Aimer. Always compiled natively.
pub struct Person {
    pub vip: bool,
    pub name: String,
    pub age: u32,
}
/// Takes a struct and a `String` by value and returns a new `String`.
pub fn greet(p: Person, greeting: String) -> String {
    format!(
        "{greeting}, {}{} ({})",
        if p.vip { "VIP " } else { "" },
        p.name,
        p.age
    )
}
pub fn apply(f: Box<dyn Fn(i32) -> i32>, n: i32) -> i32 {
    f(n) + f(n + 1)
}

pub struct Ctx<'a> {
    pub title: &'a str,
    pub frame: u32,
}
pub enum Node {
    Text(String),
    Button {
        label: String,
        on_press: Box<dyn FnMut()>,
    },
    Column(Vec<Node>),
}
pub trait Widget {
    fn build(&mut self, ctx: &Ctx<'_>) -> Node;
    fn name(&self) -> String {
        "Unknown".to_owned()
    }
}
pub struct App {
    root: Box<dyn Widget>,
    tree: Option<Node>,
    frame: u32,
}
impl App {
    // Generic: the concrete widget type is only known to the interpreter.
    pub fn new<W: Widget + 'static>(root: W) -> App {
        App::from_boxed(Box::new(root))
    }
    pub fn from_boxed(root: Box<dyn Widget>) -> App {
        App {
            root,
            tree: None,
            frame: 0,
        }
    }
    pub fn render(&mut self) -> String {
        self.frame += 1;
        self.tree = Some(self.root.build(&Ctx {
            title: "demo",
            frame: self.frame,
        }));
        fn show(n: &Node, o: &mut String) {
            match n {
                Node::Text(t) => {
                    o.push_str(t);
                    o.push(' ')
                }
                Node::Button { label, .. } => {
                    o.push('[');
                    o.push_str(label);
                    o.push_str("] ")
                }
                Node::Column(c) => c.iter().for_each(|n| show(n, o)),
            }
        }
        let mut o = format!("<{}> ", self.root.name());
        show(self.tree.as_ref().unwrap(), &mut o);
        o.trim_end().to_owned()
    }
    pub fn press(&mut self, want: &str) -> bool {
        fn go(n: &mut Node, want: &str) -> bool {
            match n {
                Node::Button { label, on_press } if label == want => {
                    on_press();
                    true
                }
                Node::Column(c) => c.iter_mut().any(|n| go(n, want)),
                _ => false,
            }
        }
        self.tree.as_mut().is_some_and(|t| go(t, want))
    }
}
thread_local!(static HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) });
pub fn on_reload_point(f: Box<dyn FnMut()>) {
    HOOK.with(|h| *h.borrow_mut() = Some(f))
}
/// Called by user code; the host may swap functions here.
pub fn reload_point() {
    let f = HOOK.with(|h| h.borrow_mut().take());
    if let Some(mut f) = f {
        f()
    }
}

/// Signatures chosen to exercise every way rustc passes values.
pub mod abi {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Rgb(pub f32, pub f32, pub f32);
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Tiny {
        pub a: u8,
        pub b: u16,
        pub c: u8,
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Mixed {
        pub a: f64,
        pub b: i32,
    }
    #[derive(Clone, Debug, PartialEq)]
    pub struct Big {
        pub v: [i64; 5],
        pub s: String,
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Twelve(pub u32, pub u32, pub u32);
    pub fn floats(a: f32, b: f64, c: i32, d: f32) -> f64 {
        a as f64 * 1000.0 + b * 100.0 + c as f64 * 10.0 + d as f64
    }
    pub fn small(a: i8, b: u8, c: i16, d: bool, e: char) -> i64 {
        a as i64 * 1_000_000 + b as i64 * 1000 + c as i64 + d as i64 + e as i64
    }
    pub fn rgb(c: Rgb, k: f32) -> Rgb {
        Rgb(c.0 * k, c.1 * k, c.2 * k)
    }
    pub fn tiny(t: Tiny) -> Tiny {
        Tiny {
            a: t.c,
            b: t.b + 1,
            c: t.a,
        }
    }
    pub fn mixed(m: Mixed) -> Mixed {
        Mixed {
            a: m.a + m.b as f64,
            b: -m.b,
        }
    }
    pub fn twelve(t: Twelve) -> Twelve {
        Twelve(t.2, t.0, t.1)
    }
    pub fn big(mut b: Big, i: usize) -> Big {
        b.v[i] = -1;
        b.s.push('!');
        b
    }
    pub fn pair(s: &str, n: usize) -> (&str, usize) {
        (&s[n..], s.len())
    }
    pub fn maybe(x: Option<i32>, y: Option<Box<i32>>) -> Result<i32, String> {
        match (x, y) {
            (Some(a), Some(b)) => Ok(a + *b),
            (None, _) => Err("no x".into()),
            _ => Err("no y".into()),
        }
    }
    pub trait Shape {
        fn scale(&self, k: f32) -> f32;
        fn color(&self, base: Rgb) -> Rgb;
        fn describe(&self, prefix: &str, big: Big) -> Big;
        fn check(&self, t: Tiny, m: Mixed) -> Option<Mixed>;
    }
    pub fn drive(s: &dyn Shape) -> String {
        let b = s.describe(
            "p",
            Big {
                v: [1; 5],
                s: "x".into(),
            },
        );
        format!(
            "{} {:?} {:?} {:?} {:?}",
            s.scale(2.0),
            s.color(Rgb(1.0, 2.0, 3.0)),
            b,
            s.check(Tiny { a: 1, b: 2, c: 3 }, Mixed { a: 0.5, b: 4 }),
            s.check(Tiny { a: 0, b: 2, c: 3 }, Mixed { a: 0.5, b: 4 })
        )
    }
    pub fn boom(n: i32) -> i32 {
        if n > 2 {
            panic!("native boom {n}")
        }
        n
    }
    pub fn guarded(f: &dyn Fn() -> i32) -> String {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            Ok(n) => format!("fine {n}"),
            Err(_) => "caught".into(),
        }
    }
}
/// More arguments than registers.
pub mod spill {
    use crate::abi::*;
    pub fn ints(
        a: u8,
        b: u16,
        c: u32,
        d: u64,
        e: i8,
        f: i16,
        g: i32,
        h: i64,
        i: u8,
        j: u32,
        k: i8,
        l: u64,
        m: bool,
    ) -> String {
        format!("{a} {b} {c} {d} {e} {f} {g} {h} {i} {j} {k} {l} {m}")
    }
    pub fn strs(a: &str, b: &str, c: &str, n: u8, d: &str, e: &str, x: f32) -> String {
        format!("{a}{b}{c}{n}{d}{e}{x}")
    }
    pub fn floats(
        a: f32,
        b: f64,
        c: f32,
        d: f64,
        e: f32,
        f: f64,
        g: f32,
        h: f64,
        i: f32,
        j: f64,
        k: u8,
    ) -> String {
        format!("{a} {b} {c} {d} {e} {f} {g} {h} {i} {j} {k}")
    }
    pub fn shifted(a: u8, t: Twelve, b: Mixed, r: Rgb, c: u8, u: Twelve) -> String {
        format!("{a} {t:?} {b:?} {r:?} {c} {u:?}")
    }
    pub trait Wide {
        fn go(&self, a: &str, b: &str, c: &str, n: u8, d: u32, e: Big, x: f32) -> String;
    }
    pub fn drive(w: &dyn Wide) -> String {
        w.go(
            "a",
            "bc",
            "def",
            7,
            70000,
            Big {
                v: [3; 5],
                s: "z".into(),
            },
            0.5,
        )
    }
}

/// The line this is called from.
#[track_caller]
pub fn line() -> u32 {
    std::panic::Location::caller().line()
}
/// A line in this file, because this function does not ask for its caller. It is generic, so it is interpreted.
pub fn line_of_its_own<T>(_: T) -> u32 {
    line()
}
/// Generic functions that ask for their caller are interpreted, and so is the one that passes it on.
#[track_caller]
pub fn line_passed_on<T>(v: T) -> u32 {
    line_of_caller(v)
}
#[track_caller]
pub fn line_of_caller<T>(_: T) -> u32 {
    std::panic::Location::caller().line()
}

/// The calling convention of C, which passes structs in other ways than Rust does.
pub mod c {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct IntFloat(pub i64, pub f64);
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct FloatInt(pub f64, pub u8);
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Large(pub [i64; 3], pub u8);
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Points(pub f32, pub f32, pub f32);
    pub type Mix = extern "C" fn(IntFloat, FloatInt, i8, bool) -> IntFloat;
    pub type Fill = extern "C" fn(i32, i32, i32, i32, i64, u8, FloatInt, Large, Large, f32) -> Large;
    pub type Move = extern "C" fn(Points, f64) -> Points;

    #[inline(never)]
    pub extern "C" fn mix(a: IntFloat, b: FloatInt, c: i8, d: bool) -> IntFloat {
        IntFloat(a.0 + b.1 as i64 + c as i64, a.1 * b.0 + d as u8 as f64)
    }
    /// The integers leave no register for the first struct on x86-64, and the others are too large for any.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub extern "C" fn fill(
        a: i32, d: i32, e: i32, f: i32, g: i64, h: u8, c: FloatInt, b: Large, i: Large, j: f32,
    ) -> Large {
        let sum = a as i64 + c.1 as i64 + d as i64 * 10 + e as i64 * 100 + f as i64 * 1000 + g * 10000;
        Large([sum, b.0[2] - i.0[0], (c.0 * 100.0 * j as f64) as i64], b.1 + h + i.1)
    }
    #[inline(never)]
    pub extern "C" fn moved(a: Points, by: f64) -> Points {
        Points(a.1, a.2 + by as f32, a.0)
    }
    /// Calls the functions of the program from compiled code.
    #[inline(never)]
    pub fn drive(m: Mix, f: Fill, p: Move) -> String {
        let b = Large([1, 2, 3], 4);
        format!(
            "{:?} {:?} {:?}",
            m(IntFloat(1, 2.5), FloatInt(3.0, 4), -5, true),
            f(1, -2, 3, 4, 5, 6, FloatInt(2.0, 3), b, Large([10, 11, 12], 13), 0.5),
            p(Points(1.0, 2.0, 3.0), 0.25)
        )
    }
}
