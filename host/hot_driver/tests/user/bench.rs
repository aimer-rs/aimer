fn add(n: i32) -> i32 {
    n + 1
}
fn fib(n: i32) -> i32 {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}
pub fn locals() -> i32 {
    let mut n = 0;
    let mut s = 0;
    while n < 1000 {
        s += n;
        n += 1;
    }
    s
}
pub fn branches() -> i32 {
    let mut s = 0;
    for n in 0..1000 {
        if n % 2 == 0 {
            s += 1;
        } else {
            s -= 1;
        }
    }
    s
}
pub fn calls() -> i32 {
    let mut s = 0;
    for _ in 0..1000 {
        s = add(s);
    }
    s
}
pub fn recursion() -> i32 {
    fib(12)
}
pub fn projections() -> i32 {
    let mut a = [0; 20];
    for n in 0usize..1000 {
        a[n % 20] += 1;
    }
    a[0]
}
