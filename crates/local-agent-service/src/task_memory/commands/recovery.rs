//! Only authenticated, verified live writes enter this queue. It carries no
//! text or credentials. Restart leaves the durable marker for manual review.
use super::*;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::Notify;

const BACKOFF: [u64; 3] = [2, 6, 18];
const CAPACITY: usize = 64;

#[derive(Clone)]
struct Job {
    project: String,
    grant: String,
    session: String,
    key: String,
    staged: bool,
    attempt: usize,
    due: Instant,
}

#[derive(Default)]
pub(in crate::task_memory) struct Queue {
    jobs: Mutex<HashMap<String, Job>>,
    wake: Notify,
}

impl Queue {
    pub(super) fn schedule(&self, rule: &Rule, row: &Candidate, staged: bool) -> bool {
        let Ok(mut jobs) = self.jobs.lock() else {
            return false;
        };
        if let Some(job) = jobs.get(&row.key) {
            return job.grant == rule.id;
        }
        if jobs.len() >= CAPACITY {
            return false;
        }
        jobs.insert(
            row.key.clone(),
            Job {
                project: rule.config.project_id.clone(),
                grant: rule.id.clone(),
                session: row.session_id.clone(),
                key: row.key.clone(),
                staged,
                attempt: 0,
                due: Instant::now() + Duration::from_secs(BACKOFF[0]),
            },
        );
        self.wake.notify_one();
        true
    }

    pub(super) fn scheduled(&self, rule: &Rule, key: &str) -> bool {
        self.jobs
            .lock()
            .is_ok_and(|jobs| jobs.get(key).is_some_and(|j| j.grant == rule.id))
    }

    pub(in crate::task_memory) async fn run(&self, state: &AppState) {
        loop {
            let Ok(next) = self
                .jobs
                .lock()
                .map(|jobs| jobs.values().min_by_key(|j| j.due).cloned())
            else {
                return;
            };
            let Some(job) = next else {
                self.wake.notified().await;
                continue;
            };
            if job.due > Instant::now() {
                tokio::select! {
                    _ = self.wake.notified() => continue,
                    _ = tokio::time::sleep_until(job.due.into()) => {}
                }
            }
            let retry = job.run(state).await;
            let Ok(mut jobs) = self.jobs.lock() else {
                return;
            };
            if retry && let Some(seconds) = BACKOFF.get(job.attempt + 1) {
                if let Some(next) = jobs.get_mut(&job.key) {
                    next.attempt += 1;
                    next.due = Instant::now() + Duration::from_secs(*seconds);
                }
            } else {
                jobs.remove(&job.key);
            }
        }
    }
}

impl Job {
    // No lock or IAM permit is retained during backoff. A revoked grant, an
    // edited source or a retired decision ends the job even if it was queued.
    async fn run(&self, state: &AppState) -> bool {
        let Some(grant) = state
            .readonly
            .memory_automation
            .grant(&self.project)
            .filter(|g| g.id == self.grant)
        else {
            return false;
        };
        let Some(_plugin) = state.readonly.intake.acquire_for(Some(PLUGIN)) else {
            return false;
        };
        let Ok(_reader) = crate::iam::memory_reader(state, grant.owner).await else {
            return false;
        };
        let job = self.clone();
        let snapshot = state.clone();
        let work = move || {
            let ctx = Context::open(&snapshot, Some(&grant.scope))?;
            let source = ctx
                .sources
                .get(&job.session)
                .filter(|s| s.project_id == job.project)
                .ok_or_else(changed)?;
            execute(
                &ctx,
                source,
                Request::Automatic(&grant, &job.key, job.staged),
            )
        };
        match blocking::run_with(state.query_capacity.clone(), work).await {
            Err(blocking::Error::Busy) => true,
            Ok(Err((status, _))) => status == StatusCode::SERVICE_UNAVAILABLE,
            _ => false,
        }
    }
}
