use mini::*;
#[derive(Debug, Clone, PartialEq)]
enum Shape {
    Circle(i32),
    Rect { w: i32, h: i32 },
    Empty,
}
trait Area {
    fn area(&self) -> i32;
    fn twice(&self) -> i32 {
        self.area() * 2
    }
}
impl Area for Shape {
    fn area(&self) -> i32 {
        match self {
            Shape::Circle(r) => 3 * r * r,
            Shape::Rect { w, h } => w * h,
            Shape::Empty => 0,
        }
    }
}
struct Unit;
impl Area for Unit {
    fn area(&self) -> i32 {
        1
    }
}
fn largest<T: PartialOrd + Copy>(xs: &[T]) -> Option<T> {
    let mut it = xs.iter();
    let mut m = *it.next()?;
    for &x in it {
        if x > m {
            m = x
        }
    }
    Some(m)
}
fn parse(s: &str) -> Result<i32, String> {
    if s.is_empty() {
        return Err("empty".to_string());
    }
    let mut n = 0;
    for b in s.bytes() {
        if !b.is_ascii_digit() {
            return Err(format!("bad byte {}", b as i32));
        }
        n = n * 10 + (b - b'0') as i32
    }
    Ok(n)
}
fn add(a: &str, b: &str) -> Result<i32, String> {
    Ok(parse(a)? + parse(b)?)
}
struct Stack<T> {
    items: Vec<T>,
}
impl<T> Stack<T> {
    fn new() -> Self {
        Self { items: Vec::new() }
    }
    fn push(&mut self, t: T) -> &mut Self {
        self.items.push(t);
        self
    }
    fn pop(&mut self) -> Option<T> {
        self.items.pop()
    }
}
macro_rules! square {
    ($e:expr) => {
        $e * $e
    };
}

