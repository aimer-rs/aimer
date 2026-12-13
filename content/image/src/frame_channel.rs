//! The bounded channel between a GIF's decoder thread and the UI thread.
//!
//! One thread sends and one receives. The sender sleeps while the channel is
//! full, so a decoder stays only a few frames ahead of what is shown. The
//! receiver never waits. Dropping either end is seen by the other.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use aimer_venus::mpsc::TryRecvError;

struct State<T> {
    queue: VecDeque<T>,
    sender_gone: bool,
    receiver_gone: bool,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    /// Only one end can be asleep at a time: the sender on a full queue, the
    /// receiver on an empty one.
    changed: Condvar,
    capacity: usize,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Sender<T>(Arc<Shared<T>>);

pub(crate) struct Receiver<T>(Arc<Shared<T>>);

/// Creates a channel holding at most `capacity` messages, which must not be
/// zero.
pub(crate) fn bounded<T>(capacity: usize) -> (Sender<T>, Receiver<T>) {
    debug_assert!(capacity > 0, "a bounded channel needs room for a message");
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            queue: VecDeque::with_capacity(capacity),
            sender_gone: false,
            receiver_gone: false,
        }),
        changed: Condvar::new(),
        capacity,
    });
    (Sender(Arc::clone(&shared)), Receiver(shared))
}

impl<T> Sender<T> {
    /// Sends `value`, sleeping while the channel is full. Returns the value
    /// once the receiver is gone.
    pub(crate) fn send(&self, value: T) -> Result<(), T> {
        let shared = &*self.0;
        let mut state = shared
            .changed
            .wait_while(shared.lock(), |state| {
                !state.receiver_gone && state.queue.len() >= shared.capacity
            })
            .unwrap_or_else(PoisonError::into_inner);
        if state.receiver_gone {
            return Err(value);
        }
        state.queue.push_back(value);
        drop(state);
        shared.changed.notify_one();
        Ok(())
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        self.0.lock().sender_gone = true;
        self.0.changed.notify_one();
    }
}

impl<T> Receiver<T> {
    /// Takes a queued message without waiting. What was sent before the sender
    /// left is still delivered.
    pub(crate) fn try_recv(&self) -> Result<T, TryRecvError> {
        let mut state = self.0.lock();
        match state.queue.pop_front() {
            Some(value) => {
                drop(state);
                self.0.changed.notify_one();
                Ok(value)
            }
            None if state.sender_gone => Err(TryRecvError::Disconnected),
            None => Err(TryRecvError::Empty),
        }
    }

    /// As [`try_recv`](Self::try_recv), waiting up to `timeout` for a message.
    #[cfg(test)]
    pub(crate) fn recv_timeout(&self, timeout: std::time::Duration) -> Result<T, TryRecvError> {
        let (state, _) = self
            .0
            .changed
            .wait_timeout_while(self.0.lock(), timeout, |state| {
                !state.sender_gone && state.queue.is_empty()
            })
            .unwrap_or_else(PoisonError::into_inner);
        drop(state);
        self.try_recv()
    }

    /// How many messages are queued.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.lock().queue.len()
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        self.0.lock().receiver_gone = true;
        self.0.changed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_messages_outlive_the_sender() {
        let (sender, receiver) = bounded(2);
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
        sender.send(1).unwrap();
        sender.send(2).unwrap();
        drop(sender);

        assert_eq!(receiver.try_recv(), Ok(1));
        assert_eq!(receiver.try_recv(), Ok(2));
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn a_full_channel_holds_the_sender_until_there_is_room() {
        let (sender, receiver) = bounded(1);
        sender.send(1).unwrap();
        let second = std::thread::spawn(move || sender.send(2));
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!second.is_finished());

        assert_eq!(receiver.try_recv(), Ok(1));

        assert_eq!(second.join().unwrap(), Ok(()));
        assert_eq!(receiver.try_recv(), Ok(2));
    }

    #[test]
    fn dropping_the_receiver_releases_a_waiting_sender() {
        let (sender, receiver) = bounded(1);
        sender.send(1).unwrap();
        let second = std::thread::spawn(move || sender.send(2));
        std::thread::sleep(std::time::Duration::from_millis(20));

        drop(receiver);

        assert_eq!(second.join().unwrap(), Err(2));
    }
}
