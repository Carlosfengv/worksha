//! A response, reply and write receipt have independent identities. Aggregate the
//! union in each scope so two skills can share an outcome without doubling it.
use super::{Hit, SkillQuery, Stamp, Turn, Turns, Write, associated, known_turn, skill_name};
use crate::{
    plugin::platform::{
        SkillDetails, SkillEvaluation, SkillMetrics, SkillRating, SkillRatingCounts, SkillReply,
        SkillResult,
    },
    projects::hash,
    sessions::journal::DeliveryTarget,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

fn evaluation(q: &SkillQuery<'_>, key: impl serde::Serialize) -> SkillEvaluation {
    let digest = hash(&serde_json::to_string(&key).expect("scalar skill identity"));
    let target_id = format!("s_{}", &digest[..62]);
    let feedback = q.feedback.get(&target_id).cloned();
    SkillEvaluation {
        target_id,
        feedback,
    }
}

fn contribution(q: &SkillQuery<'_>, hit: &Hit<'_>) -> SkillEvaluation {
    let c = hit.call;
    evaluation(
        q,
        (
            "call",
            &c.session_id,
            &c.turn_id,
            &c.id,
            &c.timestamp,
            skill_name(c),
        ),
    )
}
pub(super) fn file(q: &SkillQuery<'_>, w: &Write<'_>, path: &str) -> SkillEvaluation {
    let r = w.record;
    evaluation(
        q,
        (
            "file",
            &r.session_id,
            &r.turn_id,
            &r.id,
            &r.occurred_at,
            path,
        ),
    )
}
fn count(stats: &mut SkillRatingCounts, e: SkillEvaluation) {
    stats.eligible += 1;
    if let Some(f) = e.feedback {
        match f.rating {
            SkillRating::Direct => stats.direct += 1,
            SkillRating::Modified => stats.modified += 1,
            SkillRating::Rejected => stats.rejected += 1,
            SkillRating::Unsure => stats.unsure += 1,
        }
    }
}
fn tokens(values: impl Iterator<Item = u64>) -> Option<u128> {
    values.map(u128::from).reduce(|a, b| a + b)
}
fn measured<'a>(hit: &'a Hit<'_>, turn: Option<&Turn<'_>>) -> Option<(&'a str, u64)> {
    let id = hit.read.unwrap_or(hit.call).model_response_id.as_deref()?;
    Some((id, (*turn?.responses.get(id)?)?))
}
pub(super) fn metrics(
    hits: &[Hit<'_>],
    turns: &Turns<'_>,
    unique: &HashSet<&str>,
    earliest: &HashMap<&str, Stamp>,
    q: &SkillQuery<'_>,
) -> SkillMetrics {
    let mut m = SkillMetrics::default();
    if !q.filter.benchmark && q.quality.is_some_and(|data| data.task_feedback.is_some()) {
        m.tasks = Some(Default::default());
    }
    let mut responses = HashMap::new();
    for hit in hits {
        m.observed += usize::from(hit.result == SkillResult::Observed);
        count(&mut m.contributions, contribution(q, hit));
        if let Some((id, value)) =
            measured(hit, known_turn(hit.call).and_then(|key| turns.get(key)))
        {
            m.covered_calls += 1;
            responses.insert(id, value);
        }
    }
    m.response_count = responses.len();
    m.response_tokens = tokens(responses.into_values()).map(|n| n.to_string());
    let mut sum = 0;
    let mut shared = HashSet::new();
    for key in unique {
        let Some(turn) = turns.get(key) else { continue };
        if let (Some(stats), Some(task)) = (&mut m.tasks, &turn.task) {
            stats.total += 1;
            stats.shared += usize::from(task.skill_count > 1);
            match task.feedback.as_ref().map(|f| f.satisfied) {
                Some(true) => stats.satisfied += 1,
                Some(false) => stats.dissatisfied += 1,
                None => {}
            }
        }
        m.turn_responses += turn.responses.len();
        for value in turn.responses.values().flatten() {
            sum += u128::from(*value);
            m.measured_responses += 1;
        }
        m.covered_turns += usize::from(turn.responses.values().any(Option::is_some));
        let Some(&after) = earliest.get(key) else {
            continue;
        };
        if let Some((reply, _)) = turn.reply.filter(|(r, _)| r.at > after) {
            m.replies += 1;
            count(
                &mut m.outcomes,
                evaluation(q, ("reply", key, &reply.id, reply.at.0.to_rfc3339())),
            );
        }
        if q.include_writes {
            for write in associated(turns, key, after) {
                for item in &write.record.files {
                    if (q.visible)(Path::new(&item.path)) {
                        if write.shared {
                            shared.insert(&item.path);
                        }
                        count(&mut m.outcomes, file(q, write, &item.path));
                    }
                }
            }
        }
    }
    m.shared_files = shared.len();
    m.turn_tokens = (m.measured_responses > 0).then(|| sum.to_string());
    m
}

pub(super) fn details(hit: &Hit<'_>, turn: Option<&Turn<'_>>, q: &SkillQuery<'_>) -> SkillDetails {
    let reply = turn.and_then(|t| {
        let (r, links) = t.reply?;
        if r.at <= hit.returned? {
            return None;
        }
        let references = links
            .iter()
            .filter(|d| d.reply.as_ref() == Some(&r.native))
            .filter_map(|d| match &d.target {
                DeliveryTarget::File(path) if (q.visible)(path) => {
                    path.to_str().map(|p| super::sanitize_label(p, 2048))
                }
                DeliveryTarget::Commit(url) => Some(url.clone()),
                _ => None,
            })
            .take(12)
            .collect();
        Some(SkillReply {
            id: r.id.clone(),
            at: r.at.0.to_rfc3339(),
            references,
            shared: t.returns.get(1).is_some_and(|stamp| *stamp < r.at),
            evaluation: evaluation(q, ("reply", &hit.call.turn_id, &r.id, r.at.0.to_rfc3339())),
        })
    });
    SkillDetails {
        signal: hit.signal,
        profile: hit.profile.map(String::from),
        read_id: hit.read.map(|c| c.id.clone()),
        contribution: contribution(q, hit),
        reply,
        participants: turn
            .into_iter()
            .flat_map(|t| t.participants.iter())
            .take(12)
            .map(|name| (*name).to_owned())
            .collect(),
        participant_count: turn.map_or(0, |t| t.participants.len()),
        response_tokens: measured(hit, turn).map(|(_, n)| n.to_string()),
        turn_tokens: turn
            .and_then(|t| tokens(t.responses.values().flatten().copied()))
            .map(|n| n.to_string()),
        measured_responses: turn.map_or(0, |t| t.responses.values().flatten().count()),
        turn_responses: turn.map_or(0, |t| t.responses.len()),
    }
}