pub fn native_call() -> String {
    greet(
        Person {
            vip: true,
            name: String::from("Ada"),
            age: 36,
        },
        "Hello".to_string(),
    )
}
pub fn callback() -> String {
    let k = 7;
    format!("{}", apply(Box::new(move |x| x * k), 5))
}
pub fn generics() -> String {
    format!(
        "{} {}",
        largest(&[3, 9, 4]).unwrap_or(0),
        largest::<u8>(&[]).is_none()
    )
}
pub fn errors() -> String {
    match (add("12", "30"), add("1", "x"), add("", "1")) {
        (Ok(n), Err(e), Err(f)) => format!("{} / {} / {}", n, e, f),
        _ => String::from("wrong"),
    }
}
pub fn vectors() -> String {
    let mut s = Stack::new();
    for i in 0..20 {
        s.push(square!(i));
    }
    let a = s.pop().unwrap();
    let t: i32 = s.items.iter().sum();
    format!("{} {} {}", a, t, s.items.len())
}
pub fn iterators() -> String {
    let v: Vec<i32> = (1..=10).filter(|x| x % 2 == 0).map(|x| x * 3).collect();
    let t: i32 = v.iter().rev().take(2).sum();
    format!("{} {}", v.len(), t)
}
pub fn dynamic() -> String {
    let xs: Vec<Box<dyn Area>> = vec![
        Box::new(Shape::Circle(2)),
        Box::new(Unit),
        Box::new(Shape::Rect { w: 3, h: 4 }),
        Box::new(Shape::Empty),
    ];
    let t: i32 = xs.iter().map(|x| x.twice()).sum();
    format!("{}", t)
}
pub fn enums() -> String {
    let a = Shape::Rect { w: 1, h: 2 };
    let b = a.clone();
    format!("{} {}", (a == b) as i32, (a == Shape::Empty) as i32)
}
pub fn strings() -> String {
    let mut s = String::from("añ");
    s.push('é');
    s.push_str("z");
    let n = s.chars().count() as i32;
    let up: String = s.chars().rev().collect();
    format!("{} {} {}", s.len(), n, up)
}
pub fn function_pointers() -> String {
    fn d(x: i32) -> i32 {
        x * 2
    }
    let fs: [fn(i32) -> i32; 2] = [d, |x| x + 1];
    format!("{}", fs[0](10) + fs[1](10))
}
pub fn floats() -> String {
    let x = 2.5f64;
    let y = (x * 4.0 - 1.0) / 3.0;
    format!("{} {}", (y * 100.0) as i32, (y > 2.9) as i32)
}
pub fn sorting() -> String {
    let mut v = vec![5, 3, 9, 1, 7];
    v.sort();
    let mut o = String::new();
    for x in &v {
        o.push_str(&format!("{},", x))
    }
    o
}
pub fn debug_format() -> String {
    format!("{:?} {:>4}", Shape::Rect { w: 1, h: 2 }, 7)
}
pub fn hash_map() -> String {
    let mut m = std::collections::HashMap::new();
    m.insert(1, 10);
    m.insert(2, 20);
    format!("{}", m[&1] + m[&2])
}
pub fn overflow_panics() -> String {
    let mut x = 250u8;
    for _ in 0..10 {
        x += 1
    }
    format!("{}", x as i32)
}
pub struct Money(i32);
impl std::fmt::Display for Money {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "${}", self.0)
    }
}
pub fn user_display() -> String {
    format!("{} and {}", Money(5), Money(7))
}
struct Loud(i32, std::rc::Rc<std::cell::RefCell<Vec<i32>>>);
impl Drop for Loud {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0)
    }
}
pub fn drop_order() -> String {
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let _a = Loud(1, log.clone());
        let _b = Loud(2, log.clone());
        drop(Loud(3, log.clone()));
        let _v = vec![Loud(4, log.clone()), Loud(5, log.clone())];
    }
    format!("{:?}", log.borrow().iter().fold(0, |a, x| a * 10 + x))
}
pub fn string_map() -> String {
    let mut m = std::collections::HashMap::new();
    for w in "the cat and the dog and the bird".split(' ') {
        *m.entry(w.to_string()).or_insert(0) += 1
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort();
    let mut o = String::new();
    for (k, n) in v {
        o += &k;
        o += &n.to_string();
    }
    o
}
pub fn slices() -> String {
    let v = [1, 2, 3, 4, 5];
    let r = match &v[1..] {
        [a, .., z] => a * 10 + z,
        _ => 0,
    };
    format!(
        "{} {}",
        r,
        v.chunks(2)
            .map(|c| c.iter().product::<i32>())
            .max()
            .unwrap()
    )
}
pub fn wide_ints() -> String {
    let x = u128::MAX / 3;
    let y = (x >> 64) as u64;
    format!(
        "{} {}",
        (y % 1000) as i32,
        i64::MIN.wrapping_abs().leading_zeros()
    )
}
pub fn boxed_closures() -> String {
    let mut fs: Vec<Box<dyn Fn(&i32) -> i32>> = Vec::new();
    for k in 1..4 {
        fs.push(Box::new(move |x| x * k))
    }
    format!("{}", fs.iter().map(|f| f(&10)).sum::<i32>())
}
pub fn btree() -> String {
    let mut m = std::collections::BTreeMap::new();
    for i in [5, 1, 4, 2, 3] {
        m.insert(i, i * i);
    }
    format!("{}", m.range(2..5).map(|(k, v)| k + v).sum::<i32>())
}
pub fn parse_std() -> String {
    match ("42".parse::<i32>(), "x".parse::<i32>().is_err()) {
        (Ok(n), true) => format!("{}", n + 1),
        _ => String::from("bad"),
    }
}
pub fn index_panics() -> String {
    let v = vec![1, 2];
    let i = v.len() + 1;
    format!("{}", v[i])
}
use mini::abi::*;
pub fn abi_scalars() -> String {
    format!(
        "{} {}",
        mini::abi::floats(1.5, 2.25, 3, 0.5),
        small(-3, 200, -300, true, 'é')
    )
}
pub fn abi_aggregates() -> String {
    let b = Big {
        v: [1, 2, 3, 4, 5],
        s: "hey".to_string(),
    };
    let c = big(b.clone(), 2);
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?}",
        rgb(Rgb(1.0, 2.0, 3.0), 0.5),
        tiny(Tiny { a: 1, b: 2, c: 3 }),
        mixed(Mixed { a: 1.5, b: 2 }),
        twelve(Twelve(1, 2, 3)),
        b,
        c
    )
}
pub fn abi_pairs() -> String {
    let (s, n) = pair("hello", 2);
    format!(
        "{} {} {:?} {:?} {:?}",
        s,
        n,
        maybe(Some(1), Some(Box::new(2))),
        maybe(None, None),
        maybe(Some(1), None)
    )
}
struct Sq(f32);
impl mini::abi::Shape for Sq {
    fn scale(&self, k: f32) -> f32 {
        self.0 * k
    }
    fn color(&self, b: Rgb) -> Rgb {
        Rgb(b.2, b.1 + self.0, b.0)
    }
    fn describe(&self, prefix: &str, mut big: Big) -> Big {
        big.v[4] = 9;
        big.s.insert_str(0, prefix);
        big
    }
    fn check(&self, t: Tiny, m: Mixed) -> Option<Mixed> {
        if t.a == 1 && t.b == 2 && t.c == 3 {
            Some(Mixed {
                a: m.a * 2.0,
                b: m.b + t.c as i32,
            })
        } else {
            None
        }
    }
}
pub fn abi_callbacks() -> String {
    drive(&Sq(1.5))
}
pub fn native_panics() -> String {
    format!("{}", boom(1) + boom(3))
}
pub fn panic_round_trip() -> String {
    let k = 5;
    let a = guarded(&|| boom(k));
    let v = [1, 2];
    let b = guarded(&|| v[k as usize]);
    let c = guarded(&|| 7);
    format!("{} {} {}", a, b, c)
}
pub fn spill_calls() -> String {
    use mini::spill::*;
    format!(
        "{} | {} | {} | {}",
        ints(255, 65535, 1, 2, -1, -2, -3, -4, 9, 10, -11, 12, true),
        strs("a", "bc", "d", 5, "ef", "ghi", 1.5),
        mini::spill::floats(1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.5, 10.5, 11),
        shifted(
            1,
            Twelve(2, 3, 4),
            Mixed { a: 5.0, b: 6 },
            Rgb(7.0, 8.0, 9.0),
            10,
            Twelve(11, 12, 13)
        )
    )
}
struct W(i32);
impl mini::spill::Wide for W {
    fn go(&self, a: &str, b: &str, c: &str, n: u8, d: u32, e: Big, x: f32) -> String {
        format!("{} {} {} {} {} {} {:?} {}", self.0, a, b, c, n, d, e, x)
    }
}
pub fn spill_callbacks() -> String {
    mini::spill::drive(&W(1))
}
pub fn c_structs() -> String {
    use mini::c::*;
    extern "C" fn my_mix(a: IntFloat, b: FloatInt, c: i8, d: bool) -> IntFloat {
        IntFloat(a.0 * 2 + b.1 as i64 - c as i64, a.1 - b.0 - d as u8 as f64)
    }
    #[allow(clippy::too_many_arguments)]
    extern "C" fn my_fill(
        a: i32, d: i32, e: i32, f: i32, g: i64, h: u8, c: FloatInt, b: Large, i: Large, j: f32,
    ) -> Large {
        let ints = [a, d, e, f, h as i32, c.1 as i32].iter().fold(0, |s, x| s * 16 + *x as i64);
        Large([ints + g, b.0[0] + i.0[2], ((c.0 + j as f64) * 8.0) as i64], b.1 * i.1)
    }
    extern "C" fn my_move(a: Points, by: f64) -> Points {
        Points(a.2 * by as f32, a.0, a.1)
    }
    let (a, b) = (Large([1, -2, 30], 4), Large([5, 6, 7], 8));
    format!(
        "{:?} {:?} {:?} | {}",
        mix(IntFloat(10, 1.5), FloatInt(2.0, 200), -3, true),
        fill(1, -2, 3, 4, 5, 6, FloatInt(2.5, 2), a, b, 0.5),
        moved(Points(1.5, 2.5, 3.5), 0.25),
        drive(my_mix, my_fill, my_move)
    )
}
pub fn rc_dyn() -> String {
    use std::rc::Rc;
    #[repr(align(16))]
    struct A(i32);
    impl Area for A {
        fn area(&self) -> i32 {
            self.0
        }
    }
    let xs: Vec<Rc<dyn Area>> = vec![Rc::new(A(5)), Rc::new(Unit), Rc::new(Shape::Circle(1))];
    let ys = xs.clone();
    drop(xs);
    let r: Rc<std::cell::RefCell<dyn Area>> = Rc::new(std::cell::RefCell::new(A(8)));
    format!(
        "{} {} {}",
        ys.iter().map(|x| x.area()).sum::<i32>(),
        Rc::strong_count(&ys[0]),
        r.borrow().twice()
    )
}
pub fn any_types() -> String {
    use std::any::*;
    let xs: Vec<Box<dyn Any>> = vec![Box::new(5i32), Box::new("hi"), Box::new(Unit)];
    format!(
        "{:?} {:?} {} {}",
        xs[0].downcast_ref::<i32>(),
        xs[1].downcast_ref::<&str>(),
        xs[2].is::<Unit>(),
        TypeId::of::<i32>() == TypeId::of::<u32>()
    )
}
pub fn atomics() -> String {
    use std::sync::{Arc, Mutex, atomic::*};
    let a = Arc::new(AtomicI32::new(5));
    let b = a.clone();
    b.fetch_add(3, Ordering::SeqCst);
    let c = a.compare_exchange(8, 1, Ordering::SeqCst, Ordering::SeqCst);
    let m = Mutex::new(vec![1]);
    m.lock().unwrap().push(2);
    let n = m.lock().unwrap().len();
    format!(
        "{} {:?} {} {}",
        a.load(Ordering::SeqCst),
        c,
        Arc::strong_count(&a),
        n
    )
}
/// What was there before and what is there after, where signed and unsigned numbers differ and where nothing changes.
pub fn atomics_that_compare() -> String {
    use std::sync::{Arc, atomic::{Ordering::*, *}};
    let mut o = String::new();
    macro_rules! each {
        ($($a:ident $t:ident)*) => { $(
            for (x, y) in [($t::MAX, 1), ($t::MIN, 1), (3, 3), (5, $t::MAX), (1 as $t, !0)] {
                let a = $a::new(x);
                let max = (a.fetch_max(y, Relaxed), a.swap(x, SeqCst));
                let min = (a.fetch_min(y, AcqRel), a.swap(x, SeqCst));
                let nand = (a.fetch_nand(y, SeqCst), a.load(Acquire));
                o += &format!("{max:?}{min:?}{nand:?} ");
            }
        )* };
    }
    each!(AtomicU8 u8 AtomicI8 i8 AtomicU16 u16 AtomicI16 i16 AtomicU32 u32 AtomicI32 i32 AtomicU64 u64 AtomicI64 i64
        AtomicUsize usize AtomicIsize isize);
    let (high, low) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicI64::new(0)));
    let threads: Vec<_> = (1..5u32)
        .map(|i| {
            let (high, low) = (high.clone(), low.clone());
            std::thread::spawn(move || {
                for k in 0..500 {
                    high.fetch_max(k * i, Relaxed);
                    low.fetch_min(-((k * i) as i64), Relaxed);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap()
    }
    let flag = AtomicBool::new(true);
    format!("{o}{high:?} {low:?} {} {flag:?}", flag.fetch_nand(true, SeqCst))
}
pub fn catches() -> String {
    let mut log = Vec::new();
    for i in 0..3 {
        let r = std::panic::catch_unwind(|| {
            if i == 1 {
                panic!("no {}", i)
            }
            i * 2
        });
        log.push(match r {
            Ok(n) => format!("ok {}", n),
            Err(e) => e.downcast_ref::<String>().cloned().unwrap_or_default(),
        });
    }
    log.join(",")
}
pub fn once_boxed() -> String {
    let s = String::from("moved");
    let f: Box<dyn FnOnce(i32) -> String> = Box::new(move |n| format!("{} {}", s, n));
    let g: Box<dyn FnOnce()> = Box::new(|| ());
    g();
    f(4)
}
pub fn constructors() -> String {
    let v: Vec<Option<i32>> = (1..3).map(Some).collect();
    let s: Vec<Shape> = (1..3).map(Shape::Circle).collect();
    format!("{:?} {:?}", v, s)
}
/// Items with one name in blocks beside each other, as `#[derive(Deserialize)]` makes one struct for each field that
/// has `deserialize_with`. rustc prints the same path for all of them.
pub fn same_names_in_blocks() -> String {
    trait Read: Sized {
        fn read(s: &str) -> Self;
    }
    fn field<T: Read>(s: &str) -> T {
        T::read(s)
    }
    fn number(s: &str) -> String {
        let (a, b, c);
        {
            struct With(bool);
            impl Read for With {
                fn read(s: &str) -> Self {
                    With(s == "true")
                }
            }
            a = field::<With>("true").0
        }
        {
            struct With(String);
            impl Read for With {
                fn read(s: &str) -> Self {
                    With(s.to_uppercase())
                }
            }
            b = field::<With>(s).0
        }
        {
            struct With {
                n: i64,
            }
            impl Read for With {
                fn read(s: &str) -> Self {
                    With { n: s.len() as i64 }
                }
            }
            c = field::<With>(s).n
        }
        format!("{} {} {}", a, b, c)
    }
    let mut out = vec![number("text")];
    {
        fn helper() -> i32 {
            static KEPT: i32 = 1;
            KEPT
        }
        trait Speak {
            fn speak(&self) -> String;
        }
        impl Speak for i32 {
            fn speak(&self) -> String {
                format!("first {}", self)
            }
        }
        static PLACE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(5);
        let spoken: Box<dyn Speak> = Box::new(helper());
        let add = [1].map(|n| n + PLACE.load(std::sync::atomic::Ordering::Relaxed));
        out.push(format!("{} {:?}", spoken.speak(), add))
    }
    {
        fn helper() -> i32 {
            static KEPT: i32 = 2;
            KEPT
        }
        trait Speak {
            fn speak(&self) -> String;
        }
        impl Speak for i32 {
            fn speak(&self) -> String {
                format!("second {}", self)
            }
        }
        static PLACE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(6);
        let spoken: Box<dyn Speak> = Box::new(helper());
        let add = [1].map(|n| n * PLACE.load(std::sync::atomic::Ordering::Relaxed));
        out.push(format!("{} {:?}", spoken.speak(), add))
    }
    out.join(", ")
}
/// Functions passed by name, where a closure or a boxed `dyn` one is expected.
pub fn functions_by_name() -> String {
    struct Count(i32);
    impl Count {
        fn up(&mut self) {
            self.0 += 1
        }
        fn show(&self) -> String {
            format!("<{}>", self.0)
        }
    }
    fn once(f: impl FnOnce(&mut Count) + 'static) -> Box<dyn FnOnce(&mut Count)> {
        Box::new(f)
    }
    fn many(mut f: impl FnMut(&mut Count), c: &mut Count) {
        f(c);
        f(c)
    }
    fn double(n: i32) -> i32 {
        n * 2
    }
    let mut c = Count(1);
    once(Count::up)(&mut c);
    many(Count::up, &mut c);
    let pointer: fn(&mut Count) = Count::up;
    once(pointer)(&mut c);
    many(pointer, &mut c);
    let shared: std::rc::Rc<dyn Fn(&Count) -> String> = std::rc::Rc::new(Count::show);
    let doubled: Vec<i32> = (1..4).map(double).collect();
    let made = None.unwrap_or_else(String::new);
    format!("{} {:?} {:?} {:?}", shared(&c), doubled, Some(4).map(double), made)
}
pub fn thread_locals() -> String {
    thread_local!(static T: std::cell::Cell<i32> = const { std::cell::Cell::new(4) });
    T.with(|t| t.set(t.get() + 1));
    let r = T.with(|t| t.get());
    T.with(|t| t.set(4));
    format!("{}", r)
}
/// The macro writes the same closure for each, at the same place in its own source.
pub fn thread_locals_alike() -> String {
    use std::cell::Cell;
    thread_local! {
        static A: Cell<u16> = const { Cell::new(1) };
        static B: Cell<u16> = const { Cell::new(2) };
        static C: Cell<u16> = Cell::new(3);
        static D: Cell<u16> = Cell::new(4);
    }
    let all = || [A.get(), B.get(), C.get(), D.get()];
    let before = all();
    A.set(10);
    C.set(30);
    let after = all();
    A.set(1);
    C.set(3);
    format!("{before:?} {after:?}")
}
trait Base1 {
    fn b1(&self) -> i32;
}
trait Base2 {
    fn b2(&self) -> i32;
}
trait Both: Base1 + Base2 {
    fn both(&self) -> i32 {
        self.b1() + self.b2()
    }
}
impl Base1 for Unit {
    fn b1(&self) -> i32 {
        10
    }
}
impl Base2 for Unit {
    fn b2(&self) -> i32 {
        20
    }
}
impl Both for Unit {}
pub fn upcasting() -> String {
    let b: Box<dyn Both> = Box::new(Unit);
    let n = b.both();
    let r: &dyn Base2 = &*b;
    let m = r.b2();
    let one: Box<dyn Base1> = b;
    format!("{} {} {}", n, m, one.b1())
}
pub fn threads() -> String {
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    thread_local!(static T: std::cell::RefCell<Vec<i32>> = std::cell::RefCell::new(vec![1]));
    T.with(|t| *t.borrow_mut() = vec![1, 9]);
    let sum = Arc::new(Mutex::new(0));
    let hs: Vec<_> = (0..8)
        .map(|i| {
            let sum = sum.clone();
            std::thread::spawn(move || {
                for k in 0..2000 {
                    *sum.lock().unwrap() += k * i
                }
                T.with(|t| {
                    t.borrow_mut().push(i);
                    t.borrow().len()
                })
            })
        })
        .collect();
    let lens: Vec<usize> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("named".into())
        .spawn(move || {
            tx.send(std::thread::current().name().map(String::from))
                .unwrap()
        })
        .unwrap();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let g = gate.clone();
    let w = std::thread::spawn(move || {
        *g.0.lock().unwrap() = true;
        g.1.notify_one();
    });
    let mut open = gate.0.lock().unwrap();
    while !*open {
        open = gate.1.wait(open).unwrap()
    }
    drop(open);
    w.join().unwrap();
    let bad = std::thread::spawn(|| {
        if true {
            panic!("in thread")
        }
    })
    .join()
    .is_err();
    let mine = T.with(|t| t.borrow().len());
    let total = *sum.lock().unwrap();
    format!(
        "{} {:?} {:?} {} {}",
        total,
        lens,
        rx.recv().unwrap(),
        bad,
        mine
    )
}
struct Countdown(u32);
impl std::future::Future for Countdown {
    type Output = u32;
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<u32> {
        if self.0 == 0 {
            std::task::Poll::Ready(7)
        } else {
            self.0 -= 1;
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        }
    }
}
struct Noisy(std::rc::Rc<std::cell::RefCell<Vec<String>>>, &'static str);
impl Drop for Noisy {
    fn drop(&mut self) {
        self.0.borrow_mut().push(format!("drop {}", self.1))
    }
}
async fn add_later(a: u32, n: u32) -> Result<u32, String> {
    let x = Countdown(n).await;
    if a > 100 {
        return Err(format!("{} too big", a));
    }
    Ok(a + x)
}
pub fn async_blocks() -> String {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll, Waker},
    };
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let l = log.clone();
    let mut cx = Context::from_waker(Waker::noop());
    let mut f: Pin<Box<dyn Future<Output = Result<u32, String>>>> = Box::pin(async move {
        let _n = Noisy(l.clone(), "block");
        let mut t = 0;
        for i in 0..3 {
            t += add_later(i, i).await?;
            l.borrow_mut().push(format!("t{}", t));
        }
        add_later(t * 10, 1).await
    });
    let mut polls = 0;
    let r = loop {
        polls += 1;
        if let Poll::Ready(r) = f.as_mut().poll(&mut cx) {
            break r;
        }
    };
    let l = log.clone();
    let mut g = Box::pin(async move {
        let _n = Noisy(l, "abandoned");
        Countdown(5).await
    });
    let pending = g.as_mut().poll(&mut cx).is_pending();
    drop(g);
    let s = log.borrow().join(",");
    format!("{:?} {} {} {}", r, polls, pending, s)
}
/// What tables and text searches of libraries do with the vector instructions of this processor.
#[cfg(target_arch = "aarch64")]
pub fn vectors_of_the_processor() -> String {
    use std::arch::aarch64::*;
    let text: Vec<u8> = (0..200u32)
        .map(|i| {
            if i == 150 {
                0x1b
            } else {
                0x20 + (i % 90) as u8
            }
        })
        .collect();
    unsafe {
        let a = vld1q_u8(text.as_ptr());
        let b = vld1q_u8(text.as_ptr().add(140));
        let eq = vceqq_u8(b, vdupq_n_u8(0x1b));
        let m = vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<4>(vreinterpretq_u16_u8(
            eq,
        ))));
        let p = vpmaxq_u8(a, b);
        let mut o = [0u8; 16];
        vst1q_u8(o.as_mut_ptr(), p);
        let z = vzip1q_u8(a, b);
        let mut q = [0u8; 16];
        vst1q_u8(q.as_mut_ptr(), z);
        let wide = vmovl_u8(vget_high_u8(a));
        let mut ws = [0u16; 8];
        vst1q_u16(ws.as_mut_ptr(), vaddq_u16(wide, vdupq_n_u16(1000)));
        let ge = vcgtq_u8(a, vdupq_n_u8(0x27));
        let mut g = [0u8; 16];
        vst1q_u8(g.as_mut_ptr(), ge);
        format!(
            "{:x} {:?} {:?} {:?} {:?} {:?} {}",
            m,
            o,
            q,
            ws,
            g,
            text.iter().position(|x| *x == 0x1b),
            text.is_ascii()
        )
    }
}
#[cfg(target_arch = "x86_64")]
pub fn vectors_of_the_processor() -> String {
    use std::arch::x86_64::*;
    let text: Vec<u8> = (0..200u32)
        .map(|i| if i == 150 { 0x1b } else { 0x20 + (i % 90) as u8 })
        .collect();
    unsafe {
        let a = _mm_loadu_si128(text.as_ptr().cast());
        let b = _mm_loadu_si128(text.as_ptr().add(140).cast());
        let eq = _mm_movemask_epi8(_mm_cmpeq_epi8(b, _mm_set1_epi8(0x1b)));
        let full = _mm_movemask_epi8(_mm_or_si128(a, _mm_set1_epi8(-128)));
        let mut o = [0u8; 16];
        _mm_storeu_si128(o.as_mut_ptr().cast(), _mm_unpacklo_epi8(a, b));
        let less = _mm_cmplt_epi8(a, _mm_set1_epi8(0x27));
        let mut g = [0u8; 16];
        _mm_storeu_si128(g.as_mut_ptr().cast(), _mm_andnot_si128(less, _mm_add_epi8(a, _mm_set1_epi8(3))));
        format!(
            "{eq:x} {full:x} {o:?} {g:?} {:?} {}",
            text.iter().position(|x| *x == 0x1b),
            text.is_ascii()
        )
    }
}
/// The assembly that `aimer_tls` has in functions a debug build does not inline.
pub fn assembly_of_the_processor() -> String {
    use std::arch::asm;
    fn load(from: &u64) -> u64 {
        let v: u64;
        unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("ldr {v}, [{p}]", v = out(reg) v, p = in(reg) from, options(nostack, preserves_flags, readonly));
            #[cfg(target_arch = "x86_64")]
            asm!("mov {v}, qword ptr [{p}]", v = out(reg) v, p = in(reg) from, options(nostack, preserves_flags, readonly));
        }
        v
    }
    fn thread() -> usize {
        let v: usize;
        unsafe {
            #[cfg(all(target_arch = "aarch64", target_vendor = "apple"))]
            asm!("mrs {}, tpidrro_el0", out(reg) v, options(nomem, nostack, preserves_flags));
            #[cfg(all(target_arch = "aarch64", windows))]
            {
                // `aimer_tls` reads no register there.
                thread_local!(static HERE: u64 = const { 0 });
                v = HERE.with(|h| h as *const u64 as usize)
            }
            #[cfg(all(target_arch = "aarch64", not(any(target_vendor = "apple", windows))))]
            asm!("mrs {}, tpidr_el0", out(reg) v, options(nomem, nostack, preserves_flags));
            #[cfg(all(target_arch = "x86_64", windows))]
            asm!("mov {}, gs:[0x30]", out(reg) v, options(nostack, preserves_flags, readonly));
            #[cfg(all(target_arch = "x86_64", not(windows)))]
            asm!("mov {}, fs:0", out(reg) v, options(nostack, preserves_flags, readonly));
        }
        v & !7
    }
    let (mine, other) = (thread(), std::thread::spawn(thread).join().unwrap());
    format!("{:x} {} {}", load(&0x1234_5678_9abc_def0), mine == thread(), mine != other && other != 0)
}
pub fn text_scan() -> String {
    let mut s = "plain ascii line ".repeat(20);
    s.push_str("h\u{e9}llo \u{4f60}\u{597d}");
    let t = "x".repeat(300) + "\n" + &"y".repeat(77);
    format!(
        "{} {:?} {:?} {:?} {} {:?}",
        s.chars().count(),
        s.find("llo"),
        s.find('\u{597d}'),
        t.find('\n'),
        t.lines().count(),
        std::str::from_utf8(&s.as_bytes()[..s.len() - 1]).is_err()
    )
}

