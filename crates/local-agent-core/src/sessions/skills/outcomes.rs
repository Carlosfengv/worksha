//! A review belongs to the visible result of a single known turn, never to a skill.
use super::{CallSummary, SkillQuery, Stamp, Turn, sanitize_label, skill_name};
use crate::plugin::platform::{
    SkillProcess, SkillResult, SkillTask, SkillTaskFeedback, SkillTaskFile,
};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

pub(super) struct Attempt<'a> {
    pub call: &'a CallSummary,
    pub result: SkillResult,
    pub at: Option<DateTime<Utc>>,
    pub returned: Option<Stamp>,
}

#[derive(Default)]
struct Process {
    row: SkillProcess,
    first_receipt: Option<Stamp>,
    first_error_end: Option<DateTime<Utc>>,
    last_success_start: Option<DateTime<Utc>>,
}

type Files<'a> = BTreeMap<&'a str, (Stamp, &'a str, usize)>;

fn processes(
    turn: &Turn<'_>,
    reply: Option<Stamp>,
    files: Option<&Files<'_>>,
) -> (usize, Vec<SkillProcess>) {
    let mut by_name = BTreeMap::new();
    for a in &turn.attempts {
        let name = skill_name(a.call).unwrap_or("名称未知");
        let p = by_name.entry(name).or_insert_with(Process::default);
        let row = &mut p.row;
        if row.event_id.is_empty() {
            row.name = name.into();
            row.event_id = a.call.id.clone();
        }
        if let Some(at) = a.returned {
            p.first_receipt = Some(p.first_receipt.map_or(at, |old| old.min(at)));
        }
        match a.result {
            SkillResult::Observed => row.observed += 1,
            SkillResult::Unknown => row.unknown += 1,
            SkillResult::Returned => {
                row.returned += 1;
                p.last_success_start = p.last_success_start.max(a.at);
            }
            SkillResult::Error => {
                row.errors += 1;
                row.event_id = a.call.id.clone();
                if let Some(t) = a.call.result_at {
                    p.first_error_end = Some(p.first_error_end.map_or(t, |old| old.min(t)));
                }
            }
        }
    }
    let count = by_name.len();
    let rows = by_name
        .into_values()
        .take(12)
        .map(|mut p| {
            // Only count outcomes that follow this skill's own evidence.
            // The last visible write determines whether a file qualifies.
            if let Some(start) = p.first_receipt {
                p.row.subsequent_reply = reply.is_some_and(|at| at > start);
                p.row.subsequent_files = files.map(|f| f.values().filter(|w| w.0 > start).count());
            }
            p.row.recovered = p
                .first_error_end
                .zip(p.last_success_start)
                .is_some_and(|(a, b)| a < b);
            p.row
        })
        .collect();
    (count, rows)
}

pub(super) fn task(
    key: &str,
    turn: &Turn<'_>,
    q: &SkillQuery<'_>,
    reviews: &BTreeMap<String, SkillTaskFeedback>,
) -> Option<SkillTask> {
    let start = *turn.returns.first()?;
    let call = turn.attempts.first()?.call;
    let reply = turn.reply.map(|(r, _)| r).filter(|r| r.at > start);
    // The same outcome must have the same key regardless of page or skill.
    // If a final reply arrives or the visible writes change, stale votes cannot carry over.
    let mut digest = Sha256::new();
    digest.update(
        serde_json::to_vec(&(
            "task-v1",
            key,
            reply.map(|r| (&r.id, r.at.0.to_rfc3339(), r.chars)),
        ))
        .ok()?,
    );
    let mut paths = Files::new();
    if q.include_writes {
        for w in turn.writes.iter().filter(|w| w.start > start) {
            for file in &w.record.files {
                if !(q.visible)(Path::new(&file.path)) {
                    continue;
                }
                digest.update(
                    serde_json::to_vec(&(
                        &w.record.id,
                        w.start.0.to_rfc3339(),
                        &file.path,
                        &file.operation,
                    ))
                    .ok()?,
                );
                if file.operation == "delete" {
                    paths.remove(file.path.as_str());
                    continue;
                }
                let entry = paths
                    .entry(&file.path)
                    .or_insert((w.start, &w.record.id, 0usize));
                *entry = (w.start, &w.record.id, entry.2 + 1);
            }
        }
    }
    let end = reply
        .map(|r| r.at)
        .into_iter()
        .chain(paths.values().map(|w| w.0))
        .max()?;
    let fingerprint = format!("{:x}", digest.finalize());
    let target_id = format!("t_{}", &fingerprint[..62]);
    let (skill_count, processes) = processes(
        turn,
        reply.map(|r| r.at),
        q.include_writes.then_some(&paths),
    );
    let rewritten = paths.values().filter(|w| w.2 > 1).count();
    Some(SkillTask {
        feedback: reviews.get(&target_id).cloned(),
        target_id,
        session_id: call.session_id.clone(),
        session_title: call.session_title.clone(),
        project: call.project_name.as_deref().map(|s| sanitize_label(s, 200)),
        agent: call.agent_id.clone(),
        occurred_at: end.0.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        reply_id: reply.map(|r| r.id.clone()),
        file_count: q.include_writes.then_some(paths.len()),
        rewritten_files: q.include_writes.then_some(rewritten),
        files: paths
            .into_iter()
            .take(16)
            .map(|(path, (_, id, changes))| SkillTaskFile {
                path: sanitize_label(path, 2048),
                write_id: id.to_owned(),
                changes,
            })
            .collect(),
        processes,
        skill_count,
    })
}
