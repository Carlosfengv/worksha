//! The native bridges each own one process-wide Core ML model. Keep the
//! tokenizer and the native reference under a single lifetime and lock.
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokenizers::Tokenizer;

struct Loaded {
    tokenizer: Tokenizer,
    last_use: Instant,
}

pub(in crate::task_memory) struct Native {
    loaded: Mutex<Option<Loaded>>,
    ready: AtomicBool,
    close: unsafe extern "C" fn(),
}

impl Native {
    pub const fn new(close: unsafe extern "C" fn()) -> Self {
        Self {
            loaded: Mutex::new(None),
            ready: AtomicBool::new(false),
            close,
        }
    }

    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub fn load(&self, tokenizer: Tokenizer, open: impl FnOnce(&Tokenizer) -> bool) -> bool {
        let Ok(mut slot) = self.loaded.lock() else {
            return false;
        };
        if slot.is_some() {
            return true;
        }
        if !open(&tokenizer) {
            // SAFETY: open may have retained a model before warm-up failed.
            // The bridge is exclusively held until it is empty again.
            unsafe { (self.close)() };
            return false;
        }
        *slot = Some(Loaded {
            tokenizer,
            last_use: Instant::now(),
        });
        self.ready.store(true, Ordering::Release);
        true
    }

    pub fn predict<T>(
        &self,
        interactive: bool,
        predict: impl FnOnce(&Tokenizer) -> Option<T>,
    ) -> Option<T> {
        if !self.ready() {
            return None;
        }
        let mut slot = if interactive {
            self.loaded.try_lock().ok()?
        } else {
            self.loaded.lock().ok()?
        };
        let model = slot.as_mut()?;
        let output = predict(&model.tokenizer);
        model.last_use = Instant::now();
        output
    }

    pub fn release_after(&self, idle: Duration) {
        let mut slot = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|model| model.last_use.elapsed() >= idle)
        {
            self.ready.store(false, Ordering::Release);
            // SAFETY: no prediction or load can be in progress under this lock.
            unsafe { (self.close)() };
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Barrier, atomic::AtomicUsize};

    fn vocabulary() -> Tokenizer {
        Tokenizer::new(tokenizers::models::wordlevel::WordLevel::default())
    }

    #[test]
    fn failed_warmup_and_duplicate_load_do_not_leak_native_references() {
        static RELEASES: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn close() {
            RELEASES.fetch_add(1, Ordering::Relaxed);
        }
        let model = Native::new(close);
        assert!(!model.load(vocabulary(), |_| false));
        assert!(!model.ready());
        assert_eq!(RELEASES.load(Ordering::Relaxed), 1);
        assert!(model.load(vocabulary(), |_| true));
        assert!(model.load(vocabulary(), |_| panic!("already loaded")));
        model.release_after(Duration::from_secs(300));
        assert!(model.ready());
        model.release_after(Duration::ZERO);
        model.release_after(Duration::ZERO);
        assert_eq!(RELEASES.load(Ordering::Relaxed), 2);
        assert!(!model.ready());
    }

    #[test]
    fn interactive_queries_never_wait_and_release_cannot_interrupt_inference() {
        static CLOSED: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn close() {
            CLOSED.store(true, Ordering::Release);
        }
        let model = Native::new(close);
        let started = Barrier::new(2);
        let finish = Barrier::new(2);
        assert!(model.load(vocabulary(), |_| true));
        std::thread::scope(|scope| {
            let job = scope.spawn(|| {
                model.predict(false, |_| {
                    started.wait();
                    finish.wait();
                    Some(!CLOSED.load(Ordering::Acquire))
                })
            });
            started.wait();
            scope.spawn(|| model.release_after(Duration::ZERO));
            let busy = model.predict(true, |_| Some(1));
            finish.wait();
            assert_eq!(busy, None);
            assert_eq!(job.join().unwrap(), Some(true));
        });
        assert!(CLOSED.load(Ordering::Acquire));
        assert!(!model.ready());
        assert!(model.load(vocabulary(), |_| true));
        assert_eq!(model.predict(true, |_| Some(2)), Some(2));
        model.release_after(Duration::ZERO);
    }
}
