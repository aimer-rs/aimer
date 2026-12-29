use std::{cell::RefCell, future::Future, pin::Pin};
use std::task::{Context, Poll, Waker};
thread_local!(static SLOW: RefCell<Option<Pin<Box<dyn Future<Output = String>>>>> = const { RefCell::new(None) });
async fn pause() {
    let mut first = true;
    std::future::poll_fn(move |_| if std::mem::take(&mut first) { Poll::Pending } else { Poll::Ready(()) }).await
}
async fn slow(n: u64) -> String {
    let a = n + 1;
    pause().await;
    format!("v1 {a}")
}
/// Is not edited, but holds what is.
async fn outer(n: u64) -> String {
    slow(n).await
}
fn poll() -> Option<String> {
    SLOW.with_borrow_mut(|s| match s.as_mut().unwrap().as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(r) => Some(r),
        Poll::Pending => None,
    })
}
/// Leaves the function waiting in its middle.
pub fn begin() -> u32 {
    SLOW.set(Some(Box::pin(outer(1))));
    poll().is_none() as u32
}
pub fn end() -> String {
    poll().unwrap_or("waits".into())
}