fn labelled<T: std::fmt::Debug + 'static>(t: T) -> impl Fn(u32) -> String {
    move |n| format!("{t:?}x{n}")
}
fn through<F: Fn(u32) -> String>(f: F) -> String {
    f(1) + &f(2)
}
fn boxed_label<T: std::fmt::Debug + 'static>(t: T) -> Box<dyn Fn(u32) -> String> {
    Box::new(move |n| format!("{n}{t:?}"))
}
/// One closure in the source used with several types is several functions.
pub fn closures_in_generics() -> String {
    let nested = |x: u8| {
        let f = labelled((x, "in"));
        move |n: u32| f(n + 1)
    };
    format!(
        "{} {} {} {} {} {}",
        through(labelled(7u8)),
        through(labelled(String::from("why"))),
        through(labelled([1u64, 2])),
        boxed_label(1.5f32)(3),
        boxed_label(vec!['c'])(4),
        through(nested(9))
    )
}

fn payload(e: Box<dyn std::any::Any + Send>) -> String {
    match e.downcast::<String>() {
        Ok(s) => *s,
        Err(e) => e
            .downcast_ref::<&str>()
            .map_or("?".into(), |s| format!("&{s}")),
    }
}
/// Every catch must take back exactly the one panic it caught, or `panicking` stays wrong for good.
pub fn panics_nested() -> String {
    use std::panic::catch_unwind;
    let outer = catch_unwind(|| {
        let inner = catch_unwind(|| panic!("inner")).map_err(payload);
        let between = std::thread::panicking();
        if inner.is_err() {
            panic!("outer after {inner:?} {between}")
        }
    });
    let mut wrong = 0;
    for i in 0..200 {
        let r = catch_unwind(|| {
            if i % 2 == 0 {
                panic!("{i}")
            }
        });
        wrong += (r.is_err() != (i % 2 == 0) || std::thread::panicking()) as u32;
    }
    format!(
        "{:?} {wrong} {}",
        outer.map_err(payload),
        std::thread::panicking()
    )
}
pub fn panics_in_threads() -> String {
    let a = std::thread::spawn(|| -> u32 { panic!("fixed") });
    let b = std::thread::spawn(|| -> u32 { panic!("{} {}", "made", 2) });
    let c = std::thread::spawn(|| -> u32 { std::panic::panic_any(77u64) });
    let d = std::thread::spawn(|| 5u32);
    let c = c.join().map_err(|e| *e.downcast::<u64>().unwrap());
    let scoped = std::thread::scope(|s| {
        s.spawn(|| -> u8 { panic!("scoped") })
            .join()
            .map_err(payload)
    });
    format!(
        "{:?} {:?} {c:?} {:?} {scoped:?} {}",
        a.join().map_err(payload),
        b.join().map_err(payload),
        d.join().map_err(payload),
        std::thread::panicking()
    )
}
/// The payload must arrive once, whole, and be dropped once.
pub fn panics_resumed() -> String {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering::SeqCst},
    };
    struct Counted(Arc<AtomicU32>, [u64; 5]);
    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, SeqCst);
        }
    }
    let drops = Arc::new(AtomicU32::new(0));
    let first = Counted(drops.clone(), [1, 2, 3, 4, 5]);
    let e = catch_unwind(AssertUnwindSafe(|| resume_unwind(Box::new(first)))).unwrap_err();
    let before = drops.load(SeqCst);
    let e = catch_unwind(AssertUnwindSafe(|| resume_unwind(e))).unwrap_err();
    let sum: u64 = e.downcast_ref::<Counted>().unwrap().1.iter().sum();
    let held = drops.load(SeqCst);
    drop(e);
    let empty = catch_unwind(|| std::panic::panic_any(())).unwrap_err();
    format!(
        "{before} {sum} {held} {} {} {}",
        drops.load(SeqCst),
        empty.is::<()>(),
        Arc::strong_count(&drops)
    )
}
/// Catches a panic inside a destructor that runs because of another panic.
pub fn panics_in_drop() -> String {
    use std::cell::RefCell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    struct Guard<'a>(&'a RefCell<Vec<String>>, u32);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            let before = std::thread::panicking();
            let r = catch_unwind(|| {
                if self.1 == 2 {
                    panic!("in drop")
                }
            })
            .map_err(payload);
            self.0.borrow_mut().push(format!(
                "{} {before} {r:?} {}",
                self.1,
                std::thread::panicking()
            ));
        }
    }
    let log = RefCell::new(vec![]);
    let r = catch_unwind(AssertUnwindSafe(|| {
        let _a = Guard(&log, 1);
        let _b = Guard(&log, 2);
        panic!("first")
    }))
    .map_err(payload);
    let _c = Guard(&log, 3);
    drop(_c);
    let r: Result<(), String> = r;
    format!("{r:?} {:?}", log.borrow())
}
pub fn panics_poison() -> String {
    use std::sync::{Arc, Mutex};
    let m = Arc::new(Mutex::new(1));
    let n = m.clone();
    let r = std::thread::spawn(move || {
        let _g = n.lock().unwrap();
        panic!("held")
    })
    .join()
    .map_err(payload);
    let r: Result<(), String> = r;
    let _ = std::panic::catch_unwind(|| panic!("unrelated"));
    // A wrong count would poison this one as well.
    let clean = Mutex::new(2);
    *clean.lock().unwrap() += 1;
    format!(
        "{r:?} {} {} {:?}",
        m.is_poisoned(),
        clean.is_poisoned(),
        clean.lock().map(|x| *x).ok()
    )
}
pub fn panics_in_async() -> String {
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };
    async fn step(n: u32) -> u32 {
        let mut waited = false;
        std::future::poll_fn(move |_| {
            if std::mem::replace(&mut waited, true) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        if n == 3 {
            panic!("step {n}")
        }
        n
    }
    let mut task = pin!(async { step(1).await + step(3).await });
    let mut cx = Context::from_waker(Waker::noop());
    let mut log = vec![];
    for _ in 0..3 {
        let r =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task.as_mut().poll(&mut cx)));
        let done = r.is_err();
        log.push(format!("{:?}", r.map_err(payload)));
        if done {
            break;
        }
    }
    log.join(" ")
}

