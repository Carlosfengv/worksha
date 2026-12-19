use super::{Phase, Task, Workbench};
use chrono::{DateTime, Utc};
use local_agent_core::sessions::live::NativeActivity;
use std::{cell::RefCell, collections::VecDeque};

struct Wait {
    session: String,
    tool: String,
    start: i64,
    end: Option<i64>,
}

// Workbench has one active turn. Only keep its bounded transition metadata,
// never the approval payload, target paths, arguments, or decision.
#[derive(Default)]
pub(super) struct History(RefCell<VecDeque<Wait>>);

impl History {
    pub(super) fn observe(&self, task: &Task) {
        let mut waits = self.0.borrow_mut();
        let at = task.summary.updated;
        let approval = task
            .approval
            .as_ref()
            .filter(|_| task.summary.phase == Phase::Approval);
        if let Some(wait) = waits.back_mut().filter(|wait| wait.end.is_none()) {
            if approval.is_none() {
                wait.end = Some(at);
            }
            return;
        }
        if let (Some(request), Some(session)) = (approval, &task.session_id) {
            if waits.len() >= 64 {
                waits.pop_front();
            }
            waits.push_back(Wait {
                session: format!("{}:{session}", task.summary.agent.binary()),
                tool: request.tool.clone(),
                start: at,
                end: None,
            });
        }
    }

    pub(super) fn finish(&self) {
        if let Some(last) = self.0.borrow_mut().back_mut() {
            last.end
                .get_or_insert_with(|| Utc::now().timestamp_millis());
        }
    }
}

impl Workbench {
    pub(crate) fn annotate_approvals(&self, authorized: &mut [NativeActivity]) {
        let Ok(storage) = self.storage.try_lock() else {
            return;
        };
        let cutoff = Utc::now().timestamp_millis() - 10_800_000;
        for wait in storage.approvals.0.borrow().iter() {
            if wait.end.is_some_and(|end| end < cutoff) {
                continue;
            }
            // Do not create activities for sources outside this query's grants.
            let row = authorized
                .iter_mut()
                .filter(|row| row.session_id == wait.session)
                .filter_map(|row| {
                    let start = DateTime::parse_from_rfc3339(row.message_started_at.as_deref()?)
                        .ok()?
                        .timestamp_millis();
                    (start <= wait.start).then_some((start, row))
                })
                .max_by_key(|(start, _)| *start);
            if let Some((_, row)) = row {
                row.note_approval(&wait.tool, wait.start, wait.end);
            }
        }
    }
}
