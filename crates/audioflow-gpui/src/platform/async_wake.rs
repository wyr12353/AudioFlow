//! Zero-dependency async wakeup primitives (`AsyncSender`/`AsyncReceiver` and `AsyncSignal`)
//! used to bridge blocking OS/core threads into GPUI's async executor without timer polling.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

struct QueueState<T> {
    items: VecDeque<T>,
    waker: Option<Waker>,
    senders: usize,
    closed: bool,
}

pub struct AsyncSender<T> {
    inner: Arc<Mutex<QueueState<T>>>,
}

impl<T> Clone for AsyncSender<T> {
    fn clone(&self) -> Self {
        {
            let mut state = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.senders = state.senders.saturating_add(1);
        }
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> Drop for AsyncSender<T> {
    fn drop(&mut self) {
        let waker = {
            let mut state = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.senders = state.senders.saturating_sub(1);
            if state.senders == 0 {
                state.closed = true;
                state.waker.take()
            } else {
                None
            }
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> AsyncSender<T> {
    /// Pushes an item and wakes any awaiting receiver immediately.
    /// Returns `false` if the receiver has been dropped.
    pub fn send(&self, value: T) -> bool {
        let waker = {
            let mut state = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.closed {
                return false;
            }
            state.items.push_back(value);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        true
    }
}

pub struct AsyncReceiver<T> {
    inner: Arc<Mutex<QueueState<T>>>,
}

impl<T> Drop for AsyncReceiver<T> {
    fn drop(&mut self) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.closed = true;
        state.waker = None;
    }
}

impl<T> AsyncReceiver<T> {
    pub fn try_recv(&self) -> Option<T> {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.items.pop_front()
    }

    pub fn recv(&self) -> RecvFuture<'_, T> {
        RecvFuture { inner: &self.inner }
    }
}

pub struct RecvFuture<'a, T> {
    inner: &'a Arc<Mutex<QueueState<T>>>,
}

impl<T> Future for RecvFuture<'_, T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(item) = state.items.pop_front() {
            return Poll::Ready(Some(item));
        }
        if state.closed {
            return Poll::Ready(None);
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

pub fn async_channel<T>() -> (AsyncSender<T>, AsyncReceiver<T>) {
    let inner = Arc::new(Mutex::new(QueueState {
        items: VecDeque::new(),
        waker: None,
        senders: 1,
        closed: false,
    }));
    (
        AsyncSender {
            inner: Arc::clone(&inner),
        },
        AsyncReceiver { inner },
    )
}

/// Edge-triggered wakeup signal with zero polling overhead when idle.
pub struct AsyncSignal {
    notified: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl AsyncSignal {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            notified: AtomicBool::new(false),
            waker: Mutex::new(None),
        })
    }

    pub fn notify(&self) {
        self.notified.store(true, Ordering::Release);
        let waker = self
            .waker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn wait(&self) -> SignalFuture<'_> {
        SignalFuture { signal: self }
    }
}

pub struct SignalFuture<'a> {
    signal: &'a AsyncSignal,
}

impl Future for SignalFuture<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.signal.notified.swap(false, Ordering::AcqRel) {
            return Poll::Ready(());
        }
        let mut guard = self
            .signal
            .waker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Re-check under the waker lock to close the lost-wakeup window.
        if self.signal.notified.swap(false, Ordering::AcqRel) {
            return Poll::Ready(());
        }
        *guard = Some(cx.waker().clone());
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Wake, Waker};

    struct CountWake(std::sync::atomic::AtomicUsize);
    impl Wake for CountWake {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn async_channel_wakes_and_drains_in_order() {
        let (tx, rx) = async_channel::<u32>();
        let counter = Arc::new(CountWake(std::sync::atomic::AtomicUsize::new(0)));
        let waker = Waker::from(Arc::clone(&counter));
        let mut cx = Context::from_waker(&waker);

        let mut fut = rx.recv();
        assert_eq!(Pin::new(&mut fut).poll(&mut cx), Poll::Pending);
        assert!(tx.send(10));
        assert!(tx.send(20));
        assert_eq!(counter.0.load(Ordering::Relaxed), 1);
        assert_eq!(Pin::new(&mut fut).poll(&mut cx), Poll::Ready(Some(10)));
        assert_eq!(rx.try_recv(), Some(20));
        assert_eq!(rx.try_recv(), None);
        drop(tx);
        let mut closed_fut = rx.recv();
        assert_eq!(Pin::new(&mut closed_fut).poll(&mut cx), Poll::Ready(None));
    }

    #[test]
    fn async_signal_handles_notify_before_and_after_poll() {
        let sig = AsyncSignal::new();
        sig.notify();

        let counter = Arc::new(CountWake(std::sync::atomic::AtomicUsize::new(0)));
        let waker = Waker::from(Arc::clone(&counter));
        let mut cx = Context::from_waker(&waker);

        let mut fut1 = sig.wait();
        assert_eq!(Pin::new(&mut fut1).poll(&mut cx), Poll::Ready(()));

        let mut fut2 = sig.wait();
        assert_eq!(Pin::new(&mut fut2).poll(&mut cx), Poll::Pending);
        sig.notify();
        assert_eq!(counter.0.load(Ordering::Relaxed), 1);
        assert_eq!(Pin::new(&mut fut2).poll(&mut cx), Poll::Ready(()));
    }
}
