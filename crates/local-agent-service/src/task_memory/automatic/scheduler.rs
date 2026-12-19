//! One pending check per project. Older work keeps its place when another
//! check or a timer tick arrives. Never retain an IAM permit while waiting.
use super::*;
use tokio::time::Instant;

const POLL: Duration = Duration::from_millis(250);
const RETRIES: [u64; 3] = [2, 6, 18];

pub(super) enum Outcome {
    Done,
    Foreground,
    Busy,
}

pub(super) struct Check {
    grant: String,
    queued: Instant,
    ready: Instant,
    explicit: bool,
    retries: usize,
}

impl Check {
    fn new(grant: &str, explicit: bool, now: Instant) -> Self {
        Self {
            grant: grant.into(),
            queued: now,
            ready: now,
            explicit,
            retries: 0,
        }
    }

    fn overdue(&self, now: Instant) -> bool {
        now.duration_since(self.queued) >= Duration::from_secs(if self.explicit { 15 } else { 30 })
    }

    fn due(&self, now: Instant, idle: Duration) -> bool {
        let grace = if self.explicit {
            POLL
        } else {
            Duration::from_secs(3)
        };
        now >= self.ready && (idle >= grace || self.overdue(now))
    }

    fn delay(&mut self, now: Instant) -> bool {
        let Some(seconds) = RETRIES.get(self.retries) else {
            return false;
        };
        self.ready = now + Duration::from_secs(*seconds);
        self.queued = now;
        self.retries += 1;
        true
    }
}

type Pending = HashMap<String, Check>;

fn queue(pending: &mut Pending, project: &str, grant: &str, explicit: bool, now: Instant) {
    if let Some(check) = pending.get_mut(project)
        && check.grant == grant
    {
        check.explicit |= explicit;
        return;
    }
    pending.insert(project.to_owned(), Check::new(grant, explicit, now));
}

fn next(pending: &mut Pending, now: Instant, idle: Duration) -> Option<(String, Check)> {
    let key = pending
        .iter()
        .filter(|(_, check)| check.due(now, idle))
        .min_by_key(|(_, check)| check.queued)?
        .0
        .clone();
    pending.remove_entry(&key)
}

impl Automation {
    pub(super) fn enqueue(&self, project: &str, grant: &str) -> Result<()> {
        let mut pending = self.queued.lock().map_err(|_| unavailable())?;
        queue(&mut pending, project, grant, true, Instant::now());
        self.wake.notify_one();
        Ok(())
    }
}

// The outer lifecycle select cancels both waiting and in-flight work at exit.
pub(super) async fn run(state: &AppState) {
    let runtime = &state.readonly.memory_automation;
    let mut timer = tokio::time::interval(Duration::from_secs(INTERVAL));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut idle_since = Instant::now();
    loop {
        let waiting = runtime.queued.lock().is_ok_and(|q| !q.is_empty());
        let busy = state.observation.local_requests_active();
        tokio::select! {
            _ = timer.tick() => {
                runtime.refresh();
                let Ok(grants) = runtime.grants.lock() else { return };
                let Ok(mut pending) = runtime.queued.lock() else { return };
                let now = Instant::now();
                if !waiting { idle_since = now; }
                for (project, grant) in grants.iter() {
                    queue(&mut pending, project, &grant.id, false, now);
                }
                continue;
            }
            _ = runtime.wake.notified(), if !waiting => {
                idle_since = Instant::now();
                continue;
            }
            _ = tokio::time::sleep(POLL), if waiting => {}
        }
        let now = Instant::now();
        if busy || state.observation.local_requests_active() {
            idle_since = now;
        }
        // Even an overdue project must leave capacity for a new conversation.
        if state.observation.capacity.available_permits() < 2 {
            continue;
        }
        let Some((project, mut check)) = runtime
            .queued
            .lock()
            .ok()
            .and_then(|mut pending| next(&mut pending, now, now.duration_since(idle_since)))
        else {
            continue;
        };
        let Some(grant) = runtime.grant(&project).filter(|g| g.id == check.grant) else {
            continue;
        };
        let Some(_permit) = state.readonly.intake.acquire_for(Some(PLUGIN)) else {
            continue;
        };
        let outcome = generation::organize(state, project.clone(), grant, check.overdue(now)).await;
        idle_since = Instant::now();
        match outcome {
            Outcome::Done => continue,
            Outcome::Busy if !check.delay(idle_since) => continue,
            _ => {}
        }
        let Ok(mut pending) = runtime.queued.lock() else {
            return;
        };
        if let Some(newer) = pending.get(&project) {
            if newer.grant != check.grant {
                continue;
            }
            check.explicit |= newer.explicit;
        }
        pending.insert(project, check);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_checks_keep_the_oldest_deadline_and_do_not_starve_other_projects() {
        let mut q = Pending::new();
        let now = Instant::now();
        queue(&mut q, "a", "one", true, now);
        queue(&mut q, "b", "two", true, now + POLL);
        for _ in 0..100 {
            queue(&mut q, "a", "one", true, now + Duration::from_secs(14));
        }
        assert_eq!(q.len(), 2);
        assert!(next(&mut q, now, Duration::ZERO).is_none());
        let later = now + Duration::from_secs(15);
        let (key, mut job) = next(&mut q, later, Duration::ZERO).unwrap();
        assert_eq!(key, "a");
        assert!(job.delay(later));
        q.insert(key, job);
        queue(&mut q, "a", "one", true, later);
        assert_eq!(next(&mut q, later, POLL).unwrap().0, "b");
        assert!(next(&mut q, later, POLL).is_none());
        queue(&mut q, "a", "renewed", false, later);
        assert!(next(&mut q, later, POLL).is_none());
        let (_, mut fresh) = next(&mut q, later + Duration::from_secs(30), Duration::ZERO).unwrap();
        assert_eq!(fresh.grant, "renewed");
        for delay in RETRIES {
            assert!(fresh.delay(later));
            assert_eq!(fresh.ready - later, Duration::from_secs(delay));
        }
        assert!(!fresh.delay(later));
    }
}