struct Say<'a>(&'a std::cell::RefCell<Vec<String>>, &'static str);
impl Drop for Say<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().push(self.1.into());
        if self.1 == "bad" {
            panic!("dropping {}", self.1)
        }
    }
}
fn caught(log: &std::cell::RefCell<Vec<String>>, f: impl FnOnce()) -> String {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(payload);
    format!("{r:?} {}; ", log.take().join(","))
}
/// Values of several frames, moved ones, conditional ones and those in containers.
pub fn unwinds_in_order() -> String {
    let log = std::cell::RefCell::new(vec![]);
    fn deep<'a>(log: &'a std::cell::RefCell<Vec<String>>, n: u32, given: Say<'a>) {
        let _here = Say(log, ["d0", "d1", "d2"][n as usize]);
        if n == 0 {
            let _held = given;
            let none: Option<u32> = None;
            none.expect("nothing there");
        } else {
            deep(log, n - 1, given)
        }
    }
    let mut out = caught(&log, || {
        let _first = Say(&log, "first");
        let gone = Say(&log, "gone");
        drop(gone);
        deep(&log, 2, Say(&log, "given"));
    });
    for early in [true, false] {
        out += &caught(&log, || {
            let maybe;
            if early {
                maybe = Say(&log, "maybe");
                let _taken = maybe;
            }
            let v = vec![Say(&log, "v0"), Say(&log, "v1")];
            let b: Box<dyn std::any::Any> = Box::new(5);
            let shared = std::rc::Rc::new((Say(&log, "rc"), v));
            let _other = shared.clone();
            if shared.1.len() == 2 {
                panic!("own")
            }
            drop(b)
        });
    }
    out
}
/// Compiled code in the middle: sorting calls back, and the panic crosses it.
pub fn unwinds_through_compiled() -> String {
    let log = std::cell::RefCell::new(vec![]);
    let mut left = 5;
    let mut v: Vec<u32> = (0..40).rev().collect();
    let mut out = caught(&log, || {
        let _outer = Say(&log, "outer");
        v.sort_by(|a, b| {
            let _inner = Say(&log, "cmp");
            left -= 1;
            if left == 0 {
                panic!("compare")
            }
            a.cmp(b)
        })
    });
    v.sort();
    out += &format!("{:?}; ", v.iter().sum::<u32>());
    out += &caught(&log, || {
        let _outer = Say(&log, "outer");
        let _: Vec<Say> = (0..3)
            .map(|i| {
                if i == 2 {
                    panic!("item")
                } else {
                    Say(&log, ["i0", "i1"][i])
                }
            })
            .collect();
    });
    let map = std::cell::RefCell::new(std::collections::HashMap::new());
    out += &caught(&log, || {
        map.borrow_mut()
            .entry("k")
            .or_insert_with(|| -> u32 { panic!("entry") });
    });
    // The borrow must have ended.
    out + &format!("{}", map.borrow_mut().insert("k", 1).is_none())
}
/// When one field's destructor panics, the others still run.
pub fn unwinds_out_of_drop() -> String {
    struct Three<'a>(Say<'a>, Say<'a>, Box<Say<'a>>);
    let log = std::cell::RefCell::new(vec![]);
    let mut out = caught(&log, || {
        drop(Three(
            Say(&log, "a"),
            Say(&log, "bad"),
            Box::new(Say(&log, "c")),
        ))
    });
    out += &caught(&log, || {
        drop(vec![Say(&log, "x"), Say(&log, "bad"), Say(&log, "z")])
    });
    out += &caught(&log, || {
        let _d: Box<dyn Fn()> = {
            let s = Say(&log, "captured");
            Box::new(move || {
                let _ = &s;
            })
        };
        let _b = Say(&log, "bad");
    });
    out
}
pub fn unwinds_release_locks() -> String {
    use std::sync::{Arc, Mutex, RwLock, mpsc};
    let (m, r) = (Arc::new(Mutex::new(1)), Arc::new(RwLock::new(2)));
    let (tx, rx) = mpsc::channel::<u8>();
    let (n, s) = (m.clone(), r.clone());
    let done = std::thread::spawn(move || {
        let _tx = tx;
        let _r = s.read().unwrap();
        let mut g = n.lock().unwrap();
        *g = 9;
        panic!("locked")
    })
    .join()
    .is_err();
    // Each of these would wait forever if its guard had not been dropped.
    let held = m.lock().unwrap_or_else(|e| e.into_inner());
    format!(
        "{done} {} {} {:?} {}",
        *held,
        r.write().is_ok(),
        rx.recv(),
        Arc::strong_count(&m)
    )
}
pub fn unwinds_futures() -> String {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll, Waker},
    };
    let log = std::cell::RefCell::new(vec![]);
    let mut task: Pin<Box<dyn Future<Output = ()> + '_>> = Box::pin(async {
        let _kept = Say(&log, "kept");
        let mut waited = false;
        std::future::poll_fn(move |_| {
            if std::mem::replace(&mut waited, true) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        let _late = Say(&log, "late");
        panic!("task")
    });
    let mut cx = Context::from_waker(Waker::noop());
    let mut out = String::new();
    for _ in 0..2 {
        out += &caught(&log, || {
            let _ = task.as_mut().poll(&mut cx);
        })
    }
    // Polling it again is a panic too. The VM words its own checks differently.
    let again = caught(&log, || {
        let _ = task.as_mut().poll(&mut cx);
    });
    out += &format!(
        "{} ",
        again.starts_with("Err") && again.contains("resumed after panicking")
    );
    drop(task);
    out + &log.take().join(",")
}
/// Run by hand in `host/src/main.rs`: compiled code cannot catch its own stack overflow.
pub fn overflow_unwinds() -> String {
    fn forever(count: &std::cell::Cell<i64>) -> u64 {
        struct Back<'a>(&'a std::cell::Cell<i64>);
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() - 1)
            }
        }
        count.set(count.get() + 1);
        let _b = Back(count);
        forever(count) + 1
    }
    let count = std::cell::Cell::new(0);
    let mut deep = vec![];
    for _ in 0..2 {
        deep.push(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| forever(&count))).is_err()
                && count.get() == 0,
        )
    }
    format!("{deep:?}")
}
/// Rust ends the program when a destructor panics during another panic.
pub fn aborts_in_drop() -> String {
    let log = std::cell::RefCell::new(vec![]);
    caught(&log, || {
        let _a = Say(&log, "bad");
        panic!("first")
    })
}

