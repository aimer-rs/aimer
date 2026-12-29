use mini::*;
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

pub fn start() -> App {
    App::new(member::Counter { count: 5 })
}
fn wait<F: Future>(f: F) -> F::Output {
    let mut f = Box::pin(f);
    loop {
        if let Poll::Ready(r) = f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            return r;
        }
    }
}
pub fn report() -> String {
    let place = &member::HOME;
    format!(
        "{} | {} {:?} | {} | {:?} | calls {}",
        member::label().text(2),
        place.name,
        place.at,
        wait(member::later(1)),
        member::twice(&"x".to_string()),
        member::count(),
    )
}
pub fn fails() -> u32 {
    member::fails()
}
thread_local!(static SLOW: RefCell<Option<Pin<Box<dyn Future<Output = u32>>>>> = const { RefCell::new(None) });
fn poll() -> Option<u32> {
    SLOW.with_borrow_mut(|s| match s.as_mut().unwrap().as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(r) => Some(r),
        Poll::Pending => None,
    })
}
/// Leaves a function of the member waiting in its middle.
pub fn begin() -> u32 {
    SLOW.set(Some(Box::pin(member::slow(1))));
    poll().is_none() as u32
}
pub fn end() -> u32 {
    poll().unwrap_or(0)
}
