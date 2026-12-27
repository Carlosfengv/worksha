// O_NONBLOCK does not bound open(2) on macOS, e.g. while a file access
// decision is pending. Never tie up the memory worker or Tokio shutdown on it.
use std::{
    cell::Cell,
    path::Path,
    sync::{Arc, Condvar, LazyLock, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_millis(150);
const RETRY_AFTER: Duration = Duration::from_secs(3);
const MAX_READS: usize = 8;
static READS: LazyLock<Arc<Reads>> = LazyLock::new(Arc::default);

// Count misses on the caller, not on the detached file worker. A worker
// may finish just after the deadline and before the list is serialized.
// Synchronous project checks on other requests cannot mark this one pending.
thread_local! {
    static DEFERRED: Cell<u64> = const { Cell::new(0) };
}

pub(in crate::task_memory) fn with_read_status<T>(check: impl FnOnce() -> T) -> (T, bool) {
    let start = DEFERRED.get();
    let result = check();
    (result, DEFERRED.get() != start)
}

#[derive(Default)]
struct Reads {
    active: Mutex<Vec<Pending>>,
    changed: Condvar,
}

struct Pending {
    root: Arc<Path>,
    start: Instant,
    retired: bool,
}

struct Permit(Arc<Reads>, Arc<Path>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|read| !Arc::ptr_eq(&read.root, &self.1));
        self.0.changed.notify_all();
    }
}

impl Reads {
    fn reserve(self: &Arc<Self>, root: &Path, until: Instant) -> Option<Permit> {
        let mut active = self.active.lock().ok()?;
        // An open started while locked can remain stuck even after unlock.
        // A later authorized request can probe again. Keep at most one
        // stranded worker per root, counted towards the global limit.
        loop {
            let same = |r: &Pending| r.root.as_ref() == root;
            let deadline = match active.iter().position(|r| same(r) && !r.retired) {
                Some(i)
                    if active[i].start.elapsed() >= RETRY_AFTER
                        && active.len() < MAX_READS
                        && !active.iter().any(|r| same(r) && r.retired) =>
                {
                    active[i].retired = true;
                    break;
                }
                Some(i) => until.min(active[i].start + WAIT),
                None if active.len() < MAX_READS => break,
                None if active.iter().all(|r| r.start.elapsed() >= WAIT) => return None,
                None => until,
            };
            let left = deadline.checked_duration_since(Instant::now())?;
            let (guard, wait) = self.changed.wait_timeout(active, left).ok()?;
            active = guard;
            if wait.timed_out() {
                return None;
            }
        }
        if Instant::now() >= until {
            return None;
        }
        let key = Arc::<Path>::from(root);
        active.push(Pending {
            root: key.clone(),
            start: Instant::now(),
            retired: false,
        });
        Some(Permit(self.clone(), key))
    }

    fn run<T: Send + 'static>(
        self: &Arc<Self>,
        root: &Path,
        read: impl FnOnce(&Path) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let until = Instant::now() + WAIT;
        let Some(permit) = self.reserve(root, until) else {
            DEFERRED.set(DEFERRED.get().wrapping_add(1));
            return None;
        };
        let (send, recv) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("memory-file".into())
            .spawn(move || {
                let result = read(&permit.1);
                drop(permit);
                // Late results are discarded, never cached or published.
                let _ = send.send(result);
            })
            .ok()?;
        match recv.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(value) => value,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                DEFERRED.set(DEFERRED.get().wrapping_add(1));
                None
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }
}

pub(super) fn read(root: &Path, name: &str) -> Option<String> {
    let name = name.to_owned();
    READS.run(root, move |path| super::read_checked(path, &name))
}

pub(super) fn probe<T: Send + 'static>(
    root: &Path,
    check: impl FnOnce(&Path) -> Option<T> + Send + 'static,
) -> Option<T> {
    READS.run(root, check)
}

pub(super) fn stalled(root: &Path) -> bool {
    READS
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|r| r.root.as_ref() == root && !r.retired && r.start.elapsed() >= WAIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stranded_worker_cannot_block_recovery_or_release_a_newer_permit() {
        let reads = Arc::new(Reads::default());
        let root = Path::new("/locked");
        let reserve = || reads.reserve(root, Instant::now() + WAIT);
        let old = reserve().unwrap();
        reads.active.lock().unwrap()[0].start -= RETRY_AFTER;
        assert_eq!(
            reads.run(root, |_| Some(String::from("fresh"))).as_deref(),
            Some("fresh")
        );
        let new = reserve().unwrap();
        reads.active.lock().unwrap()[1].start -= RETRY_AFTER;
        assert!(reserve().is_none());
        drop(old);
        let pending = reads.active.lock().unwrap();
        assert_eq!(pending.len(), 1);
        assert!(Arc::ptr_eq(&pending[0].root, &new.1));
        drop(pending);
        drop(new);
        assert!(reads.active.lock().unwrap().is_empty());
    }

    #[test]
    fn stalled_open_has_one_deadline_and_no_late_publication() {
        let reads = Arc::new(Reads::default());
        let project = Path::new("/one");
        let (release, held) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let (first, pending) = with_read_status(|| {
            reads.run(project, move |_| {
                held.recv().unwrap();
                done.send(()).unwrap();
                Some("old branch")
            })
        });
        assert!(pending);
        assert_eq!(first, None);
        let start = Instant::now();
        for _ in 0..120 {
            assert!(
                with_read_status(|| reads.run(project, |_| Some("unexpected"))) == (None, true)
            );
        }
        assert!(start.elapsed() < WAIT);
        assert_eq!(
            with_read_status(|| reads.run(Path::new("/other"), |_| Some("ok"))),
            (Some("ok"), false)
        );
        release.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(2)).unwrap();
        let active = reads.active.lock().unwrap();
        let (guard, wait) = reads
            .changed
            .wait_timeout_while(active, Duration::from_secs(2), |active| {
                active.iter().any(|r| r.root.as_ref() == project)
            })
            .unwrap();
        assert!(!wait.timed_out());
        drop(guard);
        assert_eq!(
            with_read_status(|| reads.run(project, |_| Some("new branch"))),
            (Some("new branch"), false)
        );
        assert_eq!(
            with_read_status(|| reads.run(project, |_| None::<u8>)),
            (None, false)
        );
    }
}