// What follows is about library functions that are inlined, and what that does to the code around them.

/// None of these variables has its address taken, so nothing keeps their values from being read elsewhere.
fn taken_apart(mut a: i32, mut b: i32) -> String {
    let pair = (a, b);
    a = 10;
    let some = Some(b);
    b = a + pair.0;
    let copy = pair;
    a = copy.1 * 100;
    let from_some = match some {
        Some(v) => v,
        None => -1,
    };
    let mut again = (b, a);
    again = (again.1, again.0);
    let (x, y) = again;
    let sum = [a, b, pair.0, pair.1, from_some, x, y];
    format!("{sum:?}")
}
/// Values that are taken apart, swapped and overwritten while copies of them are still needed.
pub fn inlined_values() -> String {
    let mut out = vec![];
    let (mut a, mut b) = (1i64, 2i64);
    for _ in 0..5 {
        (a, b) = (b, a + b)
    }
    out.push(format!("{a} {b}"));
    // The part is read after what it came from has changed.
    let mut n = 1;
    let first = Some((n, n + 1));
    n = 50;
    let (x, y) = first.unwrap();
    out.push(format!("{x} {y} {n}"));
    out.push(taken_apart(1, 2));
    let mut last = None;
    let mut old = vec![];
    for i in 0..4 {
        old.push(last.replace(i));
    }
    out.push(format!("{old:?} {last:?}"));
    let mut pair = (String::from("left"), String::from("right"));
    std::mem::swap(&mut pair.0, &mut pair.1);
    let taken = std::mem::take(&mut pair.0);
    out.push(format!("{taken} {pair:?}"));
    // Changed through a pointer between two reads.
    let cell = std::cell::Cell::new((1u8, 2u32));
    let before = cell.get();
    cell.set((before.0 + 1, before.1 * 10));
    out.push(format!("{before:?} {:?}", cell.get()));
    let mut slot = Some(3);
    let was = slot;
    if let Some(v) = slot.as_mut() {
        *v += 1
    }
    out.push(format!("{was:?} {slot:?}"));
    // Large enough to be passed by address, and still used after the call that may change it.
    let large = [7u64; 9];
    let mut other = large;
    let sum = |mut l: [u64; 9]| {
        l[0] = 100;
        l.iter().sum::<u64>()
    };
    let summed = sum(large);
    other[1] = std::mem::replace(&mut other[2], 5) + large[0];
    out.push(format!("{summed} {large:?} {other:?}"));
    out.join("; ")
}
/// Arithmetic at the limits of its types, on constants as well as on values.
pub fn inlined_numbers() -> String {
    fn both<T: Copy, R: std::fmt::Debug>(v: T, f: impl Fn(T) -> R) -> String {
        format!("{:?} {:?}", f(v), f(std::hint::black_box(v)))
    }
    // The compiler of the bytecode works these out itself.
    let (v, w, small) = (-7i32, 200u8, i8::MIN);
    let known = (v < 0, v >> 1, v as i64, v as u8, v as u32 > 5, w > 100, w >> 1, w as i8, w as i32);
    let more = (small as u8, small as i32, small < 0, !v, !w, v ^ 3, v & 0xff, 1u64 << 63, v == -7, w != 200);
    let fails = |f: fn() -> i32| std::panic::catch_unwind(f).is_err();
    [
        format!("{known:?} {more:?}"),
        both(i32::MAX, |v| (v.checked_add(1), v.wrapping_add(1), v.saturating_add(1))),
        both(i8::MIN, |v| (v.checked_neg(), v.wrapping_abs(), v.unsigned_abs())),
        both(-7i32, |v| (v / 2, v % 2, v >> 1, v.rem_euclid(2), v as u8, v as u64)),
        both(200u8, |v| (v as i8, v as i32, v.wrapping_mul(2), v.overflowing_add(100))),
        both(u64::MAX, |v| (v as i64, v > 0, v.wrapping_add(2), v.leading_ones())),
        both(1u32, |v| (v << 31, v.checked_shl(32), v.wrapping_shl(33), v.rotate_right(1))),
        both(-1i64, |v| (v < 0, v <= -1, v > -2, v >= 0, v == -1, v != -1)),
        both(i128::MIN, |v| (v < 0, v.checked_sub(1), v.wrapping_sub(1) > 0)),
        both('z', |v| (v < 'a', v.is_alphabetic(), v as u32)),
        both(true, |v| (v == false, v != false, true == v, v & false, v | false, !v ^ true)),
        format!(
            "{} {} {}",
            fails(|| (0..3).map(|i| i32::MAX - 1 + i).sum()),
            fails(|| (i32::MAX - 2..=i32::MAX).map(|_| 1).sum()),
            fails(|| std::hint::black_box(0i32) - i32::MIN)
        ),
    ]
    .join("; ")
}
/// Every comparison, with numbers that are not comparable among them.
pub fn inlined_comparisons() -> String {
    fn all<T: PartialOrd + Copy>(xs: &[T]) -> String {
        let mut out = String::new();
        for &a in xs {
            for &b in xs {
                let mut bits = 0;
                // Both the values and the branches on them.
                for (i, c) in [a < b, a <= b, a > b, a >= b, a == b, a != b].into_iter().enumerate() {
                    bits |= (c as u32) << i
                }
                if a < b { bits |= 1 << 6 }
                if !(a <= b) { bits |= 1 << 7 }
                if a > b { bits |= 1 << 8 }
                if !(a >= b) { bits |= 1 << 9 }
                out += &format!("{bits:x}{} ", if a.partial_cmp(&b).is_none() { "?" } else { "" })
            }
        }
        out
    }
    [
        all(&[f32::NAN, -0.0, 0.0, 1.5, f32::INFINITY]),
        all(&[f64::NAN, -0.0, 0.0, -1.5, f64::NEG_INFINITY]),
        all(&[i8::MIN, -1, 0, 1, i8::MAX]),
        all(&[0u16, 1, 0x7fff, 0x8000, u16::MAX]),
        all(&[i32::MIN, -1, 0, i32::MAX]),
        all(&[0u32, 0x7fff_ffff, 0x8000_0000, u32::MAX]),
        all(&[i64::MIN, -1, 0, i64::MAX]),
        all(&[0u64, u32::MAX as u64, 1 << 63, u64::MAX]),
        all(&[i128::MIN, -1, 0, i128::MAX]),
        all(&[false, true]),
        all(&[None, Some(-1), Some(0)]),
    ]
    .join("| ")
}
/// Matches that become a table, a few tests, or nothing at all.
pub fn inlined_matches() -> String {
    fn dense(n: u8) -> i32 {
        match n { 0 => 10, 1 => 20, 2 => 30, 3 => 40, 4 => 50, 5 => 60, _ => -1 }
    }
    fn sparse(n: i64) -> i32 {
        match n { -5 => 1, 0 => 2, 1_000_000_000_000 => 3, i64::MAX => 4, _ => 5 }
    }
    fn wide(n: u128) -> i32 {
        match n { 0 => 1, 5 => 2, _ => 3 }
    }
    #[derive(Clone, Copy)]
    enum Six { A, B, C, D, E, F }
    fn name(s: Six) -> char {
        match s { Six::A => 'a', Six::B => 'b', Six::C => 'c', Six::D => 'd', Six::E => 'e', Six::F => 'f' }
    }
    // The outcome of the second test follows from the first one.
    let nested = |o: Option<i32>| o.filter(|v| *v > 1).map(|v| v * 2).ok_or("none").unwrap_or_else(|e| e.len() as i32);
    let dense: Vec<_> = [0, 1, 2, 3, 4, 5, 6, 255].map(dense).into();
    let sparse: Vec<_> = [-5, 0, 1_000_000_000_000, i64::MAX, 1, -1, i64::MIN].map(sparse).into();
    let wide: Vec<_> = [0, 5, 1 << 64, (1 << 64) + 5, u128::MAX].map(wide).into();
    let names: String = [Six::F, Six::E, Six::D, Six::C, Six::B, Six::A].map(name).iter().collect();
    let nested: Vec<_> = [None, Some(1), Some(2), Some(i32::MIN)].map(nested).into();
    format!("{dense:?} {sparse:?} {wide:?} {names} {nested:?}")
}
/// Compiled code that asks for its caller is told the same line when that was inlined.
pub fn inlined_callers() -> String {
    let direct = line();
    let own = line_of_its_own(1);
    let in_closure = Some(1).map(|_| line()).unwrap();
    let both = Some(2).map(line_of_its_own::<i32>).unwrap() == own;
    format!("{direct} {own} {in_closure} {both}")
}
#[track_caller]
fn tracked(n: i32) -> i32 {
    if n > 90 {
        // This reports the line of whoever called `tracked`, also for the overflow.
        return n + i32::MAX;
    }
    Some(n).filter(|n| *n > 0).expect("positive")
}
struct Asked(i32);
trait Asks {
    #[track_caller]
    fn line(&self) -> u32;
    fn hidden(&self) -> u32;
}
impl Asks for Asked {
    fn line(&self) -> u32 {
        std::panic::Location::caller().line() + self.0 as u32
    }
    #[track_caller]
    fn hidden(&self) -> u32 {
        std::panic::Location::caller().line()
    }
}
/// `Location::caller()` in interpreted functions, however they are reached.
pub fn caller_lines() -> String {
    let direct = line_of_caller("");
    let passed_on = line_passed_on(1);
    let in_closure = Some(1).map(|v| line_passed_on(v)).unwrap();
    let pointer: fn(i32) -> u32 = line_of_caller;
    let by_pointer = [pointer(1), Some(2).map(line_of_caller::<i32>).unwrap()];
    let object: &dyn Asks = &Asked(0);
    let by_table = [object.line(), object.hidden(), Asked(0).line(), Asked(0).hidden()];
    let last = std::panic::Location::caller().line();
    // Where a function passed by name was declared is as good as its caller gets, also in compiled code.
    format!("{direct} {passed_on} {in_closure} {by_pointer:?} {by_table:?} {last}")
}
/// What a bad index says, with the length and the index from all the places they can come from.
pub fn index_messages() -> String {
    use std::hint::black_box as given;
    fn get<T: Copy>(xs: &[T], i: usize) -> T {
        xs[i]
    }
    fn set<const N: usize>(xs: &mut [i32; N], i: usize) {
        xs[i] += 1
    }
    let all: [fn(); 10] = [
        || drop([1, 2, 3][given(7)]),
        || drop(get(&[1, 2], 2)),
        || drop(get::<u8>(&[], 0)),
        || set(&mut [0; 4], given(usize::MAX)),
        || drop([[1, 2], [3, 4]][given(1)][given(5)]),
        || drop([(); 1 << 40][given(1 << 41)]),
        || drop(given(&[1u64, 2][..])[given(1 << 33)]),
        // Both numbers are known when this is compiled.
        || {
            let (xs, i) = ([1, 2, 3], 3);
            #[allow(unconditional_panic)]
            drop(xs[i])
        },
        || {
            let xs = given([5, 6, 7]);
            for i in 0..=xs.len() {
                given(xs[i]);
            }
        },
        || drop(vec![1, 2][given(9)]),
    ];
    all.map(|f| payload(std::panic::catch_unwind(f).unwrap_err())).join("; ")
}
/// Matches on numbers of 128 bits, below and above what fits in 64.
pub fn wide_matches() -> String {
    fn unsigned(n: u128) -> i32 {
        match n {
            0 => 1,
            7 => 2,
            0x1_0000_0000_0000_0000 => 3,
            0x1_0000_0000_0000_0007 => 4,
            u128::MAX => 5,
            _ => 6,
        }
    }
    fn signed(n: i128) -> i32 {
        match n {
            -1 => 1,
            i128::MIN => 2,
            0 => 3,
            i128::MAX => 4,
            _ => 5,
        }
    }
    fn one(n: u128) -> bool {
        matches!(n, 0xffff_0000_0000_0000_0000_0001)
    }
    fn ranges(n: i128) -> i32 {
        match n {
            i128::MIN..=-1 => 1,
            0..=0x1_0000_0000_0000_0000 => 2,
            _ => 3,
        }
    }
    let high = 1u128 << 64;
    let u = [0, 7, high, high + 7, u128::MAX, 1, high + 1, u64::MAX as u128].map(unsigned);
    let s = [-1, i128::MIN, 0, i128::MAX, 1, -2, u64::MAX as i128].map(signed);
    let o = [0xffff_0000_0000_0000_0000_0001, 1, 0xffff_0000_0000_0000_0000_0000].map(one);
    let r = [-1, 0, high as i128, high as i128 + 1, i128::MIN].map(ranges);
    format!("{u:?} {s:?} {o:?} {r:?}")
}
/// The place every panic names: library functions, checks of the interpreter, and functions that ask for their caller.
pub fn panic_lines() -> String {
    let at = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let old = std::panic::take_hook();
    let (seen, here) = (at.clone(), std::thread::current().id());
    std::panic::set_hook(Box::new(move |i| {
        if std::thread::current().id() == here {
            let l = i.location().unwrap();
            let file = l.file().rsplit(['/', '\\']).next().unwrap().to_string();
            seen.lock().unwrap().push(format!("{file}:{}:{}", l.line(), l.column()))
        }
    }));
    let all: [fn() -> i32; 15] = [
        || None::<i32>.unwrap(),
        || None::<i32>.expect("a number"),
        || Err::<i32, _>(2).unwrap(),
        || Vec::<i32>::new().remove(0),
        || Vec::<i32>::new()[3],
        || [1, 2, 3][std::hint::black_box(7)],
        || std::hint::black_box(i32::MAX) + 1,
        || std::hint::black_box(i32::MIN).abs(),
        || -std::hint::black_box(i32::MIN),
        || 1 / std::hint::black_box(0),
        || 1 << std::hint::black_box(40),
        || std::hint::black_box("text")[9..].len() as i32,
        || tracked(0),
        || tracked(91),
        || {
            Some(1)
                .filter(|n| *n > 1)
                .map(|n| n + 1)
                .expect("the line of this")
        },
    ];
    for f in all {
        let _ = std::panic::catch_unwind(f);
    }
    std::panic::set_hook(old);
    let at = at.lock().unwrap();
    at.join(" ")
}
/// A panic in an inlined function still drops what its caller has, in order.
pub fn inlined_panics() -> String {
    let log = std::cell::RefCell::new(vec![]);
    let mut out = vec![];
    for at in 0..4 {
        out.push(caught(&log, || {
            let _outer = Say(&log, "outer");
            let xs = [1, 2, 3];
            let made: Vec<_> = (0..at + 1).map(|i| (Say(&log, "item"), *xs.get(i).expect("no more"))).collect();
            Some(made.len()).filter(|n| *n < 3).expect("too many");
        }));
        out.push(log.take().join(","))
    }
    out.join("; ")
}
/// Branches on floats and constants, and on enums whose tag is stored as a small number or inside a value.
pub fn constant_tests() -> String {
    fn kind(v: f32) -> u8 {
        if v == 0.0 {
            return 0;
        }
        if v < -2.0 {
            1
        } else if v >= 100.0 {
            2
        } else if v > 0.5 {
            3
        } else {
            4
        }
    }
    fn wide(v: f64) -> bool {
        if v != 3.0 { v <= 7.0 } else { false }
    }
    #[derive(Clone, Copy)]
    enum Shape {
        Flag(bool),
        Empty,
        Letter(char),
        Full,
    }
    fn shape(s: &Shape) -> i32 {
        match s {
            Shape::Flag(f) => *f as i32,
            Shape::Empty => 2,
            Shape::Letter(c) => *c as i32,
            Shape::Full => 3,
        }
    }
    fn niche(v: &Option<Option<bool>>) -> &'static str {
        match v {
            None => "none",
            Some(None) => "some none",
            Some(Some(true)) => "yes",
            Some(Some(false)) => "no",
        }
    }
    let floats = [0.0, -0.0, f32::NAN, -2.0, -2.5, 100.0, 99.9, 0.5, 0.75, f32::INFINITY, f32::NEG_INFINITY];
    let mut out = format!("{:?}", floats.map(kind));
    out += &format!(" {:?}", [3.0, 7.0, 7.5, f64::NAN, -0.0].map(wide));
    out += &format!(" {:?}", [Shape::Flag(true), Shape::Flag(false), Shape::Empty, Shape::Letter('x'), Shape::Full].map(|s| shape(&s)));
    out + &format!(" {:?}", [None, Some(None), Some(Some(true)), Some(Some(false))].map(|v| niche(&v)))
}
