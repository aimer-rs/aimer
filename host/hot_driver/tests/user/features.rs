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
pub fn vectors_neon() -> String {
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
