//! Background work that the UI polls once per frame.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};

/// Shared between a job and its owner: cancellation and progress.
#[derive(Clone, Default)]
pub struct Token {
    cancelled: Arc<AtomicBool>,
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
}

impl Token {
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
    }
    pub fn advance(&self, by: u64) {
        self.done.fetch_add(by, Ordering::Relaxed);
    }
    /// 0..=1, or `None` while the total is unknown.
    pub fn progress(&self) -> Option<f32> {
        match self.total.load(Ordering::Relaxed) {
            0 => None,
            t => Some((self.done.load(Ordering::Relaxed) as f32 / t as f32).min(1.0)),
        }
    }
}

/// A running computation. Dropping it cancels the work.
pub struct Job<T> {
    rx: mpsc::Receiver<T>,
    pub token: Token,
}

impl<T: Send + 'static> Job<T> {
    /// `wake` runs when the result is ready, so an idle UI can repaint.
    pub fn spawn(
        wake: impl FnOnce() + Send + 'static,
        work: impl FnOnce(&Token) -> T + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let token = Token::default();
        let inner = token.clone();
        std::thread::spawn(move || {
            let out = work(&inner);
            if !inner.cancelled() {
                let _ = tx.send(out);
                wake();
            }
        });
        Self { rx, token }
    }

    pub fn poll(&self) -> Poll<T> {
        match self.rx.try_recv() {
            Ok(v) => Poll::Ready(v),
            Err(mpsc::TryRecvError::Empty) => Poll::Pending,
            // The worker panicked. Never leave the UI spinning on it.
            Err(mpsc::TryRecvError::Disconnected) => Poll::Failed,
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.token.cancelled.store(true, Ordering::Relaxed);
    }
}

pub enum Poll<T> {
    Pending,
    Ready(T),
    Failed,
}

/// Take the result out of an optional job slot, clearing it once finished.
pub fn take<T: Send + 'static>(slot: &mut Option<Job<T>>) -> Option<T> {
    match slot.as_ref()?.poll() {
        Poll::Pending => None,
        Poll::Failed => {
            *slot = None;
            None
        }
        Poll::Ready(v) => {
            *slot = None;
            Some(v)
        }
    }
}
